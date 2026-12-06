from __future__ import annotations

import re
from datetime import UTC, datetime, timedelta
from email.message import EmailMessage
from email.utils import format_datetime, parseaddr
from urllib.parse import quote

from .model import MessageRecord

CONTROL_CHARS = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]+")
MEDIA_TYPE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9.+-]*/[A-Za-z0-9][A-Za-z0-9.+-]*$")
WEEKDAYS = ("SU", "MO", "TU", "WE", "TH", "FR", "SA")


def clean_header(value: str) -> str:
    """One-line, control-free text safe for an email/HTTP header value."""
    collapsed = value.replace("\r", " ").replace("\n", " ")
    return " ".join(CONTROL_CHARS.sub(" ", collapsed).split())


def _address(value: str) -> str:
    return clean_header(value)


def media_type(value: str | None) -> str:
    base = (value or "").split(";", 1)[0].strip().lower()
    return base if MEDIA_TYPE.fullmatch(base) else "application/octet-stream"


def build_eml(
    record: MessageRecord,
    body_text: str,
    body_html: str,
    attachments: list[tuple[str, str, bytes, str]],
) -> bytes:
    message = EmailMessage()
    message["Subject"] = clean_header(record.subject)
    if record.sender_email:
        sender = record.sender_email
        if record.sender_name and record.sender_name != record.sender_email:
            sender = f"{record.sender_name} <{record.sender_email}>"
        message["From"] = _address(sender)
    if record.to:
        message["To"] = _address(", ".join(record.to))
    if record.cc:
        message["Cc"] = _address(", ".join(record.cc))
    when = record.sent_at or record.received_at
    if when is not None:
        if when.tzinfo is None:
            when = when.replace(tzinfo=UTC)
        message["Date"] = format_datetime(when)
    message_id = clean_header(record.internet_message_id).strip("<>")
    if message_id:
        message["Message-ID"] = f"<{message_id}>"

    message.set_content(body_text or "")
    html_part = None
    if body_html:
        message.add_alternative(body_html, subtype="html")
        candidate = message.get_body(preferencelist=("html",))
        if isinstance(candidate, EmailMessage):
            html_part = candidate

    inline_items = [item for item in attachments if item[3]]
    regular_items = [item for item in attachments if not item[3]]

    for name, mime_type, data, content_id in inline_items:
        maintype, _, subtype = media_type(mime_type).partition("/")
        filename = safe_filename(name, "attachment")
        cid = f"<{clean_header(content_id).strip('<>')}>"
        if html_part is not None:
            html_part.add_related(
                data,
                maintype=maintype,
                subtype=subtype,
                cid=cid,
                filename=filename,
                disposition="inline",
            )
        else:
            message.add_attachment(
                data,
                maintype=maintype,
                subtype=subtype,
                filename=filename,
                cid=cid,
            )

    for name, mime_type, data, _content_id in regular_items:
        maintype, _, subtype = media_type(mime_type).partition("/")
        filename = safe_filename(name, "attachment")
        message.add_attachment(
            data,
            maintype=maintype,
            subtype=subtype,
            filename=filename,
        )
    return message.as_bytes()


def safe_filename(value: str, fallback: str) -> str:
    cleaned = "".join(
        char for char in CONTROL_CHARS.sub("", value or "") if char not in '\\/:*?"<>|\r\n'
    ).strip().strip(".")
    cleaned = " ".join(cleaned.split())
    return cleaned[:120] or fallback


def content_disposition(disposition: str, filename: str) -> str:
    """HTTP header value that survives non ASCII and hostile filenames."""
    safe = safe_filename(filename, "file")
    ascii_name = safe.encode("ascii", "ignore").decode("ascii").strip() or "file"
    return (
        f'{disposition}; filename="{ascii_name}"; '
        f"filename*=UTF-8''{quote(safe, safe='')}"
    )


def _ics_text(value: str) -> str:
    return (
        clean_header(value)
        .replace("\\", "\\\\")
        .replace(";", "\\;")
        .replace(",", "\\,")
    )


def _ics_datetime(value: datetime, all_day: bool) -> str:
    if value.tzinfo is None:
        value = value.replace(tzinfo=UTC)
    if all_day:
        return value.date().strftime("%Y%m%d")
    return value.astimezone(UTC).strftime("%Y%m%dT%H%M%SZ")


def _fold(line: str) -> str:
    if len(line.encode("utf-8")) <= 75:
        return line
    chunks: list[str] = []
    current = ""
    for character in line:
        if len((current + character).encode("utf-8")) > 75 and current:
            chunks.append(current)
            current = " " + character
        else:
            current += character
    chunks.append(current)
    return "\r\n".join(chunks)


