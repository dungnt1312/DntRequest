//! The "Custom" range: two local dates, both included.

use crate::ui::ui_text_field::ui_text_field;
use super::{MonitorView, Range};
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, ui_button};
use crate::ui::ui_toolbar::segment;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use time::{Date, Month, OffsetDateTime, UtcOffset};

const DAY_MS: u64 = 86_400_000;

/// Local midnight of `YYYY-MM-DD`, in Unix ms.
fn parse_day(text: &str, offset: UtcOffset) -> Option<u64> {
    let mut parts = text.trim().splitn(3, '-').map(|p| p.parse::<i32>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let date = Date::from_calendar_date(year, Month::try_from(u8::try_from(month).ok()?).ok()?, u8::try_from(day).ok()?).ok()?;
    u64::try_from(date.midnight().assume_offset(offset).unix_timestamp()).ok().map(|s| s * 1000)
}

/// The window covering both days whole.
fn custom(from: &str, to: &str, offset: UtcOffset) -> Result<Range, &'static str> {
    let (Some(from), Some(to)) = (parse_day(from, offset), parse_day(to, offset)) else { return Err("Use dates like 2026-12-28.") };
    if to < from {
        return Err("The first date is after the second.");
    }
    Ok(Range::Custom(from, to + DAY_MS - 1))
}

fn day_text(ms: u64, offset: UtcOffset) -> String {
    let at = OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).unwrap_or(OffsetDateTime::UNIX_EPOCH).to_offset(offset);
    format!("{:04}-{:02}-{:02}", at.year(), u8::from(at.month()), at.day())
}

fn local_offset() -> UtcOffset {
    UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC)
}

pub struct CustomRangeForm {
    from: Entity<InputState>,
    to: Entity<InputState>,
    error: Option<SharedString>,
}

impl MonitorView {
    fn open_custom_range(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = self.range.window(req_core::app_paths::now_ms());
        let mut input = |ms: u64, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder("YYYY-MM-DD");
                state.set_value(day_text(ms, local_offset()), window, cx);
                state
            })
        };
        self.custom_form = Some(CustomRangeForm { from: input(from, cx), to: input(to, cx), error: None });
        cx.notify();
    }

    fn apply_custom_range(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.custom_form else { return };
        match custom(&form.from.read(cx).value(), &form.to.read(cx).value(), local_offset()) {
            Ok(range) => {
                self.custom_form = None;
                self.set_range(range, cx);
            }
            Err(error) => form.error = Some(error.into()),
        }
        cx.notify();
    }

    /// The "Custom" button with its popup.
    pub(super) fn render_custom_range(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let active = matches!(self.range, Range::Custom(..));
        let button = segment("range-custom", "Custom", active, cx).on_click(cx.listener(|this, _, window, cx| this.open_custom_range(window, cx)));
        let holder = div().relative().flex_none().child(button);
        let Some(form) = &self.custom_form else { return holder };
        let field = |label: &'static str, input: &Entity<InputState>| {
            h_flex().gap(space::MD).items_center().child(div().flex_none().w(px(34.)).text_color(tk.text_secondary).child(label)).child(div().flex_1().child(ui_text_field(Input::new(input), ButtonSize::Sm, cx)))
        };
        let popup = v_flex()
            .id("custom-range")
            .absolute()
            .top(px(28.))
            .right_0()
            .w(px(220.))
            .gap(space::SM)
            .p(space::LG)
            .occlude()
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg()
            .text_size(px(text_size::caption()))
            .child(field("From", &form.from))
            .child(field("To", &form.to))
            .children(form.error.clone().map(|e| div().text_color(tk.danger).child(e)))
            .child(h_flex().justify_end().child(ui_button("custom-apply", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx).child("Apply").on_click(cx.listener(|this, _, _, cx| this.apply_custom_range(cx)))))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.custom_form = None;
                cx.notify();
            }));
        holder.child(deferred(popup).with_priority(10))
    }
}

#[cfg(test)]
mod tests {
    use super::{DAY_MS, Range, custom, day_text};
    use time::UtcOffset;

    #[test]
    fn both_days_are_included_and_bad_dates_refused() {
        let utc = UtcOffset::UTC;
        let Ok(Range::Custom(from, to)) = custom("2026-12-01", "2026-12-28", utc) else { panic!() };
        assert_eq!(to - from, 28 * DAY_MS - 1);
        assert_eq!((day_text(from, utc).as_str(), day_text(to, utc).as_str()), ("2026-12-01", "2026-12-28"));
        for (a, b) in [("2026-12-02", "2026-12-01"), ("2026-13-01", "2026-12-01"), ("today", "2026-12-01")] {
            assert!(custom(a, b, utc).is_err(), "{a} {b}");
        }
    }
}
