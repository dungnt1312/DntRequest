//! The Captures and Assertions sections of a request, and its "In collection runs" settings.

use crate::ui::ui_setting_row::{ui_setting_group, ui_setting_row};
use crate::ui::ui_text_field::ui_text_field;
use super::Workbench;
use super::request_tab::RequestTab;
use super::rule_rows::{AssertionRow, CaptureRow};
use super::wrapped_row::{HALF, WHOLE, wrapped_row};
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, button_icon, ui_button, ui_icon_button};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::request_assertions::{AssertionOperator, AssertionSubject};
use req_core::request_captures::{CaptureScope, CaptureSource};

const CHECK_W: f32 = 20.;
const CHOICE_W: f32 = 128.;
const OPERATOR_W: f32 = 148.;
const TOOL_W: f32 = control::MD;
/// "variable equals value".
const CONDITION_W: f32 = 400.;
/// Below these widths of the panel a rule takes several lines.
pub(super) const CAPTURE_LINE_W: f32 = 760.;
const ASSERTION_LINE_W: f32 = 600.;

/// Behind a capture that waits for a yes.
const WAITS_TINT: f32 = 0.07;

const SOURCES: [(CaptureSource, &str); 4] = [(CaptureSource::Body, "Body"), (CaptureSource::Header, "Header"), (CaptureSource::Cookie, "Cookie"), (CaptureSource::Status, "Status")];
const SCOPES: [(CaptureScope, &str); 2] = [(CaptureScope::Environment, "Environment"), (CaptureScope::Run, "This run only")];
const SUBJECTS: [(AssertionSubject, &str); 5] =
    [(AssertionSubject::Status, "Status"), (AssertionSubject::Header, "Header"), (AssertionSubject::Body, "Body"), (AssertionSubject::Time, "Time (ms)"), (AssertionSubject::Size, "Size (bytes)")];
const OPERATORS: [AssertionOperator; 8] = [
    AssertionOperator::Equals,
    AssertionOperator::NotEquals,
    AssertionOperator::Contains,
    AssertionOperator::Matches,
    AssertionOperator::LessThan,
    AssertionOperator::GreaterThan,
    AssertionOperator::Exists,
    AssertionOperator::IsType,
];

