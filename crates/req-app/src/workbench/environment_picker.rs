//! Environments per collection: which one is selected for each, and the picker in the context bar showing
//! the one of the active tab's collection. A choice counts for this panel and the agents that work in it; the
//! collection's default stays what the settings of the collection say.

use super::{SettingsPart, Workbench, WorkbenchEvent};
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::button_icon;
use crate::ui::ui_picker_chip::ui_picker_chip;
use crate::ui::ui_popup::popup_below;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::agent_environment_choice::AgentEnvironments;
use req_core::chat_prompt_notes::environment_note;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::collection_settings::CollectionSettings;
use req_core::default_environment_choice::first_choice;
use req_core::name_match::same_name;
use req_core::panel_environment_choices::{choice_for, remember_choice};
use req_core::trusted_collection_store::TrustedCollection;

const NO_ENVIRONMENT: &str = "No environment";
const PICK_TIP: &str = "Environment of this collection in this panel. AI agents that work in this panel use it too.";

/// What the picker shows, read from disk when something changes rather than on every frame.
#[derive(Default)]
pub(crate) struct EnvView {
    pub(super) collection: Option<String>,
    pub(super) names: Vec<String>,
    pub(super) selected: Option<String>,
    pub(super) production: bool,
}

impl Workbench {
    /// The collection of the active tab; drafts and requests outside a folder have none.
    pub(crate) fn active_collection(&self) -> Option<String> {
        if let Some(tab) = self.active_settings_tab() {
            return Some(tab.collection.clone());
        }
        let path = self.active_tab()?.path.as_ref()?;
        path.parent().map(|_| path.collection().to_string())
    }

    /// The remembered choice for `collection`, else its default; `None` = no environment.
    pub(crate) fn selected_environment(&self, collection: &str) -> Option<String> {
        let ws = self.workspace.as_ref()?;
        let wanted = match choice_for(&self.env_choice, collection) {
            Some(name) => name.clone(),
            None => CollectionSettings::load_or_create(ws, collection).ok()?.default_environment?,
        };
        CollectionEnvironments::open(ws, collection).ok()?.find(&wanted).ok()?
    }

    /// What the context bar shows; `None` while the open tab belongs to no collection.
    pub(crate) fn shown_environment(&self) -> Option<&str> {
        self.env_view.collection.as_ref()?;
        Some(self.env_view.selected.as_deref().unwrap_or("no environment"))
    }

    pub(crate) fn shows_production(&self) -> bool {
        self.env_view.production
    }

    /// The environment the context bar shows, when it is about `collection`.
    pub(super) fn shown_environment_of(&self, collection: &str) -> Option<Option<&str>> {
        (self.env_view.collection.as_deref() == Some(collection)).then_some(self.env_view.selected.as_deref())
    }

    /// For agents that work in this panel. A chosen environment that is gone stays in it, so that their calls fail
    /// instead of going somewhere else.
    pub(crate) fn agent_environments(&self) -> AgentEnvironments {
        AgentEnvironments::of_choices(&self.env_choice)
    }

    /// A collection shown for the first time keeps its environment from now on: a default changed elsewhere (another
    /// panel, git) must not move this panel.
    fn pin_environment(&mut self, collection: &str, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.as_ref().filter(|_| choice_for(&self.env_choice, collection).is_none()) else { return };
        if let Ok(Some(choice)) = first_choice(ws, collection) {
            remember_choice(&mut self.env_choice, collection, choice);
            cx.emit(WorkbenchEvent::StateChanged);
        }
    }

    pub(crate) fn refresh_environment(&mut self, cx: &mut Context<Self>) {
        let collection = self.active_collection();
        if let Some(collection) = &collection {
            self.pin_environment(collection, cx);
        }
        let mut view = EnvView { collection: collection.clone(), ..Default::default() };
        if let (Some(ws), Some(collection)) = (&self.workspace, &collection)
            && let Ok(store) = CollectionEnvironments::open(ws, collection)
        {
            view.names = store.list().unwrap_or_default();
            view.selected = self.selected_environment(collection);
            view.production = view.selected.as_ref().is_some_and(|name| TrustedCollection::open(ws, collection).is_ok_and(|t| t.environment_policy(name).0));
        }
        // A card or list built from the previous environment must not stay up.
        if (self.vars.collection != view.collection) || (self.vars.environment != view.selected) {
            self.hover = None;
            self.suggest = None;
        }
        let path = self.active_tab().and_then(|t| t.path.clone());
        self.vars = std::rc::Rc::new(super::variables::VarView::load(self.workspace.as_ref(), view.collection.clone(), view.selected.clone(), path.as_ref()));
        for tab in &mut self.tabs {
            tab.body_marked = false;
        }
        self.env_view = view;
    }

