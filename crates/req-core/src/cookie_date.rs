//! The `Expires` date of a cookie, read as loosely as RFC 6265 asks for (servers write it in
//! several ways).

/// Days from 1970-01-01 of a Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Milliseconds since 1970; a date before that is 0 (long expired). `None` when it is no date.
pub(crate) fn parse_cookie_date(text: &str) -> Option<u64> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == ':')).filter(|w| !w.is_empty()) {
        if time.is_none() && word.contains(':') {
            let parts: Vec<i64> = word.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
            let [h, m, s] = parts[..] else { return None };
            time = Some((h, m, s));
        } else if day.is_none() && word.len() <= 2 && word.parse::<i64>().is_ok() {
            day = word.parse().ok();
        } else if month.is_none() && let Some(at) = word.get(..3).and_then(|w| MONTHS.iter().position(|m| w.eq_ignore_ascii_case(m))) {
            month = Some(at as i64 + 1);
        } else if year.is_none() && matches!(word.len(), 2 | 4) {
            year = word.parse::<i64>().ok().map(|y| match y {
                0..=69 => y + 2000,
                70..=99 => y + 1900,
                y => y,
            });
        }
    }
    let ((h, m, s), day, month, year) = (time?, day?, month?, year?);
    let valid = (0..24).contains(&h) && (0..60).contains(&m) && (0..61).contains(&s) && (1..=31).contains(&day) && year >= 1601;
    let seconds = valid.then(|| days_from_civil(year, month, day) * 86_400 + h * 3600 + m * 60 + s)?;
    Some(u64::try_from(seconds).unwrap_or(0).saturating_mul(1000))
}

#[cfg(test)]
mod tests {
    use super::parse_cookie_date;

    #[test]
    fn dates_in_the_usual_spellings() {
        for text in ["Wed, 21 Oct 2026 07:28:00 GMT", "Wed, 21-Oct-2026 07:28:00 GMT", "Wed, 21-Oct-26 07:28:00 GMT", "Wed Oct 21 07:28:00 2026"] {
            assert_eq!(parse_cookie_date(text), Some(1_792_567_680_000), "{text}");
        }
        assert_eq!(parse_cookie_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_cookie_date("Mon, 01 Jan 1900 00:00:00 GMT"), Some(0));
        assert_eq!(parse_cookie_date("Thu, 29 Feb 2024 00:00:00 GMT"), Some(1_709_164_800_000));
        for bad in ["", "tomorrow", "Wed, 21 Oct 2026", "Wed, 21 Oct 2026 99:00:00 GMT"] {
            assert_eq!(parse_cookie_date(bad), None, "{bad}");
        }
    }
}