fn label_of<T: PartialEq + Copy>(all: &[(T, &'static str)], value: T) -> &'static str {
    all.iter().find(|(v, _)| *v == value).map_or("", |(_, label)| label)
}

/// `width`: `None` = all there is.
fn dropdown(id: String, label: impl Into<SharedString>, width: Option<f32>, cx: &App) -> Stateful<Div> {
    ui_button(SharedString::from(id), ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
        .map(|button| match width {
            Some(width) => button.flex_none().w(px(width)),
            None => button.w_full(),
        })
        .justify_between()
        .child(div().min_w_0().truncate().child(label.into()))
        .child(button_icon("chevron-down", icon::SM))
}

pub(crate) fn capture_source_label(source: CaptureSource) -> &'static str {
    SOURCES.iter().find(|(known, _)| *known == source).map_or("", |(_, label)| label)
}

/// Column titles; `None` = takes the rest.
fn head(columns: &[(&'static str, Option<f32>)], cx: &App) -> Div {
    let tk = tokens(cx);
    let cells = columns.iter().map(|(text, width)| match width {
        Some(width) => div().flex_none().w(px(*width)).truncate().child(*text),
        None => div().flex_1().min_w_0().px(space::MD).truncate().child(*text),
    });
    h_flex().gap(space::SM).pb(space::XS).border_b_1().border_color(tk.border).text_size(px(text_size::micro())).font_weight(FontWeight::SEMIBOLD).text_color(tk.text_tertiary).children(cells)
}

impl Workbench {
    fn rule_cell(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        div().flex_1().min_w_0().child(ui_text_field(self.var_input(input, cx), ButtonSize::Md, cx))
    }

    /// Checkbox, the row's fields and "remove"; the untouched last row has only fields. `fields`: with their least width
    /// when they `wrap`.
    #[allow(clippy::too_many_arguments)]
    fn rule_line(&self, tab_id: u64, kind: &'static str, index: usize, enabled: bool, blank: bool, wrap: bool, fields: Vec<(f32, AnyElement)>, problem: Option<String>, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let name = |what: &str| SharedString::from(format!("{kind}-{what}-{tab_id}-{index}"));
        let captures = kind == "capture";
        let check = Checkbox::new(name("on")).checked(enabled).on_click(cx.listener(move |this, on: &bool, window, cx| {
            let on = *on;
            this.edit_rules(tab_id, window, cx, |tab| match captures {
                true => tab.captures.get_mut(index).into_iter().for_each(|row| row.rule.enabled = on),
                false => tab.assertions.get_mut(index).into_iter().for_each(|row| row.rule.enabled = on),
            })
        }));
        let remove = ui_icon_button(name("remove"), "close", IconButtonVariant::Ghost, ButtonSize::Md, false, false, cx).on_click(cx.listener(move |this, _, window, cx| {
            this.edit_rules(tab_id, window, cx, |tab| {
                if captures && index < tab.captures.len() {
                    tab.captures.remove(index);
                } else if !captures && index < tab.assertions.len() {
                    tab.assertions.remove(index);
                }
            })
        }));
        let (check, remove) = ((!blank).then(|| check.into_any_element()), (!blank).then(|| remove.into_any_element()));
        let row = if wrap {
            wrapped_row(check, fields, remove, cx)
        } else {
            h_flex()
                .gap(space::SM)
                .items_center()
                .child(div().flex_none().w(px(CHECK_W)).children(check))
                .children(fields.into_iter().map(|(_, field)| field))
                .child(div().flex_none().w(px(TOOL_W)).children(remove))
        };
        v_flex().child(row).children(problem.map(|text| div().pl(space::SM + px(CHECK_W)).py(space::XXS).text_size(px(text_size::caption())).text_color(tk.danger).child(text)))
    }

    fn render_capture(&self, tab_id: u64, index: usize, row: &CaptureRow, blank: bool, wrap: bool, cx: &mut Context<Self>) -> Div {
        let rule = row.to_rule(cx);
        let source = dropdown(format!("capture-from-{tab_id}-{index}"), label_of(&SOURCES, rule.from), (!wrap).then_some(CHOICE_W), cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            this.open_rule_menu(tab_id, event.position(), SOURCES, move |tab, value| tab.captures.get_mut(index).into_iter().for_each(|row| row.rule.from = value), window, cx)
        }));
        let kept = label_of(&SCOPES, rule.scope);
        let kept = if wrap { format!("Kept in: {kept}") } else { kept.to_string() };
        let scope = dropdown(format!("capture-scope-{tab_id}-{index}"), kept, (!wrap).then_some(CHOICE_W), cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            this.open_rule_menu(tab_id, event.position(), SCOPES, move |tab, value| tab.captures.get_mut(index).into_iter().for_each(|row| row.rule.scope = value), window, cx)
        }));
        let mut fields = vec![(HALF, source.into_any_element())];
        if rule.from != CaptureSource::Status {
            fields.push((HALF, self.rule_cell(&row.path, cx).into_any_element()));
        } else if !wrap {
            fields.push((HALF, div().flex_1().into_any_element()));
        }
        fields.extend([(HALF, self.rule_cell(&row.regex, cx).into_any_element()), (HALF, self.rule_cell(&row.into, cx).into_any_element()), (WHOLE, scope.into_any_element())]);
        let problem = (!blank && rule.enabled).then(|| rule.validate().err()).flatten().map(|err| format!("{err:#}"));
        let waits = self.tab(tab_id).is_some_and(|tab| tab.holds_back(&rule));
        self.rule_line(tab_id, "capture", index, rule.enabled, blank, wrap, fields, problem, cx).when(waits, |line| line.rounded(px(radius::MD)).bg(tokens(cx).warning.opacity(WAITS_TINT)))
    }

    fn render_assertion(&self, tab_id: u64, index: usize, row: &AssertionRow, blank: bool, wrap: bool, cx: &mut Context<Self>) -> Div {
        let rule = row.to_rule(cx);
        let subject = dropdown(format!("assert-subject-{tab_id}-{index}"), label_of(&SUBJECTS, rule.subject), (!wrap).then_some(CHOICE_W), cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            this.open_rule_menu(tab_id, event.position(), SUBJECTS, move |tab, value| tab.assertions.get_mut(index).into_iter().for_each(|row| row.rule.subject = value), window, cx)
        }));
        let operator = dropdown(format!("assert-operator-{tab_id}-{index}"), rule.operator.label(), (!wrap).then_some(OPERATOR_W), cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            let choices = OPERATORS.map(|operator| (operator, operator.label()));
            this.open_rule_menu(tab_id, event.position(), choices, move |tab, value| tab.assertions.get_mut(index).into_iter().for_each(|row| row.rule.operator = value), window, cx)
        }));
        let named = matches!(rule.subject, AssertionSubject::Header | AssertionSubject::Body);
        let path = if named { self.rule_cell(&row.path, cx) } else { div().flex_1() };
        let expected = if rule.operator == AssertionOperator::Exists { div().flex_1() } else { self.rule_cell(&row.expected, cx) };
        // Two and two: the empty places stay, so that conditions are below each other.
        let fields = [subject.into_any_element(), path.into_any_element(), operator.into_any_element(), expected.into_any_element()].map(|field| (HALF, field)).into();
        let problem = (!blank && rule.enabled).then(|| rule.validate().err()).flatten().map(|err| format!("{err:#}"));
        self.rule_line(tab_id, "assertion", index, rule.enabled, blank, wrap, fields, problem, cx)
    }

    pub(super) fn render_captures_section(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let (last, wrap) = (tab.captures.len().saturating_sub(1), self.pane_widths().0 < CAPTURE_LINE_W);
        let columns = [("✓", Some(CHECK_W)), ("FROM", Some(CHOICE_W)), ("JSONPATH / NAME", None), ("REGEX", None), ("SAVE AS", None), ("KEPT IN", Some(CHOICE_W)), ("", Some(TOOL_W))];
        let rows: Vec<Div> = tab.captures.iter().enumerate().map(|(index, row)| self.render_capture(tab.id, index, row, index == last, wrap, cx)).collect();
        let note = "Takes values from the answer for later requests. They are kept as secrets: stored encrypted, and shown to nobody but you. The regex takes its first group.";
        v_flex().gap(space::XS).children(self.render_waiting_captures(tab, cx)).children((!wrap).then(|| head(&columns, cx))).children(rows).child(self.rules_note(note, cx))
    }

    pub(super) fn render_assertions_section(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let (last, wrap) = (tab.assertions.len().saturating_sub(1), self.pane_widths().0 < ASSERTION_LINE_W);
        let columns = [("✓", Some(CHECK_W)), ("CHECK", Some(CHOICE_W)), ("JSONPATH / NAME", None), ("CONDITION", Some(OPERATOR_W)), ("EXPECTED", None), ("", Some(TOOL_W))];
        let rows: Vec<Div> = tab.assertions.iter().enumerate().map(|(index, row)| self.render_assertion(tab.id, index, row, index == last, wrap, cx)).collect();
        v_flex().gap(space::XS).children((!wrap).then(|| head(&columns, cx))).children(rows).child(self.rules_note("Checked after every send. The results are in the Tests tab of the response, in the log and in the reports of runs.", cx))
    }

    fn rules_note(&self, text: &'static str, cx: &App) -> Div {
        div().pt(space::XS).text_size(px(text_size::caption())).text_color(tokens(cx).text_tertiary).child(text)
    }

    /// The part of the Settings section about collection runs.
    pub(super) fn render_run_rules(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let id = tab.id;
        let skip = Switch::new("setting-run-skip").checked(tab.run.skip).on_click(cx.listener(move |this, on: &bool, window, cx| {
            let on = *on;
            this.edit_rules(id, window, cx, |tab| tab.run.skip = on)
        }));
        let equals = div().flex_none().text_color(tokens(cx).text_secondary).child("equals");
        let condition = h_flex().w(px(CONDITION_W)).max_w_full().gap(space::MD).items_center().child(self.rule_cell(&tab.run.variable, cx)).child(equals).child(self.rule_cell(&tab.run.equals, cx));
        let rows = [ui_setting_row("Skip this request", None, skip, cx), ui_setting_row("Send only if", None, condition, cx)];
        ui_setting_group(Some("Collection runs"), rows.map(IntoElement::into_any_element).into(), cx)
    }
}
