//! Visual tokens: the legacy app's colour *roles* (`--fb-blue`, `--surface`, `--border`, … from
//! `src/renderer/styles.css`) skinned with the **Lens UI Kit** palette (`tokens.json`), compact density.
//! Layout and structure stay the legacy ones; only the look follows Lens:
//! - surface / ink / line only; the accent tint marks selection (legacy `*-soft` fills → `fill-secondary`);
//! - `accent` is the only brand fill, `accent-text` for blue text/links, `danger` for destructive text;
//! - floating layers on `surface-raised` over `scrim`, toasts on `inverse-surface`.
//!
//! Custom-drawn UI reads `tokens(cx)`; gpui-component widgets get the same palette from
//! `assets/lens-theme.json` (`apply_app_theme`).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::theme::{Theme, ThemeMode, ThemeSet};
use gpui_kit::*;
use req_core::folder_colors::FOLDER_COLOR_NAMES;
use req_core::profile_registry::ProfileColor;
use std::rc::Rc;

const THEME_JSON: &str = include_str!("../assets/lens-theme.json");

/// Lens type scale, compact density (body 13/18, caption 12/16, micro 11/14, headline 14/18, title 20/25),
/// times the user's font-size setting (`set_font_scale`, Settings > Appearance > Font size).
pub mod text_size {
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Font scale as f32 bits; 1.0 by default.
    static SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

    /// The choices offered in the settings: (scale, label).
    pub const SCALES: [(f32, &str); 4] = [(0.9, "Small"), (1.0, "Medium"), (1.1, "Large"), (1.2, "Extra large")];

    /// Sets the app-wide font scale (clamped to the offered range); windows re-render on their next frame.
    pub fn set_font_scale(scale: f32) {
        SCALE.store(scale.clamp(0.8, 1.3).to_bits(), Ordering::Relaxed);
    }

    pub fn font_scale() -> f32 {
        f32::from_bits(SCALE.load(Ordering::Relaxed))
    }

    /// `base` px at the current scale (for the few hand-sized labels that should follow the setting).
    pub fn scaled(base: f32) -> f32 {
        (base * font_scale()).round()
    }

    pub fn micro() -> f32 {
        scaled(11.)
    }
    pub fn caption() -> f32 {
        scaled(12.)
    }
    pub fn body() -> f32 {
        scaled(13.)
    }
    pub fn headline() -> f32 {
        scaled(14.)
    }
    pub fn title() -> f32 {
        scaled(20.)
    }
}

/// Corner radii: `SM` for what sits inside a control (chips, key caps, menu rows), `MD` for controls and
/// popups, `LG` for cards and dialogs. Badges and dots are fully round.
pub mod radius {
    pub const SM: f32 = 4.;
    pub const MD: f32 = 6.;
    pub const LG: f32 = 10.;
}

/// The one spacing scale: every padding, margin and gap is one of these.
pub mod space {
    use gpui_kit::{Pixels, px};

    /// Between things read as one (title and its detail line, cells of a chart).
    pub const XXS: Pixels = px(2.);
    /// Options of one toggle group, rows of a form table.
    pub const XS: Pixels = px(4.);
    /// Icon and its label; cells of a form row.
    pub const SM: Pixels = px(6.);
    /// Controls beside each other; side padding of inputs, menu rows and table rows.
    pub const MD: Pixels = px(8.);
    /// Padding of panels and cards; blocks below each other.
    pub const LG: Pixels = px(12.);
    /// Fields and groups of a form.
    pub const XL: Pixels = px(16.);
    /// Padding of dialogs.
    pub const XXL: Pixels = px(20.);
}

/// Control heights: buttons, inputs, pickers and square icon buttons of one tier are equally high, so a
/// row that keeps to one tier lines up. `SM`: bars, table rows and side panels. `MD`: the request line,
/// forms and dialogs.
pub mod control {
    pub const SM: f32 = 24.;
    pub const MD: f32 = 28.;
}

/// Icon sizes: `SM` / `MD` before the label of a small / medium button, `LG` alone in a button.
pub mod icon {
    pub const SM: f32 = 14.;
    pub const MD: f32 = 16.;
    pub const LG: f32 = 16.;
    /// The logo of the app, in the header.
    pub const LOGO: f32 = 24.;
}

