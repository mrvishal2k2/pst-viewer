use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// Calendar recurrence rule consumed by the frontend.
///
/// Weekday numbers match JavaScript `Date.getDay()`: Sunday is 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recurrence {
    pub kind: String,      // daily | weekdays | weekly | yearly
    pub interval: u32,     // default 1
    pub weekdays: Vec<u8>, // JS Sunday=0 .. Saturday=6
    pub month: Option<u32>,
    pub day: Option<u32>,
    pub effective: Option<String>, // YYYY-MM-DD or null
    pub until: Option<String>,
    pub text: String,
}

const WEEKDAYS: &[(&str, u8)] = &[
    ("sunday", 0),
    ("monday", 1),
    ("tuesday", 2),
    ("wednesday", 3),
    ("thursday", 4),
    ("friday", 5),
    ("saturday", 6),
];

const MONTHS: &[(&str, u32)] = &[
    ("january", 1),
    ("february", 2),
    ("march", 3),
    ("april", 4),
    ("may", 5),
    ("june", 6),
    ("july", 7),
    ("august", 8),
    ("september", 9),
    ("october", 10),
    ("november", 11),
    ("december", 12),
];

struct Patterns {
    weekday: Regex,
    yearly: Regex,
    interval: Regex,
    effective: Regex,
    until: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let weekdays = WEEKDAYS
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join("|");
        let months = MONTHS
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join("|");
        let date_pattern = |marker: &str| {
            format!(
                r"(?i){}\s*([0-9]{{1,2}})(?:/|-)([0-9]{{1,2}})(?:/|-)([0-9]{{4}})",
                marker
            )
        };
        Patterns {
            weekday: Regex::new(&format!(r"(?i)\b({})\b", weekdays)).expect("weekday pattern"),
            yearly: Regex::new(&format!(r"(?i)\bevery\s+({})\s+([0-9]{{1,2}})\b", months))
                .expect("yearly pattern"),
            interval: Regex::new(r"(?i)\bevery\s+([0-9]+)\s+(day|week|month|year)s?\b")
                .expect("interval pattern"),
            effective: Regex::new(&date_pattern("effective")).expect("effective date pattern"),
            until: Regex::new(&date_pattern("until")).expect("until date pattern"),
        }
    })
}

fn weekday_number(name: &str) -> Option<u8> {
    WEEKDAYS
        .iter()
        .find(|(weekday, _)| name.eq_ignore_ascii_case(weekday))
        .map(|(_, number)| *number)
}

fn month_number(name: &str) -> Option<u32> {
    MONTHS
        .iter()
        .find(|(month, _)| name.eq_ignore_ascii_case(month))
        .map(|(_, number)| *number)
}

/// `dashed_is_day_first` matches Python: a dashed date is day/month/year, while a
/// slash date is month/day/year unless the first number cannot be a month.
fn parse_date(text: &str, re: &Regex, dashed_is_day_first: bool) -> Option<NaiveDate> {
    let matched = re.captures(text)?;
    let full = matched.get(0)?.as_str();
    let first: u32 = matched[1].parse().ok()?;
    let second: u32 = matched[2].parse().ok()?;
    let year: i32 = matched[3].parse().ok()?;
    let (month, day) = if first > 12 || (dashed_is_day_first && full.contains('-')) {
        (second, first)
    } else {
        (first, second)
    };
    if !(1..=9999).contains(&year) {
        return None;
    }
    NaiveDate::from_ymd_opt(year, month, day)
}

