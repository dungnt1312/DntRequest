//! What a yes to captures needs to be read first: where the request goes, and each capture. The same
//! as the banner of the Captures section, which stands above these rows and under the address.

use super::ApprovalsView;
use super::inbox_row::Row;
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_button::ButtonVariant;
use crate::workbench::capture_source_label;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::action_summary::one_line;
use req_core::approvals_inbox::{WaitingCaptures, confirm_shown_captures};
use req_core::request_captures::Capture;

const SOURCE_W: f32 = 80.;
/// A pattern is read before the yes, so there is room for a long one.
const MAX_CELL_CHARS: usize = 1_000;
const MAX_ADDRESS_CHARS: usize = 400;

fn cells(source: String, path: String, regex: String, into: String) -> Div {
    let wide = |text: String| div().flex_1().min_w_0().child(text);
    h_flex().gap(space::MD).py(space::XS).items_start().child(div().flex_none().w(px(SOURCE_W)).child(source)).child(wide(path)).child(wide(regex)).child(wide(into))
}

fn capture_cells(capture: &Capture) -> Div {
    let or_dash = |text: &str| if text.trim().is_empty() { "–".to_string() } else { one_line(text, MAX_CELL_CHARS) };
    let name = one_line(&capture.into, MAX_CELL_CHARS);
    let into = if capture.enabled { name } else { format!("{name} (switched off)") };
    cells(capture_source_label(capture.from).to_string(), or_dash(&capture.path), or_dash(&capture.regex), into)
}

impl ApprovalsView {
    pub(super) fn render_captures(&self, row: Row, waiting: &WaitingCaptures, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let caption = |text: String| div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let filled = (waiting.address != waiting.url).then(|| {
            let with = waiting.environment.as_ref().map_or_else(|| "no environment".to_string(), |name| format!("environment {name}"));
            caption(format!("With {with}: {}", one_line(&waiting.address, MAX_ADDRESS_CHARS)))
        });
        let head = cells("FROM".into(), "JSONPATH / NAME".into(), "REGEX".into(), "SAVE AS SECRET".into()).text_size(px(text_size::micro())).font_weight(FontWeight::SEMIBOLD).text_color(tk.text_tertiary);
        let rows = waiting.captures.iter().map(|capture| capture_cells(capture).border_t_1().border_color(tk.divider));
        let (shown, ws) = (waiting.clone(), row.0.workspace.clone());
        let confirm = self.button("confirm", row, "check", "Confirm captures", ButtonVariant::Primary, cx).on_click(cx.listener(move |this, _, _, cx| {
            let shown = shown.clone();
            let done = format!("The captures of {} are confirmed until the request or its address changes.", shown.path);
            this.decide(ws.clone(), move |ws| confirm_shown_captures(ws, &shown).map(|()| Some(done)), cx);
        }));
        v_flex()
            .gap(space::MD)
            .p(space::LG)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border)
            .bg(tk.canvas)
            .child(
                // The parsed address first: what follows is as long and as odd as an agent made it.
                v_flex()
                    .gap(space::XXS)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Goes to {}", waiting.destinations.join(" · "))))
                    .child(caption(format!("{} {}", one_line(&waiting.method, 40), one_line(&waiting.url, MAX_ADDRESS_CHARS))))
                    .children(filled),
            )
            .child(v_flex().child(head).children(rows))
            .child(
                h_flex()
                    .gap(space::LG)
                    .items_center()
                    .child(caption("Check the address and the rows: after a yes, every send of this request replaces the secret with what the server answers.".into()).flex_1().min_w_0())
                    .child(confirm),
            )
    }
}
