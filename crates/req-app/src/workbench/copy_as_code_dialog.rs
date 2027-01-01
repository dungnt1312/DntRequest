//! "Copy as code": the active request in a shell or programming language, with a copy button.
//! Secrets are written as `{{name}}`, which the dialog says.

use super::Workbench;
use super::modals::Modal;
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_badges::Tone;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use crate::ui::ui_modal::{ModalSize, modal_panel, modal_title};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::*;
use req_core::code_snippet::{SnippetLanguage, SnippetRequest};
use req_core::send_gateway::SendContext;
use std::sync::Arc;

pub(crate) struct CodeForm {
    snippet: SnippetRequest,
    language: SnippetLanguage,
    code: Entity<EditorState>,
}

impl Workbench {
    pub(crate) fn open_copy_as_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ws), Some(tab)) = (self.workspace.clone(), self.active_tab()) else { return };
        let doc = tab.to_doc(cx);
        let path = tab.path.clone();
        let collection = path.as_ref().and_then(|p| p.parent().map(|_| p.collection().to_string()));
        let environment = collection.as_deref().and_then(|c| self.selected_environment(c));
        let context = SendContext::new(ws, Arc::new(|_| false));
        match SnippetRequest::new(&context, collection.as_deref(), path.as_ref(), environment.as_deref(), &doc) {
            Ok(snippet) => {
                let language = self.snippet_language;
                let text = Self::shown_code(&snippet, language);
                let code = cx.new(|cx| {
                    let mut state = EditorState::new(window, cx).language("text").line_number(false).folding(false).soft_wrap(true);
                    state.set_value(text, window, cx);
                    state
                });
                self.modal = Some(Modal::Code(CodeForm { snippet, language, code }));
                cx.notify();
            }
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
    }

    /// What the editor shows: the code, or why this language has none.
    fn shown_code(snippet: &SnippetRequest, language: SnippetLanguage) -> String {
        snippet.code(language).unwrap_or_else(|error| format!("No code for {}: {error:#}", language.label()))
    }

    fn choose_language(&mut self, language: SnippetLanguage, window: &mut Window, cx: &mut Context<Self>) {
        self.snippet_language = language;
        if let Some(Modal::Code(form)) = &mut self.modal {
            form.language = language;
            let text = Self::shown_code(&form.snippet, language);
            form.code.update(cx, |code, cx| code.set_value(text, window, cx));
        }
        cx.notify();
    }

    pub(super) fn render_code_form(&self, form: &CodeForm, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let languages = SnippetLanguage::ALL.map(|language| {
            segment(SharedString::from(format!("code-{language:?}")), language.label(), form.language == language, cx).on_click(cx.listener(move |this, _, window, cx| this.choose_language(language, window, cx)))
        });
        let names = form.snippet.placeholders();
        let note = if names.is_empty() {
            ui_feedback(Tone::Info, None, "This code holds no secret of the collection.", None, cx)
        } else {
            let names: Vec<String> = names.iter().map(|name| format!("{{{{{name}}}}}")).collect();
            ui_feedback(Tone::Warning, None, format!("Secrets are never written out. Fill in before running: {}", names.join(", ")), None, cx)
        };
        modal_panel("code-panel", ModalSize::Medium, cx)
            .max_w(px(860.))
            .p(space::XXL)
            .gap(space::LG)
            .child(modal_title("Copy as code"))
            .child(wrapping_segments(languages, cx))
            .child(note)
            .child(div().h(px(340.)).rounded(px(radius::MD)).border_1().border_color(tk.border).overflow_hidden().text_size(px(text_size::caption())).child(Editor::new(&form.code).h_full().appearance(false).disabled(true)))
            .child(
                h_flex()
                    .gap(space::MD)
                    .justify_end()
                    .child(ui_button("code-close", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Close").on_click(cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    })))
                    .child(ui_button("code-copy", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("copy", icon::MD)).child("Copy").on_click(cx.listener(|this, _, _, cx| {
                        let Some(Modal::Code(form)) = &this.modal else { return };
                        match form.snippet.code(form.language) {
                            Ok(code) => {
                                cx.write_to_clipboard(ClipboardItem::new_string(code));
                                ui_toast::show(Toast::success(format!("{} copied, secrets as {{{{name}}}}", form.language.label())), cx);
                            }
                            Err(error) => ui_toast::show(Toast::error(format!("Nothing copied: {error:#}")), cx),
                        }
                    }))),
            )
    }
}
