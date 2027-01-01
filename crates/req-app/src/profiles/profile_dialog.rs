//! "New profile" and "Edit profile": a name and one of eight colours. Default has a colour only.

use super::profile_actions::DialogEnd;
use super::{NOT_A_BOUNDARY, profiles_state};
use crate::design_tokens::{icon, profile_color, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_modal::{ModalSize, modal_layer, modal_panel, modal_title};
use crate::ui::ui_text_field::{ui_field_refused, ui_text_field};
use crate::ui::ui_toolbar::tip;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::profile_registry::{ProfileColor, ProfileKey};

pub struct ProfileDialog {
    /// `None`: a new one.
    edited: Option<ProfileKey>,
    name: Entity<InputState>,
    color: ProfileColor,
    error: Option<SharedString>,
    _enter: Subscription,
}

impl EventEmitter<DialogEnd> for ProfileDialog {}

/// Whether an MCP server could take this port now.
fn port_is_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

impl ProfileDialog {
    pub fn new(edited: Option<ProfileKey>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let registry = &profiles_state::get(cx).listing.registry;
        let color = match &edited {
            Some(key) => registry.color_of(key),
            // The first one no profile has.
            None => ProfileColor::ALL.into_iter().find(|color| registry.keys().iter().all(|key| registry.color_of(key) != *color)).unwrap_or_default(),
        };
        let initial = edited.as_ref().and_then(|key| registry.name_of(key)).unwrap_or_default().to_string();
        let name = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Work");
            state.set_value(initial, window, cx);
            state
        });
        name.update(cx, |state, cx| state.focus(window, cx));
        let _enter = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => this.submit(cx),
            InputEvent::Change => {
                this.error = None;
                cx.notify();
            }
            _ => {}
        });
        Self { edited, name, color, error: None, _enter }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().to_string();
        let store = &profiles_state::get(cx).store;
        let end = match &self.edited {
            Some(key) => store.edit(key, &name, self.color).map(|()| DialogEnd::Changed),
            None => store.create(&name, self.color, &port_is_free).map(|profile| DialogEnd::Created(ProfileKey::Other(profile.id))),
        };
        match end {
            Ok(end) => cx.emit(end),
            Err(error) => {
                self.error = Some(format!("{error:#}").into());
                cx.notify();
            }
        }
    }

    fn colors(&self, cx: &mut Context<Self>) -> Div {
        h_flex().gap(space::XS).children(ProfileColor::ALL.into_iter().map(|color| {
            let chosen = color == self.color;
            ui_button(("profile-color", color as usize), if chosen { ButtonVariant::Selected } else { ButtonVariant::Ghost }, ButtonSize::Md, true, false, cx)
                .child(div().size(px(icon::SM)).rounded_full().bg(profile_color(color)))
                .tooltip(tip(color.label()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.color = color;
                    cx.notify();
                }))
        }))
    }
}

impl Render for ProfileDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let caption = |text: SharedString| div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let label = |text: &'static str| div().font_weight(FontWeight::MEDIUM).child(text);
        let is_new = self.edited.is_none();
        let has_name = self.edited != Some(ProfileKey::Default);
        let (title, done) = if is_new { ("New profile", "Create and open") } else { ("Edit profile", "Save") };
        let field = ui_field_refused(ui_text_field(Input::new(&self.name), ButtonSize::Md, cx), self.error.is_some(), cx);
        let panel = modal_panel("profile-dialog", ModalSize::Medium, cx)
            .max_w(px(460.))
            .p(space::XXL)
            .gap(space::LG)
            .child(modal_title(title))
            .when(has_name, |d| d.child(v_flex().gap(space::SM).child(label("Name")).child(div().child(field))))
            .child(v_flex().gap(space::SM).child(label("Color")).child(self.colors(cx)))
            .when(is_new, |d| d.child(caption("It starts empty, in a window of its own, with its own settings, secrets, request log and chats.".into())).child(caption(NOT_A_BOUNDARY.into())))
            .when(!is_new && has_name, |d| d.child(caption("The folder of its collections keeps its name.".into())))
            .children(self.error.clone().map(|error| div().text_size(px(text_size::caption())).text_color(tk.danger).child(error)))
            .child(
                h_flex()
                    .gap(space::MD)
                    .justify_end()
                    .child(ui_button("profile-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEnd::Cancelled))))
                    .child(ui_button("profile-save", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("check", icon::MD)).child(done).on_click(cx.listener(|this, _, _, cx| this.submit(cx)))),
            );
        modal_layer("profile-scrim", cx).child(panel)
    }
}
