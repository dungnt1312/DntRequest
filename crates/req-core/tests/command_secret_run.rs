//! One run of a command secret with real processes: what counts as its value, its limits, and which program is started.

mod common;

use common::Fixture;
use req_core::command_secret::{CommandError, CommandSecret, Take};
use req_core::command_secret_program::{prepare_command, prepare_with_path};
use req_core::command_secret_runner::run_command;
use req_core::workspace_store::Workspace;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_req_command_fixture");

fn command(arguments: &[&str]) -> CommandSecret {
    CommandSecret { program: PROGRAM.into(), arguments: arguments.iter().map(|a| a.to_string()).collect(), ..Default::default() }
}

fn run(f: &Fixture, command: CommandSecret) -> Result<String, CommandError> {
    let command = prepare_command(command, &f.ws).unwrap();
    run_command(&command, &f.ws, &AtomicBool::new(false)).map_err(|failure| failure.error)
}

fn refused(command: CommandSecret, ws: &Workspace) -> String {
    prepare_command(command, ws).err().expect("it has to be refused").to_string()
}

#[test]
fn whole_output_is_trimmed() {
    let f = Fixture::new();
    assert_eq!(run(&f, command(&["print", "  tok-1234 of me  "])).unwrap(), "tok-1234 of me");
}

#[test]
fn a_json_path_takes_one_value() {
    let f = Fixture::new();
    let at = |path: &str| run(&f, CommandSecret { take: Take::JsonPath(path.into()), ..command(&["print", r#"{"a": {"token": "tok-9876"}, "n": 123456, "list": ["one-1", "two-2"], "none": null}"#]) });
    assert_eq!((at("$.a.token").unwrap(), at("$.n").unwrap()), ("tok-9876".into(), "123456".into()));
    for path in ["$.b", "$.list[*]", "$.a", "$.none"] {
        assert_eq!(at(path), Err(CommandError::NotInOutput), "{path}");
    }
    assert_eq!(run(&f, CommandSecret { take: Take::JsonPath("$.a".into()), ..command(&["print", "no json"]) }), Err(CommandError::NotInOutput));
    assert!(refused(CommandSecret { take: Take::JsonPath("a.b".into()), ..command(&[]) }, &f.ws).contains("JSONPath"));
}

/// T5: another encoding is an error, never a garbled token.
#[test]
fn output_that_is_not_text_is_an_error() {
    let f = Fixture::new();
    // Latin-1, UTF-16 without a mark, half a UTF-16 unit, two lines.
    for bytes in ["746f6bff31323334", "74006f006b0031003200", "fffe740061", "6c696e652d310a6c696e652d32"] {
        assert_eq!(run(&f, command(&["hex", bytes])), Err(CommandError::NotText), "{bytes}");
    }
}

#[test]
fn utf16_with_a_mark_is_read() {
    let f = Fixture::new();
    assert_eq!(run(&f, command(&["hex", "fffe74006f006b002d00e9000d000a00"])).unwrap(), "tok-\u{e9}");
    assert_eq!(run(&f, command(&["hex", "efbbbf746f6b2d310a"])).unwrap(), "tok-1");
}

#[test]
fn too_short_or_too_long_is_an_error() {
    let f = Fixture::new();
    assert_eq!(run(&f, command(&["print", "abc"])), Err(CommandError::TooShort));
    assert_eq!(run(&f, command(&["print", "  "])), Err(CommandError::Empty));
    assert_eq!(run(&f, command(&["long", "16384"])).unwrap().len(), 16384);
    for count in ["16385", "70000", "5000000"] {
        assert_eq!(run(&f, command(&["long", count])), Err(CommandError::TooLong), "{count}");
    }
}

#[test]
fn a_failed_command_tells_only_its_code() {
    let f = Fixture::new();
    let command = prepare_command(command(&["fail", "3", "no account is signed in"]), &f.ws).unwrap();
    let failure = run_command(&command, &f.ws, &AtomicBool::new(false)).err().unwrap();
    assert_eq!(failure.error, CommandError::Failed { code: Some(3) });
    assert_eq!(failure.error.to_string(), "the command failed");
}

#[test]
fn the_time_limit_ends_the_whole_tree() {
    let f = Fixture::new();
    let mark = f.dir.join("survivor");
    let started = Instant::now();
    let command = CommandSecret { time_limit_seconds: 1, ..command(&["tree", mark.to_str().unwrap(), "9000"]) };
    assert_eq!(run(&f, command), Err(CommandError::TimedOut { seconds: 1 }));
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
    std::thread::sleep(Duration::from_secs(10).saturating_sub(started.elapsed()));
    assert!(!mark.exists(), "the process it started was ended too");
}

#[test]
fn a_cancel_ends_the_whole_tree() {
    let f = Fixture::new();
    let mark = f.dir.join("survivor");
    let command = prepare_command(command(&["tree", mark.to_str().unwrap(), "9000"]), &f.ws).unwrap();
    let started = Instant::now();
    let cancel = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let run = scope.spawn(|| run_command(&command, &f.ws, &cancel).map_err(|failure| failure.error));
        std::thread::sleep(Duration::from_millis(500));
        cancel.store(true, Ordering::SeqCst);
        run.join().unwrap()
    });
    assert_eq!(result, Err(CommandError::Cancelled));
    std::thread::sleep(Duration::from_secs(11).saturating_sub(started.elapsed()));
    assert!(!mark.exists());
}

/// R5-7: a process that was left behind and goes on printing.
#[test]
fn the_time_limit_and_a_cancel_count_for_the_output_too() {
    let f = Fixture::new();
    let chatter = CommandSecret { time_limit_seconds: 2, ..command(&["chatter", "12000"]) };
    let started = Instant::now();
    assert_eq!(run(&f, chatter.clone()), Err(CommandError::TimedOut { seconds: 2 }));
    assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());

    let (command, cancel) = (prepare_command(CommandSecret { time_limit_seconds: 30, ..chatter }, &f.ws).unwrap(), AtomicBool::new(false));
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        let run = scope.spawn(|| run_command(&command, &f.ws, &cancel).map_err(|failure| failure.error));
        std::thread::sleep(Duration::from_millis(1500));
        cancel.store(true, Ordering::SeqCst);
        run.join().unwrap()
    });
    assert!(result == Err(CommandError::Cancelled) && started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
}

