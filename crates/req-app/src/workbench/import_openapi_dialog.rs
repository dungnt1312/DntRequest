//! Preview of an OpenAPI import: every request that would be added, changed or removed, each with a
//! tick. Nothing is written before "Import". The same API again offers to update its collection.

use super::Workbench;
use super::modals::Modal;
use super::tree_panel::method_color;
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, ROW_H, icon, radius, space, text_size, tokens};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use crate::ui::ui_modal::{ModalSize, modal_panel, modal_title};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::tip;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::openapi_import::{OpenApiFile, apply_plan, earlier_imports, plan_import};
use req_core::openapi_import_plan::{ChangeKind, OpenApiPlan, PlannedChange};

pub(crate) struct OpenApiForm {
    /// Away while a plan is worked out.
    file: Option<OpenApiFile>,
    plan: Option<OpenApiPlan>,
    /// Collections made from this API before.
    earlier: Vec<String>,
    /// The one to update; `None` = a new collection.
    into: Option<String>,
}


fn label_of(kind: ChangeKind) -> (&'static str, Tone) {
    match kind {
        ChangeKind::Setup => ("Setup", Tone::Neutral),
        ChangeKind::Added => ("Added", Tone::Success),
        ChangeKind::Changed => ("Changed", Tone::Info),
        ChangeKind::Removed => ("Removed", Tone::Danger),
        ChangeKind::Deleted => ("Deleted by you", Tone::Warning),
    }
}

impl Workbench {
    pub(super) fn open_openapi_import(&mut self, file: OpenApiFile, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        let earlier = earlier_imports(ws, &file).unwrap_or_default();
        let into = earlier.first().cloned();
        self.modal = Some(Modal::OpenApi(OpenApiForm { file: Some(file), plan: None, earlier, into }));
        self.plan_openapi(window, cx);
    }

