//! The chip of the profile in the header and its menu. No chip while Default is the only profile; on a custom folder it
//! names that and leads to the settings.

use super::profile_actions::ProfileRequest;
use super::profiles_state;
use crate::app_root::AppRoot;
use crate::design_tokens::{DOT, PROFILE_CHIP_MAX_W, control, profile_color};
use crate::ui::ui_context_menu::{MenuItem, open_menu};
use crate::ui::ui_picker_chip::ui_picker;
use crate::ui::ui_toolbar::tip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::profile_registry::ProfileColor;

pub(crate) fn profile_dot(color: ProfileColor) -> Div {
    div().flex_none().size(px(DOT)).rounded_full().bg(profile_color(color))
}

impl AppRoot {
    /// Room the chip takes in the header at most.
    pub(crate) fn profile_chip_room(cx: &App) -> f32 {
        if profiles_state::get(cx).badge().is_some() { PROFILE_CHIP_MAX_W } else { 0. }
    }

    pub(crate) fn render_profile_chip(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (name, color) = profiles_state::get(cx).badge()?;
        let text = format!("Profile: {name}");
        let chip = ui_picker("profile-chip", profile_dot(color), name, None, cx).flex_none().max_w(px(PROFILE_CHIP_MAX_W));
        // The tooltip would stand over the open menu.
        let chip = chip.when(self.profiles.menu.is_none(), |d| d.tooltip(tip(text)));
        Some(chip.on_click(cx.listener(|root, event: &ClickEvent, window, cx| {
            let below = event.position() + point(px(0.), px(control::SM / 2.));
            root.open_profile_menu(below, window, cx);
        })))
    }

    fn open_profile_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        profiles_state::refresh(cx);
        let root = cx.entity().downgrade();
        let profiles = profiles_state::get(cx);
        let Some(own) = profiles.own.clone() else { return self.on_profile_request(&ProfileRequest::Manage, window, cx) };
        let mut items = Vec::new();
        for key in profiles.listing.registry.keys() {
            let is_own = key == own;
            let hint = if is_own { Some("this window") } else { profiles.is_open(&key).then_some("open") };
            let item = MenuItem::of(&root, profiles.name_of(&key), {
                let key = key.clone();
                move |root, window, cx| {
                    if !is_own {
                        root.on_profile_request(&ProfileRequest::Open(key.clone()), window, cx);
                    }
                }
            });
            let item = item.dot(profile_color(profiles.listing.registry.color_of(&key))).checked(is_own);
            items.push(match hint {
                Some(hint) => item.hint(hint),
                None => item,
            });
        }
        let alone = profiles.listing.registry.profiles.is_empty();
        items.push(MenuItem::Separator);
        items.push(MenuItem::of(&root, "Switch to…", move |root, window, cx| root.open_switch_menu(at, window, cx)).disabled(alone));
        items.push(MenuItem::of(&root, "New profile…", |root, window, cx| root.on_profile_request(&ProfileRequest::New, window, cx)));
        items.push(MenuItem::of(&root, "Manage profiles…", |root, window, cx| root.on_profile_request(&ProfileRequest::Manage, window, cx)));
        open_menu(|root: &mut Self| &mut root.profiles.menu, self, at, items, window, cx);
    }

    /// The others: choosing one opens it and closes this window.
    fn open_switch_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let root = cx.entity().downgrade();
        let profiles = profiles_state::get(cx);
        let mut items = vec![MenuItem::new("Close this window and open", |_, _| {}).disabled(true)];
        for key in profiles.listing.registry.keys().into_iter().filter(|key| Some(key) != profiles.own.as_ref()) {
            let color = profile_color(profiles.listing.registry.color_of(&key));
            items.push(MenuItem::of(&root, profiles.name_of(&key), move |root, window, cx| root.on_profile_request(&ProfileRequest::Switch(key.clone()), window, cx)).dot(color));
        }
        open_menu(|root: &mut Self| &mut root.profiles.menu, self, at, items, window, cx);
    }
}
