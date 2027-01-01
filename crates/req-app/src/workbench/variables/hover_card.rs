//! The card over a `{{variable}}`: which environment it comes from and its value. A secret shows
//! "hidden" until the owner clicks "Reveal"; the revealed value lives only as long as the card.

use super::super::Workbench;
use super::super::settings_part::SettingsPart;
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::dynamic_values::{DYNAMIC_VALUES, is_dynamic};
use req_core::item_path::ItemPath;
use std::time::Duration;

/// The card stays this long after the pointer left, so it can be reached.
const LINGER: Duration = Duration::from_millis(350);

pub(crate) struct HoverCard {
    name: SharedString,
    at: Point<Pixels>,
    revealed: Option<SharedString>,
    pointer_on_card: bool,
    /// Bumped whenever a pending close must not happen.
    generation: u64,
}

impl Workbench {
    pub(crate) fn hover_variable(&mut self, name: &SharedString, at: Point<Pixels>, over: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !over {
            return self.leave_variable(window, cx);
        }
        match &mut self.hover {
            Some(card) if card.name == *name && card.at == at => card.generation += 1,
            _ => {
                self.hover = Some(HoverCard { name: name.clone(), at, revealed: None, pointer_on_card: false, generation: 0 });
                cx.notify();
            }
        }
    }

    pub(crate) fn leave_variable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = &mut self.hover else { return };
        if card.pointer_on_card {
            return;
        }
        card.generation += 1;
        let generation = card.generation;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LINGER).await;
            this.update(cx, |this, cx| {
                if this.hover.as_ref().is_some_and(|c| c.generation == generation && !c.pointer_on_card) {
                    this.hover = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The only place a secret value is read for the screen, on the owner's click.
    fn reveal_variable(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(card)) = (&self.workspace, &mut self.hover) else { return };
        let (Some(collection), Some(environment)) = (&self.vars.collection, &self.vars.environment) else { return };
        let value = CollectionEnvironments::open(ws, collection)
            .and_then(|store| store.load(environment))
            .ok()
            .and_then(|env| env.variables.into_iter().find(|v| v.enabled && v.key.trim() == card.name.as_ref()).map(|v| v.value));
        card.revealed = value.map(Into::into);
        cx.notify();
    }

    pub(crate) fn render_hover_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.hover.as_ref()?;
        let tk = tokens(cx);
        let vars = &self.vars;
        let caption = |text: String| div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let folder = vars.folder_of(&card.name).map(String::from);
        let source = match (&vars.environment, &vars.collection) {
            _ if folder.is_some() => format!("Folder {}", folder.as_deref().unwrap_or_default()),
            _ if is_dynamic(&card.name) => "Made when the request is sent".into(),
            (Some(env), Some(collection)) if vars.knows(&card.name) => format!("Environment {env} of {collection}"),
            (Some(env), Some(_)) => format!("Not defined in environment {env}"),
            (None, Some(collection)) => format!("No environment selected for {collection}"),
            _ => "Save the request into a collection to use variables".into(),
        };
        let value = match vars.vars.get(card.name.as_ref()) {
            Some(None) if vars.commands.contains_key(card.name.as_ref()) => {
                let is_set = vars.commands[card.name.as_ref()];
                Some(div().text_color(if is_set { tk.text_secondary } else { tk.warning }).child(if is_set { "secret · from a command" } else { "Command not set on this computer" }))
            }
            Some(Some(value)) => Some(div().child(if value.is_empty() { "(empty)".to_string() } else { value.clone() })),
            Some(None) => Some(match &card.revealed {
                Some(value) => div().child(value.clone()),
                None => div().text_color(tk.text_secondary).child("secret · hidden"),
            }),
            None => DYNAMIC_VALUES.iter().find(|(name, _)| *name == card.name.as_ref()).map(|(_, text)| div().child(*text)),
        };
        let secret_hidden = !vars.commands.contains_key(card.name.as_ref()) && matches!(vars.vars.get(card.name.as_ref()), Some(None)) && card.revealed.is_none();
        let reveal = secret_hidden.then(|| {
            ui_button("variable-reveal", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                .child(button_icon("eye", icon::SM))
                .child("Reveal")
                .on_click(cx.listener(|this, _, _, cx| this.reveal_variable(cx)))
        });
        let edit = vars.collection.clone().map(|collection| {
            ui_button("variable-edit", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("edit", icon::SM)).child("Edit").on_click(cx.listener(move |this, _, window, cx| {
                this.hover = None;
                match folder.as_deref().and_then(|f| ItemPath::parse(f).ok()) {
                    Some(folder) => this.open_settings(&folder, Some(SettingsPart::Variables), window, cx),
                    None => this.open_collection_settings(&collection, Some(SettingsPart::Environments), window, cx),
                }
            }))
        });
        let panel = v_flex()
            .id("variable-card")
            .occlude()
            .w(px(300.))
            .gap(space::SM)
            .p(space::LG)
            .rounded(px(radius::LG))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .text_color(tk.text)
            .text_size(px(text_size::body()))
            .shadow_lg()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{{{{{}}}}}", card.name)))
            .child(caption(source))
            .children(value.map(|v| v.max_h(px(80.)).overflow_hidden()))
            .child(h_flex().gap(space::SM).justify_end().children(reveal).children(edit))
            .on_hover(cx.listener(|this, over: &bool, window, cx| {
                if let Some(card) = &mut this.hover {
                    card.pointer_on_card = *over;
                    card.generation += 1;
                }
                if !*over {
                    this.leave_variable(window, cx);
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.hover = None;
                cx.notify();
            }));
        Some(deferred(anchored().position(card.at).snap_to_window_with_margin(px(8.)).child(panel)).with_priority(15).into_any_element())
    }
}
