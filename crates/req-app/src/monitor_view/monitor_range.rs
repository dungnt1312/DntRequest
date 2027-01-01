//! The time range of the Monitor view: the presets and the chosen dates, and how each is cut
//! into chart bars.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Range {
    Hour,
    #[default]
    Day,
    Week,
    /// First and last millisecond of the chosen dates.
    Custom(u64, u64),
}

impl Range {
    pub const ALL: [Range; 3] = [Range::Hour, Range::Day, Range::Week];

    pub fn key(self) -> &'static str {
        match self {
            Range::Hour => "1h",
            Range::Day => "24h",
            Range::Week => "7d",
            Range::Custom(..) => "custom",
        }
    }

    /// What the UI prefs keep.
    pub fn saved(self) -> String {
        match self {
            Range::Custom(from, to) => format!("custom:{from}:{to}"),
            preset => preset.key().to_string(),
        }
    }

    pub fn from_key(key: Option<&str>) -> Range {
        if let Some((from, to)) = key.and_then(|k| k.strip_prefix("custom:")?.split_once(':'))
            && let (Ok(from), Ok(to)) = (from.parse::<u64>(), to.parse::<u64>())
            && from <= to
        {
            return Range::Custom(from, to);
        }
        Range::ALL.into_iter().find(|r| Some(r.key()) == key).unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Range::Hour => "1 h",
            Range::Day => "24 h",
            Range::Week => "7 d",
            Range::Custom(..) => "custom",
        }
    }

    pub fn period(self) -> String {
        match self {
            Range::Custom(..) => "in the chosen dates".to_string(),
            preset => format!("in the last {}", preset.label()),
        }
    }

    /// The first and last millisecond counted.
    pub fn window(self, now: u64) -> (u64, u64) {
        match self {
            Range::Custom(from, to) => (from, to),
            preset => (preset.from_ms(now), now),
        }
    }

    /// Width of one chart bar and how many there are.
    pub fn bars(self) -> (u64, u64) {
        match self {
            Range::Hour => (5 * 60_000, 12),
            Range::Day => (3_600_000, 24),
            Range::Week => (6 * 3_600_000, 28),
            Range::Custom(from, to) => {
                const HOUR: u64 = 3_600_000;
                let span = to.saturating_sub(from) + 1;
                // Hours up to two days, quarter days up to two weeks, then whole days (at most about 60 bars).
                let width = match span.div_ceil(24 * HOUR) {
                    0..=2 => HOUR,
                    3..=14 => 6 * HOUR,
                    days => days.div_ceil(60) * 24 * HOUR,
                };
                (width, span.div_ceil(width))
            }
        }
    }

    pub fn chart_title(self) -> &'static str {
        match self {
            Range::Hour => "Requests per 5 minutes",
            Range::Day => "Requests per hour",
            Range::Week => "Requests per 6 hours",
            Range::Custom(..) => match self.bars().0 {
                3_600_000 => "Requests per hour",
                21_600_000 => "Requests per 6 hours",
                86_400_000 => "Requests per day",
                _ => "Requests over time",
            },
        }
    }

    pub fn latency_title(self) -> &'static str {
        match self.bars().0 {
            300_000 => "Latency per 5 minutes (ms)",
            3_600_000 => "Latency per hour (ms)",
            21_600_000 => "Latency per 6 hours (ms)",
            86_400_000 => "Latency per day (ms)",
            _ => "Latency over time (ms)",
        }
    }

    /// Start of the first bar, so that tiles, chart and table count the same requests.
    pub fn from_ms(self, now: u64) -> u64 {
        if let Range::Custom(from, _) = self {
            return from;
        }
        let (width, count) = self.bars();
        (now / width).saturating_sub(count - 1) * width
    }
}
