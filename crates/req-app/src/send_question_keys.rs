//! The keyboard while a question is open. Nothing reaches the views behind it, and "yes" takes two
//! deliberate steps: move to "Allow", then Enter.

use gpui_kit::Keystroke;

/// The buttons a question has beside "Deny" and "Allow".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Extras {
    /// "Show details"
    pub details: bool,
    /// "Allow for this session"
    pub session: bool,
}

/// What the keyboard is on, in the order of Tab. "Deny" for every new question.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Stop {
    /// "Show details", when there are any.
    Details,
    /// "Allow for this session", when it is offered. Farthest from "Deny" going forward: plain "Allow" comes first.
    AllowSession,
    #[default]
    Deny,
    Allow,
}

impl Stop {
    fn moved(self, forward: bool, extras: Extras) -> Stop {
        let all = [(Stop::Details, extras.details), (Stop::AllowSession, extras.session), (Stop::Deny, true), (Stop::Allow, true)];
        let stops: Vec<Stop> = all.into_iter().filter(|(_, there)| *there).map(|(stop, _)| stop).collect();
        let at = stops.iter().position(|stop| *stop == self).unwrap_or(0);
        stops[(at + if forward { 1 } else { stops.len() - 1 }) % stops.len()]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum KeyChoice {
    Allow,
    AllowSession,
    Deny,
    Move(Stop),
    ToggleDetails,
    /// The text, one step up (-1) or down (1).
    Scroll(i8),
    /// Swallowed.
    Nothing,
    /// Belongs to Windows (Alt+F4).
    PassOn,
}

/// What the key means once keys count (`send_question_key_guard`).
pub(crate) fn key_choice(stroke: &Keystroke, on: Stop, extras: Extras) -> KeyChoice {
    let modifiers = stroke.modifiers;
    let plain = !modifiers.modified();
    match stroke.key.as_str() {
        "f4" if modifiers.alt => KeyChoice::PassOn,
        "escape" => KeyChoice::Deny,
        "tab" if !(modifiers.control || modifiers.alt || modifiers.platform) => KeyChoice::Move(on.moved(!modifiers.shift, extras)),
        "right" if plain => KeyChoice::Move(on.moved(true, extras)),
        "left" if plain => KeyChoice::Move(on.moved(false, extras)),
        "up" if plain => KeyChoice::Scroll(-1),
        "down" if plain => KeyChoice::Scroll(1),
        "enter" | "space" if plain && on == Stop::Details => KeyChoice::ToggleDetails,
        "enter" if plain => match on {
            Stop::Allow => KeyChoice::Allow,
            Stop::AllowSession => KeyChoice::AllowSession,
            Stop::Deny | Stop::Details => KeyChoice::Deny,
        },
        _ => KeyChoice::Nothing,
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would pull in GPUI's own `test` attribute.
    use super::{Extras, KeyChoice, Stop, key_choice};
    use crate::app_commands::COMMANDS;
    use gpui_kit::Keystroke;

    const STOPS: [Stop; 4] = [Stop::Details, Stop::AllowSession, Stop::Deny, Stop::Allow];
    const ALL: Extras = Extras { details: true, session: true };

    fn choice(keys: &'static str, on: Stop) -> KeyChoice {
        key_choice(&Keystroke::parse(keys).unwrap(), on, ALL)
    }

    /// The stops one key goes through, starting at a new question.
    fn walk(keys: &'static str, details: bool) -> Vec<Stop> {
        let extras = Extras { details, session: false };
        let mut on = Stop::default();
        let mut seen = Vec::new();
        for _ in 0..4 {
            let KeyChoice::Move(next) = key_choice(&Keystroke::parse(keys).unwrap(), on, extras) else { panic!("{keys} does not move") };
            on = next;
            seen.push(on);
        }
        seen
    }

    #[test]
    fn only_plain_enter_on_allow_says_yes() {
        assert_eq!(choice("enter", Stop::Allow), KeyChoice::Allow);
        assert_eq!(choice("enter", Stop::Deny), KeyChoice::Deny);
        for keys in ["space", "ctrl-enter", "shift-enter", "alt-enter", "y", "a", "tab", "escape", "up", "down"] {
            assert_ne!(choice(keys, Stop::Allow), KeyChoice::Allow, "{keys}");
            assert!(STOPS.into_iter().all(|on| choice(keys, on) != KeyChoice::AllowSession), "{keys}");
        }
        for on in STOPS {
            assert_eq!(choice("escape", on), KeyChoice::Deny);
        }
    }

    #[test]
    fn tab_goes_through_details_deny_and_allow() {
        use Stop::{Allow, Deny, Details};
        assert_eq!(Stop::default(), Deny);
        for keys in ["tab", "right"] {
            assert_eq!(walk(keys, true), [Allow, Details, Deny, Allow], "{keys}");
            // "Allow secrets to go to ...?" and "Approve for the command line?" have no details.
            assert_eq!(walk(keys, false), [Allow, Deny, Allow, Deny], "{keys}");
        }
        for keys in ["shift-tab", "left"] {
            assert_eq!(walk(keys, true), [Details, Allow, Deny, Details], "{keys}");
            assert_eq!(walk(keys, false), [Allow, Deny, Allow, Deny], "{keys}");
        }
    }

    #[test]
    fn the_session_is_reached_only_when_it_is_offered() {
        let next = |on: Stop, forward, details, session| on.moved(forward, Extras { details, session });
        assert_eq!(choice("enter", Stop::AllowSession), KeyChoice::AllowSession);
        assert_eq!([next(Stop::Deny, true, true, true), next(Stop::Allow, true, true, true), next(Stop::Details, true, true, true), next(Stop::AllowSession, true, true, true)], [Stop::Allow, Stop::Details, Stop::AllowSession, Stop::Deny]);
        assert_eq!([next(Stop::Allow, true, false, true), next(Stop::Deny, false, false, true), next(Stop::Deny, false, false, false)], [Stop::AllowSession, Stop::AllowSession, Stop::Allow]);
    }

    #[test]
    fn enter_and_space_on_details_answer_nothing() {
        for keys in ["enter", "space"] {
            assert_eq!(choice(keys, Stop::Details), KeyChoice::ToggleDetails, "{keys}");
        }
        assert_eq!((choice("up", Stop::Deny), choice("down", Stop::Details)), (KeyChoice::Scroll(-1), KeyChoice::Scroll(1)));
    }

    #[test]
    fn no_shortcut_of_the_app_gets_past_the_question() {
        for command in COMMANDS {
            for keys in command.default_keys {
                assert!(STOPS.into_iter().all(|on| !matches!(choice(keys, on), KeyChoice::Allow | KeyChoice::AllowSession | KeyChoice::PassOn)), "{keys}");
            }
        }
    }
}