fn iso(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

fn effective(text: &str) -> Option<String> {
    let parsed = parse_date(text, &patterns().effective, true)?;
    if parsed.year() >= 1900 {
        Some(iso(parsed))
    } else {
        None
    }
}

fn until(text: &str) -> Option<String> {
    parse_date(text, &patterns().until, true).map(iso)
}

/// Turn Outlook's recurrence description into a calendar-friendly rule.
///
/// Returns `None` when the text is empty or not one of the supported shapes, so
/// the UI can fall back to showing the raw description.
pub fn parse(text: &str) -> Option<Recurrence> {
    if text.is_empty() {
        return None;
    }
    let lowered = crate::casefold(text);
    if !lowered.contains("every") {
        return None;
    }

    let patterns = patterns();
    let interval_match = patterns.interval.captures(text);
    let interval_unit_day = match interval_match.as_ref() {
        Some(caps) => caps[2].eq_ignore_ascii_case("day"),
        None => false,
    };

    let mut rule = Recurrence {
        kind: String::new(),
        interval: 1,
        weekdays: Vec::new(),
        month: None,
        day: None,
        effective: None,
        until: None,
        text: text.trim().to_string(),
    };

    if let Some(yearly) = patterns.yearly.captures(text) {
        if let Some(month) = month_number(&yearly[1]) {
            rule.kind = "yearly".to_string();
            rule.month = Some(month);
            rule.day = yearly[2].parse().ok();
        }
    } else if lowered.contains("every weekday") {
        rule.kind = "weekdays".to_string();
        rule.weekdays = vec![1, 2, 3, 4, 5];
    } else if lowered.contains("every day") || interval_unit_day {
        rule.kind = "daily".to_string();
    } else {
        let mut days = BTreeSet::new();
        for capture in patterns.weekday.captures_iter(text) {
            if let Some(day) = weekday_number(&capture[1]) {
                days.insert(day);
            }
        }
        if !days.is_empty() {
            rule.kind = "weekly".to_string();
            rule.weekdays = days.into_iter().collect();
        }
    }

    if rule.kind.is_empty() {
        return None;
    }

    if let Some(caps) = interval_match {
        rule.interval = match caps[1].parse::<u32>() {
            Ok(n) => n.max(1),
            Err(_) => u32::MAX,
        };
    }

    rule.effective = effective(text);
    rule.until = until(text);
    Some(rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_recurrence_weekly_weekday_list() {
        let text = "every Tuesday, Wednesday, and Thursday from 14:30 to 15:00";
        let parsed = parse(text).unwrap();
        assert_eq!(parsed.kind, "weekly");
        assert_eq!(parsed.weekdays, vec![2, 3, 4]);
        assert_eq!(parsed.interval, 1);
        assert_eq!(parsed.month, None);
        assert_eq!(parsed.day, None);
        assert_eq!(parsed.effective, None);
        assert_eq!(parsed.until, None);
        assert_eq!(parsed.text, text);

        let json = serde_json::to_value(&parsed).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "kind": "weekly",
                "interval": 1,
                "weekdays": [2, 3, 4],
                "month": null,
                "day": null,
                "effective": null,
                "until": null,
                "text": text
            })
        );
        let round_trip: Recurrence = serde_json::from_value(json).unwrap();
        assert_eq!(round_trip, parsed);
    }

    #[test]
    fn test_parse_recurrence_weekdays_with_effective_and_until() {
        let text =
            "Occurs every weekday from 4:15 PM to 4:45 PM effective 11/15/2024 until 12/20/2024.";
        let parsed = parse(text).unwrap();
        assert_eq!(parsed.kind, "weekdays");
        assert_eq!(parsed.weekdays, vec![1, 2, 3, 4, 5]);
        assert_eq!(parsed.effective.as_deref(), Some("2024-11-15"));
        assert_eq!(parsed.until.as_deref(), Some("2024-12-20"));
        assert_eq!(parsed.interval, 1);
        assert_eq!(parsed.text, text);
    }

    #[test]
    fn test_parse_recurrence_daily_and_yearly() {
        let daily = parse("every day from 14:00 to 15:00").unwrap();
        assert_eq!(daily.kind, "daily");
        assert!(daily.weekdays.is_empty());

        let yearly =
            parse("Occurs every December 22 effective 22-12-1601. (UTC+05:30) Chennai").unwrap();
        assert_eq!(yearly.kind, "yearly");
        assert_eq!(yearly.month, Some(12));
        assert_eq!(yearly.day, Some(22));
        assert_eq!(yearly.effective, None);
        assert!(yearly.weekdays.is_empty());
    }

    #[test]
    fn test_parse_recurrence_keeps_interval() {
        let weekly = parse("Occurs every 2 weeks on Monday from 09:00 to 09:30").unwrap();
        assert_eq!(weekly.kind, "weekly");
        assert_eq!(weekly.interval, 2);
        assert_eq!(weekly.weekdays, vec![1]);

        let daily = parse("every 3 days from 10:00 to 11:00").unwrap();
        assert_eq!(daily.kind, "daily");
        assert_eq!(daily.interval, 3);

        let months = parse("every 2 months on Monday").unwrap();
        assert_eq!(months.kind, "weekly");
        assert_eq!(months.interval, 2);
        assert_eq!(months.weekdays, vec![1]);

        let zero = parse("every 0 days").unwrap();
        assert_eq!(zero.kind, "daily");
        assert_eq!(zero.interval, 1);
    }

    #[test]
    fn test_parse_recurrence_rejects_unrelated_text() {
        assert_eq!(parse("Project kickoff meeting"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("Occurs every 2 weeks from 09:00 to 09:30"), None);
    }

    #[test]
    fn test_parse_recurrence_date_order_and_year_floor() {
        let dashed = parse("every day effective 5-6-2024 until 15/01/2024").unwrap();
        assert_eq!(dashed.effective.as_deref(), Some("2024-06-05"));
        assert_eq!(dashed.until.as_deref(), Some("2024-01-15"));

        let invalid_dashed_until = parse("every day until 12-20-2024").unwrap();
        assert_eq!(invalid_dashed_until.until, None);

        let kept = parse("every day effective 01-01-1900").unwrap();
        assert_eq!(kept.effective.as_deref(), Some("1900-01-01"));

        let dropped = parse("every day effective 01-01-1899").unwrap();
        assert_eq!(dropped.effective, None);

        let slash = parse("every day effective 12/22/2024").unwrap();
        assert_eq!(slash.effective.as_deref(), Some("2024-12-22"));

        assert_eq!(parse("  every day  ").unwrap().text, "every day");
    }
}
