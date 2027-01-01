//! The drawer of one tool call: who, what, how it ended, the summary of the change, and the ways on: the
//! logged request, the item, "Undo".

use super::activity_text::{outcome_color, outcome_label, outcome_note, who, without_project};
use super::activity_undo::workspace_of;
use super::{ActivityEvent, ActivityView, MonitorPlace};
use crate::action_summary_view::{summary_rows, texts_of_log};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::monitor_view::monitor_format::{duration, row_time};
use crate::workbench::SettingsPart;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, button_icon, ui_button, ui_icon_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::agent_activity_log::ActivityRow;
use req_core::item_path::ItemPath;
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::Workspace;

pub(super) struct Drawer {
    pub row: ActivityRow,
    /// And the project it is in.
    item: Option<(Workspace, Item)>,
}

/// What the call was about, when it is still there.
enum Item {
    Request(ItemPath),
    Settings(String, SettingsPart),
    Dashboards,
}

/// What of the settings of a collection the tool changed.
fn settings_part(tool: &str, path: &ItemPath) -> Option<SettingsPart> {
    match tool {
        "set_environment_variable" | "set_variables" | "save_environment" => Some(SettingsPart::Environments),
        "save_folder_settings" if path.parent().is_none() => Some(SettingsPart::Defaults),
        _ => None,
    }
}

fn item_of(row: &ActivityRow, ws: &Workspace) -> Option<Item> {
    let path = ItemPath::parse(row.item.as_deref()?).ok()?;
    if row.tool.contains("panel") || row.tool.contains("scheduled_check") {
        return Some(Item::Dashboards);
    }
    if let Some(part) = settings_part(&row.tool, &path) {
        return ws.root().join(path.as_str()).is_dir().then(|| Item::Settings(path.as_str().to_string(), part));
    }
    // A folder has no page of its own to go to.
    ws.read_request(&path).is_ok().then_some(Item::Request(path))
}

impl ActivityView {
    pub(super) fn open_drawer(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.iter().find(|row| row.id == id).cloned() {
            self.show_call(row, cx);
        }
    }

    pub(in crate::monitor_view) fn show_call(&mut self, row: ActivityRow, cx: &mut Context<Self>) {
        let item = workspace_of(&row, cx).and_then(|ws| item_of(&row, &ws).map(|item| (ws, item)));
        self.drawer = Some(Drawer { row, item });
        cx.notify();
    }

    fn close_drawer(&mut self, cx: &mut Context<Self>) {
        self.drawer = None;
        cx.notify();
    }

    fn drawer_actions(&self, drawer: &Drawer, cx: &mut Context<Self>) -> Div {
        let row = &drawer.row;
        let go = |id: &'static str, glyph: &'static str, label: &'static str, cx: &App| ui_button(id, ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon(glyph, icon::SM)).child(label);
        let send = match (row.run_id.clone(), row.log_id) {
            (Some(run), _) => Some(go("activity-run", "list", "Requests of the run", cx).on_click(cx.listener(move |_, _, _, cx| cx.emit(ActivityEvent::ShowRun(run.clone()))))),
            (None, Some(id)) => Some(go("activity-send", "list", "Logged request", cx).on_click(cx.listener(move |_, _, _, cx| cx.emit(ActivityEvent::OpenLogRow(id))))),
            (None, None) => None,
        };
        let item = drawer.item.as_ref().map(|(ws, item)| {
            let (ws, project) = (ws.clone(), ProjectKey::of(ws));
            let (label, place) = match item {
                Item::Request(path) => ("Open request", MonitorPlace::Request(path.clone())),
                Item::Settings(collection, part) => ("Collection settings", MonitorPlace::Settings(collection.clone(), *part)),
                Item::Dashboards => return go("activity-item", "external-link", "Dashboards", cx).on_click(cx.listener(move |_, _, _, cx| cx.emit(ActivityEvent::OpenDashboards(ws.clone())))),
            };
            go("activity-item", "external-link", label, cx).on_click(cx.listener(move |_, _, _, cx| cx.emit(ActivityEvent::Open(project.clone(), place.clone()))))
        });
        let undo = self.can_undo(row, cx).then(|| {
            let row = row.clone();
            go("activity-undo", "refresh", if row.caller == "chat" { "Undo turn" } else { "Undo" }, cx).on_click(cx.listener(move |this, _, _, cx| this.undo(&row, cx)))
        });
        h_flex().flex_wrap().gap(space::MD).children(send).children(item).children(undo)
    }

