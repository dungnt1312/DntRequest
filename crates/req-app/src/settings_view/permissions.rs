//! Settings > Permissions: what MCP agents may do (`req_core::mcp_tool_permissions`), what happens where the user could be
//! asked first (`req_core::agent_approval_settings`), whether changes of the chat wait for "Apply", and two presets.

use super::self_saving_field::row_line;
use super::settings_frame::GROUP_GAP;
use super::{SettingsEvent, SettingsView};
use crate::design_tokens::{space, tokens};
use crate::mcp_manager_view::manager_widgets::{caption, group_title, segmented};
use crate::ui::ui_setting_row::{ui_setting_group, ui_setting_row};
use crate::ui::ui_toolbar::{segment, segment_state, wrapping_segments};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer, load_agent_approvals, save_agent_approvals};
use req_core::app_paths::app_data_dir;
use req_core::caller_policy::Access;
use req_core::chat_preferences::ChatPreferences;
use req_core::mcp_tool_permissions::{McpPermissions, ToolGroup};

const ANSWERS: [(DefaultAnswer, &str); 2] = [(DefaultAnswer::Allow, "Allow"), (DefaultAnswer::Ask, "Ask")];
const ACCESS: [(Access, &str); 3] = [(Access::Allow, "Allow"), (Access::Ask, "Ask"), (Access::Deny, "Deny")];

/// As stored when Settings was opened, or changed since.
pub(super) struct ShownApprovals {
    approvals: AgentApprovals,
    pub chat_review: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preset {
    Relaxed,
    Strict,
    Custom,
}

impl ShownApprovals {
    pub fn load() -> Self {
        Self { approvals: load_agent_approvals(&app_data_dir()), chat_review: ChatPreferences::load().review_changes }
    }

    /// What the settings come to. Relaxed is in force only as it is, Strict also where something is stricter still.
    fn preset(&self, permissions: McpPermissions) -> Preset {
        match (self.approvals, self.chat_review) {
            (AgentApprovals::RELAXED, false) if permissions == McpPermissions::default() => Preset::Relaxed,
            (AgentApprovals::STRICT, true) if permissions.is_strict() => Preset::Strict,
            _ => Preset::Custom,
        }
    }

    /// A preset leaves Read and Send as they are, so `true`: they alone make it `Custom`.
    fn only_read_or_send_differ(&self, permissions: McpPermissions) -> bool {
        let as_in_a_preset = McpPermissions { read: Access::Allow, send: Access::Allow, ..permissions };
        self.preset(permissions) == Preset::Custom && self.preset(as_in_a_preset) != Preset::Custom
    }
}

impl SettingsView {
    /// `false` = it could not be stored, and nothing changed.
    fn store_approvals(&mut self, approvals: AgentApprovals, chosen: &[ApprovalKind], cx: &mut Context<Self>) -> bool {
        let result = save_agent_approvals(&app_data_dir(), approvals, chosen);
        let stored = result.is_ok();
        if stored {
            self.approvals.approvals = approvals;
        }
        self.note_saved(result, cx);
        stored
    }

    fn choose_preset(&mut self, strict: bool, cx: &mut Context<Self>) {
        if self.store_approvals(if strict { AgentApprovals::STRICT } else { AgentApprovals::RELAXED }, &ApprovalKind::ALL, cx) {
            self.approvals.chat_review = strict;
            cx.emit(SettingsEvent::ApprovalPreset(strict));
        }
    }

    fn preset_row(&self, cx: &mut Context<Self>) -> Div {
        let permissions = self.mcp.read(cx).permissions();
        let preset = self.approvals.preset(permissions);
        let choice = |strict: bool, label: &'static str, is: Preset, cx: &mut Context<Self>| segment(label, label, preset == is, cx).on_click(cx.listener(move |this, _, _, cx| this.choose_preset(strict, cx))).into_any_element();
        let choices = [choice(false, "Relaxed", Preset::Relaxed, cx), choice(true, "Strict", Preset::Strict, cx), segment_state("Custom", preset == Preset::Custom, cx).into_any_element()];
        let left = self.approvals.only_read_or_send_differ(permissions).then(|| row_line("Custom because of Read or Send below: a preset leaves these two as you set them.", tokens(cx).text_secondary));
        ui_setting_row("Preset", Some("Relaxed allows. Strict asks, and denies deletes. Anything in between is Custom.".into()), wrapping_segments(choices, cx), cx).children(left)
    }