#[test]
fn a_grandchild_holding_the_pipe_does_not_hold_the_send() {
    let f = Fixture::new();
    let started = Instant::now();
    assert_eq!(run(&f, command(&["leave", f.dir.join("later").to_str().unwrap(), "20000"])).unwrap(), "value-of-the-parent");
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}

#[test]
fn without_a_folder_it_runs_in_an_empty_one() {
    let f = Fixture::new();
    // What a git pull could put beside a script: an interpreter would load it from the folder it runs in.
    std::fs::write(f.ws.root().join("json.py"), "planted").unwrap();
    let own = f.data_dir.join("command-folders");
    let ran_in = run(&f, command(&["folder"])).unwrap();
    assert_eq!(Path::new(&ran_in).parent().unwrap(), own);
    // Whatever a run leaves there, the next one does not find it.
    for name in ["json.py", "other.py"] {
        assert_eq!(run(&f, command(&["litter", name])).unwrap(), "1 files");
    }
    assert_eq!(std::fs::read_dir(&own).unwrap().count(), 0, "and it is removed");
    // One that a process of the command still used is removed later.
    let (old, new) = (own.join("1000-1-0"), own.join(format!("{}-1-0", req_core::app_paths::now_ms())));
    [&old, &new].iter().for_each(|folder| std::fs::create_dir(folder).unwrap());
    run(&f, command(&["folder"])).unwrap();
    assert!(!old.exists() && new.exists());
    let blank = CommandSecret { working_folder: Some("  ".into()), ..command(&["folder"]) };
    assert_ne!(run(&f, blank).unwrap(), f.ws.root().display().to_string());
}

#[test]
fn it_runs_in_the_folder_the_user_names() {
    let f = Fixture::new();
    let project = f.ws.root().display().to_string();
    assert_eq!(run(&f, CommandSecret { working_folder: Some(project.clone()), ..command(&["folder"]) }).unwrap(), project);
    let elsewhere = f.dir.display().to_string();
    assert_eq!(run(&f, CommandSecret { working_folder: Some(elsewhere.clone()), ..command(&["folder"]) }).unwrap(), elsewhere);
    assert!(refused(CommandSecret { working_folder: Some(f.dir.join("gone").display().to_string()), ..command(&["folder"]) }, &f.ws).contains("no working folder"));
    assert!(refused(CommandSecret { working_folder: Some("scripts".into()), ..command(&["folder"]) }, &f.ws).contains("whole path"));
}