/// One-line rows of tables, trees and lists; column headings; the bar of open tabs; status dots.
pub const ROW_H: f32 = 28.;
pub const TABLE_HEAD_H: f32 = 24.;
pub const TAB_BAR_H: f32 = 36.;
/// The bar under the tabs that says which project and environment a panel works with; its pickers at their widest.
pub const CONTEXT_BAR_H: f32 = 30.;
pub const PICKER_MAX_W: f32 = 200.;
pub const PROFILE_CHIP_MAX_W: f32 = 150.;
/// The least room for one of several panels: a split that would leave less is refused.
pub const EDITOR_PANEL_MIN_W: f32 = 400.;
pub const EDITOR_PANEL_MIN_H: f32 = 320.;
/// Below this width a panel keeps only its main button and puts the others into a "more" menu.
pub const EDITOR_PANEL_NARROW_W: f32 = 560.;
pub const DOT: f32 = 7.;
/// Label column of the short forms of a request (auth, OAuth 2, binary body, folder settings).
pub const FORM_LABEL_W: f32 = 130.;

/// Lens compact TopBar height; window caption buttons; legacy sidebar widths (structure kept).
pub const HEADER_H: f32 = 40.;
pub const WINDOW_CONTROLS_W: f32 = 126.;
pub const SIDEBAR_W: f32 = 210.;
pub const SIDEBAR_COLLAPSED_W: f32 = 64.;

pub struct Tokens {
    /// `accent` — primary button fill, checked controls, unread/count accents.
    pub fb_blue: Hsla,
    /// `accent-pressed`.
    pub fb_blue_hover: Hsla,
    /// `accent-text` — accent-coloured text, links.
    pub accent_text: Hsla,
    /// `on-accent`.
    pub white: Hsla,
    /// `surface` — page, bars, sidebar (legacy `--surface`, `--canvas`, `--surface-subtle`).
    pub surface: Hsla,
    pub canvas: Hsla,
    pub surface_subtle: Hsla,
    /// `surface-raised` — dialogs, menus.
    pub surface_raised: Hsla,
    /// `fill-secondary` — secondary buttons, inputs, selected/hover rows (legacy `*-soft`, `--hover`).
    pub fill_secondary: Hsla,
    /// `fill-pressed` — hover/press of `fill-secondary` (legacy `--surface-strong`, `--selected`).
    pub fill_pressed: Hsla,
    /// `line` — every 1px hairline (legacy `--border`, `--border-strong`, `--divider`).
    pub border: Hsla,
    pub border_strong: Hsla,
    pub divider: Hsla,
    /// `ink` / `ink-muted`.
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub text_strong_secondary: Hsla,
    pub text_disabled: Hsla,
    /// `control-off` — switch track when off.
    pub track: Hsla,
    /// `online` (success), legacy warning (Lens has none), `danger`, `badge` (count pills).
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
    pub danger_hover: Hsla,
    pub badge: Hsla,
    /// Label colour of the PUT method (the other methods reuse the roles above).
    pub method_put: Hsla,
    /// Legacy hover / selected backgrounds → `fill-secondary` / `fill-pressed`.
    pub hover: Hsla,
    pub selected: Hsla,
    /// `scrim` behind dialogs.
    pub scrim: Hsla,
    /// Toast: `inverse-surface`, `inverse-ink`, `inverse-accent`.
    pub toast_bg: Hsla,
    pub toast_ink: Hsla,
    pub toast_accent: Hsla,
    /// Windows caption buttons (hover = fill-secondary, close keeps the OS red).
    pub window_control_hover: Hsla,
    pub window_control_active: Hsla,
    pub window_close_hover: Hsla,
    pub window_close_active: Hsla,
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

fn with_alpha(value: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = rgb(value).into();
    c.a = alpha;
    c
}

fn light() -> Tokens {
    let (surface, fill, pressed, line, ink, muted) = (0xffffff, 0xefefef, 0xdbdbdb, 0xdbdbdb, 0x000000, 0x6b6b6b);
    Tokens {
        fb_blue: hex(0x4150f7),
        fb_blue_hover: hex(0x3240d6),
        accent_text: hex(0x4150f7),
        white: hex(0xffffff),
        surface: hex(surface),
        canvas: hex(surface),
        surface_subtle: hex(surface),
        surface_raised: hex(0xffffff),
        fill_secondary: hex(fill),
        fill_pressed: hex(pressed),
        border: hex(line),
        border_strong: hex(line),
        divider: hex(line),
        text: hex(ink),
        text_secondary: hex(muted),
        text_tertiary: hex(muted),
        text_strong_secondary: hex(ink),
        text_disabled: hex(muted),
        track: hex(0x8e8e8e),
        success: hex(0x1f9d3f),
        // Dark yellow: orange is not used in this app.
        warning: hex(0x756600),
        danger: hex(0xd92636),
        danger_hover: hex(0xb81f2d),
        badge: hex(0xe0243a),
        method_put: hex(0x7c3aed),
        // Lighter than `selected` so a hovered row never looks selected.
        hover: hex(0xf6f6f6),
        selected: hex(fill),
        scrim: with_alpha(0x000000, 0.65),
        toast_bg: hex(0x262626),
        toast_ink: hex(0xffffff),
        toast_accent: hex(0x8a96ff),
        window_control_hover: hex(fill),
        window_control_active: hex(pressed),
        window_close_hover: hex(0xc42b1c),
        window_close_active: hex(0xb22a1b),
    }
}

fn dark() -> Tokens {
    // Approved palette: warm greys, the blue-violet of the logo (lighter, to stand out on the dark ground), no orange.
    let (ground, surface, raised, fill, line, line_strong) = (0x141312, 0x1b1917, 0x23201d, 0x2a2622, 0x34302b, 0x474039);
    let (ink, muted, dim) = (0xefeae2, 0xa79e92, 0x8a8176);
    let (accent, accent_text, accent_tint) = (0x7c84ff, 0xaab0ff, 0x23264a);
    let error = 0xf0607a;
    Tokens {
        fb_blue: hex(accent),
        fb_blue_hover: hex(accent_text),
        accent_text: hex(accent_text),
        white: hex(ground),
        surface: hex(surface),
        canvas: hex(ground),
        surface_subtle: hex(surface),
        surface_raised: hex(raised),
        fill_secondary: hex(fill),
        fill_pressed: hex(line),
        border: hex(line),
        border_strong: hex(line_strong),
        divider: hex(line),
        text: hex(ink),
        text_secondary: hex(muted),
        text_tertiary: hex(dim),
        text_strong_secondary: hex(ink),
        text_disabled: hex(dim),
        track: hex(line_strong),
        success: hex(0x4ade80),
        warning: hex(0xe9cb4f),
        danger: hex(error),
        danger_hover: hex(0xf4859a),
        badge: hex(error),
        // Not purple: that is too close to the accent.
        method_put: hex(0x3fc7d4),
        // Neutral, so a hovered row never looks selected.
        hover: hex(raised),
        selected: hex(accent_tint),
        scrim: with_alpha(0x000000, 0.72),
        toast_bg: hex(ink),
        toast_ink: hex(ground),
        toast_accent: hex(accent_tint),
        window_control_hover: hex(fill),
        window_control_active: hex(line),
        window_close_hover: hex(0xc42b1c),
        window_close_active: hex(0xb22a1b),
    }
}

/// Tokens of the active theme mode.
pub fn tokens(cx: &App) -> &'static Tokens {
    use std::sync::OnceLock;
    static LIGHT: OnceLock<Tokens> = OnceLock::new();
    static DARK: OnceLock<Tokens> = OnceLock::new();
    if cx.theme().mode.is_dark() { DARK.get_or_init(dark) } else { LIGHT.get_or_init(light) }
}

