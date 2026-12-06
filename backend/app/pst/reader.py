from __future__ import annotations

import contextlib
import hashlib
import logging
import re
import threading
from collections.abc import Iterable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from . import cache, render
from .model import AttachmentSummary, FolderRecord, ItemKind, MessageRecord, ThreadGroup
from .props import (
    PSETID_ADDRESS,
    PSETID_APPOINTMENT,
    PSETID_COMMON,
    PSETID_TASK,
    as_datetime,
    as_text,
    attribute,
    filetime_to_datetime,
    float_of,
    looks_like_email,
    named_property_ids,
    prop_int,
    prop_text,
    properties,
    strip_brackets,
)
from .recurrence import parse_recurrence
from .thread import assign_thread_keys, conversation_key, group_threads

CONTROL_CHARS = re.compile(r"^[\x00-\x08\x0b\x0c\x0e-\x1f]+")
PREFIX_MARKERS = re.compile(
    r"^\s*(?:\[[^\]]{1,40}\]\s*)*(?:re|fw|fwd|aw|sv|accepted|declined|tentative|"
    r"canceled|cancelled|updated|new time|meeting request|automatic reply|"
    r"out of office)\s*:",
    re.IGNORECASE,
)

KIND_BY_CLASS = {
    "IPM.Note": "mail",
    "IPM.Schedule.Meeting.Request": "meeting",
    "IPM.Schedule.Meeting.Resp.Pos": "meeting",
    "IPM.Schedule.Meeting.Resp.Neg": "meeting",
    "IPM.Schedule.Meeting.Resp.Tent": "meeting",
    "IPM.Schedule.Meeting.Canceled": "meeting",
    "IPM.Appointment": "appointment",
    "IPM.Contact": "contact",
    "IPM.Task": "task",
    "IPM.StickyNote": "note",
}

logger = logging.getLogger(__name__)

PREVIEWABLE = ("image/", "text/", "application/pdf", "application/json")
MAX_HTML_CHARS = 4_000_000
SEARCH_TEXT_LIMIT = 65_536
SEARCH_PEOPLE_LIMIT = 16_000
SEARCH_ATTACHMENT_LIMIT = 8_000


def _digest(prefix: str, value: str, length: int = 16) -> str:
    return f"{prefix}_{hashlib.sha1(value.encode('utf-8', 'replace')).hexdigest()[:length]}"


def _clean_text(value: str) -> str:
    return CONTROL_CHARS.sub("", value or "").strip()


def _kind_of(message_class: str) -> ItemKind:
    if message_class in KIND_BY_CLASS:
        return KIND_BY_CLASS[message_class]  # type: ignore[return-value]
    for prefix, kind in (
        ("IPM.Schedule.Meeting", "meeting"),
        ("IPM.Appointment", "appointment"),
        ("IPM.Contact", "contact"),
        ("IPM.Task", "task"),
        ("IPM.StickyNote", "note"),
        ("IPM.Note", "mail"),
    ):
        if message_class.startswith(prefix):
            return kind  # type: ignore[return-value]
    return "other"


def _unfold_headers(raw: str) -> str:
    return re.sub(r"\r?\n[ \t]+", " ", raw or "")


def _split_address_list(value: str, separators: str) -> list[str]:
    """Split an address list on separators outside quoted names and angle brackets."""
    parts: list[str] = []
    current: list[str] = []
    quoted = False
    angle = 0
    for char in value:
        if char == '"':
            quoted = not quoted
        elif not quoted:
            if char == "<":
                angle += 1
            elif char == ">":
                angle = max(angle - 1, 0)
            elif char in separators and angle == 0:
                parts.append("".join(current))
                current = []
                continue
        current.append(char)
    parts.append("".join(current))
    return [cleaned for part in parts if (cleaned := part.strip().strip(";").strip())]


MESSAGE_ID = re.compile(r"<([^<>]+)>")


def _header_value(headers: str, name: str) -> str:
    pattern = re.compile(
        rf"(?:^|\n){re.escape(name)}\s*:\s*(.+?)(?=\r?\n[A-Za-z][A-Za-z0-9-]*\s*:|$)",
        re.S | re.I,
    )
    match = pattern.search(headers)
    return " ".join(match.group(1).split()) if match else ""


def _header_addresses(headers: str, name: str) -> list[str]:
    value = _header_value(headers, name)
    return _split_address_list(value, ",;") if value else []


def _header_message_ids(headers: str, name: str) -> list[str]:
    value = _header_value(headers, name)
    if not value:
        return []
    ids = MESSAGE_ID.findall(value) or [token for token in value.split() if "@" in token]
    return [stripped for token in ids if (stripped := token.strip().strip("<>"))]


def _split_display_list(value: str) -> list[str]:
    if not value:
        return []
    return _split_address_list(value, ";")


def _address_label(name: str, email: str) -> str:
    """Join a display name and address the way readers expect to see them."""
    name = _clean_text(name)
    email = _clean_text(email)
    if name and email and name.casefold() != email.casefold():
        return f'"{name}" <{email}>'
    return email or name


