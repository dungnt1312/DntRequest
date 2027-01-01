//! "Delete profile": what is lost, what stays, and the name to type. The core checks the name again, and everything else.

use super::profile_actions::DialogEnd;
use super::profiles_state;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_modal::{ModalSize, modal_layer, modal_panel, modal_title};
use crate::ui::ui_text_field::ui_text_field;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::profile_registry::ProfileKey;

pub struct ProfileDeleteDialog {
    key: ProfileKey,
    name: SharedString,
    /// Its own folder for collections, which stays.
    collections: String,
    typed: Entity<InputState>,
    deleting: bool,
    error: Option<SharedString>,
    _typing: Subscription,
}

impl EventEmitter<DialogEnd> for ProfileDeleteDialog {}

impl ProfileDeleteDialog {
    pub fn new(key: ProfileKey, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let profiles = profiles_state::get(cx);
        let (name, collections) = (profiles.name_of(&key), profiles.collections_of(&key).display().to_string());
        let typed = cx.new(|cx| InputState::new(window, cx).placeholder(name.clone()));
        typed.update(cx, |state, cx| state.focus(window, cx));
        let _typing = cx.subscribe_in(&typed, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => this.delete(cx),
            _ => cx.notify(),
        });
        Self { key, name, collections, typed, deleting: false, error: None, _typing }
    }

    fn is_confirmed(&self, cx: &App) -> bool {
        self.typed.read(cx).value().trim() == self.name.as_ref() && !self.deleting
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        if !self.is_confirmed(cx) {
            return;
        }
        self.deleting = true;
        let (store, key, typed) = (profiles_state::get(cx).store.clone(), self.key.clone(), self.typed.read(cx).value().to_string());
        let task = cx.background_spawn(async move { store.delete(&key, &typed) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.deleting = false;
                match result {
                    Ok(None) => cx.emit(DialogEnd::Deleted(format!("Profile \"{}\" was deleted.", this.name).into())),
                    Ok(Some(left)) => cx.emit(DialogEnd::Deleted(format!("Profile \"{}\" was deleted, but some of its files are still in {}. Delete that folder by hand.", this.name, left.display()).into())),
                    Err(error) => this.error = Some(format!("{error:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for ProfileDeleteDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let ready = self.is_confirmed(cx);
        let line = |text: String| div().text_color(tk.text_secondary).child(text);
        let panel = modal_panel("profile-delete-dialog", ModalSize::Medium, cx)
            .max_w(px(500.))
            .p(space::XXL)
            .gap(space::LG)
            .child(modal_title(format!("Delete profile \"{}\"?", self.name)))
            .child(
                v_flex()
                    .gap(space::SM)
                    .child(line("Deleted for good: its secrets and allowed hosts, request log and dashboards data, chats, approvals, unsaved requests, settings and MCP token.".into()))
                    .child(line(format!("Not deleted: collections. Those of its own folder are in {}.", self.collections))),
            )
            .child(v_flex().gap(space::SM).child(div().child(format!("Type {} to confirm.", self.name))).child(div().child(ui_text_field(Input::new(&self.typed), ButtonSize::Md, cx))))
            .children(self.error.clone().map(|error| div().text_size(px(text_size::caption())).text_color(tk.danger).child(error)))
            .child(
                h_flex()
                    .gap(space::MD)
                    .justify_end()
                    .child(ui_button("profile-keep", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEnd::Cancelled))))
                    .child(
                        ui_button("profile-delete", ButtonVariant::Danger, ButtonSize::Md, false, !ready, cx)
                            .child(button_icon("trash", icon::MD))
                            .child(if self.deleting { "Deleting…" } else { "Delete profile" })
                            .when(ready, |d| d.on_click(cx.listener(|this, _, _, cx| this.delete(cx)))),
                    ),
            );
        modal_layer("profile-delete-scrim", cx).child(panel)
    }
}