/// Theme switching (header sun/moon button + Settings > Appearance > Theme) is hidden in this phase:
/// light mode still needs a UI/UX pass, so the app always starts dark. Flip to `true` to bring it back.
pub const THEME_SWITCH_ENABLED: bool = false;

/// Installs the Lens palette into gpui-component's theme (both modes) and switches to `mode`.
pub fn apply_app_theme(mode: ThemeMode, cx: &mut App) {
    let set: ThemeSet = match serde_json::from_str(THEME_JSON) {
        Ok(set) => set,
        Err(err) => {
            req_core::error_log::note_error("lens-theme.json invalid", &err);
            return;
        }
    };
    Theme::change(mode, None, cx);
    for config in set.themes {
        Theme::global_mut(cx).apply_config(&Rc::new(config));
    }
    Theme::change(mode, None, cx);
    // The strip behind the line numbers has the ground of the text beside it.
    let ground = tokens(cx).canvas;
    std::sync::Arc::make_mut(&mut Theme::global_mut(cx).highlight_theme).style.editor_gutter_background = Some(ground);
    // Focus is shown by the colour of the 1px border alone, without a ring around the control.
    Theme::global_mut(cx).focus_ring = false;
    // Always-visible, draggable scrollbar thumbs (default `Scrolling` fades out, so users saw no thumb to grab).
    // Must go through set_scrollbar_mode: it projects the mode onto the base theme the scrollbar paints from.
    Theme::set_scrollbar_mode(gpui_kit::component::scroll::ScrollbarMode::Always, cx);
}

/// The dot of a profile. Quieter than the colours of methods and states, and none near the accent (selected) or orange.
pub fn profile_color(color: ProfileColor) -> Hsla {
    hex(match color {
        ProfileColor::Grey => 0x9aa3ad,
        ProfileColor::Teal => 0x2f9e8f,
        ProfileColor::Sky => 0x5b9fd0,
        ProfileColor::Lime => 0xa9c46c,
        ProfileColor::Sand => 0xd9cfae,
        ProfileColor::Rose => 0xe79bb5,
        ProfileColor::Orchid => 0xc06fc9,
        ProfileColor::Mint => 0xa5e0cd,
    })
}

