from __future__ import annotations

import contextlib
import gzip
import hashlib
import json
import uuid
from dataclasses import asdict, fields
from datetime import datetime
from pathlib import Path
from typing import Any

from ..paths import data_dir, protect_dir, protect_file
from .model import AttachmentSummary, MessageRecord

CACHE_VERSION = 7


def _cache_file(path: Path) -> Path:
    key = hashlib.sha1(str(path.resolve()).encode("utf-8")).hexdigest()[:20]
    return data_dir() / "cache" / f"{key}.json.gz"


def _encode(record: MessageRecord) -> dict[str, Any]:
    payload: dict[str, Any] = {}
    for field in fields(record):
        value = getattr(record, field.name)
        if isinstance(value, datetime):
            payload[field.name] = {"__datetime__": value.isoformat()}
        elif field.name == "attachments":
            payload[field.name] = [asdict(attachment) for attachment in value]
        else:
            payload[field.name] = value
    return payload


def _decode(payload: dict[str, Any]) -> MessageRecord:
    values = dict(payload)
    values["attachments"] = [AttachmentSummary(**item) for item in values.get("attachments", [])]
    for field in fields(MessageRecord):
        value = values.get(field.name)
        if isinstance(value, dict) and "__datetime__" in value:
            values[field.name] = datetime.fromisoformat(value["__datetime__"])
    return MessageRecord(**values)


def load(path: Path) -> list[MessageRecord] | None:
    """Return cached records for this exact file revision, or None."""
    cache_file = _cache_file(path)
    if not cache_file.is_file():
        return None
    try:
        stat = path.stat()
        with gzip.open(cache_file, "rt", encoding="utf-8") as handle:
            payload = json.load(handle)
        if not isinstance(payload, dict) or not isinstance(payload.get("records"), list):
            return None
        if not all(isinstance(item, dict) for item in payload["records"]):
            return None
        if (
            payload.get("version") != CACHE_VERSION
            or payload.get("path") != str(path.resolve())
            or payload.get("size") != stat.st_size
            or payload.get("mtime") != stat.st_mtime_ns
        ):
            return None
        return [_decode(item) for item in payload.get("records", [])]
    except (OSError, EOFError, ValueError, TypeError, KeyError, json.JSONDecodeError):
        return None


def save(path: Path, records: list[MessageRecord]) -> None:
    cache_file = _cache_file(path)
    try:
        stat = path.stat()
    except OSError:
        return
    payload = {
        "version": CACHE_VERSION,
        "path": str(path.resolve()),
        "size": stat.st_size,
        "mtime": stat.st_mtime_ns,
        "records": [_encode(record) for record in records],
    }
    temporary = cache_file.with_suffix(f".{uuid.uuid4().hex}.tmp")
    try:
        cache_file.parent.mkdir(parents=True, exist_ok=True)
        protect_dir(cache_file.parent)
        with temporary.open("xb") as raw:
            protect_file(temporary)
            with gzip.open(raw, "wt", encoding="utf-8") as handle:
                json.dump(payload, handle, ensure_ascii=False)
        temporary.replace(cache_file)
        protect_file(cache_file)
    except OSError:
        with contextlib.suppress(OSError):
            temporary.unlink(missing_ok=True)
