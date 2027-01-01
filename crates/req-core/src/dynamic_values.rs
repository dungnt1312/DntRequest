//! Values made up at send time: `{{$timestamp}}`, `{{$isoTimestamp}}`, `{{$uuid}}`, `{{$guid}}`, `{{$randomInt}}`,
//! `{{$randomString}}`. They join the variables of one send, so a name used twice in a request has
//! one value, and the log shows exactly what was sent.

use crate::app_paths::now_ms;
use crate::environment_store::{EnvVar, Environment};
use anyhow::{Result, anyhow};

/// Name (without braces) and what it gives, for the autocomplete list.
pub const DYNAMIC_VALUES: [(&str, &str); 6] = [
    ("$timestamp", "Unix time in seconds"),
    ("$isoTimestamp", "UTC time, 2026-01-31T12:00:00.000Z"),
    ("$uuid", "random UUID (version 4)"),
    ("$guid", "random UUID (version 4), Postman's name for it"),
    ("$randomInt", "whole number from 0 to 999"),
    ("$randomString", "16 random letters and digits"),
];

const STRING_LENGTH: usize = 16;

pub fn is_dynamic(name: &str) -> bool {
    DYNAMIC_VALUES.iter().any(|(known, _)| *known == name)
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil_date(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day_of_year - (153 * month_index + 2) / 5 + 1)
}

/// `2026-01-31T12:00:00.000Z`.
pub fn iso_timestamp(at_ms: u64) -> String {
    let (seconds, ms) = (at_ms / 1000, at_ms % 1000);
    let (year, month, day) = civil_date((seconds / 86_400) as i64);
    let of_day = seconds % 86_400;
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z", of_day / 3600, of_day / 60 % 60, of_day % 60)
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::getrandom(&mut bytes).map_err(|e| anyhow!("cannot make a random value: {e}"))?;
    Ok(bytes)
}

pub(crate) fn uuid() -> Result<String> {
    let mut bytes = random::<16>()?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

/// Adds this send's values to the variables a request sees; they win over a variable of that name.
pub(crate) fn add_dynamic_values(scope: &mut Environment) -> Result<()> {
    const LETTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let now = now_ms();
    let text: String = random::<STRING_LENGTH>()?.iter().map(|b| char::from(LETTERS[usize::from(*b) % LETTERS.len()])).collect();
    let number = u64::from_le_bytes(random::<8>()?) % 1000;
    for (name, value) in [("$timestamp", (now / 1000).to_string()), ("$isoTimestamp", iso_timestamp(now)), ("$uuid", uuid()?), ("$guid", uuid()?), ("$randomInt", number.to_string()), ("$randomString", text)] {
        scope.variables.retain(|v| v.key.trim() != name);
        scope.variables.push(EnvVar { secret: false, ..EnvVar::new(name, value) });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_time_matches_known_dates() {
        for (ms, text) in [(0, "1970-01-01T00:00:00.000Z"), (951_782_400_123, "2000-02-29T00:00:00.123Z"), (1_798_416_000_000, "2026-12-28T00:00:00.000Z"), (1_735_689_599_999, "2024-12-31T23:59:59.999Z")] {
            assert_eq!(iso_timestamp(ms), text);
        }
    }

    #[test]
    fn every_listed_value_is_filled_and_random_ones_differ() {
        let make = || {
            let mut scope = Environment::default();
            add_dynamic_values(&mut scope).unwrap();
            scope.vars()
        };
        let (a, b) = (make(), make());
        assert!(DYNAMIC_VALUES.iter().all(|(name, _)| a.contains_key(*name)) && a.len() == DYNAMIC_VALUES.len());
        assert!(a["$uuid"] != b["$uuid"] && a["$randomString"] != b["$randomString"]);
        assert_eq!((a["$uuid"].len(), &a["$uuid"][14..15]), (36, "4"));
        assert!(a["$randomInt"].parse::<u32>().unwrap() < 1000);
    }

    #[test]
    fn postmans_guid_is_a_uuid_too() {
        let mut scope = Environment::default();
        add_dynamic_values(&mut scope).unwrap();
        let guid = scope.vars().get("$guid").cloned().unwrap_or_default();
        assert_eq!((guid.len(), guid.get(14..15)), (36, Some("4")), "{guid}");
        assert!(is_dynamic("$guid"));
    }
}