    /// Laid over the whole Monitor view by it.
    pub(in crate::monitor_view) fn render_drawer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let drawer = self.drawer.as_ref()?;
        let tk = tokens(cx);
        let row = &drawer.row;
        let caption = px(text_size::caption());
        let mut outcome = outcome_label(&row.outcome).to_string();
        if let Some(note) = outcome_note(row) {
            outcome.push_str(&format!(" ({note})"));
        }
        let mut facts = vec![("Who", who(row)), ("Project", row.project.as_ref().map_or_else(|| without_project(row).to_string(), |project| crate::open_projects::label_of(project, cx)))];
        facts.extend(row.session.clone().map(|session| ("Session", session)));
        facts.extend((row.caller == "chat").then_some(row.turn).flatten().map(|turn| ("Turn", turn.to_string())));
        facts.push(("Group", row.group.clone()));
        facts.extend(row.target.clone().map(|target| ("Target", target)));
        facts.push(("Took", duration(row.duration_ms)));
        let facts = facts.into_iter().map(|(label, value)| {
            h_flex()
                .items_start()
                .gap(space::MD)
                .child(div().flex_none().w(px(80.)).text_size(caption).text_color(tk.text_secondary).child(label))
                .child(div().flex_1().min_w_0().child(value))
        });
        let summary = row.summary.as_deref().map(|summary| {
            let label = match (row.group.as_str(), row.outcome.as_str()) {
                ("Write" | "Delete", "done") => "Changed",
                ("Write" | "Delete", "proposed") => "Would change",
                ("Write" | "Delete", _) => "Asked for",
                _ => "Result",
            };
            v_flex().gap(space::XS).child(div().text_size(caption).text_color(tk.text_secondary).child(label)).child(summary_rows(&texts_of_log(summary), cx))
        });
        let claimed = row.client.is_some().then(|| div().text_size(caption).text_color(tk.text_tertiary).child("The name is what the client says about itself; nobody has checked it."));
        let hidden = (row.reason.as_deref() == Some("secret_in_arguments")).then(|| div().text_size(caption).text_color(tk.text_tertiary).child("The call held the value of a secret, so what it was about is not kept."));
        let close = ui_icon_button("activity-close", "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(|this, _, _, cx| this.close_drawer(cx)));
        let panel = v_flex()
            .id("activity-drawer")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(relative(0.5))
            .min_w(px(340.))
            .max_w(px(480.))
            .gap(space::MD)
            .p(space::LG)
            .occlude()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg()
            .child(h_flex().items_center().gap(space::MD).child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).child(row.tool.clone())).child(close))
            .child(
                h_flex()
                    .gap(space::MD)
                    .child(div().text_color(outcome_color(&row.outcome, cx)).font_weight(FontWeight::SEMIBOLD).child(outcome))
                    .child(div().text_size(caption).text_color(tk.text_secondary).child(row_time(row.at_ms, req_core::app_paths::now_ms()))),
            )
            .children(facts)
            .children(summary)
            .children(claimed)
            .children(hidden)
            .child(self.drawer_actions(drawer, cx));
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::settings_part;
    use crate::workbench::SettingsPart;
    use req_core::item_path::ItemPath;

    #[test]
    fn a_change_of_settings_leads_to_the_tab_it_is_in() {
        let part = |tool: &str, path: &str| settings_part(tool, &ItemPath::parse(path).unwrap());
        assert_eq!(part("set_environment_variable", "shop"), Some(SettingsPart::Environments));
        assert_eq!(part("save_folder_settings", "shop"), Some(SettingsPart::Defaults));
        assert_eq!([part("save_folder_settings", "shop/auth"), part("save_request", "shop/a")], [None; 2]);
    }
}
