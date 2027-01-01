//! Test helper: the command of a command secret. The first argument selects what it does:
//! `print <text>`, `hex <bytes>`, `long <count>` (so many letters), `sleep <ms> <text>`, `fail <code> <stderr>`, `env <NAME>`, `args ...` (all of them as
//! JSON), `folder` (where it runs), `count <file> <ms> <prefix>` (adds a line to the file, waits, prints the prefix and
//! the number of lines), `leave <file> <ms>` (prints, ends, and leaves a process that holds its output), `tree <file>
//! <ms>` (waits for such a process), `chatter <ms>` (prints, ends, and leaves a process that goes on printing for that long), `litter <file>`
//! (writes a file where it runs and prints how many are there). The process left or waited for writes to the file when it lived to its end.

use std::io::Write;
use std::time::Duration;

fn spawn_child(arguments: &[&str]) -> std::io::Result<std::process::Child> {
    std::process::Command::new(std::env::current_exe()?).args(arguments).spawn()
}

fn main() -> std::io::Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let all: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let sleep = |ms: &str| std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or_default()));
    match all[..] {
        ["print", text] => println!("{text}"),
        ["hex", bytes] => {
            let bytes: Vec<u8> = (0..bytes.len() / 2).filter_map(|at| u8::from_str_radix(&bytes[at * 2..at * 2 + 2], 16).ok()).collect();
            std::io::stdout().write_all(&bytes)?;
        }
        ["long", count] => print!("{}", "x".repeat(count.parse().unwrap_or_default())),
        ["sleep", ms, text] => {
            sleep(ms);
            println!("{text}");
        }
        ["fail", code, text] => {
            println!("half-a-value-on-stdout");
            eprintln!("{text}");
            std::process::exit(code.parse().unwrap_or(1));
        }
        ["env", name] => println!("{}", std::env::var(name).unwrap_or_else(|_| "(not there)".into())),
        ["args", ..] => println!("{}", serde_json::to_string(&all[1..])?),
        ["folder"] => println!("{}", std::env::current_dir()?.display()),
        ["count", file, ms, prefix] => {
            std::fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(b"run\n")?;
            let runs = std::fs::read_to_string(file)?.lines().count();
            sleep(ms);
            println!("{prefix}{runs}");
        }
        ["leave", file, ms] => {
            spawn_child(&["survive", file, ms])?;
            println!("value-of-the-parent");
        }
        ["tree", file, ms] => {
            spawn_child(&["survive", file, ms])?.wait()?;
            println!("value-of-the-parent");
        }
        ["chatter", ms] => {
            spawn_child(&["chattering", ms])?;
            print!("value-of-the-parent");
        }
        ["chattering", ms] => {
            let end = std::time::Instant::now() + Duration::from_millis(ms.parse().unwrap_or_default());
            while std::time::Instant::now() < end && std::io::stdout().write_all(b".").and_then(|()| std::io::stdout().flush()).is_ok() {
                sleep("100");
            }
        }
        ["litter", name] => {
            std::fs::write(name, "left behind")?;
            println!("{} files", std::fs::read_dir(".")?.count());
        }
        ["survive", file, ms] => {
            sleep(ms);
            std::fs::write(file, "it lived")?;
        }
        _ => std::process::exit(64),
    }
    Ok(())
}
