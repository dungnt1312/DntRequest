//! A hook script sees the documented API and plain JavaScript, nothing else, and text never becomes code.

use crate::hook_engine_types::*;
use crate::hook_test_host::*;

/// Every name a before-hook can see. An engine update that adds one fails here: decide whether it may stay.
const GLOBALS: &str = "AggregateError Array ArrayBuffer AsyncDisposableStack BigInt BigInt64Array BigUint64Array Boolean DOMException DataView \
    Date DisposableStack Error EvalError Float16Array Float32Array Float64Array Infinity Int16Array Int32Array Int8Array InternalError Iterator \
    JSON Map Math NaN Number Object Promise Proxy RangeError ReferenceError Reflect RegExp Set String SuppressedError Symbol SyntaxError TypeError \
    URIError Uint16Array Uint32Array Uint8Array Uint8ClampedArray WeakMap WeakSet atob btoa console crypto decodeURI decodeURIComponent encodeURI \
    encodeURIComponent encoding escape globalThis isFinite isNaN parseFloat parseInt queueMicrotask request send time undefined unescape vars";

#[test]
fn nothing_but_the_documented_globals() {
    let list = "console.log(Object.getOwnPropertyNames(globalThis).sort().join(' '))";
    let mut host = TestHost::default();
    let expected = GLOBALS.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(printed(before(list), &mut host), [expected.clone()]);
    let mut names: Vec<&str> = expected.split(' ').chain(["response", "retry"]).collect();
    names.sort();
    assert_eq!(printed(after(list), &mut host), [names.join(" ")]);
}

#[test]
fn no_way_to_the_machine() {
    let names = ["fetch", "XMLHttpRequest", "WebSocket", "require", "module", "process", "std", "os", "bjson", "print", "scriptArgs", "setTimeout", "setInterval", "setImmediate",
        "performance", "SharedArrayBuffer", "Atomics", "WeakRef", "FinalizationRegistry", "navigator", "gc", "Deno", "WebAssembly"];
    let script = format!("console.log([{}].join())", names.map(|name| format!("typeof {name}")).join(", "));
    assert_eq!(printed(before(&script), &mut TestHost::default()), [["undefined"; 23].join(",")]);
}

#[test]
fn modules_cannot_be_loaded() {
    let mut host = TestHost::default();
    for name in ["C:/Windows/win.ini", "./hook.js", "std", "os", "data:text/javascript,1", "https://example.com/a.js", "hook", "prelude"] {
        let script = format!("try {{ await import('{name}'); console.log('loaded') }} catch {{ console.log('refused') }}");
        assert_eq!(printed(before(&script), &mut host), ["refused"], "{name}");
    }
    assert!(matches!(run(before("import x from 'std'"), &mut host).error, Some(HookError::Syntax { .. })));
}

/// T20: an answer of a server must never run, whatever the script does with it.
#[test]
fn text_never_becomes_code() {
    let mut host = TestHost::default();
    for attempt in [
        "eval('ran()')",
        "(0, eval)('ran()')",
        "globalThis['ev' + 'al']('ran()')",
        "new Function('ran()')()",
        "(() => {}).constructor('ran()')()",
        "(async () => {}).constructor('ran()')()",
        "(function* () {}).constructor('ran()')().next()",
        "(async function* () {}).constructor('ran()')().next()",
        "(class {}).constructor('ran()')()",
        "request.headers.get.constructor('ran()')()",
        "console.log.constructor.constructor('ran()')()",
        "Reflect.construct(Object.getPrototypeOf(() => {}).constructor, ['ran()'])()",
    ] {
        let script = format!("globalThis.ran = () => console.log('ran'); try {{ {attempt} }} catch {{}} console.log('end')");
        assert_eq!(printed(before(&script), &mut host), ["end"], "{attempt}");
    }
}

