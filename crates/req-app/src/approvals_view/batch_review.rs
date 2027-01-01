//! "Review all" for captures, value panels, hooks and what hooks write: every waiting row with where it goes, what it takes and why it waits, a
//! tick for each, and one button that confirms the ticked ones (`req_core::approvals_batch_review`). There is no
//! "tick all": what an agent touched takes a tick of its own.

use super::ApprovalsView;
use super::batch_keys::{BatchKey, BatchKeys, Stop};
use super::hook_review::OpenScript;
use crate::hook_review_box::{HOOK_POWER, written_by_hook};
use crate::action_summary_view::risk_icon;
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_layout::{SCROLL_GUTTER, page_header};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::approvals_batch_review::{BatchResult, BatchReview, ReviewGroup, ReviewRow};
use req_core::workspace_store::Workspace;
use std::time::Instant;

pub(super) enum OpenReview {
    /// `script`: of the row whose hook is being read.
    List { ws: Workspace, review: BatchReview, keys: BatchKeys, scroll: ScrollHandle, script: Option<OpenScript> },
    Done { ws: Workspace, group: ReviewGroup, result: BatchResult },
}

impl OpenReview {
    /// The one project all its rows are of.
    pub fn workspace(&self) -> &Workspace {
        match self {
            OpenReview::List { ws, .. } | OpenReview::Done { ws, .. } => ws,
        }
    }
}

fn title_of(group: ReviewGroup) -> &'static str {
    match group {
        ReviewGroup::Captures => "Review all captures",
        ReviewGroup::ValuePanels => "Review all value panels",
        ReviewGroup::Hooks => "Review all hooks",
        ReviewGroup::HookWrites => "Review all variables of hooks",
    }
}

