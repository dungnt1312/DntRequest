//! The right side of the Run tab: progress and totals, and one row per request sent.

use super::RunView;
use crate::design_tokens::{ROW_H, radius, space, text_size, tokens};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_feedback::ui_feedback;
use crate::workbench::method_color;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::run_report::{RunOutcome, RunResult};


pub(super) fn outcome_chip(outcome: RunOutcome) -> (&'static str, Tone) {
    match outcome {
        RunOutcome::Passed => ("Passed", Tone::Success),
        RunOutcome::Failed => ("Failed", Tone::Danger),
        RunOutcome::Error => ("Error", Tone::Danger),
        RunOutcome::Skipped => ("Skipped", Tone::Neutral),
    }
}

fn seconds(ms: u64) -> String {
    if ms < 1000 { format!("{ms} ms") } else { format!("{:.1} s", ms as f64 / 1000.) }
}

/// What the row says after the name: the first problem, else how many tests passed.
fn remark(result: &RunResult) -> String {
    if let Some(error) = &result.error {
        return error.clone();
    }
    match result.tests.iter().find(|test| !test.passed) {
        Some(test) => format!("{}, got {}", test.name, test.actual.as_deref().unwrap_or("nothing")),
        None if result.note.is_some() => result.note.clone().unwrap_or_default(),
        None if result.tests.is_empty() => String::new(),
        None if result.tests.len() == 1 => "1 test passed".into(),
        None => format!("{} tests passed", result.tests.len()),
    }
}

impl RunView {
    pub(super) fn render_summary(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let s = &self.summary;
        let problem = self.error.clone().map(|error| ui_feedback(Tone::Danger, Some("Nothing was sent".into()), error, None, cx));
        if self.running.is_none() && self.report.is_none() {
            return v_flex().flex_none().children(problem);
        }
        let missing = s.needs_the_user.texts().into_iter().map(|text| ui_badge(text, Tone::Warning, cx)).collect::<Vec<_>>();
        let chips = [(s.passed, "passed", Tone::Success), (s.failed, "failed", Tone::Danger), (s.errors, "with errors", Tone::Danger), (s.skipped, "skipped", Tone::Neutral)];
        let chips = chips.into_iter().filter(|(count, ..)| *count > 0).map(|(count, label, tone)| ui_badge(format!("{count} {label}"), tone, cx));
        let tests = s.tests_passed + s.tests_failed;
        let state = match (&self.running, &self.report) {
            (Some(running), _) => match &running.current {
                Some(path) => format!("{} of {} · {}", self.results.len(), running.total, self.short_path(path)),
                None => "Starting…".to_string(),
            },
            (None, Some(report)) => {
                let took = seconds(report.finished_ms.saturating_sub(report.started_ms));
                match &report.stopped {
                    Some(why) => format!("Stopped after {took}: {why}"),
                    None => format!("Finished in {took}"),
                }
            }
            (None, None) => String::new(),
        };
        let share = self.running.as_ref().map(|running| self.results.len() as f32 / running.total.max(1) as f32);
        let bar = share.map(|share| div().h(px(4.)).w_full().overflow_hidden().rounded_full().bg(tk.fill_secondary).child(div().h_full().w(relative(share.clamp(0., 1.))).bg(tk.accent_text)));
        let line = h_flex()
            .flex_wrap()
            .items_center()
            .gap(space::MD)
            .children(chips)
            .children(missing)
            .children((tests > 0).then(|| div().text_color(tk.text_secondary).child(format!("{} of {tests} tests passed", s.tests_passed))))
            .child(div().flex_1().min_w_0().truncate().text_right().text_color(tk.text_secondary).child(state));
        v_flex().flex_none().gap(space::SM).child(line).children(bar)
    }

    fn result_row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let result = &self.results[index];
        let (label, tone) = outcome_chip(result.outcome);
        let many = self.results.last().is_some_and(|last| last.iteration > 1);
        let selected = self.selected == Some(index);
        h_flex()
            .id(("run-result", index))
            .w_full()
            .h(px(ROW_H))
            .gap(space::MD)
            .px(space::MD)
            .items_center()
            .border_b_1()
            .border_color(tk.divider)
            .cursor_pointer()
            .when(selected, |d| d.bg(tk.selected))
            .when(!selected, |d| d.hover(|s| s.bg(tk.hover)))
            .child(div().flex_none().w(px(66.)).child(h_flex().child(ui_badge(label, tone, cx))))
            .children(many.then(|| div().flex_none().w(px(34.)).text_color(tk.text_tertiary).child(format!("#{}", result.iteration))))
            .child(div().flex_none().w(px(44.)).truncate().text_size(px(text_size::micro())).font_weight(FontWeight::BOLD).text_color(method_color(&result.method, cx)).child(result.method.clone()))
            .child(div().flex_1().min_w_0().truncate().child(self.short_path(&result.path).to_string()))
            .child(div().flex_1().min_w_0().truncate().text_size(px(text_size::caption())).text_color(if result.outcome.is_failure() { tk.danger } else if result.note.is_some() { tk.warning } else { tk.text_tertiary }).child(remark(result)))
            .child(div().flex_none().w(px(34.)).text_right().child(result.status.map(|s| s.to_string()).unwrap_or_default()))
            .child(div().flex_none().w(px(62.)).text_right().text_color(tk.text_secondary).child(if result.status.is_some() { seconds(result.duration_ms) } else { String::new() }))
            .on_click(cx.listener(move |this, _, window, cx| this.select_result(index, window, cx)))
    }

    pub(super) fn render_results(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let frame = v_flex().flex_1().min_h(px(90.)).w_full().overflow_hidden().rounded(px(radius::LG)).border_1().border_color(tk.border);
        if self.results.is_empty() {
            let text = if self.running.is_some() { "Waiting for the first answer…" } else { "The result of every request appears here." };
            return frame.items_center().justify_center().text_color(tk.text_tertiary).child(text);
        }
        let list = uniform_list("run-results", self.results.len(), cx.processor(|this, range: std::ops::Range<usize>, _, cx| range.filter(|i| *i < this.results.len()).map(|i| this.result_row(i, cx)).collect::<Vec<_>>()))
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0();
        frame.child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::remark;
    use req_core::request_assertions::AssertionResult;
    use req_core::run_report::RunResult;

    #[test]
    fn a_row_names_the_first_problem() {
        let test = |passed: bool| AssertionResult { name: "status equals 200".into(), passed, expected: "200".into(), actual: Some("500".into()), error: None };
        let result = |tests: Vec<AssertionResult>, error: Option<&str>| RunResult { tests, error: error.map(String::from), ..Default::default() };
        assert_eq!(remark(&result(vec![test(true), test(false)], None)), "status equals 200, got 500");
        assert_eq!(remark(&result(vec![test(true)], None)), "1 test passed");
        assert_eq!(remark(&result(vec![test(false)], Some("no connection"))), "no connection");
        assert_eq!(remark(&result(Vec::new(), None)), "");
        let lacking = |error: Option<&str>| RunResult { note: Some("capture not stored".into()), ..result(vec![test(true)], error) };
        assert_eq!((remark(&lacking(None)).as_str(), remark(&lacking(Some("no connection"))).as_str()), ("capture not stored", "no connection"));
    }
}