/// The colours of `FOLDER_COLOR_NAMES`, in its order.
const FOLDER_COLORS: [u32; FOLDER_COLOR_NAMES.len()] = [0xf0607a, 0xe9cb4f, 0x4ade80, 0x60a5fa, 0xc084fc, 0xf472b6];

/// `None` for a name this version does not know.
pub fn folder_color(name: &str) -> Option<Hsla> {
    FOLDER_COLOR_NAMES.iter().position(|known| *known == name).map(|at| hex(FOLDER_COLORS[at]))
}

/// The one tier/grade palette (S..D) used by every page (comps, units, items, traits, augments
/// fallbacks). Red S is the MetaTFT convention; danger red stays for text only (trend, "Hard").
pub fn grade_color(letter: char) -> Hsla {
    rgb(match letter.to_ascii_uppercase() {
        'S' => 0xf0607a,
        'A' => 0xc084fc,
        'B' => 0xe9cb4f,
        'C' => 0x4ade80,
        _ => 0x8a8176,
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::{FOLDER_COLOR_NAMES, THEME_JSON, dark, folder_color, light, profile_color};
    use gpui_kit::{Hsla, Rgba};
    use req_core::profile_registry::ProfileColor;

    /// Relative luminance contrast (WCAG 2).
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let light = |c: Hsla| {
            let c: Rgba = c.into();
            let [r, g, b] = [c.r, c.g, c.b].map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn is_orange(color: Hsla) -> bool {
        color.s >= 0.4 && (15. ..=48.).contains(&(color.h * 360.))
    }

    #[test]
    fn warnings_are_yellow_and_readable_in_both_themes() {
        for tk in [light(), dark()] {
            assert!(!is_orange(tk.warning) && [tk.canvas, tk.surface, tk.surface_raised, tk.fill_secondary].iter().all(|ground| contrast(tk.warning, *ground) >= 4.5));
        }
    }

    #[test]
    fn accent_and_method_colours_are_readable() {
        let tk = dark();
        assert!(contrast(tk.white, tk.fb_blue) >= 4.5, "ink on accent fills");
        for ground in [tk.canvas, tk.surface, tk.surface_raised, tk.fill_secondary, tk.selected] {
            for text in [tk.accent_text, tk.text, tk.success, tk.warning, tk.method_put, tk.danger] {
                assert!(contrast(text, ground) >= 4.5);
            }
        }
    }

    #[test]
    fn profile_colours_can_be_told_apart_and_none_is_orange() {
        let tk = dark();
        let all = ProfileColor::ALL.map(profile_color);
        let far = |a: Hsla, b: Hsla| {
            let (a, b): (Rgba, Rgba) = (a.into(), b.into());
            ((a.r - b.r).powi(2) + (a.g - b.g).powi(2) + (a.b - b.b).powi(2)).sqrt()
        };
        for (n, color) in all.into_iter().enumerate() {
            assert!([tk.surface, tk.surface_raised, tk.selected].iter().all(|ground| contrast(color, *ground) >= 3.), "{n} on the grounds of the header, a menu and a chosen row");
            assert!(!is_orange(color), "{n} is orange");
            assert!(all[..n].iter().chain([&tk.fb_blue, &tk.accent_text, &tk.danger, &tk.success, &tk.warning, &tk.method_put]).all(|other| far(color, *other) > 0.14), "{n} looks like another colour");
        }
    }

    #[test]
    fn folder_colours_stand_out_on_every_row() {
        let tk = dark();
        for name in FOLDER_COLOR_NAMES {
            for ground in [tk.surface, tk.surface_raised, tk.hover, tk.fill_pressed, tk.selected] {
                assert!(contrast(folder_color(name).unwrap(), ground) >= 3., "{name}");
            }
        }
        assert_eq!(folder_color("Plaid"), None);
    }

    /// The widgets of gpui-component read their colours from the JSON file: both must name the same accent.
    #[test]
    fn widget_theme_has_the_accent_of_the_tokens() {
        let (json, tk) = (serde_json::from_str::<serde_json::Value>(THEME_JSON).unwrap(), dark());
        let colors = &json["themes"][1]["colors"];
        for (key, color) in [("ring", tk.fb_blue), ("primary.background", tk.fb_blue), ("link", tk.accent_text), ("list.active.background", tk.selected), ("selection.background", tk.selected)] {
            let written: Hsla = Rgba::try_from(colors[key].as_str().unwrap()).unwrap().into();
            assert!(contrast(written, color) < 1.01, "{key}");
        }
    }
}
