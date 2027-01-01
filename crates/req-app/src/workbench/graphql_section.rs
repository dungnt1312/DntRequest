//! The GraphQL body: query, variables and operation name, and the outline of the schema that
//! "Fetch schema" asked the server for.

use crate::ui::ui_text_field::ui_text_field;
use super::Workbench;
use super::request_tab::RequestTab;
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::{Editor, EditorState, Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::graphql_schema::{SchemaOutline, fetch_schema};
use req_core::json_body_text::check_json;
use req_core::request_model::RequestBody;
use req_core::send_gateway::SendContext;
use std::rc::Rc;

/// Below this width of the panel the schema is under the editors.
const BESIDE_W: f32 = 640.;

pub(crate) struct GraphqlInputs {
    pub query: Entity<EditorState>,
    pub variables: Entity<EditorState>,
    pub operation: Entity<InputState>,
    pub schema: SchemaState,
}

#[derive(Default)]
pub(crate) enum SchemaState {
    #[default]
    None,
    Loading,
    /// One line per type and field: (is a type, text).
    Loaded(Rc<Vec<(bool, SharedString)>>),
}

impl SchemaState {
    pub fn of(schema: &SchemaOutline) -> Self {
        let lines = schema.types.iter().flat_map(|t| std::iter::once((true, format!("{} {}", t.kind, t.name).into())).chain(t.fields.iter().map(|field| (false, field.clone().into()))));
        Self::Loaded(Rc::new(lines.collect()))
    }
}

impl GraphqlInputs {
    pub fn to_body(&self, cx: &App) -> RequestBody {
        RequestBody::Graphql { query: self.query.read(cx).value().to_string(), variables: self.variables.read(cx).value().to_string(), operation_name: self.operation.read(cx).value().trim().to_string() }
    }
}

impl Workbench {
    /// Sends the introspection query with this tab's URL, auth and headers, as the user.
    fn fetch_graphql_schema(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.absorb_typed_query(id, window, cx);
        let (Some(ws), Some(tab)) = (self.workspace.clone(), self.tab(id)) else { return };
        let (doc, path) = (tab.to_doc(cx), tab.path.clone());
        let environment = path.as_ref().filter(|p| p.parent().is_some()).and_then(|p| self.selected_environment(p.collection()));
        let mut context = SendContext::new(ws, crate::send_question_queue::confirmer(cx, None));
        context.log = crate::request_log_service::handle(cx).log();
        let Some(tab) = self.tab_mut(id) else { return };
        let before = std::mem::replace(&mut tab.graphql.schema, SchemaState::Loading);
        cx.notify();
        let task = cx.background_spawn(async move { fetch_schema(&context, path.as_ref(), environment.as_deref(), &doc) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                let Some(tab) = this.tab_mut(id) else { return };
                match result {
                    Ok(schema) => tab.graphql.schema = SchemaState::of(&schema),
                    Err(err) => {
                        tab.graphql.schema = before;
                        ui_toast::show(Toast::error(format!("Couldn't fetch the schema: {err:#}")), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_graphql_body(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let id = tab.id;
        let inputs = &tab.graphql;
        let problem = check_json(&inputs.variables.read(cx).value()).err();
        let caption = |text: &'static str| div().flex_none().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let frame = |id: &'static str, editor: &Entity<EditorState>, bad: bool| {
            let hovered = editor.clone();
            div()
                .id(id)
                .min_h(px(48.))
                .rounded(px(radius::MD))
                .border_1()
                .border_color(if bad { tk.danger } else { tk.border })
                .overflow_hidden()
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| this.hover_body(&hovered, event.position, window, cx)))
                .child(Editor::new(editor).h_full().appearance(false))
        };
        let loading = matches!(inputs.schema, SchemaState::Loading);
        let fetch = ui_button("graphql-fetch", ButtonVariant::Secondary, ButtonSize::Sm, false, loading, cx)
            .child(button_icon("refresh", icon::SM))
            .child(if loading { "Fetching…" } else { "Fetch schema" })
            .when(!loading, |button| button.on_click(cx.listener(move |this, _, window, cx| this.fetch_graphql_schema(id, window, cx))));
        let schema = match &inputs.schema {
            SchemaState::Loaded(lines) => {
                let lines = lines.clone();
                uniform_list("graphql-schema", lines.len(), move |range, _, _| {
                    range
                        .map(|at| {
                            let (is_type, text) = &lines[at];
                            div().h(px(20.)).px(space::MD).whitespace_nowrap().when(*is_type, |d| d.text_color(tk.accent_text)).when(!is_type, |d| d.pl(space::XXL).text_color(tk.text_secondary)).child(text.clone())
                        })
                        .collect::<Vec<_>>()
                })
                .size_full()
                .into_any_element()
            }
            _ => div().p(space::LG).text_color(tk.text_tertiary).child("Fetch the schema to see the types and fields of this API here.").into_any_element(),
        };
        let below = self.pane_widths().0 < BESIDE_W;
        let left = v_flex()
            .flex_1()
            .min_w_0()
            .map(|d| if below { d.w_full().min_h(px(230.)) } else { d.h_full() })
            .gap(space::SM)
            // As high as "Fetch schema", so that both frames begin at one height.
            .child(h_flex().flex_none().h(px(control::SM)).child(caption("Query")))
            .child(frame("graphql-query", &inputs.query, false).flex_1())
            .child(caption("Variables (JSON)"))
            .child(frame("graphql-variables", &inputs.variables, problem.is_some()).h(px(90.)).flex_none())
            .children(problem.map(|p| div().flex_none().text_size(px(text_size::caption())).text_color(tk.danger).child(format!("Line {}, column {}: {}", p.line, p.column, p.message))));
        // Below the editors only its button takes room until there is a schema.
        let shown = !below || matches!(inputs.schema, SchemaState::Loaded(_));
        let right = v_flex()
            .flex_none()
            .map(|d| if below { d.w_full().when(shown, |d| d.h(px(200.))) } else { d.w(px(300.)).h_full() })
            .gap(space::SM)
            .child(h_flex().flex_none().justify_between().child(caption("Schema")).child(fetch))
            .children(shown.then(|| div().flex_1().min_h_0().rounded(px(radius::MD)).border_1().border_color(tk.border).overflow_hidden().text_size(px(text_size::caption())).child(schema)));
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::MD)
            .child(h_flex().flex_none().gap(space::MD).child(caption("Operation name")).child(div().flex_1().min_w_0().max_w(px(260.)).child(ui_text_field(Input::new(&inputs.operation), ButtonSize::Sm, cx))))
            .child(
                h_flex()
                    .id("graphql-columns")
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .gap(space::MD)
                    .when(below, |d| d.flex_col().overflow_y_scroll())
                    .child(left)
                    .child(right),
            )
    }
}
