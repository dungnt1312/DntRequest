//! The two bodies that send files: the multipart table (text and file rows, each with an optional
//! content type) and the single file of a binary body. A chosen file outside the workspace is
//! remembered as allowed by `request_file_access`; nothing else can name one.

use crate::ui::ui_text_field::ui_text_field;
use super::Workbench;
use super::multipart_rows::PartRow;
use super::request_tab::RequestTab;
use super::wrapped_row::{HALF, WHOLE, wrapped_row};
use crate::design_tokens::{FORM_LABEL_W, control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, button_icon, ui_button, ui_icon_button};
use crate::ui::ui_toolbar::{segment, segments};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::request_file_access::allow_picked_file;
use req_core::request_model::PartKind;

const CHECK_W: f32 = 20.;
const KIND_W: f32 = 104.;
const TYPE_W: f32 = 170.;
const TOOL_W: f32 = control::MD;
/// Below this width of the panel a part takes several lines.
const PART_LINE_W: f32 = 760.;

/// Which file a picker fills.
#[derive(Clone, Copy)]
pub(super) enum FileSlot {
    Binary,
    Part(usize),
}

impl Workbench {
    fn pick_body_file(&mut self, tab_id: u64, slot: FileSlot, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose the file to send".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(file) = paths.into_iter().next() else { return };
            let written = cx.background_spawn(async move { allow_picked_file(&ws, &file) }).await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(path) => {
                    this.push_undo(tab_id, cx);
                    if let Some(tab) = this.tab_mut(tab_id) {
                        match slot {
                            FileSlot::Binary => tab.binary_path = path,
                            FileSlot::Part(index) => {
                                if let Some(row) = tab.parts.get_mut(index) {
                                    (row.kind, row.file) = (PartKind::File, path);
                                }
                            }
                        }
                    }
                    this.on_tab_edited(tab_id, window, cx);
                }
                Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
            })
            .ok();
        })
        .detach();
    }

    /// The chosen file and the button to choose another one.
    fn file_field(&self, id: SharedString, tab_id: u64, slot: FileSlot, path: &str, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let shown = if path.is_empty() { "No file chosen".to_string() } else { path.to_string() };
        h_flex()
            .flex_1()
            .min_w_0()
            .gap(space::SM)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h(px(control::MD))
                    .px(space::MD)
                    .gap(space::SM)
                    .items_center()
                    .rounded(px(radius::MD))
                    .bg(tk.fill_secondary)
                    .text_color(if path.is_empty() { tk.text_tertiary } else { tk.text })
                    .child(div().flex_none().text_color(tk.text_secondary).child(button_icon("file-text", icon::SM)))
                    .child(div().min_w_0().truncate().child(shown)),
            )
            .child(ui_button(id, ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Choose file").on_click(cx.listener(move |this, _, window, cx| this.pick_body_file(tab_id, slot, window, cx))))
    }

    pub(super) fn render_multipart_table(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let tab_id = tab.id;
        let head = |text: &'static str, width: Option<f32>| {
            let cell = div().px(space::MD).truncate().child(text);
            match width {
                Some(width) => cell.flex_none().w(px(width)),
                None => cell.flex_1().min_w_0(),
            }
        };
        let header = h_flex()
            .gap(space::SM)
            .pb(space::XS)
            .border_b_1()
            .border_color(tk.border)
            .text_size(px(text_size::micro()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.text_tertiary)
            .child(div().flex_none().w(px(CHECK_W)).child("✓"))
            .child(head("NAME", None))
            .child(head("TYPE", Some(KIND_W)))
            .child(head("VALUE", None).flex_grow(2.))
            .child(head("CONTENT TYPE", Some(TYPE_W)))
            .child(div().flex_none().w(px(TOOL_W)));
        let (last, wrap) = (tab.parts.len().saturating_sub(1), self.pane_widths().0 < PART_LINE_W);
        let rows: Vec<Div> = tab.parts.iter().enumerate().map(|(index, row)| self.render_part(tab_id, index, row, index == last, wrap, cx)).collect();
        v_flex()
            .gap(space::XS)
            .children((!wrap).then_some(header))
            .children(rows)
            .child(div().pt(space::XS).text_size(px(text_size::caption())).text_color(tk.text_tertiary).child("Files are read when the request is sent. Paths inside the workspace are saved relative to it."))
    }

    fn render_part(&self, tab_id: u64, index: usize, row: &PartRow, is_last: bool, wrap: bool, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let name = |what: &str| SharedString::from(format!("part-{what}-{tab_id}-{index}"));
        let cell = |input: &Entity<InputState>, cx: &mut Context<Self>| div().child(ui_text_field(self.var_input(input, cx), ButtonSize::Md, cx));
        let kinds = [(PartKind::Text, "Text"), (PartKind::File, "File")].map(|(kind, label)| {
            segment(name(label), label, row.kind == kind, cx).h(px(control::MD)).on_click(cx.listener(move |this, _, window, cx| {
                this.edit_parts(tab_id, window, cx, |rows| {
                    if let Some(row) = rows.get_mut(index) {
                        row.kind = kind;
                    }
                })
            }))
        });
        let value = match row.kind {
            PartKind::Text => cell(&row.value, cx).flex_1().min_w_0(),
            PartKind::File => self.file_field(name("pick"), tab_id, FileSlot::Part(index), &row.file, cx),
        };
        let check = Checkbox::new(name("on")).checked(row.enabled).on_click(cx.listener(move |this, on: &bool, window, cx| {
            let on = *on;
            this.edit_parts(tab_id, window, cx, |rows| {
                if let Some(row) = rows.get_mut(index) {
                    row.enabled = on;
                }
            })
        }));
        let remove = (!is_last).then(|| {
            ui_icon_button(name("delete"), "close", IconButtonVariant::Ghost, ButtonSize::Md, false, false, cx).on_click(cx.listener(move |this, _, window, cx| {
                this.suggest = None;
                this.edit_parts(tab_id, window, cx, |rows| {
                    if index < rows.len() {
                        rows.remove(index);
                    }
                })
            }))
        });
        let (key, content_type) = (cell(&row.key, cx), cell(&row.content_type, cx));
        let kinds = h_flex().flex_none().w(px(KIND_W)).child(segments(cx).children(kinds));
        let line = if wrap {
            let value_w = if row.kind == PartKind::File { WHOLE } else { HALF };
            let fields = vec![(HALF, key.into_any_element()), (KIND_W, kinds.into_any_element()), (value_w, value.into_any_element()), (HALF, content_type.into_any_element())];
            wrapped_row(Some(check.into_any_element()), fields, remove.map(IntoElement::into_any_element), cx)
        } else {
            h_flex()
                .gap(space::SM)
                .items_center()
                .child(div().flex_none().w(px(CHECK_W)).child(check))
                .child(key.flex_1().min_w_0())
                .child(kinds)
                .child(value.flex_grow(2.))
                .child(content_type.flex_none().w(px(TYPE_W)))
                .child(div().flex_none().w(px(TOOL_W)).children(remove))
        };
        line.text_size(px(text_size::body())).when(!row.enabled, |d| d.text_color(tk.text_tertiary))
    }

    pub(super) fn render_binary_body(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let line = |label: &'static str, field: Div| h_flex().gap(space::MD).items_center().max_w(px(720.)).child(div().flex_none().w(px(FORM_LABEL_W)).text_color(tk.text_secondary).child(label)).child(field);
        let content_type = div().flex_1().min_w_0().child(ui_text_field(self.var_input(&tab.binary_type, cx), ButtonSize::Md, cx));
        v_flex()
            .gap(space::MD)
            .child(line("File", self.file_field("binary-pick".into(), tab.id, FileSlot::Binary, &tab.binary_path, cx)))
            .child(line("Content type", content_type))
            .child(div().text_size(px(text_size::caption())).text_color(tk.text_tertiary).child("The file is the whole body. It is streamed, so its size does not matter."))
    }
}
