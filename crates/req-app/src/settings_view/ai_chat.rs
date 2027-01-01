//! Settings > AI chat: base URL, model and key of one OpenAI-compatible provider. The key belongs to its server: when the
//! base URL names another one the key is cleared and the user is told, so it is never sent to a newly typed address.

use super::provider_change::{ClearedKey, Typed, check_base_url, next_provider};
use super::self_saving_field::{SelfSavingField, is_left, row_line};
use super::{SettingsEvent, SettingsView};
use crate::design_tokens::tokens;
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_setting_row::{setting_field, ui_setting_group, ui_setting_row};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::*;
use req_core::llm_provider_settings::{LlmSettings, load_llm_settings, save_llm_settings};

const FIELD_W: f32 = 320.;
const MONO: &str = "Consolas";

pub(super) struct AiFields {
    base_url: SelfSavingField,
    model: SelfSavingField,
    key: SelfSavingField,
    stored: LlmSettings,
    key_shown: bool,
    /// A key is typed that is not stored, because the base URL is not either.
    key_waits: bool,
    cleared: Option<ClearedKey>,
}

impl AiFields {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let fields = Self {
            base_url: SelfSavingField::new("https://api.openai.com/v1", window, cx),
            model: SelfSavingField::new("gpt-4.1", window, cx),
            key: SelfSavingField::new("Empty for a local LLM", window, cx),
            stored: LlmSettings::default(),
            key_shown: false,
            key_waits: false,
            cleared: None,
        };
        for field in fields.all() {
            cx.subscribe_in(&field.input, window, |this, _, event, window, cx| {
                if is_left(event) {
                    this.leave_ai_fields(window, cx);
                }
            })
            .detach();
        }
        fields
    }

    fn all(&self) -> [&SelfSavingField; 3] {
        [&self.base_url, &self.model, &self.key]
    }

    fn show(&mut self, window: &mut Window, cx: &mut App) {
        self.base_url.show(self.stored.base_url.clone(), window, cx);
        self.model.show(self.stored.model.clone(), window, cx);
        self.show_stored_key(window, cx);
    }

    fn show_stored_key(&mut self, window: &mut Window, cx: &mut App) {
        self.key_waits = false;
        self.key.show(self.stored.api_key.clone(), window, cx);
    }

    /// Reads the file again; the key is hidden.
    pub fn load(&mut self, window: &mut Window, cx: &mut App) {
        (self.stored, self.cleared) = (load_llm_settings(), None);
        self.show(window, cx);
        self.show_key(false, window, cx);
    }

    fn show_key(&mut self, shown: bool, window: &mut Window, cx: &mut App) {
        self.key_shown = shown;
        self.key.input.update(cx, |input, cx| input.set_masked(!shown, window, cx));
    }

    pub fn is_refused(&self) -> bool {
        self.base_url.is_refused()
    }

    pub fn take_back(&mut self, window: &mut Window, cx: &mut App) -> bool {
        // A key that waits was typed for the address: it goes with it, and never to the stored one.
        if self.base_url.take_back(window, cx) {
            if self.key_waits {
                self.show_stored_key(window, cx);
            }
            return true;
        }
        self.model.take_back(window, cx) || self.key.take_back(window, cx)
    }
}

impl SettingsView {
    pub(super) fn leave_ai_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ai = &mut self.ai;
        let as_typed = |text: &str| Ok(text.to_string());
        let mut typed = Typed { base_url: ai.base_url.leave(cx, check_base_url), model: ai.model.leave(cx, as_typed), key: ai.key.leave(cx, as_typed) };
        ai.key_waits = typed.hold_key(ai.base_url.is_refused());
        if ai.base_url.is_refused() {
            self.forget_saved();
        }
        let ai = &mut self.ai;
        if typed.base_url.is_none() && typed.model.is_none() && typed.key.is_none() {
            return cx.notify();
        }
        let (next, taken) = next_provider(&ai.stored, typed, ai.cleared.as_ref());
        let result = save_llm_settings(&next);
        if result.is_ok() {
            // What was cleared stays known until its server is back or another key is cleared.
            if taken.is_some() || !next.api_key.is_empty() {
                ai.cleared = taken;
            }
            let refused = ai.base_url.is_refused();
            ai.stored = next.clone();
            if !refused {
                ai.base_url.show(next.base_url.clone(), window, cx);
            }
            ai.model.show(next.model.clone(), window, cx);
            if !ai.key_waits {
                ai.key.show(next.api_key.clone(), window, cx);
            }
            cx.emit(SettingsEvent::Saved(next));
        }
        self.note_saved(result, cx);
    }

    pub(super) fn ai_chat(&self, cx: &mut Context<Self>) -> Div {
        let ai = &self.ai;
        let held = |field: gpui_kit::component::input::Input| setting_field(FIELD_W, self.content_w).child(field.font_family(MONO));
        let eye = toolbar_button("settings-key-show", if ai.key_shown { "eye-off" } else { "eye" }, if ai.key_shown { "Hide the API key" } else { "Show the API key" }, ButtonSize::Sm, cx).on_click(cx.listener(|this, _, window, cx| {
            this.ai.show_key(!this.ai.key_shown, window, cx);
            cx.notify();
        }));
        let about_key = if ai.key_waits {
            Some("Not saved yet: the key is stored together with a valid base URL.")
        } else {
            ai.cleared.as_ref().filter(|_| ai.stored.api_key.is_empty()).map(|_| "Cleared: the base URL names another server now. Enter the key for that one.")
        };
        let about_key = about_key.map(|text| row_line(text, tokens(cx).warning));
        let rows = vec![
            ui_setting_row("Base URL", Some("OpenAI-compatible, up to /v1".into()), held(ai.base_url.field(cx)), cx).children(ai.base_url.problem(cx)).into_any_element(),
            ui_setting_row("Model", Some("Must support tool calling".into()), held(ai.model.field(cx)), cx).into_any_element(),
            ui_setting_row("API key", Some("Stays on this computer".into()), held(ai.key.field(cx).pr(px(1.)).suffix(eye)), cx).children(about_key).into_any_element(),
        ];
        ui_setting_group(None, rows, cx)
    }
}
