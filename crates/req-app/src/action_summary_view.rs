//! Draws what an agent's action changes (`req_core::action_summary`), the same way in the question prompt, the
//! chat and the activity drawer: warnings stand out, values are a diff.

use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::button_icon;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::action_summary::{ActionSummary, RISK_MARK};
use req_core::text_diff::{DiffKind, DiffLine};

/// One line where label and text are not kept apart: in a card, a saved chat, the activity log.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SummaryText {
    pub risk: bool,
    pub text: String,
}

pub(crate) fn texts_of(summary: &ActionSummary) -> Vec<SummaryText> {
    summary.lines.iter().map(|line| SummaryText { risk: line.risk, text: format!("{}: {}", line.label, line.text) }).collect()
}

/// The lines of a row of the activity log.
pub(crate) fn texts_of_log(summary: &str) -> Vec<SummaryText> {
    let warning = |line: &str| line.strip_prefix(RISK_MARK).and_then(|rest| rest.strip_prefix(' ')).map(String::from);
    summary.lines().map(|line| warning(line).map_or_else(|| SummaryText { risk: false, text: line.into() }, |text| SummaryText { risk: true, text })).collect()
}

pub(crate) fn risk_icon(cx: &App) -> Div {
    div().flex_none().text_color(tokens(cx).warning).child(button_icon("alert-circle", icon::SM))
}

pub(crate) fn summary_rows(lines: &[SummaryText], cx: &App) -> Div {
    let tk = tokens(cx);
    v_flex().gap(space::XS).children(lines.iter().map(|line| {
        h_flex()
            .items_start()
            .gap(space::SM)
            .when(line.risk, |d| d.text_color(tk.warning).child(risk_icon(cx)))
            .child(div().flex_1().min_w_0().child(line.text.clone()))
    }))
}

pub(crate) fn diff_block(lines: &[DiffLine], max_lines: usize, cx: &App) -> Div {
    let tk = tokens(cx);
    let more = lines.len().saturating_sub(max_lines);
    v_flex()
        .rounded(px(radius::MD))
        .bg(tk.canvas)
        .py(space::XS)
        .font_family("Consolas")
        .text_size(px(text_size::micro()))
        .children(lines.iter().take(max_lines).map(|line| {
            let (mark, color) = match line.kind {
                DiffKind::Added => ("+", tk.success),
                DiffKind::Removed => ("-", tk.danger),
                DiffKind::Same => (" ", tk.text_tertiary),
            };
            h_flex()
                .items_start()
                .gap(space::SM)
                .px(space::MD)
                .text_color(color)
                .child(div().flex_none().w(px(8.)).child(mark))
                .child(div().flex_1().min_w_0().child(line.text.clone()))
        }))
        .when(more > 0, |d| d.child(div().px(space::MD).text_color(tk.text_tertiary).child(format!("… {more} more lines"))))
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would pull in GPUI's own `test` attribute.
    use super::texts_of_log;

    #[test]
    fn a_warning_is_known_by_its_mark_at_the_start_only() {
        let lines = texts_of_log("URL: a → ! b\n! TLS: off");
        assert_eq!(lines.iter().map(|line| (line.risk, line.text.as_str())).collect::<Vec<_>>(), [(false, "URL: a → ! b"), (true, "TLS: off")]);
    }
}
