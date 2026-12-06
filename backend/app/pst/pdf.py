"""Offline, searchable reading copies. Email HTML is never interpreted by the PDF engine."""

from __future__ import annotations

import re
import threading
from collections.abc import Iterable
from datetime import UTC, datetime
from functools import lru_cache
from html import escape
from pathlib import Path
from typing import Any, BinaryIO

from reportlab.lib import colors
from reportlab.lib.pagesizes import A4
from reportlab.lib.styles import ParagraphStyle
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.platypus import PageBreak, Paragraph, SimpleDocTemplate, Spacer

MAX_ITEMS = 500
MAX_TEXT_CHARS = 5_000_000
# ReportLab font subset state is mutable. Serialize PDF builds across request threads.
_BUILD_LOCK = threading.Lock()
FONTS = Path(__file__).with_name("fonts")
FONT_NAMES = ("NotoSans", "NotoSansDevanagari", "NotoSansArabic", "NotoSansSC")
CONTROL = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")


class PdfLimitError(ValueError):
    pass


@lru_cache(maxsize=1)
def _fonts() -> tuple[tuple[str, set[int]], ...]:
    available = []
    for name in FONT_NAMES:
        face = TTFont(name, str(FONTS / f"{name}-Regular.ttf"))
        pdfmetrics.registerFont(face)
        available.append((name, set(face.face.charToGlyph)))
    return tuple(available)


def _clean(value: Any) -> str:
    return CONTROL.sub("", str(value or "")).replace("\r\n", "\n").replace("\r", "\n")


def _markup(text: str, missing: set[int]) -> str:
    """Escape all message data and select only our bundled, embedded fonts."""
    runs: list[str] = []
    current = ""
    chunk: list[str] = []
    for char in text:
        chosen = next((name for name, glyphs in _fonts() if ord(char) in glyphs), "")
        if not chosen:
            if char in {"\t", "\n"}:
                chosen, char = FONT_NAMES[0], " "
            else:
                missing.add(ord(char))
                chosen, char = FONT_NAMES[0], f"[U+{ord(char):04X}]"
        if current and chosen != current:
            runs.append(f'<font name="{current}">{escape("".join(chunk))}</font>')
            chunk = []
        current = chosen
        chunk.append(char)
    if chunk:
        runs.append(f'<font name="{current}">{escape("".join(chunk))}</font>')
    return "".join(runs)


def _date(value: Any) -> str:
    if not value:
        return ""
    try:
        parsed = datetime.fromisoformat(str(value).replace("Z", "+00:00"))
        if parsed.tzinfo is None:
            parsed = parsed.replace(tzinfo=UTC)
        return parsed.astimezone(UTC).strftime("%d %b %Y, %H:%M UTC")
    except ValueError:
        return _clean(value)


def write_pdf(details: Iterable[dict], target: BinaryIO, *, title: str, archive_name: str) -> None:
    with _BUILD_LOCK:
        _write_pdf(details, target, title=title, archive_name=archive_name)


