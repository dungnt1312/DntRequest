//! What a script can make the app do outside the engine: keep names, answer calls, start commands (R6-4, R6-8, R6-10).

mod common;
mod hook_common;

use hook_common::{REQUEST, Shop, error_of, request, shop};
use req_core::caller_policy::Caller;
use req_core::command_secret::CommandSecret;
use std::time::{Duration, Instant};

const NO_MEMORY: &str = "The hook used more than 32 MB of memory";

/// The error the user reads, and how long it took.
fn failure(shop: &Shop, script: &str) -> (String, Duration) {
    let began = Instant::now();
    let outcome = shop.send_approved(&request(script, ""), Caller::User);
    (error_of(&outcome), began.elapsed())
}

/// Every text of these is a new one for the app, although only blanks or letters are added. Caught, they still end the
/// script. A few turns only, so that the test cannot fill the memory itself. `vars.refresh` ends after three names anyway.
#[test]
fn what_a_script_hands_over_counts_as_its_memory() {
    let shop = shop();
    for call in ["vars.get('base' + pad.slice(i))", "vars.get('none' + pad.slice(i))", "vars.set('a' + i, pad.slice(i))", "vars.set('a' + pad.slice(i), 'x')", "await send('login' + pad.slice(i))", "await send('login', { vars: { a: pad.slice(i) } })"] {
        let script = format!("const pad = ' '.repeat(8000000); for (let i = 0; i < 6; i++) try {{ {call} }} catch {{}}");
        let (error, _) = failure(&shop, &script);
        assert!(error.contains(NO_MEMORY), "{call}: {error}");
    }
    assert!(shop.got().is_empty(), "nothing was sent");
    // What fits is no matter.
    let (error, _) = failure(&shop, "for (let i = 0; i < 1000; i++) vars.get(' base'); if (vars.get('base ') !== vars.get('base')) throw 'no'");
    assert_eq!(error, "");
}

#[test]
fn a_loop_of_calls_ends_with_a_limit_that_names_itself() {
    let shop = shop();
    let (error, took) = failure(&shop, "while (true) try { vars.get('base') } catch {}");
    assert!(error.contains("The hook asked for variables and requests more than 10000 times"), "{error}");
    assert!(took < Duration::from_secs(7), "{took:?}");
}

/// The user presses Send once, so the program starts once.
#[test]
fn a_command_that_fails_is_not_started_for_every_call() {
    let shop = shop();
    let runs = shop.f.dir.join("runs.txt");
    let started = || std::fs::read_to_string(&runs).map_or(0, |text| text.lines().count());
    let command = CommandSecret { program: "cmd.exe".into(), arguments: vec!["/c".into(), format!("echo x>>{}&exit 1", runs.display())], ..Default::default() };
    shop.f.environments("shop").save_command("dev", "key", command).unwrap();
    let get = "for (let i = 0; i < 20; i++) try { vars.get('key') } catch (error) { if (i % 19 === 0) console.log(error.message) }";
    let outcome = shop.send_approved(&request(get, get), Caller::User);
    let consoles: Vec<Vec<&str>> = outcome.record().hooks.iter().map(|hook| hook.console.lines().collect()).collect();
    assert_eq!((error_of(&outcome).as_str(), started()), ("", 1), "{consoles:?}");
    assert!(consoles.len() == 2 && consoles.iter().flatten().all(|line| *line == consoles[0][0] && line.contains("key")), "{consoles:?}");
    // The next send tries again.
    shop.send();
    assert_eq!(started(), 2);
    // Asked for by name it is started once more, which has a limit of its own.
    shop.send_approved(&request("try { vars.get('key') } catch {} try { await vars.refresh('key') } catch {} try { vars.get('key') } catch {}", ""), Caller::User);
    assert_eq!(started(), 4, "{REQUEST}");
}