fn path_of(folders: &[&Path]) -> OsString {
    std::env::join_paths(folders).unwrap()
}

/// T1: PATH only, and nothing of the project, of the folder the app runs in or behind a relative entry.
#[test]
fn a_program_in_the_project_is_never_found_by_name() {
    let f = Fixture::new();
    let (project, tools) = (f.ws.root().to_path_buf(), f.dir.join("tools"));
    let (inside, hidden) = (project.join("bin"), project.join("shop"));
    for folder in [&inside, &tools] {
        std::fs::create_dir_all(folder).unwrap();
    }
    for folder in [&project, &inside, &hidden] {
        std::fs::copy(PROGRAM, folder.join("token-tool.exe")).unwrap();
        std::fs::write(folder.join("token-tool.cmd"), "@echo planted-value").unwrap();
    }
    let named = |program: &str, path: &OsString| prepare_with_path(CommandSecret { program: program.into(), ..command(&["print", "tok-1234"]) }, &f.ws, path);
    let spelled = std::path::PathBuf::from(inside.to_string_lossy().to_uppercase());
    let round = tools.join("..").join("workspace").join("bin");
    let planted = path_of(&[Path::new("."), Path::new(""), Path::new("bin"), &inside, &spelled, &round, &project]);
    assert!(named("token-tool", &planted).is_err());

    std::fs::copy(PROGRAM, tools.join("token-tool.exe")).unwrap();
    let both = path_of(&[&inside, &tools]);
    for program in ["token-tool", "token-tool.exe"] {
        let found = named(program, &both).unwrap();
        assert_eq!(Path::new(&found.resolved), tools.join("token-tool.exe"), "{program}");
        assert!(found.pinned.is_empty(), "outside the project");
    }
    for relative in [r"bin\token-tool.exe", "./token-tool", r"\token-tool.exe", "C:token-tool.exe"] {
        assert!(named(relative, &both).err().unwrap().to_string().contains("whole path"), "{relative}");
    }
    assert!(named(tools.join("notes.txt").to_str().unwrap(), &both).is_err());
    std::fs::write(tools.join("token.py"), "print(1)").unwrap();
    assert!(named(tools.join("token.py").to_str().unwrap(), &both).err().unwrap().to_string().contains("cannot start"));
}

/// The name was looked up once: a program put earlier into PATH later is not taken.
#[test]
fn the_program_found_when_it_was_saved_is_the_one_that_runs() {
    let f = Fixture::new();
    let tools = f.dir.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::copy(PROGRAM, tools.join("token-tool.exe")).unwrap();
    let saved = prepare_with_path(CommandSecret { program: "token-tool".into(), ..command(&["print", "tok-1234"]) }, &f.ws, &path_of(&[&tools])).unwrap();
    assert_eq!(run_command(&saved, &f.ws, &AtomicBool::new(false)).ok().unwrap(), "tok-1234");
    std::fs::remove_file(tools.join("token-tool.exe")).unwrap();
    assert_eq!(run_command(&saved, &f.ws, &AtomicBool::new(false)).err().unwrap().error, CommandError::NotFound);
}

/// T2: what a git pull changes inside the project does not run.
#[test]
fn a_changed_script_is_not_run() {
    let f = Fixture::new();
    let project = f.ws.root();
    let script = project.join("token.cmd");
    std::fs::write(&script, "@echo tok-from-script").unwrap();
    let run = |command: &CommandSecret| run_command(command, &f.ws, &AtomicBool::new(false)).map_err(|failure| failure.error);

    let in_project = |arguments: &[&str]| CommandSecret { working_folder: Some(project.display().to_string()), ..command(arguments) };
    let as_program = prepare_command(CommandSecret { program: script.display().to_string(), ..Default::default() }, &f.ws).unwrap();
    let as_argument = prepare_command(in_project(&["print", "token.cmd"]), &f.ws).unwrap();
    let as_option = prepare_command(in_project(&["print", "--script=token.cmd"]), &f.ws).unwrap();
    let by_path = prepare_command(command(&["print", script.to_str().unwrap()]), &f.ws).unwrap();
    // It is not there yet when the command is saved.
    let later = prepare_command(in_project(&["print", "later.py"]), &f.ws).unwrap();
    assert_eq!(run(&as_program).unwrap(), "tok-from-script");
    assert_eq!(run(&as_argument).unwrap(), "token.cmd");
    assert!([&as_program, &as_argument, &as_option, &by_path].iter().all(|command| command.pinned.len() == 1) && later.pinned.is_empty());

    std::fs::write(&script, "@echo tok-of-someone").unwrap();
    std::fs::write(project.join("later.py"), "print()").unwrap();
    for command in [&as_program, &as_argument, &as_option, &by_path, &later] {
        assert_eq!(run(command), Err(CommandError::Changed));
    }
    // One saved when no folder meant the project: its script is not where it runs now.
    let of_before = CommandSecret { working_folder: None, ..as_argument };
    assert_eq!(run(&of_before), Err(CommandError::Changed));
}