impl ApprovalsView {
    /// Before any shortcut sees the key, as long as the list is open and has the keyboard.
    pub(super) fn take_review_keys(cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            let taken = view.update(cx, |this, cx| this.focus.contains_focused(window, cx) && this.review_key(&event.keystroke, cx));
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        })
        .detach();
    }

    fn review_key(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let key = match &mut self.review {
            None => return false,
            Some(OpenReview::Done { .. }) => return if stroke.key == "escape" { self.close_review(cx); true } else { false },
            Some(OpenReview::List { review, keys, scroll, .. }) => {
                let key = keys.key(stroke, review.rows().len(), Instant::now());
                if let BatchKey::Moved(Stop::Row(row)) = key {
                    scroll.scroll_to_item(row);
                }
                key
            }
        };
        match key {
            BatchKey::PassOn => return false,
            BatchKey::Toggle(row) if self.read_on(row, Instant::now(), cx) => {}
            BatchKey::Toggle(row) => self.toggle_row(row, cx),
            BatchKey::Confirm => self.confirm_selected(cx),
            BatchKey::Close => self.close_review(cx),
            BatchKey::Moved(_) | BatchKey::Nothing => {}
        }
        cx.notify();
        true
    }

    fn toggle_row(&mut self, row: usize, cx: &mut Context<Self>) {
        // What is ticked while the yes is being stored would not be part of it.
        if let Some(OpenReview::List { review, .. }) = self.review.as_mut().filter(|_| !self.busy) {
            review.toggle(row);
            cx.notify();
        }
    }

    fn close_review(&mut self, cx: &mut Context<Self>) {
        // While a yes is being stored its result is still to come.
        if !self.busy {
            self.review = None;
            cx.notify();
        }
    }

    pub(super) fn open_review(&mut self, ws: Workspace, group: ReviewGroup, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let read = ws.clone();
        let task = cx.background_spawn(async move { BatchReview::open(&read, group) });
        cx.spawn(async move |this, cx| {
            let opened = task.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match opened {
                    Ok(review) if this.is_open(&ws) => {
                        this.review = Some(OpenReview::List { ws, review, keys: BatchKeys::new(Instant::now()), scroll: ScrollHandle::new(), script: None });
                    }
                    Ok(_) => {}
                    Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn confirm_selected(&mut self, cx: &mut Context<Self>) {
        let Some(OpenReview::List { ws, review, .. }) = &self.review else { return };
        if self.busy || review.selected() == 0 {
            return;
        }
        let (ws, review) = (ws.clone(), review.clone());
        self.busy = true;
        let (group, reviewed) = (review.group, ws.clone());
        let task = cx.background_spawn(async move { review.confirm_selected(&reviewed) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                this.read(&ws, cx);
                if this.is_open(&ws) {
                    this.review = Some(OpenReview::Done { ws, group, result });
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn render_review_row(&self, group: ReviewGroup, index: usize, row: &ReviewRow, (ticked, may_tick): (bool, bool), on: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let script = match &self.review {
            Some(OpenReview::List { script: Some(script), .. }) if script.row == index => Some(script.text.clone()),
            _ => None,
        };
        let script_button = row.hook().map(|_| self.render_script_button(index, script.is_some(), cx));
        let writes = group == ReviewGroup::HookWrites;
        let goes = row.hook().is_none() && !writes;
        let small = |text: String| div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let addresses = row.addresses();
        let addresses = if addresses.is_empty() { "nowhere yet: it has no address".to_string() } else { addresses.join(" · ") };
        let agent = row.reason.by_agent();
        let why = h_flex()
            .gap(space::XS)
            .items_start()
            .text_size(px(text_size::caption()))
            .text_color(if agent { tk.warning } else { tk.text_secondary })
            .when(agent, |d| d.child(risk_icon(cx)))
            .child(div().flex_1().min_w_0().child(row.reason.text()));
        // Never cut: a yes to half a host name is a yes to nobody knows what.
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap(space::XXS)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(row.title()))
            .children(goes.then(|| div().child(format!("Goes to {addresses}"))))
            .children(row.takes().into_iter().map(|takes| small(format!("{} {takes}", if writes { "Keeps" } else { "Takes" }))))
            .children(row.hook().and_then(written_by_hook).map(small))
            .child(why)
            .children(script_button)
            .children(script.map(|script| div().pt(space::SM).child(script)))
            .children((!may_tick).then(|| small("Read its script to the end to tick it.".into())));
        h_flex()
            .id(("review-row", index))
            .flex_none()
            .gap(space::LG)
            .items_start()
            .px(space::MD)
            .py(space::MD)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.divider)
            .when(on, |d| d.bg(tk.selected))
            .child(Checkbox::new(("review-tick", index)).checked(ticked).disabled(!may_tick).on_click(cx.listener(move |this, _: &bool, _, cx| this.toggle_row(index, cx))))
            .child(text)
    }

    fn render_review_list(&self, review: &BatchReview, keys: &BatchKeys, scroll: &ScrollHandle, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let rows: Vec<_> = review.rows().iter().enumerate().map(|(index, row)| self.render_review_row(review.group, index, row, (review.is_ticked(index), review.may_tick(index)), keys.on == Stop::Row(index), cx)).collect();
        let selected = review.selected();
        let marked = |button: Stateful<Div>, stop: Stop| button.when(keys.on == stop, |b| b.border_color(tk.accent_text));
        let close = ui_button("review-close", ButtonVariant::Secondary, ButtonSize::Md, false, self.busy, cx).child(button_icon("close", icon::MD)).child("Close").on_click(cx.listener(|this, _, _, cx| this.close_review(cx)));
        let confirm = ui_button("review-confirm", ButtonVariant::Primary, ButtonSize::Md, false, self.busy || selected == 0, cx).child(button_icon("check", icon::MD)).child(format!("Confirm selected ({selected})")).on_click(cx.listener(|this, _, _, cx| this.confirm_selected(cx)));
        let what = match review.group {
            ReviewGroup::Captures => "After a yes, every send of a ticked request replaces the secret with what the server answers.",
            ReviewGroup::ValuePanels => "After a yes, the number is kept from every response to a ticked request, your own included.",
            ReviewGroup::Hooks => HOOK_POWER,
            ReviewGroup::HookWrites => "After a yes, every send that runs this script stores the value it makes, always as a secret.",
        };
        let keys_help = if review.group == ReviewGroup::Hooks { "Up and Down move, Space reads a script, then ticks." } else { "Up and Down move, Space ticks." };
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::LG)
            .child(v_flex().id("review-rows").flex_1().min_h_0().overflow_y_scroll().track_scroll(scroll).mr(px(-SCROLL_GUTTER)).pr(px(SCROLL_GUTTER)).gap(space::SM).children(rows))
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::MD)
                    .items_center()
                    .child(div().flex_1().min_w_0().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(format!("{what} {keys_help}")))
                    .child(marked(close, Stop::Close))
                    .child(marked(confirm, Stop::Confirm)),
            )
    }

    fn render_review_result(&self, ws: &Workspace, group: ReviewGroup, result: &BatchResult, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let section = |title: String, rows: Vec<String>| {
            (!rows.is_empty()).then(|| v_flex().flex_none().gap(space::XXS).child(div().font_weight(FontWeight::SEMIBOLD).child(title)).children(rows.into_iter().map(|row| div().text_color(tk.text_secondary).child(row))))
        };
        let failed = result.failed.iter().map(|(title, why)| format!("{title}: {}", req_core::action_summary::one_line(why, 400))).collect();
        let sections = [
            section(format!("{} skipped: changed since you opened this", result.skipped.len()), result.skipped.clone()),
            section("Not stored".to_string(), failed),
            section(format!("{} confirmed", result.confirmed.len()), result.confirmed.clone()),
        ];
        let ws = ws.clone();
        let again = ui_button("review-again", ButtonVariant::Secondary, ButtonSize::Md, false, self.busy, cx).child(button_icon("refresh", icon::MD)).child("Review what still waits").on_click(cx.listener(move |this, _, _, cx| this.open_review(ws.clone(), group, cx)));
        let close = ui_button("review-close", ButtonVariant::Primary, ButtonSize::Md, false, self.busy, cx).child(button_icon("check", icon::MD)).child("Done").on_click(cx.listener(|this, _, _, cx| this.close_review(cx)));
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::LG)
            .child(div().flex_none().text_size(px(text_size::headline())).child(result.text()))
            .child(v_flex().id("review-result").flex_1().min_h_0().overflow_y_scroll().gap(space::LG).children(sections.into_iter().flatten()))
            .child(h_flex().flex_none().justify_end().gap(space::MD).child(again).child(close))
    }

    /// In place of the list while it is open.
    pub(super) fn render_review(&self, cx: &mut Context<Self>) -> Option<Div> {
        let open = self.review.as_ref()?;
        let (group, note, body) = match open {
            OpenReview::List { review, keys, scroll, .. } if review.group == ReviewGroup::Hooks => (review.group, "Nothing is ticked: read each script first. A yes counts for exactly the text that was shown.", self.render_review_list(review, keys, scroll, cx)),
            OpenReview::List { review, keys, scroll, .. } if review.group == ReviewGroup::HookWrites => (review.group, "Nothing is ticked. A yes counts for this script as it is now, this variable and this environment.", self.render_review_list(review, keys, scroll, cx)),
            OpenReview::List { review, keys, scroll, .. } => (review.group, "Ticked are only requests you confirmed in an older version that are still the same. Check where they go. Tick the others after reading why they wait.", self.render_review_list(review, keys, scroll, cx)),
            OpenReview::Done { ws, group, result } => (*group, "Each yes counts for exactly what its row showed.", self.render_review_result(ws, *group, result, cx)),
        };
        let count = if let Some(OpenReview::List { review, .. }) = &self.review { format!(" ({})", review.rows().len()) } else { String::new() };
        let project = self.label_of(open.workspace()).map(|label| format!(" of {label}")).unwrap_or_default();
        Some(v_flex().flex_1().min_h_0().gap(space::LG).child(page_header(format!("{}{project}{count}", title_of(group)), Some(note.into()), cx)).child(body))
    }
}
