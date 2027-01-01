//! The row of tabs over the settings of a collection or folder. Tabs without room go into a "..." menu at the right.

use super::settings_part::SettingsPart;
use super::settings_saved::SaveState;
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, control, space};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_context_menu::{MenuItem, MenuPlace, OpenMenu, open_menu};
use crate::ui::ui_layout::{underline_tab, underline_tab_strip};
use crate::ui::ui_tab_overflow::tabs_that_fit;
use crate::ui::ui_toolbar::menu_button;
use gpui_kit::*;

/// "Not saved" with its icon, and a gap before it.
const SAVED_W: f32 = 90.;

/// A view with such a row.
pub(super) trait SettingsTabs: Sized + 'static {
    fn show_part(&mut self, part: SettingsPart, window: &mut Window, cx: &mut Context<Self>);
    /// Where the view keeps the open menu, which it draws.
    fn tabs_menu(&mut self) -> &mut OpenMenu;
}

/// `tabs` with their labels; one with a mark (`!`, `•`) always has room.
pub(super) fn settings_strip<T: SettingsTabs>(tabs: Vec<(SettingsPart, String)>, chosen: SettingsPart, width: f32, menu_open: bool, saved: &SaveState, cx: &mut Context<T>) -> Div {
    let narrow = width < EDITOR_PANEL_NARROW_W;
    // Without room only what went wrong is said.
    let saved = saved.render(cx).filter(|_| !narrow || matches!(saved, SaveState::Failed(_)));
    let room = width - 2. * f32::from(space::XL) - if saved.is_some() || !narrow { SAVED_W } else { control::SM };
    let labels: Vec<_> = tabs.iter().map(|(part, label)| (label.as_str(), *part == chosen || label.ends_with(['!', '•']))).collect();
    let fits = tabs_that_fit(&labels, room, cx);
    let (shown, hidden): (Vec<_>, Vec<_>) = tabs.into_iter().zip(fits).partition(|(_, fits)| *fits);
    let more = (!hidden.is_empty()).then(|| {
        menu_button("settings-more-tabs", "more", "More tabs", menu_open, ButtonSize::Sm, cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            let view = cx.entity().downgrade();
            let items = hidden.iter().map(|&((part, ref label), _)| MenuItem::of(&view, label.clone(), move |this: &mut T, window, cx| this.show_part(part, window, cx)));
            open_menu(T::tabs_menu, this, MenuPlace::ending_at(event.position()), items.collect(), window, cx);
        }))
    });
    underline_tab_strip(cx)
        .flex_nowrap()
        .items_center()
        .px(space::XL)
        .children(shown.into_iter().map(|((part, label), _)| {
            underline_tab(SharedString::from(format!("settings-part-{part:?}")), label, part == chosen, cx).on_click(cx.listener(move |this, _, window, cx| this.show_part(part, window, cx)))
        }))
        .child(div().flex_1())
        .children(saved)
        .children(more)
}