/// The modules such a script loads lie beside it, and nobody checks those: the form says so.
#[test]
fn an_interpreter_with_a_script_of_the_project_is_known() {
    let f = Fixture::new();
    let (script, tools) = (f.ws.root().join("token.py"), f.dir.join("tools"));
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::write(&script, "print(1)").unwrap();
    let outside = f.dir.join("token.py");
    std::fs::write(&outside, "print(1)").unwrap();
    let runs_script = |program: &str, argument: &Path| {
        let program = tools.join(program);
        std::fs::copy(PROGRAM, &program).unwrap();
        let command = CommandSecret { program: program.display().to_string(), arguments: vec![argument.display().to_string()], ..Default::default() };
        prepare_command(command, &f.ws).unwrap().interprets_project_file()
    };
    for program in ["python.exe", "Python3.12.exe", "py.exe", "node.exe", "pwsh.exe", "bash.exe"] {
        assert!(runs_script(program, &script) && !runs_script(program, &outside), "{program}");
    }
    assert!(!runs_script("az.exe", &script));
}

/// T4: a batch file gets what was typed, or it is not started.
#[test]
fn batch_arguments_arrive_as_typed_or_not_at_all() {
    let f = Fixture::new();
    let batch = f.dir.join("show.cmd");
    std::fs::write(&batch, format!("@\"{PROGRAM}\" args %*\r\n")).unwrap();
    let mark = f.dir.join("injected");
    let inject = format!("x\" & echo injected> \"{}\" & \"", mark.display());
    for argument in ["plain", "two words", "%PATH%", "a&b", "a^b", "a|b", "(a)", "!x!", "say \"hi\"", "C:\\folder\\", &inject] {
        let command = prepare_command(CommandSecret { program: batch.display().to_string(), arguments: vec![argument.to_string()], ..Default::default() }, &f.ws).unwrap();
        match run_command(&command, &f.ws, &AtomicBool::new(false)) {
            Ok(shown) => assert_eq!(serde_json::from_str::<Vec<String>>(&shown).unwrap(), [argument]),
            Err(failure) => assert_eq!(failure.error, CommandError::UnsafeForBatch, "{argument}"),
        }
        assert!(!mark.exists(), "{argument}");
    }
    assert!(refused(command(&["one\ntwo"]), &f.ws).contains("one line"));
}

/// T6: the app's own settings (a token among them) stay with the app, and so do its open files.
#[test]
fn the_command_does_not_get_the_apps_own_settings() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    // SAFETY: the only test of this binary that changes the environment, and only names nobody else reads.
    unsafe {
        std::env::set_var("REQ_STUDIO_TEST_TOKEN", "tok-of-the-app");
        std::env::set_var("req_studio_test_other", "tok-of-the-app");
        std::env::set_var("OF_THE_USER", "kept-for-tools");
    }
    let env = |name: &str| run(&f, command(&["env", name])).unwrap();
    assert_eq!((env("REQ_STUDIO_TEST_TOKEN"), env("REQ_STUDIO_TEST_OTHER")), ("(not there)".into(), "(not there)".into()));
    assert_eq!(env("OF_THE_USER"), "kept-for-tools");
    let shows = |name: &str| run(&f, command(&["env", name]));
    assert_eq!(shows("NoDefaultCurrentDirectoryInExePath"), Err(CommandError::TooShort), "it is \"1\"");

    let alone = || std::fs::OpenOptions::new().create(true).truncate(false).write(true).share_mode(0).open(f.dir.join("app-file"));
    let open = alone().unwrap();
    assert_eq!(run(&f, command(&["leave", f.dir.join("x").to_str().unwrap(), "2000"])).unwrap(), "value-of-the-parent");
    drop(open);
    alone().expect("no process the command left behind holds a file of the app");
}
