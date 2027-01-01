//! Settings > Profiles: every profile with its colour, size and last use, and what can be done with it. The root view
//! carries it out (`ProfileRequest`).

use super::settings_frame::GROUP_GAP;
use super::{SettingsEvent, SettingsView};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::mcp_manager_view::manager_widgets::caption;
use crate::monitor_view::size_text;
use crate::profiles::profile_actions::ProfileRequest;
use crate::profiles::profile_menu::profile_dot;
use crate::profiles::{NOT_A_BOUNDARY, profiles_state};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_context_menu::{MenuItem, MenuPlace, open_menu};
use crate::ui::ui_layout::time_ago;
use crate::ui::ui_setting_row::{setting_label, setting_note, ui_setting_group, ui_setting_row_of};
use crate::ui::ui_toolbar::{more_button, tip};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::profile_registry::ProfileKey;
use req_core::profile_removal::folder_size;

impl SettingsView {
    /// Counts the bytes of every profile off the UI thread.
    pub fn measure_profiles(&mut self, cx: &mut Context<Self>) {
        let profiles = profiles_state::get(cx);
        if profiles.own.is_none() {
            return;
        }
        let roots: Vec<_> = profiles.listing.registry.keys().into_iter().filter_map(|key| Some((profiles.folder_of(&key)?, key))).collect();
        let sizes = cx.background_spawn(async move { roots.into_iter().map(|(root, key)| (key, folder_size(&root))).collect() });
        cx.spawn(async move |this, cx| {
            let sizes = sizes.await;
            this.update(cx, |this, cx| {
                this.profile_sizes = sizes;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Everything about a profile that has no button of its own.
    fn open_actions_of(&mut self, key: ProfileKey, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let profiles = profiles_state::get(cx);
        let (is_own, is_open, folder) = (profiles.own.as_ref() == Some(&key), profiles.is_open(&key), profiles.folder_of(&key));
        let keep = match &key {
            ProfileKey::Default => Some("Default cannot be deleted"),
            _ if is_open => Some("Close its window to delete it"),
            _ => None,
        };
        let view = cx.entity().downgrade();
        let asks = |label: &'static str, request: ProfileRequest| MenuItem::of(&view, label, move |_, _, cx| cx.emit(SettingsEvent::Profile(request.clone())));
        let mut items = Vec::new();
        if let Some(folder) = folder.filter(|_| !is_own) {
            items.push(MenuItem::new("Open folder", move |_, cx| cx.open_with_system(&folder)).icon("folder"));
        }
        items.push(asks(if key == ProfileKey::Default { "Change color…" } else { "Rename or change color…" }, ProfileRequest::Edit(key.clone())).icon("edit"));
        items.push(asks("Create desktop shortcut", ProfileRequest::Shortcut(key.clone())).icon("shortcut"));
        items.push(MenuItem::Separator);
        items.push(asks("Delete…", ProfileRequest::Delete(key)).icon("trash").danger().disabled(keep.is_some()).locked(keep.map(Into::into)));
        open_menu(|this: &mut Self| &mut this.profile_menu, self, MenuPlace::ending_at(at), items, window, cx);
    }

    fn profile_row(&self, index: usize, key: ProfileKey, cx: &mut Context<Self>) -> Div {
        let profiles = profiles_state::get(cx);
        let registry = &profiles.listing.registry;
        let (is_own, folder) = (profiles.own.as_ref() == Some(&key), profiles.folder_of(&key));
        let used = registry.last_used_ms(&key);
        let state = if is_own {
            Some("This window".to_string())
        } else if profiles.is_open(&key) {
            Some("Open".to_string())
        } else {
            (used > 0).then(|| format!("Last used {}", time_ago(used)))
        };
        let size = self.profile_sizes.iter().find(|(of, _)| *of == key).map(|(_, bytes)| size_text(*bytes));
        let note = state.into_iter().chain(size).collect::<Vec<_>>().join(" · ");
        let button = |name: &'static str, icon: &'static str, label: &'static str| ui_button(SharedString::from(format!("profile-{name}-{index}")), ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon(icon, icon::MD)).child(label);
        let main = match folder.clone().filter(|_| is_own) {
            Some(folder) => button("folder", "folder", "Open folder").on_click(move |_, _, cx| cx.open_with_system(&folder)),
            None => button("open", "chevron-right", "Open window").on_click(cx.listener({
                let key = key.clone();
                move |_, _, _, cx| cx.emit(SettingsEvent::Profile(ProfileRequest::Open(key.clone())))
            })),
        };
        let more = more_button(SharedString::from(format!("profile-more-{index}")), self.profile_menu.is_some(), ButtonSize::Md, cx).on_click(cx.listener({
            let key = key.clone();
            move |this, event: &ClickEvent, window, cx| this.open_actions_of(key.clone(), event.position() + point(space::LG, space::LG), window, cx)
        }));
        let name = h_flex().gap(space::MD).child(profile_dot(registry.color_of(&key))).child(setting_label(profiles.name_of(&key), cx).min_w_0().truncate());
        let text = v_flex().id(SharedString::from(format!("profile-text-{index}"))).child(name).child(setting_note(note, cx));
        // Where it is on the disk.
        let text = match folder {
            Some(folder) => text.tooltip(tip(folder.display().to_string())),
            None => text,
        };
        ui_setting_row_of(text, h_flex().gap(space::XS).child(main).child(more), cx)
    }

    pub(super) fn profiles(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let profiles = profiles_state::get(cx);
        let body = v_flex().w_full().gap(GROUP_GAP);
        if profiles.own.is_none() {
            let folder = profiles.root().dir.display().to_string();
            return body
                .child(div().text_size(px(text_size::body())).text_color(tk.text_secondary).child("This window works with a data folder that was named when it was started. It belongs to no profile, and profiles are not shown here."))
                .child(caption(folder, cx));
        }
        let (keys, problem) = (profiles.listing.registry.keys(), profiles.listing.problem.clone());
        let rows = keys.into_iter().enumerate().map(|(index, key)| self.profile_row(index, key, cx).into_any_element()).collect();
        let new = ui_button("profile-new", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("plus", icon::MD)).child("New profile").on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Profile(ProfileRequest::New))));
        body.children(problem.map(|text| div().text_color(tk.warning).child(text)))
            .child(ui_setting_group(None, rows, cx))
            .child(h_flex().child(new))
            .child(v_flex().gap(space::XS).child(caption("Each profile has its own window, collections, settings, secrets, request log, chats and MCP server. Several can be open at once.", cx)).child(caption(NOT_A_BOUNDARY, cx)))
    }
}
