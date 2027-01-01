//! The chat panel's "History" view: saved conversations, searchable; each can be opened, renamed,
//! exported as Markdown (secrets masked) or deleted.

use crate::ui::ui_text_field::{ui_search_field, ui_text_field};
use super::ChatSidebar;
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::open_projects::label_of;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use crate::ui::ui_layout::time_ago as ago;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::Input;
use gpui_kit::component::tooltip::Tooltip;
use req_core::chat_history_library::{conversation_markdown, rename_conversation, search_conversations};
use req_core::chat_history_store::load_conversation;
use req_core::chat_outbound_redaction::workspace_secrets;

fn section_title(text: &'static str, cx: &App) -> Div {
    div().pt(space::XS).text_size(px(text_size::caption())).font_weight(FontWeight::SEMIBOLD).text_color(tokens(cx).text_secondary).child(text)
}

fn empty_note(text: &'static str, cx: &App) -> Div {
    div().text_size(px(text_size::caption())).text_color(tokens(cx).text_tertiary).child(text)
}

/// A list row: title + muted detail, with a delete button on the right.
fn row(id: ElementId, title: String, detail: String, cx: &App) -> Stateful<Div> {
    let tk = tokens(cx);
    h_flex()
        .id(id)
        .gap(space::MD)
        .px(space::MD)
        .py(space::SM)
        .rounded(px(radius::MD))
        .border_1()
        .border_color(tk.border)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::XXS)
                .child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(title))
                .child(div().text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(detail)),
        )
}

fn delete_button(id: ElementId, cx: &App) -> Stateful<Div> {
    ui_button(id, ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx).child(button_icon("trash", icon::LG))
}

impl ChatSidebar {
    pub(crate) fn search_history(&mut self, cx: &mut Context<Self>) {
        self.saved_chats = search_conversations(&self.history_search.read(cx).value());
        cx.notify();
    }

    fn start_rename(&mut self, id: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = Some(id);
        self.rename_input.update(cx, |state, cx| {
            state.set_value(title, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn finish_rename(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.renaming.take() {
            let title = self.rename_input.read(cx).value().to_string();
            if let Err(err) = rename_conversation(&id, &title) {
                ui_toast::show(Toast::error(format!("Couldn't rename: {err:#}")), cx);
            }
        }
        self.search_history(cx);
    }

    fn export_conversation(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(conversation) = load_conversation(id) else { return };
        let text = conversation_markdown(&conversation);
        // Shared files get the same masking as what goes to the provider.
        let workspace = match self.project_of_saved(conversation.project.as_ref(), cx) {
            Ok(workspace) => workspace,
            Err(project) => return ui_toast::show(Toast::error(format!("Open project {project} to export this chat: its secrets can't be read while it is closed")), cx),
        };
        let masked = match workspace.map(|ws| workspace_secrets(&ws)) {
            Some(Ok(secrets)) => secrets.mask(&text),
            _ => {
                ui_toast::show(Toast::error("Couldn't read the workspace secrets, so nothing was exported"), cx);
                return;
            }
        };
        let picked = cx.prompt_for_new_path(&req_core::app_paths::default_workspace_dir(), Some("chat.md"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = picked.await {
                let result = std::fs::write(&path, masked);
                this.update(cx, |_, cx| match result {
                    Ok(()) => ui_toast::show(Toast::success(format!("Saved {}", path.display())), cx),
                    Err(err) => ui_toast::show(Toast::error(format!("Couldn't save: {err}")), cx),
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn render_history_view(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let rows = self.saved_chats.iter().enumerate().map(|(i, chat)| {
            let (open_id, delete_id) = (chat.id.clone(), chat.id.clone());
            if self.renaming.as_deref() == Some(chat.id.as_str()) {
                return h_flex()
                    .gap(space::SM)
                    .child(div().flex_1().min_w_0().child(ui_text_field(Input::new(&self.rename_input), ButtonSize::Sm, cx)))
                    .child(ui_button("chat-rename-save", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx).child("Save").on_click(cx.listener(|this, _, _, cx| this.finish_rename(cx))))
                    .into_any_element();
            }
            let (rename_id, export_id, title) = (chat.id.clone(), chat.id.clone(), chat.title.clone());
            // An older version did not keep the project.
            let detail = chat.project.as_ref().map_or_else(|| ago(chat.updated_ms), |project| format!("{} · {}", label_of(project, cx), ago(chat.updated_ms)));
            row(ElementId::NamedInteger("saved-chat".into(), i as u64), chat.title.clone(), detail, cx)
                .cursor_pointer()
                .hover(|s| s.bg(tk.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.open_conversation(&open_id, cx)))
                .child(
                    ui_button(ElementId::NamedInteger("saved-chat-rename".into(), i as u64), ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                        .child(button_icon("edit", icon::LG))
                        .tooltip(|window, cx| Tooltip::new("Rename").build(window, cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.start_rename(rename_id.clone(), title.clone(), window, cx);
                        })),
                )
                .child(
                    ui_button(ElementId::NamedInteger("saved-chat-export".into(), i as u64), ButtonVariant::Ghost, ButtonSize::Sm, true, false, cx)
                        .child(button_icon("download", icon::LG))
                        .tooltip(|window, cx| Tooltip::new("Export as Markdown").build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.export_conversation(&export_id, cx);
                        })),
                )
                .child(
                    delete_button(ElementId::NamedInteger("saved-chat-delete".into(), i as u64), cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.delete_saved_chat(&delete_id, cx);
                        })),
                )
                .into_any_element()
        });
        let rows: Vec<AnyElement> = rows.collect();
        v_flex()
            .gap(space::SM)
            .child(section_title("Chat history", cx))
            .child(ui_search_field(&self.history_search, ButtonSize::Sm, cx))
            .when(self.saved_chats.is_empty(), |d| d.child(empty_note("No saved chats found.", cx)))
            .children(rows)
    }
}