    pub(crate) fn select_environment(&mut self, collection: &str, name: Option<String>, cx: &mut Context<Self>) {
        // An empty name remembers "No environment".
        remember_choice(&mut self.env_choice, collection, name.unwrap_or_default());
        self.refresh_environment(cx);
        cx.emit(WorkbenchEvent::StateChanged);
        cx.notify();
    }

    /// `from` was renamed, or deleted (`to` is `None`): the panel goes on with the new name, or without an
    /// environment rather than with one nobody chose. True when it was chosen here.
    pub(super) fn follow_environment(&mut self, collection: &str, from: &str, to: Option<&str>, cx: &mut Context<Self>) -> bool {
        let chosen = choice_for(&self.env_choice, collection).is_some_and(|chosen| same_name(chosen, from));
        if chosen {
            self.select_environment(collection, to.map(String::from), cx);
        }
        chosen
    }

    /// For the chat's system prompt: names only, never values.
    pub(crate) fn environment_note(&self) -> Option<String> {
        let collection = self.active_collection()?;
        let Some(name) = self.selected_environment(&collection) else {
            return Some(environment_note(&collection, None));
        };
        let environment = CollectionEnvironments::open(self.workspace.as_ref()?, &collection).ok()?.load(&name).ok()?;
        let names: Vec<String> = environment.variables.into_iter().filter(|v| v.enabled).map(|v| v.key).collect();
        Some(environment_note(&collection, Some((&name, &names))))
    }

    /// Control of the context bar: the environment of the active tab's collection.
    /// `width`: the most it may take; a longer name is cut off and in the tooltip.
    pub(super) fn render_environment_picker(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let EnvView { collection, names, selected, production } = &self.env_view;
        let badge = production.then(|| ui_badge("PROD", Tone::Danger, cx));
        let name = selected.clone().unwrap_or_else(|| NO_ENVIRONMENT.into());
        let tip = format!("{name}. {PICK_TIP}");
        let trigger = ui_picker_chip("env-trigger", "globe", name, badge, cx)
            .max_w(px(width))
            .when(!self.env_menu_open, |d| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.env_menu_open = true;
                this.refresh_environment(cx);
                cx.notify();
            }));
        let holder = div().relative().flex_none().child(trigger);
        if !self.env_menu_open {
            return holder;
        }
        let row = |id: SharedString, active: bool| {
            h_flex().id(id).gap(space::SM).px(space::MD).py(space::XS).rounded(px(radius::SM)).cursor_pointer().when(active, |d| d.bg(tk.fill_secondary)).hover(|s| s.bg(tk.hover))
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        match collection {
            None => rows.push(div().px(space::MD).py(space::XS).max_w(px(240.)).text_color(tk.text_secondary).child("Environments belong to a collection. Open a saved request to pick one.").into_any_element()),
            Some(collection) => {
                let options = std::iter::once(None).chain(names.iter().cloned().map(Some));
                for name in options {
                    let target = (collection.clone(), name.clone());
                    let label = name.clone().unwrap_or_else(|| NO_ENVIRONMENT.into());
                    let element = row(SharedString::from(format!("env-{name:?}")), *selected == name)
                        .when(name.is_none(), |d| d.text_color(tk.text_secondary))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.env_menu_open = false;
                            this.select_environment(&target.0, target.1.clone(), cx);
                        }));
                    rows.push(element.into_any_element());
                }
                let collection = collection.clone();
                let manage = row("env-manage".into(), false).border_t_1().border_color(tk.border).child(button_icon("edit", icon::SM)).child("Manage environments…");
                rows.push(manage.on_click(cx.listener(move |this, _, window, cx| this.open_collection_settings(&collection, Some(SettingsPart::Environments), window, cx))).into_any_element());
            }
        }
        let menu = div()
            .flex()
            .flex_col()
            .id("env-popup")
            .min_w(px(220.))
            .p(space::XS)
            .occlude()
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg()
            .text_size(px(text_size::body()))
            .children(rows)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.env_menu_open = false;
                cx.notify();
            }));
        holder.child(popup_below(control::SM, true, menu))
    }
}
