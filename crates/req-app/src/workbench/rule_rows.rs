//! The rows of the Captures and Assertions sections as inputs: made from the saved rules, read back
//! into them, with an untouched row kept at the end to type into.

use super::Workbench;
use super::request_tab::RequestTab;
use super::variables::{SuggestRole, SuggestTarget};
use crate::ui::ui_context_menu::{MenuItem, open_menu};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::request_assertions::Assertion;
use req_core::request_captures::Capture;
use req_core::request_model::{RunCondition, RunRules};

/// What is typed is in the inputs, the rest in `rule`.
pub(crate) struct CaptureRow {
    pub rule: Capture,
    pub path: Entity<InputState>,
    pub regex: Entity<InputState>,
    pub into: Entity<InputState>,
    _subs: [Subscription; 3],
}

pub(crate) struct AssertionRow {
    pub rule: Assertion,
    pub path: Entity<InputState>,
    pub expected: Entity<InputState>,
    _subs: [Subscription; 2],
}

/// "Skip in runs" and "run only if", as inputs.
pub(crate) struct RunRulesInputs {
    pub skip: bool,
    pub variable: Entity<InputState>,
    pub equals: Entity<InputState>,
    _subs: [Subscription; 2],
}

fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}

impl CaptureRow {
    pub fn to_rule(&self, cx: &App) -> Capture {
        Capture { path: text(&self.path, cx), regex: text(&self.regex, cx), into: text(&self.into, cx), ..self.rule.clone() }
    }
}

impl AssertionRow {
    pub fn to_rule(&self, cx: &App) -> Assertion {
        Assertion { path: text(&self.path, cx), expected: text(&self.expected, cx), ..self.rule.clone() }
    }
}

impl RequestTab {
    /// Untouched rows are not part of the request.
    pub fn capture_rules(&self, cx: &App) -> Vec<Capture> {
        self.captures.iter().map(|row| row.to_rule(cx)).filter(|rule| *rule != Capture::default()).collect()
    }

    pub fn assertion_rules(&self, cx: &App) -> Vec<Assertion> {
        self.assertions.iter().map(|row| row.to_rule(cx)).filter(|rule| *rule != Assertion::default()).collect()
    }

    pub fn run_rules(&self, cx: &App) -> RunRules {
        let variable = text(&self.run.variable, cx).trim().to_string();
        let equals = Some(text(&self.run.equals, cx)).filter(|value| !value.is_empty());
        RunRules { skip: self.run.skip, only_if: (!variable.is_empty()).then_some(RunCondition { variable, equals }) }
    }
}

impl Workbench {
    fn rule_input(tab_id: u64, value: &str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>) -> (Entity<InputState>, Subscription) {
        let value = value.to_string();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder);
            state.set_value(value, window, cx);
            state
        });
        let sub = cx.subscribe_in(&input, window, move |this: &mut Self, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.on_tab_edited(tab_id, window, cx);
                this.suggest_for(SuggestTarget::Input(input.clone()), &SuggestRole::Variables, window, cx);
            }
            InputEvent::PressEnter { secondary: true, .. } => this.send_tab(tab_id, window, cx),
            InputEvent::Blur => this.close_suggestions(cx),
            _ => {}
        });
        (input, sub)
    }

    fn capture_row(tab_id: u64, rule: &Capture, window: &mut Window, cx: &mut Context<Self>) -> CaptureRow {
        let (path, path_sub) = Self::rule_input(tab_id, &rule.path, "JSONPath or name", window, cx);
        let (regex, regex_sub) = Self::rule_input(tab_id, &rule.regex, "Regex (optional)", window, cx);
        let (into, into_sub) = Self::rule_input(tab_id, &rule.into, "Variable name", window, cx);
        CaptureRow { rule: rule.clone(), path, regex, into, _subs: [path_sub, regex_sub, into_sub] }
    }

    fn assertion_row(tab_id: u64, rule: &Assertion, window: &mut Window, cx: &mut Context<Self>) -> AssertionRow {
        let (path, path_sub) = Self::rule_input(tab_id, &rule.path, "JSONPath or name", window, cx);
        let (expected, expected_sub) = Self::rule_input(tab_id, &rule.expected, "Expected value", window, cx);
        AssertionRow { rule: rule.clone(), path, expected, _subs: [path_sub, expected_sub] }
    }

    pub(super) fn capture_rows(tab_id: u64, rules: &[Capture], window: &mut Window, cx: &mut Context<Self>) -> Vec<CaptureRow> {
        rules.iter().map(|rule| Self::capture_row(tab_id, rule, window, cx)).collect()
    }

    pub(super) fn assertion_rows(tab_id: u64, rules: &[Assertion], window: &mut Window, cx: &mut Context<Self>) -> Vec<AssertionRow> {
        rules.iter().map(|rule| Self::assertion_row(tab_id, rule, window, cx)).collect()
    }

    pub(super) fn run_rules_inputs(tab_id: u64, rules: &RunRules, window: &mut Window, cx: &mut Context<Self>) -> RunRulesInputs {
        let condition = rules.only_if.clone().unwrap_or_default();
        let (variable, variable_sub) = Self::rule_input(tab_id, &condition.variable, "Always", window, cx);
        let (equals, equals_sub) = Self::rule_input(tab_id, &condition.equals.unwrap_or_default(), "Any value", window, cx);
        RunRulesInputs { skip: rules.skip, variable, equals, _subs: [variable_sub, equals_sub] }
    }

    pub(super) fn ensure_trailing_rules(tab: &mut RequestTab, window: &mut Window, cx: &mut Context<Self>) {
        if tab.captures.last().is_none_or(|row| row.to_rule(cx) != Capture::default()) {
            tab.captures.push(Self::capture_row(tab.id, &Capture::default(), window, cx));
        }
        if tab.assertions.last().is_none_or(|row| row.to_rule(cx) != Assertion::default()) {
            tab.assertions.push(Self::assertion_row(tab.id, &Assertion::default(), window, cx));
        }
    }

    /// Changes the rules of a tab as one undo step.
    pub(super) fn edit_rules(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>, edit: impl FnOnce(&mut RequestTab)) {
        self.push_undo(tab_id, cx);
        if let Some(tab) = self.tab_mut(tab_id) {
            edit(tab);
        }
        self.on_tab_edited(tab_id, window, cx);
    }

    /// A menu of choices at the pointer, each one an edit of the tab.
    pub(super) fn open_rule_menu<T: Copy + 'static>(
        &mut self,
        tab_id: u64,
        position: Point<Pixels>,
        choices: impl IntoIterator<Item = (T, &'static str)>,
        set: impl Fn(&mut RequestTab, T) + Clone + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let items = choices.into_iter().map(|(value, label)| {
            let set = set.clone();
            MenuItem::of(&this, label, move |this, window, cx| this.edit_rules(tab_id, window, cx, |tab| set(tab, value)))
        });
        open_menu(|this: &mut Self| &mut this.tab_menu, self, position, items.collect(), window, cx);
    }
}
