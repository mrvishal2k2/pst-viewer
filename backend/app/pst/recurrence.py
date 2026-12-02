from __future__ import annotations

import re
from datetime import date
from typing import Any

MONTHS = {
    "january": 1,
    "february": 2,
    "march": 3,
    "april": 4,
    "may": 5,
    "june": 6,
    "july": 7,
    "august": 8,
    "september": 9,
    "october": 10,
    "november": 11,
    "december": 12,
}

# JavaScript weekday numbering (Sunday = 0) so the calendar can use getDay() directly.
WEEKDAYS = {
    "sunday": 0,
    "monday": 1,
    "tuesday": 2,
    "wednesday": 3,
    "thursday": 4,
    "friday": 5,
    "saturday": 6,
}

DATE = re.compile(r"(\d{1,2})[/-](\d{1,2})[/-](\d{4})")
WEEKDAY_WORD = re.compile(r"\b(" + "|".join(WEEKDAYS) + r")\b", re.IGNORECASE)
YEARLY = re.compile(r"\bevery\s+(" + "|".join(MONTHS) + r")\s+(\d{1,2})\b", re.IGNORECASE)
INTERVAL = re.compile(r"\bevery\s+(\d+)\s+(day|week|month|year)s?\b", re.IGNORECASE)


def _parse_date(
    text: str, marker: str, *, dashed_is_day_first: bool
) -> date | None:
    match = re.search(rf"{marker}\s*" + DATE.pattern, text, re.IGNORECASE)
    if not match:
        return None
    first, second, year = (int(part) for part in match.groups())
    if first > 12 or (dashed_is_day_first and "-" in match.group(0)):
        day, month = first, second
    else:
        month, day = first, second
    try:
        return date(year, month, day)
    except ValueError:
        return None


def _effective(text: str) -> date | None:
    parsed = _parse_date(text, "effective", dashed_is_day_first=True)
    if parsed and parsed.year >= 1900:
        return parsed
    return None


def _until(text: str) -> date | None:
    return _parse_date(text, "until", dashed_is_day_first=True)


def parse_recurrence(text: str) -> dict[str, Any] | None:
    """Turn Outlook's recurrence description into a calendar-friendly rule.

    Returns None when the text is missing or not one of the supported shapes, so
    the UI can fall back to showing the raw description.
    """
    if not text:
        return None
    lowered = text.casefold()
    if "every" not in lowered:
        return None

    rule: dict[str, Any] = {
        "kind": "",
        "interval": 1,
        "weekdays": [],
        "month": None,
        "day": None,
        "effective": None,
        "until": None,
        "text": text.strip(),
    }

    interval_match = INTERVAL.search(text)
    interval_unit = interval_match.group(2).casefold() if interval_match else ""
    yearly = YEARLY.search(text)
    if yearly:
        rule["kind"] = "yearly"
        rule["month"] = MONTHS[yearly.group(1).casefold()]
        rule["day"] = int(yearly.group(2))
    elif "every weekday" in lowered:
        rule["kind"] = "weekdays"
        rule["weekdays"] = [1, 2, 3, 4, 5]
    elif "every day" in lowered or interval_unit == "day":
        rule["kind"] = "daily"
    else:
        names = {WEEKDAYS[name.casefold()] for name in WEEKDAY_WORD.findall(text)}
        if names:
            rule["kind"] = "weekly"
            rule["weekdays"] = sorted(names)

    if not rule["kind"]:
        return None

    if interval_match:
        rule["interval"] = max(1, int(interval_match.group(1)))

    effective = _effective(text)
    until = _until(text)
    rule["effective"] = effective.isoformat() if effective else None
    rule["until"] = until.isoformat() if until else None
    return rule
