//! Tests tab: every assertion with what was expected and what came, and the values that were kept
//! (names only). The rows are also used by the Run tab.

use super::super::response_state::ResponsePanel;
use super::note;
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_badges::{Tone, ui_badge};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::request_assertions::AssertionResult;
use req_core::request_captures::{CaptureResult, CaptureScope};

/// "Tests (3 passed, 1 failed)"; `short`: only the failed ones when there are any.
pub(super) fn tests_label(tests: &[AssertionResult], short: bool) -> String {
    let failed = tests.iter().filter(|test| !test.passed).count();
    match (tests.len() - failed, failed) {
        (0, 0) => "Tests".into(),
        (passed, 0) => format!("Tests ({passed} passed)"),
        (passed, failed) if passed == 0 || short => format!("Tests ({failed} failed)"),
        (passed, failed) => format!("Tests ({passed} passed, {failed} failed)"),
    }
}

fn outcome_of(test: &AssertionResult) -> Option<String> {
    match (&test.error, &test.actual) {
        (Some(error), _) => Some(error.clone()),
        (None, _) if test.passed => None,
        (None, Some(actual)) => Some(format!("got {actual}")),
        (None, None) => Some("there is no such value in the answer".into()),
    }
}

fn row(chip: Div, name: String, extra: Option<String>, bad: bool, cx: &App) -> Div {
    let tk = tokens(cx);
    h_flex()
        .items_start()
        .gap(space::MD)
        .py(space::XS)
        .border_b_1()
        .border_color(tk.divider)
        .child(div().flex_none().w(px(62.)).child(h_flex().child(chip)))
        .child(div().flex_1().min_w_0().child(name))
        .child(div().flex_1().min_w_0().text_size(px(text_size::caption())).text_color(if bad { tk.danger } else { tk.text_secondary }).children(extra))
}

/// Failed tests first.
pub(crate) fn test_rows(tests: &[AssertionResult], captures: &[CaptureResult], cx: &App) -> Vec<Div> {
    let (passed, failed): (Vec<_>, Vec<_>) = tests.iter().partition(|test| test.passed);
    let tests = failed.into_iter().chain(passed).map(|test| {
        let chip = if test.passed { ui_badge("Passed", Tone::Success, cx) } else { ui_badge("Failed", Tone::Danger, cx) };
        row(chip, test.name.clone(), outcome_of(test), !test.passed, cx)
    });
    let captures = captures.iter().map(|capture| match (&capture.error, &capture.warning) {
        (None, Some(warning)) => row(ui_badge("Skipped", Tone::Warning, cx), format!("save as {}", capture.into), Some(warning.clone()), false, cx),
        (Some(error), _) => row(ui_badge("Failed", Tone::Danger, cx), format!("save as {}", capture.into), Some(error.clone()), true, cx),
        (None, None) => {
            let place = match capture.scope {
                CaptureScope::Environment => "as a secret of the environment",
                CaptureScope::Run => "for the rest of the run",
            };
            row(ui_badge("Saved", Tone::Info, cx), capture.into.clone(), Some(capture.note.clone().unwrap_or_else(|| place.into())), false, cx)
        }
    });
    tests.chain(captures).collect()
}

impl ResponsePanel {
    pub(super) fn render_tests(&self, cx: &mut Context<Self>) -> Div {
        let rows = self.shown.as_ref().map(|shown| test_rows(&shown.record.tests, &shown.record.captures, cx)).unwrap_or_default();
        if rows.is_empty() {
            return div().child(note("Add checks in the Assertions section of the request.", cx));
        }
        v_flex().size_full().child(v_flex().id("response-tests").flex_1().min_h_0().overflow_y_scroll().children(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::{outcome_of, tests_label};
    use req_core::request_assertions::AssertionResult;

    #[test]
    fn the_label_counts_and_a_failure_says_what_came() {
        let test = |passed: bool, actual: Option<&str>| AssertionResult { name: "status equals 200".into(), passed, expected: "200".into(), actual: actual.map(String::from), error: None };
        assert_eq!(tests_label(&[], false), "Tests");
        assert_eq!(tests_label(&[test(true, None)], true), "Tests (1 passed)");
        assert_eq!(tests_label(&[test(true, None), test(false, None)], false), "Tests (1 passed, 1 failed)");
        assert_eq!(tests_label(&[test(true, None), test(false, None)], true), "Tests (1 failed)");
        assert_eq!(outcome_of(&test(false, Some("500"))).as_deref(), Some("got 500"));
        assert_eq!(outcome_of(&test(true, Some("200"))), None);
        assert!(outcome_of(&test(false, None)).is_some_and(|text| text.contains("no such value")));
    }
}