    fn mcp_row(&self, index: usize, group: ToolGroup, cx: &mut Context<Self>) -> Div {
        let current = self.mcp.read(cx).permissions().access(group);
        let options = ACCESS.iter().map(|(access, label)| ((*label).into(), *access == current)).collect();
        let choice = segmented(format!("mcp-permission-{index}"), options, move |this: &mut Self, choice, _, cx| this.mcp.update(cx, |mcp, cx| mcp.set_permission(group, ACCESS[choice].0, cx)), cx);
        ui_setting_row(group_title(group), Some(group.description().into()), choice, cx)
    }

    fn approval_row(&self, index: usize, kind: ApprovalKind, cx: &mut Context<Self>) -> Div {
        let current = self.approvals.approvals.answer(kind);
        let options = ANSWERS.iter().map(|(answer, label)| ((*label).into(), *answer == current)).collect();
        let choice = segmented(
            format!("agent-approval-{index}"),
            options,
            move |this: &mut Self, choice, _, cx| {
                let approvals = this.approvals.approvals.with(kind, ANSWERS[choice].0);
                this.store_approvals(approvals, &[kind], cx);
            },
            cx,
        );
        ui_setting_row(kind.label(), Some(kind.description().into()), choice, cx).children(kind.warning().map(|text| row_line(text, tokens(cx).warning)))
    }

    fn chat_row(&self, cx: &mut Context<Self>) -> Div {
        let review = self.approvals.chat_review;
        let choice = segmented(
            "agent-approval-chat",
            vec![("Allow".into(), !review), ("Ask".into(), review)],
            |this: &mut Self, choice, _, cx| {
                this.approvals.chat_review = choice == 1;
                cx.emit(SettingsEvent::ChatReview(choice == 1));
                cx.notify();
            },
            cx,
        );
        ui_setting_row("Changes by the AI chat", Some("Ask: they wait for Apply".into()), choice, cx)
    }

    pub(super) fn permissions(&self, cx: &mut Context<Self>) -> Div {
        let mcp = ToolGroup::ALL.into_iter().enumerate().map(|(index, group)| self.mcp_row(index, group, cx).into_any_element()).collect();
        let mut approvals: Vec<AnyElement> = ApprovalKind::ALL.into_iter().enumerate().map(|(index, kind)| self.approval_row(index, kind, cx).into_any_element()).collect();
        approvals.push(self.chat_row(cx).into_any_element());
        v_flex()
            .w_full()
            .gap(GROUP_GAP)
            .child(self.preset_row(cx))
            .child(ui_setting_group(Some("MCP agents may"), mcp, cx))
            .child(ui_setting_group(Some("Any agent, without asking you"), approvals, cx))
            .child(
                v_flex()
                    .gap(space::MD)
                    .child(caption("What is allowed takes effect at once and is listed under Approvals for a day, where you can revoke it. What you revoked waits until you confirm it, or choose Allow here again.", cx))
                    .child(caption("Who can send with each environment is set in the collection, under Access.", cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Preset, ShownApprovals};
    use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer};
    use req_core::caller_policy::Access;
    use req_core::mcp_tool_permissions::{McpPermissions, ToolGroup};

    #[test]
    fn any_single_change_makes_a_preset_custom_unless_strict_gets_stricter() {
        let presets = [
            (ShownApprovals { approvals: AgentApprovals::RELAXED, chat_review: false }, McpPermissions::default(), Preset::Relaxed),
            (ShownApprovals { approvals: AgentApprovals::STRICT, chat_review: true }, McpPermissions::STRICT, Preset::Strict),
        ];
        for (shown, permissions, preset) in presets {
            assert_eq!(shown.preset(permissions), preset);
            for group in ToolGroup::ALL {
                let mut changed = permissions;
                changed.set(group, if permissions.access(group) == Access::Ask { Access::Allow } else { Access::Ask });
                let of_read_or_send = matches!(group, ToolGroup::Read | ToolGroup::Send);
                let stays = preset == Preset::Strict && of_read_or_send;
                assert_eq!(shown.preset(changed), if stays { Preset::Strict } else { Preset::Custom }, "{group:?}");
                assert_eq!(shown.only_read_or_send_differ(changed), of_read_or_send && !stays, "{group:?}");
            }
            for kind in ApprovalKind::ALL {
                let other = if shown.approvals.answer(kind) == DefaultAnswer::Ask { DefaultAnswer::Allow } else { DefaultAnswer::Ask };
                assert_eq!(ShownApprovals { approvals: shown.approvals.with(kind, other), ..shown }.preset(permissions), Preset::Custom, "{kind:?}");
            }
            assert_eq!(ShownApprovals { chat_review: !shown.chat_review, ..shown }.preset(permissions), Preset::Custom);
        }
    }
}
