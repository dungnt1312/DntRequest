//! App buttons, compact and light (Lens skin): Sm 24px / Md 28px, radius 6, 12/13 medium labels.
//! - Primary: neutral fill + line, the one main action of a view (Save, Send). No accent-filled buttons:
//!   the accent only marks what is selected.
//! - Secondary: outlined (1px line on the page), plain actions (Retry, Show more, Refresh).
//! - Selected: the active option of a toggle group (tabs, regions, windows, filters): accent text +
//!   accent line on `selected`, the same look as the comps filter chips. Inactive options use Secondary.
//! - Ghost: no fill or line (toolbar / header icon buttons); Danger: outlined, red text.
//! Hover one step darker, disabled 45% opacity. Icon-only buttons are squares of the same height.
//! One row uses one size, also for its text fields (`ui_text_field`). Buttons that close a dialog or a
//! form stand in this order: secondary, then primary (or danger) last.
//!
//! App standard: every action button leads with a small icon (`button_icon`, `icon::SM` in Sm, `icon::MD`
//! in Md) before its label; icon-only buttons (`icon::LG`) have a tooltip.
//! Toggle options stay text-only: `Selected` when active, `Secondary` otherwise.

use crate::app_assets::AppIcon;
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    /// Active option of a toggle group.
    Selected,
    Ghost,
    Danger,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonSize {
    Sm,
    Md,
}

impl ButtonSize {
    /// Height of a button, a text field and a square icon button of this size.
    pub const fn height(self) -> f32 {
        match self {
            ButtonSize::Sm => control::SM,
            ButtonSize::Md => control::MD,
        }
    }
}

/// Lens disabled state: `opacity: .45`, no hover, not clickable.
const DISABLED_OPACITY: f32 = 0.45;

/// `<Button variant size iconOnly disabled>`; children (icon, label) are added by the caller.
pub fn ui_button(id: impl Into<ElementId>, variant: ButtonVariant, size: ButtonSize, icon_only: bool, disabled: bool, cx: &App) -> Stateful<Div> {
    let tk = tokens(cx);
    let h = size.height();
    let (font, pad) = match size {
        ButtonSize::Md => (text_size::body(), space::LG),
        ButtonSize::Sm => (text_size::caption(), space::MD),
    };
    let clear = transparent_black();
    // (fill, line, text); every variant draws a 1px line so sizes match side by side.
    let (bg, line, fg) = match variant {
        ButtonVariant::Primary => (tk.fill_secondary, tk.fill_pressed, tk.text),
        ButtonVariant::Secondary => (clear, tk.border, tk.text),
        ButtonVariant::Selected => (tk.selected, tk.accent_text, tk.accent_text),
        ButtonVariant::Ghost => (clear, clear, tk.text),
        ButtonVariant::Danger => (clear, tk.border, tk.danger),
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .h(px(h))
        .items_center()
        .justify_center()
        .gap(space::XS)
        .when(icon_only, |d| d.w(px(h)))
        .when(!icon_only, |d| d.px(pad))
        .rounded(px(radius::MD))
        .border_1()
        .border_color(line)
        .bg(bg)
        .text_color(fg)
        .text_size(px(font))
        .line_height(px(text_size::scaled(16.)))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when(disabled, |d| d.opacity(DISABLED_OPACITY))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(move |s| match variant {
                ButtonVariant::Primary => s.bg(tk.fill_pressed),
                ButtonVariant::Secondary => s.bg(tk.hover).border_color(tk.fill_pressed),
                ButtonVariant::Selected => s.bg(tk.fill_pressed),
                ButtonVariant::Ghost | ButtonVariant::Danger => s.bg(tk.fill_secondary),
            })
        })
}

/// Icon inside a button; `size` is one of `design_tokens::icon`.
pub fn button_icon(name: &'static str, size: f32) -> Icon {
    Icon::from(AppIcon(name)).size(px(size))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IconButtonVariant {
    Ghost,
    Secondary,
}

/// Square icon-only button, as high as the buttons and fields of its size.
pub fn ui_icon_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    variant: IconButtonVariant,
    size: ButtonSize,
    danger: bool,
    disabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let tk = tokens(cx);
    let secondary = variant == IconButtonVariant::Secondary;
    let idle = if danger {
        tk.danger
    } else if size == ButtonSize::Sm && !secondary {
        tk.text_secondary
    } else {
        tk.text
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .size(px(size.height()))
        .items_center()
        .justify_center()
        .rounded(px(radius::MD))
        .when(secondary, |d| d.bg(tk.fill_secondary))
        .text_color(idle)
        .child(button_icon(icon, icon::LG))
        .when(disabled, |d| d.opacity(DISABLED_OPACITY))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(move |s| {
                let s = if secondary { s.bg(tk.fill_pressed) } else { s };
                // Ghost icons get the ghost buttons' hover fill: small ones are already
                // `text_secondary`, so a colour change alone showed nothing.
                let s = if secondary { s } else { s.bg(tk.fill_secondary) };
                if danger { s } else { s.text_color(tk.text) }
            })
        })
}
