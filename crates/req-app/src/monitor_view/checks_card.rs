//! "Scheduled checks" card of the Overview tab: each check with its last result, "Run now" and
//! "Remove". A click on the row opens the request, or the Run tab of a folder.

use super::approval_row::approval_row;
use super::{MonitorEvent, MonitorPlace, MonitorView};
use crate::design_tokens::{DOT, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, ui_icon_button};
use crate::ui::ui_layout::{section_title, time_ago, ui_card};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::project_ref::ProjectKey;
use req_core::schedule_runner::JobId;
use req_core::scheduled_check_store::remove_check;

impl MonitorView {
    pub(super) fn render_checks(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.data.checks.is_empty() {
            return None;
        }
        let ws = self.workspace.clone()?;
        let tk = tokens(cx);
        let states = crate::schedule_service::states(&ws, cx);
        let rows: Vec<_> = self
            .data
            .checks
            .iter()
            .enumerate()
            .map(|(index, check)| {
                let job = JobId::Check(check.request.clone());
                let (result, color) = match states.get(&job) {
                    Some(state) if state.running => ("running…".to_string(), tk.text_secondary),
                    Some(state) => match (&state.last_error, state.last_run_ms) {
                        (Some(error), Some(at)) => (format!("{error} · {}", time_ago(at)), tk.danger),
                        (None, Some(at)) => (format!("OK {} · {}", state.last_status.unwrap_or_default(), time_ago(at)), tk.success),
                        _ => ("not run yet".to_string(), tk.text_tertiary),
                    },
                    None => ("not run yet".to_string(), tk.text_tertiary),
                };
                let folder = check.folder;
                let every = format!("{} min", check.every_minutes);
                let expects = if folder { format!("runs the folder every {every}") } else { format!("every {every}, expects {}", check.expect_status) };
                let waiting = states.get(&job).and_then(|s| s.needs_approval.clone());
                let approval = waiting.map(|reason| approval_row(("check-approve", index), ws.clone(), job.clone(), &reason, check.every_minutes, check.environment.as_deref(), cx));
                let (open, run, remove) = (check.request.clone(), job, check.request.clone());
                let (running, project) = (ws.clone(), ProjectKey::of(&ws));
                let row = h_flex()
                    .id(("check-row", index))
                    .flex_none()
                    .gap(space::MD)
                    .px(space::XS)
                    .items_center()
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .hover(|s| s.bg(tk.hover))
                    .text_size(px(text_size::caption()))
                    .child(div().flex_none().size(px(DOT)).rounded_full().bg(color))
                    .child(div().flex_1().min_w_0().truncate().child(check.request.clone()))
                    .child(div().flex_none().text_color(tk.text_tertiary).child(expects))
                    .child(div().flex_1().min_w_0().truncate().text_color(color).child(result))
                    .child(ui_icon_button(("check-run", index), "refresh", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        crate::schedule_service::run_now(&running, run.clone(), cx);
                    })))
                    .child(ui_icon_button(("check-remove", index), "trash", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.remove_scheduled_check(&remove, cx);
                    })))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if let Ok(path) = ItemPath::parse(&open) {
                            cx.emit(MonitorEvent::Open(project.clone(), if folder { MonitorPlace::Run(path) } else { MonitorPlace::Request(path) }));
                        }
                    }));
                v_flex().flex_none().gap(space::XXS).child(row).children(approval.map(|a| a.pl(px(19.)).pr(space::XS)))
            })
            .collect();
        let list = v_flex().id("check-list").max_h(px(140.)).overflow_y_scroll().children(rows);
        Some(ui_card(cx).flex_none().gap(space::XS).py(space::MD).child(section_title("Scheduled checks", Some(if crate::profiles::profiles_state::get(cx).badge().is_some() { "run while this profile is open" } else { "run while the app is open" }.into()), cx)).child(list))
    }

    fn remove_scheduled_check(&mut self, request: &str, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        if let Err(err) = ItemPath::parse(request).and_then(|path| remove_check(ws, &path)) {
            ui_toast::show(Toast::error(format!("{err:#}")), cx);
        }
        self.reload(cx);
    }
}
