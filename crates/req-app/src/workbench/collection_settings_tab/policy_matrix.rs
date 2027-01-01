//! "Who can send": the callers down, the environments across, each cell a menu. A cell nobody set follows the default of
//! its environment and is muted.

use super::super::settings_page::{Col, caption, cell, section, table_head, table_line};
use super::CollectionSettingsView;
use crate::design_tokens::{DOT, space, tokens};
use crate::ui::ui_context_menu::{MenuItem, open_menu};
use crate::ui::ui_toolbar::{choice_field, tip};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::caller_policy::{Access, Caller, CallerPolicy};

const CALLERS: [(Caller, &str); 4] = [(Caller::User, "You"), (Caller::Chat, "AI chat"), (Caller::Mcp, "MCP agents"), (Caller::Schedule, "Schedules")];
const CHOICES: [(Access, &str); 3] = [(Access::Allow, "Allow"), (Access::Ask, "Ask"), (Access::Deny, "Deny")];
const CELL_W: f32 = 104.;
const CALLER_MIN_W: f32 = 90.;

fn access_label(access: Access) -> &'static str {
    CHOICES.into_iter().find(|(known, _)| *known == access).map_or("", |(_, text)| text)
}

fn access_color(access: Access, cx: &App) -> Hsla {
    let tk = tokens(cx);
    match access {
        Access::Allow => tk.success,
        Access::Ask => tk.warning,
        Access::Deny => tk.danger,
    }
}

fn chosen(policy: &mut CallerPolicy, caller: Caller) -> &mut Option<Access> {
    match caller {
        Caller::User => &mut policy.user,
        Caller::Chat => &mut policy.chat,
        Caller::Mcp => &mut policy.mcp,
        Caller::Schedule => &mut policy.schedule,
    }
}

/// What holds in a cell, and what the user chose there: `None` = it follows the default.
fn in_cell(mut policy: CallerPolicy, production: bool, caller: Caller) -> (Access, Option<Access>) {
    (policy.access(caller, production), *chosen(&mut policy, caller))
}

fn default_text(production: bool, caller: Caller) -> String {
    format!("Default ({})", access_label(CallerPolicy::default().access(caller, production)))
}

/// The policy after a choice; `None` = back to the default, which only the item that says so does.
fn after_choice(mut policy: CallerPolicy, caller: Caller, access: Option<Access>) -> CallerPolicy {
    *chosen(&mut policy, caller) = access;
    policy
}

impl CollectionSettingsView {
    pub(super) fn choose_access(&mut self, environment: &str, caller: Caller, access: Option<Access>, cx: &mut Context<Self>) {
        let Some((production, before)) = self.policies.get(environment).copied() else { return };
        let policy = after_choice(before, caller, access);
        if policy == before {
            return;
        }
        let saved = self.trusted().and_then(|mut trusted| trusted.set_environment_policy(environment, production, policy));
        if self.kept(saved, cx).is_some() {
            self.policies.insert(environment.to_string(), (production, policy));
        }
    }

    fn open_access_menu(&mut self, environment: &str, caller: Caller, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((production, policy)) = self.policies.get(environment).copied() else { return };
        let (_, set) = in_cell(policy, production, caller);
        let view = cx.entity().downgrade();
        let item = |label: String, access: Option<Access>| {
            let environment = environment.to_string();
            MenuItem::of(&view, label, move |this: &mut Self, _, cx| this.choose_access(&environment, caller, access, cx)).checked(set == access)
        };
        let mut items: Vec<_> = CHOICES.map(|(access, label)| item(label.into(), Some(access)).dot(access_color(access, cx))).into();
        items.extend([MenuItem::Separator, item(default_text(production, caller), None)]);
        open_menu(|this: &mut Self| &mut this.menu, self, at, items, window, cx);
    }

    fn render_access_cell(&self, environment: &str, caller: Caller, cx: &mut Context<Self>) -> Stateful<Div> {
        let (production, policy) = self.policies.get(environment).copied().unwrap_or_default();
        let (access, set) = in_cell(policy, production, caller);
        let dot = div().flex_none().size(px(DOT)).rounded_full().bg(access_color(access, cx)).when(set.is_none(), |d| d.opacity(0.6));
        let name = environment.to_string();
        choice_field(SharedString::from(format!("policy-{caller}-{environment}")), dot, access_label(access), CELL_W, cx)
            .when(set.is_none(), |d| d.text_color(tokens(cx).text_secondary))
            .when(set.is_none() && self.menu.is_none(), |d| d.tooltip(tip("The default: nothing was chosen here")))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.open_access_menu(&name, caller, event.position(), window, cx)))
    }

    pub(super) fn render_policies(&self, cx: &mut Context<Self>) -> Div {
        let block = section("Who can send", "One column per environment.", cx);
        if self.names.is_empty() {
            return block.child(caption("No environment yet.", tokens(cx).text_secondary));
        }
        let titles = [("".into(), Col::Share(28.))].into_iter().chain(self.names.iter().map(|name| (name.to_uppercase().into(), Col::Share(24.)))).collect();
        let rows: Vec<_> = CALLERS
            .into_iter()
            .map(|(caller, label)| {
                let label = cell(Col::Share(28.)).id(label).truncate().child(label).when(caller == Caller::Schedule, |d| d.tooltip(tip("A schedule also has to be approved itself. A run from the command line counts as one.")));
                let cells: Vec<_> = self.names.iter().map(|name| cell(Col::Share(24.)).child(self.render_access_cell(name, caller, cx))).collect();
                table_line(cx).child(label).children(cells)
            })
            .collect();
        // Many environments scroll sideways.
        let width = CALLER_MIN_W + self.names.len() as f32 * (CELL_W + f32::from(space::LG));
        block.child(div().id("policy-table").w_full().overflow_x_scroll().child(v_flex().w_full().min_w(px(width)).child(table_head(titles, cx)).children(rows)))
    }
}

#[cfg(test)]
mod tests {
    use super::{CALLERS, CHOICES, after_choice, default_text, in_cell};
    use req_core::caller_policy::{Access, Caller, CallerPolicy};

    #[test]
    fn a_choice_made_twice_stays() {
        for (caller, _) in CALLERS {
            for (access, _) in CHOICES {
                let once = after_choice(CallerPolicy::default(), caller, Some(access));
                assert_eq!(after_choice(once, caller, Some(access)), once);
                assert!([true, false].iter().all(|production| once.access(caller, *production) == access));
            }
            let denied = after_choice(CallerPolicy::default(), caller, Some(Access::Deny));
            assert_eq!(after_choice(denied, caller, None), CallerPolicy::default());
        }
    }

    #[test]
    fn a_cell_says_whether_it_was_chosen_or_follows_the_default() {
        let default = CallerPolicy::default();
        assert_eq!(in_cell(default, false, Caller::Mcp), (Access::Allow, None));
        assert_eq!(in_cell(default, true, Caller::Mcp), (Access::Deny, None), "the default of a production environment");
        // The same as the default, and still a choice: it stays when the environment becomes production.
        let allowed = after_choice(default, Caller::Mcp, Some(Access::Allow));
        assert_eq!([in_cell(allowed, false, Caller::Mcp), in_cell(allowed, true, Caller::Mcp)], [(Access::Allow, Some(Access::Allow)); 2]);
        assert_eq!(in_cell(allowed, true, Caller::Chat), (Access::Ask, None), "the others are not touched");
        assert_eq!([default_text(false, Caller::Mcp), default_text(true, Caller::Mcp)], ["Default (Allow)", "Default (Deny)"]);
    }
}