def _rrule(record: MessageRecord) -> str | None:
    rule = record.recurrence
    if not rule:
        return None
    interval = max(1, int(rule.get("interval") or 1))
    kind = rule.get("kind")
    parts: list[str] = []
    if kind == "daily":
        parts = ["FREQ=DAILY", f"INTERVAL={interval}"]
    elif kind == "weekdays":
        parts = ["FREQ=WEEKLY", "BYDAY=MO,TU,WE,TH,FR", f"INTERVAL={interval}"]
    elif kind == "weekly":
        days = [WEEKDAYS[index] for index in rule.get("weekdays", []) if 0 <= index < 7]
        if not days:
            return None
        parts = ["FREQ=WEEKLY", f"BYDAY={','.join(days)}", f"INTERVAL={interval}"]
    elif kind == "yearly":
        month = rule.get("month")
        day = rule.get("day")
        if not month or not day:
            return None
        parts = ["FREQ=YEARLY", f"BYMONTH={month}", f"BYMONTHDAY={day}", f"INTERVAL={interval}"]
    else:
        return None
    until = rule.get("until")
    if until:
        suffix = "" if record.is_all_day else "T235959Z"
        parts.append(f"UNTIL={until.replace('-', '')}{suffix}")
    return ";".join(parts)


def build_ics(records: list[MessageRecord], calendar_name: str = "PST Viewer") -> str:
    stamp = datetime.now(UTC).strftime("%Y%m%dT%H%M%SZ")
    lines = [
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:-//PST Viewer//EN",
        "CALSCALE:GREGORIAN",
        "METHOD:PUBLISH",
        f"X-WR-CALNAME:{_ics_text(calendar_name)}",
    ]
    for record in records:
        start = record.start_at or record.sent_at or record.received_at
        if start is None:
            continue
        all_day = bool(record.is_all_day)
        end = record.end_at
        if end is None:
            end = start + (timedelta(days=1) if all_day else timedelta(hours=1))
        uid = (record.internet_message_id or record.id).strip("<>") or record.id
        event = [
            "BEGIN:VEVENT",
            f"UID:{_ics_text(uid)}@pst-viewer",
            f"DTSTAMP:{stamp}",
            f"DTSTART{';VALUE=DATE' if all_day else ''}:{_ics_datetime(start, all_day)}",
            f"DTEND{';VALUE=DATE' if all_day else ''}:{_ics_datetime(end, all_day)}",
            f"SUMMARY:{_ics_text(record.subject)}",
            "STATUS:CONFIRMED",
            "TRANSP:OPAQUE",
        ]
        if record.location:
            event.append(f"LOCATION:{_ics_text(record.location)}")
        if record.organizer:
            organizer = _ics_person(record.organizer)
            if organizer:
                event.append(f"ORGANIZER:{organizer}")
        for attendee in record.to[:50]:
            person = _ics_person(attendee)
            if person:
                event.append(f"ATTENDEE;ROLE=REQ-PARTICIPANT:{person}")
        recurrence = _rrule(record)
        if recurrence:
            event.append(f"RRULE:{recurrence}")
        if record.snippet:
            event.append(f"DESCRIPTION:{_ics_text(record.snippet)}")
        event.append("END:VEVENT")
        lines.extend(event)
    lines.append("END:VCALENDAR")
    return "\r\n".join(_fold(line) for line in lines) + "\r\n"


def _ics_person(value: str) -> str:
    _, address = parseaddr(value)
    if address and "@" in address:
        return f"mailto:{address}"
    if "@" in value and " " not in value:
        return f"mailto:{value.strip('<>')}"
    return ""


def _vcard_text(value: str) -> str:
    return (
        clean_header(value)
        .replace("\\", "\\\\")
        .replace(";", "\\;")
        .replace(",", "\\,")
    )


def build_vcf(records: list[MessageRecord]) -> str:
    lines: list[str] = []
    for record in records:
        name = record.contact_name or record.subject or "Unknown contact"
        parts = name.split()
        family = parts[-1] if len(parts) > 1 else ""
        given = " ".join(parts[:-1]) if len(parts) > 1 else name
        card = [
            "BEGIN:VCARD",
            "VERSION:3.0",
            "PRODID:-//PST Viewer//EN",
            f"UID:{_vcard_text(record.id)}@pst-viewer",
            f"FN:{_vcard_text(name)}",
            f"N:{_vcard_text(family)};{_vcard_text(given)};;;",
        ]
        if record.contact_email:
            card.append(f"EMAIL;TYPE=INTERNET:{_vcard_text(record.contact_email)}")
        if record.contact_phone:
            card.append(f"TEL;TYPE=WORK,VOICE:{_vcard_text(record.contact_phone)}")
        if record.contact_mobile:
            card.append(f"TEL;TYPE=CELL:{_vcard_text(record.contact_mobile)}")
        if record.contact_company:
            card.append(f"ORG:{_vcard_text(record.contact_company)}")
        if record.contact_title:
            card.append(f"TITLE:{_vcard_text(record.contact_title)}")
        if record.contact_department:
            card.append(f"X-DEPARTMENT:{_vcard_text(record.contact_department)}")
        if record.contact_office:
            card.append(f"X-OFFICE:{_vcard_text(record.contact_office)}")
        if record.contact_manager:
            card.append(f"X-MANAGER:{_vcard_text(record.contact_manager)}")
        card.append("END:VCARD")
        lines.extend(_fold(line) for line in card)
    return "\r\n".join(lines) + ("\r\n" if lines else "")