    /// Works the preview out again, for the target now chosen.
    fn plan_openapi(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ws), Some(Modal::OpenApi(form))) = (self.workspace.clone(), &mut self.modal) else { return };
        let Some(file) = form.file.take() else { return };
        form.plan = None;
        let into = form.into.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (file, plan) = cx
                .background_spawn(async move {
                    let plan = plan_import(&ws, &file, into.as_deref());
                    (file, plan)
                })
                .await;
            this.update(cx, |this, cx| {
                // Closed meanwhile: nothing to show.
                let Some(Modal::OpenApi(form)) = &mut this.modal else { return };
                match plan {
                    Ok(plan) => {
                        form.file = Some(file);
                        form.plan = Some(plan);
                    }
                    Err(err) => {
                        this.modal = None;
                        ui_toast::show(Toast::error(format!("Couldn't import: {err:#}")), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn import_openapi(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ws), Some(Modal::OpenApi(form))) = (self.workspace.clone(), &mut self.modal) else { return };
        let Some(plan) = form.plan.take() else { return };
        let notes = plan.notes.clone();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(async move { apply_plan(&ws, plan) }).await;
            this.update(cx, |this, cx| {
                this.modal = None;
                this.reload_lists(cx);
                match result {
                    Ok(done) => {
                        let kept = done.kept.iter().map(|path| format!("{path} was edited meanwhile and left alone"));
                        let title = format!("{}: {} added, {} changed, {} removed", done.collection, done.added, done.changed, done.removed);
                        this.show_import_report(title, kept.chain(notes).collect(), cx);
                    }
                    Err(err) => ui_toast::show(Toast::error(format!("Couldn't import: {err:#}")), cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// `narrow`: the details are in the tooltip only.
    fn change_row(index: usize, change: &PlannedChange, narrow: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let (label, tone) = label_of(change.kind);
        let details = change.details.join(" · ");
        let badge = h_flex().flex_none().child(ui_badge(label, tone, cx));
        // At the end in a narrow panel, so that the titles start below each other without a column for it.
        let (first, last) = if narrow { (None, Some(badge)) } else { (Some(badge.w(px(110.))), None) };
        h_flex()
            .id(("openapi-row", index))
            .h(px(ROW_H))
            .w_full()
            .gap(space::MD)
            .items_center()
            .px(space::MD)
            .child(Checkbox::new(("openapi-change", index)).checked(change.selected).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                if let Some(Modal::OpenApi(OpenApiForm { plan: Some(plan), .. })) = &mut this.modal
                    && let Some(change) = plan.changes.get_mut(index)
                {
                    change.selected = *checked;
                    cx.notify();
                }
            })))
            .children(first)
            .when(!change.method.is_empty(), |d| d.child(div().flex_none().w(px(58.)).text_size(px(text_size::caption())).font_weight(FontWeight::BOLD).text_color(method_color(&change.method, cx)).child(change.method.clone())))
            .map(|d| {
                if narrow {
                    let all = if details.is_empty() { change.title.clone() } else { format!("{}: {details}", change.title) };
                    return d.tooltip(tip(all)).child(div().flex_1().min_w_0().truncate().child(change.title.clone())).children(last);
                }
                d.child(div().flex_none().max_w(px(340.)).truncate().child(change.title.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(details))
            })
    }

    fn change_list(&self, count: usize, cx: &mut Context<Self>) -> Div {
        let list = uniform_list(
            "openapi-changes",
            count,
            cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                let Some(Modal::OpenApi(OpenApiForm { plan: Some(plan), .. })) = &this.modal else { return Vec::new() };
                let narrow = this.size.0 < EDITOR_PANEL_NARROW_W;
                range.filter_map(|i| Some(Self::change_row(i, plan.changes.get(i)?, narrow, cx))).collect()
            }),
        )
        .size_full();
        let height = (count as f32 * ROW_H).clamp(ROW_H, 420.);
        div().h(px(height)).min_h(px(ROW_H)).rounded(px(radius::MD)).border_1().border_color(tokens(cx).border).child(list)
    }

    fn openapi_targets(&self, form: &OpenApiForm, cx: &mut Context<Self>) -> Option<Div> {
        if form.earlier.is_empty() {
            return None;
        }
        let option = |label: String, into: Option<String>, cx: &mut Context<Self>| {
            segment(SharedString::from(format!("openapi-into-{}", into.as_deref().unwrap_or_default())), label, form.into == into, cx).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(Modal::OpenApi(form)) = &mut this.modal {
                    form.into = into.clone();
                }
                this.plan_openapi(window, cx);
            }))
        };
        let mut options: Vec<_> = form.earlier.iter().map(|name| option(format!("Update {name}"), Some(name.clone()), cx)).collect();
        options.push(option("Import as a new collection".into(), None, cx));
        Some(wrapping_segments(options, cx))
    }

    pub(super) fn render_openapi_import(&self, form: &OpenApiForm, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let panel = modal_panel("openapi-panel", ModalSize::Medium, cx).max_w(px(860.)).p(space::XXL).gap(space::LG);
        let muted = |text: String| div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let Some(plan) = &form.plan else { return panel.child(modal_title("Import OpenAPI")).child(muted("Reading the file…".into())) };
        let selected = plan.changes.iter().filter(|c| c.selected).count();
        let counts = [(ChangeKind::Added, "added"), (ChangeKind::Changed, "changed"), (ChangeKind::Removed, "no longer in the API")];
        let mut facts: Vec<String> = counts.into_iter().map(|(kind, label)| (plan.count(kind), label)).filter(|(n, _)| *n > 0).map(|(n, label)| format!("{n} {label}")).collect();
        if plan.unchanged > 0 {
            facts.push(format!("{} unchanged", plan.unchanged));
        }
        let title = if plan.is_update { format!("Update {} from OpenAPI", plan.collection) } else { format!("Import {} from OpenAPI", plan.api_title) };
        let content = if plan.changes.is_empty() { muted("The collection is up to date.".into()).into_any_element() } else { self.change_list(plan.changes.len(), cx).into_any_element() };
        let notes = (!plan.notes.is_empty()).then(|| {
            v_flex().id("openapi-notes").max_h(px(96.)).overflow_y_scroll().gap(space::XXS).children(plan.notes.iter().map(|note| muted(format!("• {note}"))))
        });
        let ready = selected > 0;
        panel
            .child(modal_title(title))
            .children(self.openapi_targets(form, cx))
            .child(muted(format!("{}. Edits you made stay where the API did not change; removed requests go to the trash only when ticked.", facts.join(", "))))
            .child(content)
            .children(notes)
            .child(muted("Credentials become secret variables without a value: fill them in under Settings > Environments of the collection.".into()))
            .child(
                h_flex()
                    .justify_end()
                    .gap(space::MD)
                    .child(ui_button("openapi-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    })))
                    .child(
                        ui_button("openapi-ok", ButtonVariant::Primary, ButtonSize::Md, false, !ready, cx)
                            .child(button_icon("import", icon::MD))
                            .child(if plan.is_update { format!("Apply {selected} change(s)") } else { "Import".to_string() })
                            .when(ready, |d| d.on_click(cx.listener(|this, _, window, cx| this.import_openapi(window, cx)))),
                    ),
            )
    }
}