def _write_pdf(details: Iterable[dict], target: BinaryIO, *, title: str, archive_name: str) -> None:
    _fonts()
    body = ParagraphStyle(
        "Body",
        fontName=FONT_NAMES[0],
        fontSize=10,
        leading=15,
        spaceAfter=7,
        shaping=0,
        splitLongWords=1,
    )
    heading = ParagraphStyle("Heading", parent=body, fontSize=17, leading=23, spaceAfter=14)
    meta = ParagraphStyle(
        "Metadata", parent=body, fontSize=9, leading=13, textColor=colors.HexColor("#444444")
    )
    small = ParagraphStyle("Notice", parent=meta, fontSize=8, leading=12)
    story: list = []
    chars = 0
    missing: set[int] = set()

    def add(value: Any, style=body) -> None:
        nonlocal chars
        text = _clean(value)
        chars += len(text)
        if chars > MAX_TEXT_CHARS:
            raise PdfLimitError(
                "PDF export exceeds 5 million text characters. Narrow the folder, search or date range."
            )
        # Bound paragraph layout cost and allow page breaks inside arbitrarily long messages.
        for line in text.split("\n"):
            if len(story) > 20_000:
                raise PdfLimitError(
                    "PDF export has too many text blocks. Narrow the export or select a smaller message."
                )
            if not line:
                story.append(Spacer(1, 5))
            for start in range(0, len(line), 2000):
                chunk = line[start : start + 2000]
                # Shape complex scripts, but keep Latin/CJK Unicode extraction exact.
                shaped = any("\u0600" <= char <= "\u0dff" for char in chunk)
                paragraph_style = (
                    ParagraphStyle("Shaped", parent=style, shaping=1) if shaped else style
                )
                story.append(Paragraph(_markup(chunk, missing), paragraph_style))

    count = 0
    for item in details:
        count += 1
        if count > MAX_ITEMS:
            raise PdfLimitError(
                f"PDF export is limited to {MAX_ITEMS} items. Narrow the folder, search or date range."
            )
        if count > 1:
            story.append(PageBreak())
        add(item.get("subject") or item.get("contact_name") or "Untitled item", heading)
        add(
            f"Archive: {archive_name} | Folder: {item.get('folder_path', '')} | Item: {item.get('id', '')}",
            small,
        )
        if item.get("source_notice"):
            add(item["source_notice"], small)
        sender_name = str(item.get("sender_name") or "").strip()
        sender_email = str(item.get("sender_email") or "").strip()
        if (
            item.get("kind") in {"task", "contact", "note"}
            and not sender_email
            and sender_name.lower() == "unknown sender"
        ):
            sender_display = ""
        elif sender_name and sender_email and sender_name.lower() != sender_email.lower():
            sender_display = f"{sender_name} <{sender_email}>"
        else:
            sender_display = sender_name or sender_email
        organizer = item.get("organizer")
        if (
            item.get("kind") == "task"
            and item.get("task_owner")
            and organizer == item.get("task_owner")
        ):
            organizer = None
        fields = [
            ("From", sender_display),
            ("To", "; ".join(item.get("to", []))),
            ("Cc", "; ".join(item.get("cc", []))),
            ("Date", _date(item.get("sent_at") or item.get("received_at"))),
            ("Start", _date(item.get("start_at"))),
            ("End", _date(item.get("end_at"))),
            ("Location", item.get("location")),
            ("Organizer", organizer),
            ("Recurrence", (item.get("recurrence") or {}).get("text")),
            ("Contact", item.get("contact_name")),
            ("Email", item.get("contact_email")),
            ("Phone", item.get("contact_phone")),
            ("Mobile", item.get("contact_mobile")),
            ("Company", item.get("contact_company")),
            ("Title", item.get("contact_title")),
            ("Department", item.get("contact_department")),
            ("Office", item.get("contact_office")),
            ("Manager", item.get("contact_manager")),
            ("Task status", item.get("task_status")),
            ("Owner", item.get("task_owner")),
            ("Completed", _date(item.get("completed_at"))),
        ]
        if item.get("is_all_day"):
            fields.append(("All day", "Yes"))
        if item.get("task_percent") is not None:
            pct = max(0.0, min(100.0, float(item["task_percent"])))
            fields.append(("Progress", f"{pct:g}%"))
        for label, value in fields:
            if value:
                add(f"{label}: {value}", meta)
        story.append(Spacer(1, 10))
        if item.get("unavailable"):
            add("Message content is unavailable: the parser could not read this item.", small)
        else:
            add(item.get("body_text") or "No readable message body.")
            if item.get("quoted_text"):
                add("Quoted correspondence", meta)
                add(item["quoted_text"])
        if item.get("body_oversized"):
            add(
                "The source HTML was too large for rich rendering; this reading copy uses extracted plain text.",
                small,
            )
        attachments = item.get("attachments") or []
        if attachments:
            add("Attachments (inventory only; file contents are not embedded)", meta)
            for attachment in attachments:
                add(
                    f"{attachment['name']} — {attachment.get('size', 0):,} bytes"
                    + (" (inline image)" if attachment.get("inline") else ""),
                    small,
                )
    if not count:
        raise ValueError("There are no items to export.")
    if missing:
        story.append(Spacer(1, 10))
        add(
            "Font notice: unsupported characters are shown as Unicode code points: "
            + ", ".join(f"U+{code:04X}" for code in sorted(missing)),
            small,
        )

    def footer(canvas, doc):
        canvas.saveState()
        canvas.setFont(FONT_NAMES[0], 8)
        canvas.setFillColor(colors.HexColor("#666666"))
        canvas.drawString(42, 26, "PST Viewer | Local reading copy | Dates in UTC")
        canvas.drawRightString(A4[0] - 42, 26, f"Page {doc.page}")
        canvas.restoreState()

    document = SimpleDocTemplate(
        target,
        pagesize=A4,
        leftMargin=42,
        rightMargin=42,
        topMargin=42,
        bottomMargin=45,
        title=_clean(title),
        author="PST Viewer",
    )
    document.build(story, onFirstPage=footer, onLaterPages=footer)
