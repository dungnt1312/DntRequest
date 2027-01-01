//! Preview view: pictures as pictures, SVG as its text, HTML as plain text. Nothing is executed
//! or fetched.

use crate::design_tokens::space;
use super::super::response_state::ResponsePanel;
use super::body_pretty::{code_box, text_list};
use super::{fmt_size, mono, note};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::html_text_preview::html_to_text;
use req_core::response_body_analysis::{AnalyzedBody, BodyShape, ImageKind};
use req_core::response_text_lines::TextRows;
use std::sync::Arc;

impl ResponsePanel {
    pub(super) fn prepare_preview(&mut self, body: &AnalyzedBody, cx: &mut Context<Self>) {
        match body.shape {
            BodyShape::Html => {
                // A panic here would end the app and take unsaved edits with it.
                let html: &str = &body.raw;
                let text = std::panic::catch_unwind(|| html_to_text(html)).unwrap_or_else(|_| "Preview unavailable.".into());
                self.preview = Some(TextRows::new(Arc::from(text), 110));
            }
            BodyShape::Svg => self.preview = Some(TextRows::new(body.raw.clone(), 160)),
            BodyShape::Image(kind) if self.image.is_none() => {
                let Some(data) = self.shown.as_ref().map(|s| s.data.clone()) else { return };
                let format = match kind {
                    ImageKind::Png => ImageFormat::Png,
                    ImageKind::Jpeg => ImageFormat::Jpeg,
                    ImageKind::Gif => ImageFormat::Gif,
                    ImageKind::Webp => ImageFormat::Webp,
                };
                let response = Arc::as_ptr(&data) as usize;
                let task = cx.background_spawn(async move { data.full_body().ok().map(|bytes| Arc::new(Image::from_bytes(format, bytes.into_owned()))) });
                cx.spawn(async move |this, cx| {
                    let image = task.await;
                    this.update(cx, |this, cx| {
                        if this.shown.as_ref().map(|s| Arc::as_ptr(&s.data) as usize) == Some(response) {
                            this.image = image;
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
            }
            _ => {}
        }
    }

    pub(super) fn render_preview(&self, body: &AnalyzedBody, cx: &mut Context<Self>) -> AnyElement {
        if let BodyShape::Image(_) = body.shape {
            let size = self.shown.as_ref().map_or(0, |s| s.data.body_len());
            let picture = match &self.image {
                Some(image) => img(image.clone()).max_w_full().max_h_full().object_fit(ObjectFit::ScaleDown).into_any_element(),
                None => note("Loading the picture…", cx).into_any_element(),
            };
            return v_flex()
                .size_full()
                .gap(space::SM)
                .child(note(format!("Picture, {}", fmt_size(size)), cx))
                .child(h_flex().flex_1().min_h_0().items_center().justify_center().overflow_hidden().child(picture))
                .into_any_element();
        }
        let Some(rows) = &self.preview else { return note("Nothing to preview.", cx).into_any_element() };
        let what = if body.shape == BodyShape::Html { "Text of the page: tags, scripts and styles removed, nothing loaded." } else { "SVG source (not drawn)." };
        let list = text_list("response-preview", rows.len(), false, |this: &Self, i| this.preview.as_ref()?.row(i).map(|(n, t)| (n, t.to_string())), cx);
        v_flex()
            .size_full()
            .gap(space::XS)
            .child(note(what, cx))
            .child(div().flex_1().min_h_0().child(mono(code_box(cx), cx).p(space::MD).child(list.flex_1().min_h_0())))
            .into_any_element()
    }
}
