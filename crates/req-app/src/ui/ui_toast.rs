//! Toasts: short feedback stacked bottom-right. Info and success hide after 4 s, errors stay until
//! closed and are shown once per text; a toast may carry one action button ("Undo") and its own duration. The stack is one global entity (`init`),
//! drawn once by the root view (`stack`); anything with an `App` adds to it with `show`.

use super::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, button_icon, ui_button, ui_icon_button};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use std::time::Duration;

const AUTO_HIDE: Duration = Duration::from_secs(4);
/// Older toasts are dropped beyond this many.
const MAX_TOASTS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

type Action = Box<dyn FnOnce(&mut Window, &mut App)>;

pub struct Toast {
    kind: ToastKind,
    text: SharedString,
    action: Option<(SharedString, Action)>,
    /// How long it stays when it is not an error.
    stays: Duration,
}

impl Toast {
    fn new(kind: ToastKind, text: impl Into<SharedString>) -> Self {
        Self { kind, text: text.into(), action: None, stays: AUTO_HIDE }
    }

    pub fn info(text: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Info, text)
    }

    pub fn success(text: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Success, text)
    }

    pub fn error(text: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Error, text)
    }

    /// Stays this long instead of the usual 4 s (errors stay until closed anyway).
    pub fn lasting(mut self, stays: Duration) -> Self {
        self.stays = stays;
        self
    }

    /// Adds the action button; pressing it closes the toast, then runs `run`.
    pub fn action(mut self, label: impl Into<SharedString>, run: impl FnOnce(&mut Window, &mut App) + 'static) -> Self {
        self.action = Some((label.into(), Box::new(run)));
        self
    }
}

#[derive(Default)]
pub struct ToastStack {
    toasts: Vec<(u64, Toast)>,
    next_id: u64,
}

struct ToastHub(Entity<ToastStack>);
impl Global for ToastHub {}

pub fn init(cx: &mut App) {
    let stack = cx.new(|_| ToastStack::default());
    cx.set_global(ToastHub(stack));
}

/// The entity to place in the window.
pub fn stack(cx: &App) -> Entity<ToastStack> {
    cx.global::<ToastHub>().0.clone()
}

pub fn show(toast: Toast, cx: &mut App) {
    stack(cx).update(cx, |stack, cx| stack.push(toast, cx));
}

#[cfg(test)]
pub fn shown_texts(cx: &App) -> Vec<SharedString> {
    stack(cx).read(cx).toasts.iter().map(|(_, toast)| toast.text.clone()).collect()
}

/// Where the same error is shown already.
fn same_error(shown: &[(u64, Toast)], new: &Toast) -> Option<usize> {
    let same = |toast: &Toast| toast.kind == ToastKind::Error && toast.text == new.text;
    (new.kind == ToastKind::Error).then(|| shown.iter().position(|(_, toast)| same(toast))).flatten()
}

impl ToastStack {
    fn push(&mut self, toast: Toast, cx: &mut Context<Self>) {
        if let Some(index) = same_error(&self.toasts, &toast) {
            // Same place and id, so that a click on its button just now still counts.
            self.toasts[index].1 = toast;
            return cx.notify();
        }
        self.next_id += 1;
        let id = self.next_id;
        if toast.kind != ToastKind::Error {
            let stays = toast.stays;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(stays).await;
                this.update(cx, |this, cx| this.remove(id, cx)).ok();
            })
            .detach();
        }
        self.toasts.push((id, toast));
        if self.toasts.len() > MAX_TOASTS {
            self.toasts.remove(0);
        }
        cx.notify();
    }

    fn remove(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Toast> {
        let index = self.toasts.iter().position(|(toast, _)| *toast == id)?;
        cx.notify();
        Some(self.toasts.remove(index).1)
    }

    fn run_action(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, run)) = self.remove(id, cx).and_then(|toast| toast.action) {
            // Deferred: the action may show another toast, which updates this entity.
            window.defer(cx, run);
        }
    }

    fn card(&self, id: u64, toast: &Toast, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let (icon, tone) = match toast.kind {
            ToastKind::Info => ("info", tk.accent_text),
            ToastKind::Success => ("check", tk.success),
            ToastKind::Error => ("alert-circle", tk.danger),
        };
        let action = toast.action.as_ref().map(|(label, _)| {
            ui_button(("toast-action", id as usize), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                .text_color(tk.accent_text)
                .child(label.clone())
                .on_click(cx.listener(move |this, _, window, cx| this.run_action(id, window, cx)))
        });
        h_flex()
            .id(("toast", id as usize))
            .occlude()
            .items_center()
            .gap(space::MD)
            .pl(space::LG)
            .pr(space::SM)
            .py(space::SM)
            .rounded(px(radius::LG))
            .border_1()
            .border_color(if toast.kind == ToastKind::Error { tk.danger } else { tk.border_strong })
            .bg(tk.surface_raised)
            .shadow_lg()
            .text_size(px(text_size::body()))
            .child(div().flex_none().text_color(tone).child(button_icon(icon, icon::LG)))
            .child(div().flex_1().min_w_0().child(toast.text.clone()))
            .children(action)
            .child(ui_icon_button(("toast-close", id as usize), "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.remove(id, cx);
            })))
    }
}

impl Render for ToastStack {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cards: Vec<_> = self.toasts.iter().map(|(id, toast)| self.card(*id, toast, cx)).collect();
        v_flex().absolute().right(px(12.)).bottom(px(12.)).w(px(360.)).max_w(relative(0.94)).gap(space::MD).children(cards)
    }
}

#[cfg(test)]
mod tests {
    use super::{Toast, same_error};

    #[test]
    fn the_same_error_takes_the_place_of_the_one_shown() {
        let shown = [(4, Toast::info("locked")), (7, Toast::error("other")), (9, Toast::error("locked"))];
        assert_eq!(same_error(&shown, &Toast::error("locked").action("Unlock", |_, _| {})), Some(2));
        assert_eq!(same_error(&shown, &Toast::error("new")), None);
        // Info and success hide by themselves: each one stays its own time.
        assert_eq!(same_error(&shown, &Toast::info("locked")), None);
    }
}
