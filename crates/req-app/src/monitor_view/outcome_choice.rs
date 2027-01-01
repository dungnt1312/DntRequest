//! The choices of the "outcome / status class" filter above the Monitor table.

/// The outcome / status class choice above the table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OutcomeChoice {
    Outcome(&'static str),
    StatusClass(u8),
}

impl OutcomeChoice {
    pub const ALL: [OutcomeChoice; 10] = [
        OutcomeChoice::Outcome("ok"),
        OutcomeChoice::Outcome("http_error"),
        OutcomeChoice::Outcome("network_error"),
        OutcomeChoice::Outcome("blocked"),
        OutcomeChoice::Outcome("denied"),
        OutcomeChoice::Outcome("cancelled"),
        OutcomeChoice::StatusClass(2),
        OutcomeChoice::StatusClass(3),
        OutcomeChoice::StatusClass(4),
        OutcomeChoice::StatusClass(5),
    ];

    pub fn label(self) -> String {
        match self {
            OutcomeChoice::Outcome("ok") => "OK".into(),
            OutcomeChoice::Outcome("http_error") => "HTTP error".into(),
            OutcomeChoice::Outcome("network_error") => "Network error".into(),
            OutcomeChoice::Outcome("blocked") => "Blocked".into(),
            OutcomeChoice::Outcome("denied") => "Denied".into(),
            OutcomeChoice::Outcome("cancelled") => "Cancelled".into(),
            OutcomeChoice::Outcome(other) => other.into(),
            OutcomeChoice::StatusClass(class) => format!("Status {class}xx"),
        }
    }
}
