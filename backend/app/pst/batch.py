from __future__ import annotations

import csv
import email
import io
import mailbox
import zipfile
from collections.abc import Callable, Iterable
from pathlib import Path
from typing import BinaryIO

from . import export
from .model import MessageRecord

MessageRenderer = Callable[[MessageRecord], bytes]

DANGEROUS_CSV_PREFIXES = ("=", "+", "-", "@", "\t", "\r")


def csv_cell(value: object) -> str:
    """Keep spreadsheet apps from treating mailbox text as a formula."""
    text = "" if value is None else str(value)
    if text and text[0] in DANGEROUS_CSV_PREFIXES:
        return f"'{text}"
    return text


CSV_COLUMNS = [
    "id",
    "folder",
    "subject",
    "from_name",
    "from_email",
    "to",
    "cc",
    "sent_at",
    "received_at",
    "kind",
    "size_bytes",
    "attachments",
    "message_id",
]


def build_csv(records: Iterable[MessageRecord]) -> bytes:
    buffer = io.StringIO(newline="")
    writer = csv.writer(buffer)
    writer.writerow(CSV_COLUMNS)
    for record in records:
        writer.writerow(
            [
                csv_cell(record.id),
                csv_cell(record.folder_path),
                csv_cell(record.subject),
                csv_cell(record.sender_name),
                csv_cell(record.sender_email),
                csv_cell("; ".join(record.to)),
                csv_cell("; ".join(record.cc)),
                csv_cell(record.sent_at.isoformat() if record.sent_at else ""),
                csv_cell(record.received_at.isoformat() if record.received_at else ""),
                csv_cell(record.kind),
                csv_cell(record.size),
                csv_cell("; ".join(record.attachment_names)),
                csv_cell(record.internet_message_id),
            ]
        )
    return buffer.getvalue().encode("utf-8-sig")


def _unique_name(name: str, used: set[str]) -> str:
    candidate = name
    counter = 2
    stem, dot, extension = name.rpartition(".")
    while candidate.casefold() in used:
        candidate = f"{stem}-{counter}.{extension}" if dot else f"{name}-{counter}"
        counter += 1
    used.add(candidate.casefold())
    return candidate


def write_eml_zip(
    records: Iterable[MessageRecord], render: MessageRenderer, target: Path | BinaryIO
) -> None:
    used: set[str] = set()
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as bundle:
        for record in records:
            base = export.safe_filename(record.subject, record.id)
            folders = "/".join(
                export.safe_filename(part, "folder")
                for part in record.folder_path.split("/")
                if part.strip()
            )
            name = _unique_name(f"{folders}/{base}.eml" if folders else f"{base}.eml", used)
            bundle.writestr(name, render(record))


def write_mbox(records: Iterable[MessageRecord], render: MessageRenderer, target: Path) -> None:
    box = mailbox.mbox(target, create=True)
    try:
        for record in records:
            box.add(email.message_from_bytes(render(record)))
        box.flush()
    finally:
        box.close()