def _recipient_addresses(message: Any) -> tuple[list[str], list[str]]:
    """Read the recipient table, splitting To and Cc.

    Outlook keeps these as separate entries from the transport headers, and they
    are the only place a real SMTP address survives when the headers are absent
    or hold Exchange display names only.
    """
    to: list[str] = []
    cc: list[str] = []
    try:
        recipients = message.recipients
        count = int(attribute(recipients, "number_of_recipients", 0) or 0)
    except Exception:
        return to, cc
    for index in range(count):
        try:
            entry_props = properties(recipients.get_recipient(index))
        except Exception:
            continue
        # 0x0C15 is the recipient type: 1=To, 2=Cc, 3=Bcc.
        recipient_type = prop_int(entry_props, 0x0C15)
        if recipient_type == 3:
            continue
        address = strip_brackets(prop_text(entry_props, 0x39FE, 0x3003))
        label = _address_label(prop_text(entry_props, 0x3001), address)
        if not label:
            continue
        target = cc if recipient_type == 2 else to
        if label not in target:
            target.append(label)
    return to, cc


def _query_parts(query: str) -> tuple[list[str], list[str]]:
    """Split a query into bare terms and quoted phrases, all lower-cased."""
    phrases = [match.strip().casefold() for match in re.findall(r'"([^"]+)"', query) if match.strip()]
    remainder = re.sub(r'"[^"]*"', " ", query)
    terms = [term for term in re.split(r"\s+", remainder.strip().casefold()) if term]
    return terms, phrases


def _relevance(record: MessageRecord, terms: list[str], phrases: list[str]) -> int:
    """Rank matches by where they occur: subject, then people, then body."""
    subject = record.subject.casefold()
    people = " ".join(
        [record.sender_name, record.sender_email, *record.to, *record.cc]
    ).casefold()
    attachments = " ".join(record.attachment_names).casefold()
    details = " ".join(
        [
            record.location,
            record.contact_name,
            record.contact_email,
            record.contact_company,
            record.contact_title,
            record.task_status,
            record.task_owner,
        ]
    ).casefold()
    score = 0
    for phrase in phrases:
        if phrase in subject:
            score += 40
        elif phrase in people:
            score += 18
        elif phrase in attachments:
            score += 10
        elif phrase in details:
            score += 8
        else:
            score += 4
    for term in terms:
        if term in subject:
            score += 10
        elif term in people:
            score += 6
        elif term in attachments:
            score += 4
        elif term in details:
            score += 3
        else:
            score += 1
    if terms and all(term in subject for term in terms):
        score += 8
    return score


