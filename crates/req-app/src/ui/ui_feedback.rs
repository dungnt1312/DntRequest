//! Legacy `Feedback` banner and `Field` wrapper skinned with Lens: banners sit on `fill-secondary`
//! (no tinted boxes) with the tone carried by the 17px icon; fields use Lens Input labelling —
//! label body-strong 13/600, hint caption `ink-muted`, error caption `danger` (replaces the hint).

use super::ui_badges::Tone;
use crate::app_assets::AppIcon;
use crate::design_tokens::{radius, space, text_size, tokens};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub fn ui_feedback(tone: Tone, title: Option<SharedString>, body: impl IntoElement, action: Option<AnyElement>, cx: &App) -> Div {
    let tk = tokens(cx);
    let (icon_color, icon) = match tone {
        Tone::Success => (tk.success, "check"),
        Tone::Warning => (tk.warning, "alert-circle"),
        Tone::Danger => (tk.danger, "alert-circle"),
        Tone::Info | Tone::Neutral => (tk.accent_text, "info"),
    };
    h_flex()
        .items_start()
        .gap(space::MD)
        .px(space::LG)
        .py(space::MD)
        .rounded(px(radius::MD))
        .bg(tk.fill_secondary)
        .text_color(tk.text)
        .text_size(px(text_size::body()))
        .line_height(px(18.))
        .child(div().flex_none().text_color(icon_color).child(Icon::from(AppIcon(icon)).size(px(17.))))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .when_some(title, |d, title| d.child(div().font_weight(FontWeight::SEMIBOLD).child(title)))
                .child(div().text_color(tk.text_secondary).child(body)),
        )
        .when_some(action, |d, action| d.child(div().ml_auto().child(action)))
}

pub fn ui_field(
    label: impl Into<SharedString>,
    required: bool,
    control: impl IntoElement,
    hint: Option<SharedString>,
    error: Option<SharedString>,
    cx: &App,
) -> Div {
    let tk = tokens(cx);
    let label: SharedString = label.into();
    v_flex()
        .min_w_0()
        .gap(space::SM)
        .child(
            div()
                .text_size(px(text_size::body()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tk.text)
                .child(if required { SharedString::from(format!("{label} *")) } else { label }),
        )
        .child(control)
        .when_some(error.clone(), |d, error| d.child(div().text_size(px(text_size::caption())).text_color(tk.danger).child(error)))
        .when(error.is_none(), |d| {
            d.when_some(hint, |d, hint| d.child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(hint)))
        })
}