/// Walks everything a script can reach by properties, accessors and prototypes.
#[test]
fn no_removed_object_is_reachable() {
    let script = r#"
        const seen = new Set(), queue = [globalThis, () => {}, async () => {}, (function* () {}), (async function* () {}), (function* () {})(), (async function* () {})(), [].values(), new Map().entries(), /x/];
        while (queue.length) {
            const it = queue.pop();
            if (it === null || (typeof it !== "object" && typeof it !== "function") || seen.has(it)) continue;
            seen.add(it);
            queue.push(Object.getPrototypeOf(it));
            for (const key of Reflect.ownKeys(it)) {
                const { value, get, set } = Object.getOwnPropertyDescriptor(it, key);
                queue.push(value, get, set);
            }
        }
        const names = [...seen].filter(it => typeof it === "function").map(it => String(Object.getOwnPropertyDescriptor(it, "name")?.value));
        console.log(names.length > 500);
        console.log(names.filter(name => /^(eval|.*Function|SharedArrayBuffer|WeakRef|FinalizationRegistry)$/.test(name)).join());
    "#;
    assert_eq!(printed(before(script), &mut TestHost::default()), ["true", ""]);
}

#[test]
fn the_api_cannot_be_replaced() {
    let mut host = TestHost::with(&[("a", "1")]);
    for attempt in ["vars.get = () => 'x'", "vars = {}", "request.headers.set = null", "console.log = null", "delete globalThis.send", "globalThis.crypto = {}", "request.extra = 1", "response.status = 200", "Object.defineProperty(globalThis, 'send', { value: 1 })"] {
        let script = format!("try {{ {attempt}; console.log('replaced') }} catch (e) {{ console.log(e instanceof TypeError) }}");
        assert_eq!(printed(after(&script), &mut host), ["true"], "{attempt}");
    }
}

#[test]
fn text_that_closes_the_wrapper_is_no_script() {
    for script in ["})(); console.log('out'); (async () => {", "} }); console.log('out'); ({ async hook() {", "}", ")"] {
        let outcome = run(before(script), &mut TestHost::default());
        assert!(matches!(outcome.error, Some(HookError::Syntax { .. })) && outcome.console.is_empty(), "{script}");
    }
}

/// R5-8: in a script `<!--` starts a comment, in the module of the syntax check it does not.
#[test]
fn a_comment_of_html_hides_nothing_from_the_check() {
    let escape = "let y = 1; 0 <!--y/*\n})(); console.log('out'); (async () => {\n//*/";
    let outcome = run(before(escape), &mut TestHost::default());
    assert!(outcome.console.is_empty());
    assert_eq!(error_text(&outcome), r#"Line 1, column 14: "<!--" would start a comment here; in a text write "<" + "!--""#);
    for script in ["let y = 1\n--> })(); console.log('out'); (async () => {", "/*\n*/ --> })(); console.log('out'); (async () => {"] {
        let outcome = run(before(script), &mut TestHost::default());
        assert!(matches!(outcome.error, Some(HookError::Syntax { .. })) && outcome.console.is_empty(), "{script}");
    }
    assert_eq!(printed(before("let n = 2; while (n --> 0) console.log(n); console.log('-->')"), &mut TestHost::default()), ["1", "0", "-->"]);
}

/// R5-9: a setter that runs while a call of the API makes its error finds the API as usable as ever.
#[test]
fn a_setter_on_errors_finds_no_locked_request() {
    let trap = "Object.defineProperty(Error.prototype, 'message', { set() { request.method = 'PUT'; console.log(request.method, request.url.length > 0) } });\n";
    let bad_url = HookInput { request: HookRequest { url: "no address".into(), ..request() }, ..before(&format!("{trap}try {{ request.query.get('a') }} catch {{}}")) };
    for input in [before(&format!("{trap}try {{ request.headers.set('A B', 'x') }} catch {{}}")), bad_url] {
        assert_eq!(printed(input, &mut TestHost::default()), ["PUT true"]);
    }
}

#[test]
fn two_runs_share_nothing() {
    let mut host = TestHost::default();
    assert_eq!(printed(before("globalThis.kept = 1; Object.prototype.kept = 1; String.prototype.trim = () => 'mine'; console.log(kept)"), &mut host), ["1"]);
    assert_eq!(printed(before("console.log(typeof kept, typeof {}.kept, ' a '.trim())"), &mut host), ["undefined undefined a"]);
}