class PstArchive:
    """Owns one open PST and an in-memory index of its items."""

    # libpff has no multi-threading support. A lock per archive is not enough:
    # two independently opened files would still enter libpff concurrently.
    _native_lock = threading.RLock()

    def __init__(self) -> None:
        self._lock = self._native_lock
        self._module: Any = None
        self._file: Any = None
        self._path: Path | None = None
        self._folders: dict[str, FolderRecord] = {}
        self._folder_objects: dict[str, Any] = {}
        self._root_folders: list[str] = []
        self._records: dict[str, MessageRecord] = {}
        self._order: list[str] = []
        self._folders_by_id: dict[str, list[str]] = {}
        self._threads: dict[str, ThreadGroup] = {}
        self._named: dict[tuple[str, str | int], int] = {}
        self._indexing = False
        self._progress = 0
        self._total = 0
        self._warnings: list[str] = []
        self._error: str | None = None
        self._from_cache = False
        self._thread: threading.Thread | None = None
        self._generation = 0
        self.session_id: str | None = None
        self._password_protected: bool | None = False
        self._encryption = "none"

    # ---------------------------------------------------------------- lifecycle

    def open(self, path: Path) -> None:
        import pypff  # imported lazily so the API can report a friendly error

        if not path.is_file():
            raise RuntimeError(f"{path} is not a readable file")
        self.close()
        with self._lock:
            pst_file = pypff.file()
            try:
                pst_file.open(str(path))
                root = pst_file.get_root_folder()
                if root is None:
                    raise RuntimeError("The archive has no readable root folder")
            except Exception:
                with contextlib.suppress(Exception):
                    pst_file.close()
                raise
            metadata_warnings = []
            password: int | None = None
            encryption = "unknown"
            try:
                store = pst_file.get_message_store()
                password = prop_int(properties(store), 0x67FF) if store is not None else 0
                encryption = {0: "none", 1: "compressible", 2: "high"}.get(
                    pst_file.get_encryption_type(), "unknown"
                )
            except Exception as error:
                metadata_warnings.append(
                    f"Archive protection metadata could not be read ({type(error).__name__})"
                )
            self._generation += 1
            self._module = pypff
            self._file = pst_file
            self._path = path
            self._named = named_property_ids(pst_file)
            self._warnings = metadata_warnings
            self._error = None
            self._from_cache = False
            self._password_protected = bool(password) if password is not None else None
            self._encryption = encryption
            self._scan_folders(root, None, "")
            self._indexing = False
            self._progress = 0
            self._total = sum(folder.message_count for folder in self._folders.values())

    def close(self) -> None:
        with self._lock:
            self._generation += 1
            self._indexing = False
            thread = self._thread
            self._thread = None
        if thread and thread.is_alive():
            thread.join(timeout=10)
        with self._lock:
            if self._file is not None:
                with contextlib.suppress(Exception):
                    self._file.close()
            self._file = None
            self._module = None
            self._path = None
            self._folders.clear()
            self._folder_objects.clear()
            self._root_folders.clear()
            self._records.clear()
            self._order.clear()
            self._folders_by_id.clear()
            self._threads.clear()
            self._named.clear()
            self._progress = 0
            self._total = 0
            self._from_cache = False
            self._password_protected = False
            self._encryption = "none"
            self._error = None
            self._warnings = []
            self.session_id = None

    @property
    def path(self) -> Path | None:
        return self._path

    def status(self) -> dict[str, Any]:
        with self._lock:
            return {
                "open": self._path is not None,
                "archive_id": self.session_id,
                "password_protected": self._password_protected,
                "encryption": self._encryption,
                "path": str(self._path) if self._path else None,
                "name": self._path.name if self._path else None,
                "indexing": self._indexing,
                "indexed": self._progress,
                "total": self._total,
                "progress": (self._progress / self._total) if self._total else (0 if self._indexing else 1),
                "warnings": len(self._warnings),
                "warning_samples": self._warnings[:10],
                "error": self._error,
                "cached": self._from_cache,
                "counts": self._counts(),
            }

    # ------------------------------------------------------------------ scanning

    def _scan_folders(self, parent: Any, parent_id: str | None, parent_path: str) -> list[str]:
        ids: list[str] = []
        try:
            count = int(parent.number_of_sub_folders or 0)
            if count < 0:
                raise ValueError("Negative folder count")
        except Exception as error:
            self._warnings.append(f"A folder table could not be read ({type(error).__name__})")
            return ids
        for index in range(count):
            try:
                folder = parent.get_sub_folder(index)
                name = _clean_text(as_text(attribute(folder, "name", ""))) or f"Folder {index + 1}"
            except Exception as error:
                message = f"Folder {index + 1} could not be read ({type(error).__name__})"
                self._warnings.append(message)
                logger.warning("%s", message)
                continue
            path = f"{parent_path}/{name}".strip("/")
            # Display names need not be unique among siblings in damaged/imported PSTs.
            folder_id = _digest("f", f"{parent_id}:{index}:{name}")
            try:
                message_count = int(folder.number_of_sub_messages or 0)
            except Exception as error:
                self._warnings.append(f"A message table could not be read ({type(error).__name__})")
                message_count = 0
            record = FolderRecord(
                id=folder_id,
                name=name,
                path=path,
                parent_id=parent_id,
                index_path=(),
                message_count=message_count,
            )
            self._folders[folder_id] = record
            self._folder_objects[folder_id] = folder
            record.children = [
                self._folders[child_id] for child_id in self._scan_folders(folder, folder_id, path)
            ]
            ids.append(folder_id)
        if parent_id is None:
            self._root_folders = ids
        return ids

    # ----------------------------------------------------------------- indexing

    def start_index(self) -> None:
        with self._lock:
            if self._indexing:
                return
            self._generation += 1
            token = self._generation
            self._indexing = True
            self._thread = threading.Thread(
                target=self._index, args=(token,), name="pst-index", daemon=True
            )
            self._thread.start()

    def _index(self, token: int) -> None:
        try:
            self._index_locked(token)
        except Exception as error:  # keep the app usable, surface the reason
            with self._lock:
                if token == self._generation:
                    self._error = f"Indexing stopped: {type(error).__name__}: {error}"
        finally:
            with self._lock:
                if token == self._generation:
                    self._indexing = False

    def _current(self, token: int) -> bool:
        return token == self._generation and self._indexing

    def _adopt_records(
        self, token: int, records: list[MessageRecord], *, from_cache: bool = False
    ) -> bool:
        with self._lock:
            if not self._current(token):
                return False
            self._records = {record.id: record for record in records}
            self._order = [record.id for record in records]
            folders: dict[str, list[str]] = {}
            for record in records:
                folders.setdefault(record.folder_id, []).append(record.id)
            self._folders_by_id = folders
            for folder_id, ids in folders.items():
                folder_record = self._folders.get(folder_id)
                if folder_record is None:
                    continue
                kind_counts: dict[str, int] = {}
                for message_id in ids:
                    kind = self._records[message_id].kind
                    kind_counts[kind] = kind_counts.get(kind, 0) + 1
                folder_record.message_count = len(ids)
                folder_record.unread_count = sum(
                    1 for message_id in ids if not self._records[message_id].is_read
                )
                folder_record.kind_counts = kind_counts
            assign_thread_keys(records)
            self._threads = {
                key: ThreadGroup(key=key, subject=group[0].subject, messages=group)
                for key, group in group_threads(records).items()
            }
            self._progress = self._total
            self._from_cache = from_cache
            return True

    def _index_locked(self, token: int) -> None:
        if self._path is not None and not self._warnings:
            cached = cache.load(self._path)
            if cached and self._adopt_records(token, cached, from_cache=True):
                return
        with self._lock:
            if not self._current(token):
                return
            folders = list(self._folder_objects.items())
        for folder_id, folder in folders:
            ids: list[str] = []
            kind_counts: dict[str, int] = {}
            with self._lock:
                if not self._current(token):
                    return
                try:
                    count = int(folder.number_of_sub_messages or 0)
                except Exception as error:
                    self._warnings.append(f"A message table could not be indexed ({type(error).__name__})")
                    count = 0
            for index in range(count):
                with self._lock:
                    if not self._current(token):
                        return
                    try:
                        record = self._read_record(folder_id, folder, index)
                    except Exception as error:
                        warning = f"Message {index + 1} could not be indexed ({type(error).__name__})"
                        self._warnings.append(warning)
                        logger.warning("%s", warning)
                        continue
                    if record is None:
                        continue
                    self._records[record.id] = record
                    self._order.append(record.id)
                    ids.append(record.id)
                    kind_counts[record.kind] = kind_counts.get(record.kind, 0) + 1
                    self._progress += 1
            with self._lock:
                if not self._current(token):
                    return
                self._folders_by_id[folder_id] = ids
                folder_record = self._folders.get(folder_id)
                if folder_record is not None:
                    folder_record.message_count = len(ids)
                    folder_record.kind_counts = kind_counts
                    folder_record.unread_count = sum(
                        1 for message_id in ids if not self._records[message_id].is_read
                    )
        with self._lock:
            if not self._current(token):
                return
            records = list(self._records.values())
            assign_thread_keys(records)
            self._threads = {
                key: ThreadGroup(key=key, subject=group[0].subject, messages=group)
                for key, group in group_threads(records).items()
            }
            self._progress = self._total
            # A partial snapshot must not suppress parser warnings on the next launch.
            path = self._path if not self._warnings and not self._error else None
        if path is not None:
            cache.save(path, records)

    def _pid(self, guid: str, key: str | int, fallback: int | None = None) -> int | None:
        return self._named.get((guid, key), fallback)

    def _named_text(
        self, props: dict[int, dict[str, Any]], guid: str, key: str | int, fallback: int | None = None
    ) -> str:
        property_id = self._pid(guid, key, fallback)
        return prop_text(props, property_id) if property_id is not None else ""

    def _named_int(
        self, props: dict[int, dict[str, Any]], guid: str, key: str | int, fallback: int | None = None
    ) -> int | None:
        property_id = self._pid(guid, key, fallback)
        return prop_int(props, property_id) if property_id is not None else None

    def _named_float(
        self, props: dict[int, dict[str, Any]], guid: str, key: str | int, fallback: int | None = None
    ) -> float | None:
        property_id = self._pid(guid, key, fallback)
        return float_of(props.get(property_id)) if property_id is not None else None

    def _read_record(self, folder_id: str, folder: Any, index: int) -> MessageRecord | None:
        try:
            message = folder.get_sub_message(index)
        except Exception as error:
            warning = f"Message {index} could not be read ({type(error).__name__})"
            self._warnings.append(warning)
            logger.warning("%s", warning)
            return None

        props: dict[int, dict[str, Any]] = {}
        try:
            props = properties(message)
        except Exception:
            props = {}

        message_class = _clean_text(prop_text(props, 0x001A)) or "IPM.Note"
        kind = _kind_of(message_class)
        message_id = _digest("m", f"{folder_id}:{index}")

        subject = _clean_text(
            as_text(attribute(message, "subject", ""))
            or prop_text(props, 0x0037)
            or prop_text(props, 0x0070)
        )
        if not subject:
            subject = "(No subject)"
        while PREFIX_MARKERS.match(subject) and kind in {"mail", "meeting"}:
            subject = PREFIX_MARKERS.sub("", subject, count=1).strip()

        conversation_topic = _clean_text(
            as_text(attribute(message, "conversation_topic", "")) or prop_text(props, 0x0070)
        )

        sender_name = (
            _clean_text(as_text(attribute(message, "sender_name", "")))
            or prop_text(props, 0x0C1A, 0x0042, 0x3FF8)
            or prop_text(props, 0x8014)
        )
        headers = _unfold_headers(
            as_text(attribute(message, "transport_headers", "")) or prop_text(props, 0x007D, 0x64F0)
        )
        sender_email = self._resolve_sender_email(props, headers)

        to = _header_addresses(headers, "To") or _split_display_list(prop_text(props, 0x0E04))
        cc = _header_addresses(headers, "Cc") or _split_display_list(prop_text(props, 0x0E03))
        if not any("<" in item for item in to) or not any("<" in item for item in cc):
            table_to, table_cc = _recipient_addresses(message)
            if not any("<" in item for item in to):
                to = table_to or to
            if not any("<" in item for item in cc):
                cc = table_cc or cc

        received = as_datetime(attribute(message, "delivery_time"))
        if received is None:
            received = filetime_to_datetime(prop_int(props, 0x0E06, 0x0039))
        sent = as_datetime(attribute(message, "client_submit_time"))
        if sent is None:
            sent = filetime_to_datetime(prop_int(props, 0x0039, 0xF0A, 0x3007))
        if sent is None:
            sent = received

        flags = prop_int(props, 0x0E07)
        is_read = bool((flags if flags is not None else 1) & 0x0001)
        importance_value = prop_int(props, 0x0017)
        importance = "low" if importance_value == 0 else ("high" if importance_value == 2 else "normal")
        size = prop_int(props, 0x0E08) or 0

        attachments = self._read_attachments(message)
        body_kind, body_html, body_text = self._read_body(message, props)
        plain = body_text
        if body_html:
            plain = render.to_plain_text(body_html)
        elif body_kind == "empty":
            plain = ""

        start_at = end_at = completed_at = None
        location = organizer = ""
        recurring = False
        is_all_day = False
        contact_name = contact_email = contact_phone = contact_mobile = ""
        contact_company = contact_title = contact_department = contact_office = contact_manager = ""
        task_status = ""
        task_percent: float | None = None
        task_owner = ""
        is_complete = False

        if kind in {"appointment", "meeting"}:
            start_at = filetime_to_datetime(
                self._named_int(props, PSETID_APPOINTMENT, 0x820D, 0x8004)
            ) or filetime_to_datetime(prop_int(props, 0x0060))
            end_at = filetime_to_datetime(
                self._named_int(props, PSETID_APPOINTMENT, 0x820E, 0x8005)
            ) or filetime_to_datetime(prop_int(props, 0x0061))
            location = _clean_text(
                self._named_text(props, PSETID_APPOINTMENT, 0x8208, 0x80EB)
            )
            organizer = _clean_text(prop_text(props, 0x0C1A, 0x0042))
            recurring = bool(self._named_int(props, PSETID_APPOINTMENT, 0x8223, 0x8001))
            is_all_day = bool(self._named_int(props, PSETID_APPOINTMENT, 0x8215, 0x80E9))
        elif kind == "task":
            start_at = filetime_to_datetime(
                self._named_int(props, PSETID_TASK, 0x8104, 0x805B)
            )
            if start_at is None:
                start_at = filetime_to_datetime(
                    self._named_int(props, PSETID_COMMON, 0x8516, 0x810E)
                )
            end_at = filetime_to_datetime(
                self._named_int(props, PSETID_TASK, 0x8105, 0x8054)
            )
            if end_at is None:
                end_at = filetime_to_datetime(
                    self._named_int(props, PSETID_COMMON, 0x8517, 0x8053)
                )
            completed_at = filetime_to_datetime(
                self._named_int(props, PSETID_TASK, 0x810F, 0x8010)
            )
            status_value = self._named_int(props, PSETID_TASK, 0x8101, 0x801C)
            task_status = {
                0: "Not started",
                1: "In progress",
                2: "Complete",
                3: "Waiting on someone",
                4: "Deferred",
            }.get(status_value if status_value is not None else -1, "")
            percent = self._named_float(props, PSETID_TASK, 0x8102, 0x801A)
            if percent is not None:
                task_percent = max(0.0, min(1.0, percent)) * 100
            is_complete = bool(self._named_int(props, PSETID_TASK, 0x811C, 0x8018))
            if status_value == 2:
                is_complete = True
                if task_percent is None:
                    task_percent = 100.0
            task_owner = _clean_text(
                self._named_text(props, PSETID_TASK, 0x811F, 0x8014)
            )
            organizer = task_owner
            recurring = bool(self._named_int(props, PSETID_TASK, 0x8126, 0x802B))
        elif kind == "contact":
            given = _clean_text(prop_text(props, 0x3A06))
            surname = _clean_text(prop_text(props, 0x3A11))
            contact_name = _clean_text(prop_text(props, 0x3001))
            if not contact_name or "," in contact_name:
                contact_name = " ".join(part for part in (given, surname) if part) or subject
            # 0x8084 is the SMTP display address; 0x8083 often holds a raw EX DN.
            contact_email = self._named_text(
                props, PSETID_ADDRESS, 0x8084, 0x81C0
            ) or self._named_text(props, PSETID_ADDRESS, 0x8083, 0x81B8)
            contact_phone = _clean_text(prop_text(props, 0x3A08))
            contact_mobile = _clean_text(prop_text(props, 0x3A1C))
            contact_company = _clean_text(prop_text(props, 0x3A16))
            contact_title = _clean_text(prop_text(props, 0x3A17))
            contact_department = _clean_text(prop_text(props, 0x3A18))
            contact_office = _clean_text(prop_text(props, 0x3A19))
            contact_manager = _clean_text(prop_text(props, 0x3A4E))

        snippet = render.summarize(plain)
        references = list(
            dict.fromkeys(
                [
                    *_header_message_ids(headers, "References"),
                    *_header_message_ids(headers, "In-Reply-To"),
                ]
            )
        )
        recurrence = None
        if kind in {"appointment", "meeting"} and recurring:
            recurrence = parse_recurrence(
                _clean_text(self._named_text(props, PSETID_APPOINTMENT, 0x8232, 0x810A))
            )
        file_attachments = [item for item in attachments if not item.inline]
        attachment_names = [item.name for item in file_attachments][:6]
        search_blob = " ".join(
            [
                subject,
                conversation_topic,
                sender_name,
                sender_email,
                " ".join([*to, *cc])[:SEARCH_PEOPLE_LIMIT],
                " ".join(item.name for item in attachments)[:SEARCH_ATTACHMENT_LIMIT],
                contact_name,
                contact_email,
                contact_company,
                contact_title,
                contact_department,
                task_status,
                task_owner,
                location,
                plain[:SEARCH_TEXT_LIMIT],
            ]
        ).casefold()

        return MessageRecord(
            id=message_id,
            folder_id=folder_id,
            folder_path=self._folders[folder_id].path if folder_id in self._folders else "",
            index=index,
            subject=subject,
            sender_name=sender_name or sender_email or "Unknown sender",
            sender_email=sender_email,
            to=to,
            cc=cc,
            sent_at=sent,
            received_at=received,
            is_read=is_read,
            importance=importance,
            kind=kind,
            message_class=message_class,
            size=size,
            has_attachments=bool(file_attachments),
            attachment_names=attachment_names,
            attachments=attachments,
            conversation_key=conversation_key(conversation_topic, subject, message_id, kind),
            conversation_topic=conversation_topic,
            snippet=snippet,
            search_text=search_blob,
            body_kind=body_kind,
            internet_message_id=prop_text(props, 0x1035).strip().strip("<>"),
            start_at=start_at,
            end_at=end_at,
            location=location,
            organizer=organizer,
            is_recurring=recurring,
            is_all_day=is_all_day,
            flag_status=_clean_text(prop_text(props, 0x1090)) if kind == "task" else "",
            contact_name=contact_name,
            contact_email=contact_email,
            contact_phone=contact_phone,
            contact_mobile=contact_mobile,
            contact_company=contact_company,
            contact_title=contact_title,
            contact_department=contact_department,
            contact_office=contact_office,
            contact_manager=contact_manager,
            task_status=task_status,
            task_percent=task_percent,
            task_owner=task_owner,
            is_complete=is_complete,
            completed_at=completed_at,
            references=references,
            recurrence=recurrence,
        )

    def _resolve_sender_email(self, props: dict[int, dict[str, Any]], headers: str) -> str:
        for property_id in (0x5D01, 0x5D02, 0x39FE, 0x0C1F, 0x4023):
            candidate = strip_brackets(prop_text(props, property_id))
            if looks_like_email(candidate):
                return candidate
        from_headers = _header_addresses(headers, "From") or _header_addresses(headers, "Sender")
        if from_headers:
            match = re.search(r"<([^>]+)>", from_headers[0])
            candidate = strip_brackets(match.group(1) if match else from_headers[0])
            if looks_like_email(candidate):
                return candidate
        return ""

    def _read_attachments(self, message: Any) -> list[AttachmentSummary]:
        output: list[AttachmentSummary] = []
        try:
            count = int(attribute(message, "number_of_attachments", 0) or 0)
        except Exception:
            return output
        for index in range(count):
            try:
                attachment = message.get_attachment(index)
            except Exception:
                continue
            try:
                props = properties(attachment)
            except Exception:
                props = {}
            name = (
                _clean_text(prop_text(props, 0x3707, 0x3704, 0x3001))
                or f"Attachment {index + 1}"
            )
            mime = _clean_text(prop_text(props, 0x370E)) or "application/octet-stream"
            content_id = strip_brackets(prop_text(props, 0x3712))
            size = prop_int(props, 0x0E20)
            if size is None:
                try:
                    size = int(attribute(attachment, "size", 0) or 0)
                except Exception:
                    size = 0
            output.append(
                AttachmentSummary(
                    id=f"a{index}",
                    name=name,
                    size=size,
                    mime_type=mime,
                    content_id=content_id,
                    inline=bool(content_id),
                )
            )
        return output

    def _read_body(self, message: Any, props: dict[int, dict[str, Any]]) -> tuple[str, str, str]:
        html = ""
        try:
            html = as_text(attribute(message, "html_body", ""))
        except Exception:
            html = ""
        if not html:
            html = as_text(props.get(0x1013, {}).get("data", b""))
        if html:
            return "html", html, render.to_plain_text(html)

        text = ""
        try:
            text = as_text(attribute(message, "plain_text_body", ""))
        except Exception:
            text = ""
        if not text:
            text = prop_text(props, 0x1000) or _clean_text(prop_text(props, 0x3FD9))
        if text:
            return "text", "", text

        rtf: str | bytes = ""
        try:
            raw_rtf = attribute(message, "rtf_body", b"")
            if isinstance(raw_rtf, (bytes, bytearray)):
                rtf = bytes(raw_rtf).rstrip(b"\x00")
            elif isinstance(raw_rtf, str):
                rtf = raw_rtf.rstrip("\x00")
        except Exception:
            rtf = ""
        if rtf:
            return "rtf", "", render.rtf_to_text(rtf)
        return "empty", "", ""

    # ------------------------------------------------------------------- queries

    def _counts(self) -> dict[str, int]:
        counts = {"mail": 0, "meeting": 0, "appointment": 0, "contact": 0, "task": 0, "note": 0, "other": 0}
        for record in self._records.values():
            counts[record.kind] = counts.get(record.kind, 0) + 1
        counts["all"] = len(self._records)
        counts["unread"] = sum(1 for record in self._records.values() if not record.is_read)
        counts["threads"] = len(
            {
                record.conversation_key
                for record in self._records.values()
                if record.kind in {"mail", "meeting"}
            }
        )
        return counts

    def folder_tree(self) -> list[dict[str, Any]]:
        with self._lock:
            return [self._folders[folder_id].to_dict() for folder_id in self._root_folders]

    def folder(self, folder_id: str) -> FolderRecord | None:
        with self._lock:
            return self._folders.get(folder_id)

    def descendant_ids(self, folder_id: str) -> list[str]:
        output: list[str] = []
        stack = [folder_id]
        while stack:
            current = stack.pop()
            output.append(current)
            record = self._folders.get(current)
            if record:
                stack.extend(child.id for child in record.children)
        return output

    def _records_in(self, folder_id: str | None) -> list[MessageRecord]:
        if not folder_id:
            return [self._records[message_id] for message_id in self._order]
        ids = self.descendant_ids(folder_id)
        output: list[MessageRecord] = []
        for current in ids:
            output.extend(self._records[message_id] for message_id in self._folders_by_id.get(current, []))
        return output

    def messages(
        self,
        folder_id: str | None = None,
        *,
        kinds: Iterable[str] | None = None,
        query: str = "",
        unread: bool | None = None,
        has_attachments: bool | None = None,
        date_from: datetime | None = None,
        date_to: datetime | None = None,
        sort: str = "newest",
    ) -> list[MessageRecord]:
        with self._lock:
            records = self._records_in(folder_id)
            kind_set = set(kinds) if kinds else None
            terms, phrases = _query_parts(query)
            scores: dict[str, int] = {}
            output: list[MessageRecord] = []
            for record in records:
                if kind_set and record.kind not in kind_set:
                    continue
                if unread is not None and record.is_read == unread:
                    continue
                if has_attachments is not None and record.has_attachments != has_attachments:
                    continue
                when = record.sent_at or record.received_at
                if (date_from or date_to) and when is None:
                    continue
                if date_from and when and when < date_from:
                    continue
                if date_to and when and when > date_to:
                    continue
                if terms and not all(term in record.search_text for term in terms):
                    continue
                if phrases and not all(phrase in record.search_text for phrase in phrases):
                    continue
                if terms or phrases:
                    scores[record.id] = _relevance(record, terms, phrases)
                output.append(record)
            floor = datetime.min.replace(tzinfo=UTC)
            if sort == "largest":
                output.sort(
                    key=lambda item: (item.size, item.sent_at or item.received_at or floor),
                    reverse=True,
                )
                return output
            if sort == "oldest":
                def oldest_key(item: MessageRecord):
                    when = (
                        item.start_at or item.sent_at or item.received_at
                        if kind_set == {"appointment"}
                        else item.sent_at or item.received_at
                    )
                    return (when is None, when or floor, -scores.get(item.id, 0))

                output.sort(key=oldest_key)
                return output
            output.sort(
                key=lambda item: (
                    item.sent_at or item.received_at or floor,
                    scores.get(item.id, 0),
                ),
                reverse=True,
            )
            if terms or phrases:
                return output
            if kind_set == {"contact"}:
                output.sort(key=lambda item: (item.contact_name or item.subject).casefold())
            elif kind_set == {"task"}:
                output.sort(
                    key=lambda item: (
                        item.is_complete,
                        item.end_at is None,
                        item.end_at or floor,
                        item.subject.casefold(),
                    )
                )
            elif kind_set == {"appointment"}:
                output.sort(
                    key=lambda item: (
                        item.start_at
                        or item.sent_at
                        or item.received_at
                        or floor
                    ),
                    reverse=True,
                )
            return output

    def threads(
        self,
        folder_id: str | None = None,
        *,
        query: str = "",
        unread: bool | None = None,
        has_attachments: bool | None = None,
        date_from: datetime | None = None,
        date_to: datetime | None = None,
        sort: str = "newest",
    ) -> list[dict[str, Any]]:
        records = self.messages(
            folder_id,
            kinds={"mail", "meeting"},
            query=query,
            unread=unread,
            has_attachments=has_attachments,
            date_from=date_from,
            date_to=date_to,
        )
        with self._lock:
            grouped = group_threads(records)
            groups = [
                ThreadGroup(key=key, subject=group[0].subject, messages=group)
                for key, group in grouped.items()
            ]
        terms, phrases = _query_parts(query)
        floor = datetime.min.replace(tzinfo=UTC)
        scored: list[tuple[datetime, int, int, dict[str, Any]]] = []
        for group in groups:
            summary = group.summary()
            score = (
                max((_relevance(message, terms, phrases) for message in group.messages), default=0)
                if (terms or phrases)
                else 0
            )
            total_size = sum(message.size for message in group.messages)
            latest = max(
                (
                    message.sent_at or message.received_at or floor
                    for message in group.messages
                ),
                default=floor,
            )
            scored.append((latest, total_size, score, summary))
        # Date is the primary order everywhere, including search results. Relevance
        # only breaks ties between items with the same timestamp.
        if sort == "largest":
            scored.sort(key=lambda pair: (pair[1], pair[0], pair[2]), reverse=True)
        elif sort == "oldest":
            scored.sort(key=lambda pair: (pair[0] == floor, pair[0], -pair[2]))
        else:
            scored.sort(key=lambda pair: (pair[0], pair[2]), reverse=True)
        return [summary for _, _, _, summary in scored]

    def thread(self, key: str) -> list[MessageRecord]:
        with self._lock:
            group = self._threads.get(key)
            if group is None:
                return []
            return sorted(
                group.messages,
                key=lambda message: message.sent_at or message.received_at or datetime.min.replace(tzinfo=UTC),
            )

    def record(self, message_id: str) -> MessageRecord | None:
        with self._lock:
            return self._records.get(message_id)

    # ------------------------------------------------------------------- details

    def detail(self, message_id: str, *, for_export: bool = False) -> dict[str, Any] | None:
        with self._lock:
            record = self._records.get(message_id)
            if record is None:
                return None
            summary = record.summary()
            folder = self._folder_objects.get(record.folder_id)
            if folder is None:
                return None
            try:
                message = folder.get_sub_message(record.index)
            except Exception:
                return {**summary, "body_kind": "empty", "body_html": "", "quoted_html": "",
                        "body_text": "", "quoted_text": "", "headers": "", "attachments": [],
                        "body_oversized": False, "unavailable": True}

            props: dict[int, dict[str, Any]] = {}
            with contextlib.suppress(Exception):
                props = properties(message)
            body_kind, body_html, body_text = self._read_body(message, props)
            headers = _unfold_headers(
                as_text(attribute(message, "transport_headers", "")) or prop_text(props, 0x007D, 0x64F0)
            )
            attachments = [item.to_dict() for item in record.attachments]
            content_ids = {
                item.content_id: item.id for item in record.attachments if item.content_id
            }
            for item in record.attachments:
                content_ids.setdefault(item.name, item.id)
            record_id = record.id

        if for_export:
            # Mail exports need the original CID references, not viewer-only image URLs.
            # PDF uses only the extracted text, never interpreting this HTML.
            return {
                **summary, "body_kind": body_kind, "body_html": body_html,
                "body_text": render.to_plain_text(body_html) if body_html else body_text,
                "quoted_html": "", "quoted_text": "", "headers": headers,
                "attachments": attachments, "body_oversized": False,
            }

        # Sanitizing a large newsletter is the expensive part. Do it after the
        # archive lock is released so list/status requests stay responsive.
        quoted_html = ""
        quoted_text = ""
        body_oversized = bool(body_html) and len(body_html) > MAX_HTML_CHARS
        if body_oversized:
            body_text = render.to_plain_text(body_html)
            body_html = ""
            body_kind = "text"
        elif body_html:
            base_url = f"/api/messages/{record_id}/attachments"
            main_html, quote_html = render.split_quoted_html(body_html)
            body_html = render.sanitize_html(main_html, content_ids, base_url, self.session_id) if main_html else ""
            if quote_html:
                quoted_html = render.sanitize_html(quote_html, content_ids, base_url, self.session_id)
            body_text = render.to_plain_text(main_html)
            quoted_text = render.to_plain_text(quote_html)
        elif body_text:
            body_text, quoted_text = render.split_quoted_text(body_text)

        return {
            **summary,
            "body_kind": body_kind,
            "body_html": body_html,
            "quoted_html": quoted_html,
            "body_text": body_text,
            "quoted_text": quoted_text,
            "headers": headers,
            "attachments": attachments,
            "body_oversized": body_oversized,
            "previewable": [item["id"] for item in attachments if item["mime_type"].startswith(PREVIEWABLE)],
        }

    def attachment(self, message_id: str, attachment_id: str) -> tuple[str, str, bytes] | None:
        with self._lock:
            record = self._records.get(message_id)
            if record is None:
                return None
            summary = next((item for item in record.attachments if item.id == attachment_id), None)
            if summary is None:
                return None
            folder = self._folder_objects.get(record.folder_id)
            if folder is None:
                return None
            try:
                message = folder.get_sub_message(record.index)
                index = int(attachment_id.lstrip("a"))
                attachment = message.get_attachment(index)
                size = int(attribute(attachment, "size", 0) or 0)
                data = attachment.read_buffer(size) if size else b""
                return summary.name, summary.mime_type, bytes(data)
            except Exception:
                return None
