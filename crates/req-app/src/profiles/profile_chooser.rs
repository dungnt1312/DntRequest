//! The small window of a start that names no profile there is: the reason and the profiles to choose from. This process has no
//! data root then and gets none: it reads the list, starts the chosen profile as another process and ends.

use super::profile_start::open_profile;
use crate::design_tokens::{DOT, profile_color, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, ui_button};
use crate::ui::ui_modal::modal_title;
use gpui_kit::component::theme::ThemeMode;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::profile_registry::{ProfileKey, ProfileRegistry};
use req_core::profile_store::ProfileStore;

struct ProfileChooser {
    store: ProfileStore,
    registry: ProfileRegistry,
    reason: SharedString,
}

/// Shows the window until the user chose or closed it. Never returns.
pub fn ask(reason: String) -> ! {
    let store = ProfileStore::of_user();
    let listing = store.load();
    let reason = [Some(reason), listing.problem].into_iter().flatten().collect::<Vec<_>>().join(" ");
    gpui_kit::application().with_assets(crate::app_assets::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        let capture = crate::offscreen_capture_mode::enabled();
        let options = WindowOptions {
            show: !capture,
            focus: !capture,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(440.), px(420.)), cx))),
            titlebar: Some(TitlebarOptions { title: Some("Choose a profile".into()), ..Default::default() }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            crate::design_tokens::apply_app_theme(ThemeMode::Dark, cx);
            if capture {
                crate::offscreen_capture_mode::show_offscreen(window);
            }
            window.on_window_should_close(cx, |_, cx| {
                cx.quit();
                true
            });
            cx.new(|_| ProfileChooser { store, registry: listing.registry, reason: reason.into() })
        })
        .detach_and_log_err(cx);
    });
    std::process::exit(0)
}

impl ProfileChooser {
    fn row(&self, index: usize, key: ProfileKey, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let name = self.registry.name_of(&key).unwrap_or_default().to_string();
        let color = profile_color(self.registry.color_of(&key));
        ui_button(("choose-profile", index), ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
            .w_full()
            .justify_start()
            .gap(space::MD)
            .child(div().flex_none().size(px(DOT)).rounded_full().bg(color))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .children(self.store.dirs().is_open(&key).then(|| div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child("open")))
            .on_click(cx.listener(move |this, _, _, cx| match open_profile(&this.store, &key) {
                Ok(()) => cx.quit(),
                Err(error) => {
                    this.reason = format!("{error:#}").into();
                    cx.notify();
                }
            }))
    }
}

impl Render for ProfileChooser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let rows: Vec<_> = self.registry.keys().into_iter().enumerate().map(|(index, key)| self.row(index, key, cx)).collect();
        v_flex()
            .size_full()
            .p(space::XXL)
            .gap(space::LG)
            .bg(tk.surface)
            .text_color(tk.text)
            .text_size(px(text_size::body()))
            .child(modal_title("Choose a profile"))
            .child(div().text_color(tk.text_secondary).child(self.reason.clone()))
            .child(v_flex().id("profiles").flex_1().min_h_0().overflow_y_scroll().gap(space::XS).rounded(px(radius::MD)).children(rows))
            .child(h_flex().justify_end().child(ui_button("choose-none", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(|_, _, cx| cx.quit())))
    }
}
