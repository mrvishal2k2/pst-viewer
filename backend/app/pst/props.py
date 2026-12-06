from __future__ import annotations

import struct
import uuid
from datetime import UTC, datetime, timedelta
from typing import Any

FILETIME_EPOCH = datetime(1601, 1, 1, tzinfo=UTC)

# Property-set GUIDs used by Outlook's named properties.  Named property ids are
# assigned per archive, so they must be resolved through the name-to-id map.
PSETID_APPOINTMENT = "00062002-0000-0000-c000-000000000046"
PSETID_TASK = "00062003-0000-0000-c000-000000000046"
PSETID_ADDRESS = "00062004-0000-0000-c000-000000000046"
PSETID_COMMON = "00062008-0000-0000-c000-000000000046"
PS_PUBLIC_STRINGS = "00020329-0000-0000-c000-000000000046"


def attribute(item: Any, name: str, default: Any = None) -> Any:
    """Read a pypff attribute, tolerating the many OSError paths it raises."""
    try:
        return getattr(item, name, default)
    except Exception:
        return default


def as_text(value: Any) -> str:
    if value is None:
        return ""
    if isinstance(value, str):
        return value
    if not isinstance(value, bytes):
        return str(value)
    if value.startswith(b"\xff\xfe"):
        return value.decode("utf-16-le", errors="replace").lstrip("\ufeff").rstrip("\x00")
    if value.startswith(b"\xfe\xff"):
        return value.decode("utf-16-be", errors="replace").lstrip("\ufeff").rstrip("\x00")
    trimmed = value.rstrip(b"\x00")
    head = trimmed[:200]
    if b"\x00" in head:
        # NUL-heavy payloads are UTF-16; decide the byte order from the NUL positions.
        odd_nuls = head[1::2].count(0)
        even_nuls = head[0::2].count(0)
        encoding = "utf-16-le" if odd_nuls >= even_nuls else "utf-16-be"
        return value.decode(encoding, errors="replace").rstrip("\x00")
    for encoding in ("utf-8", "cp1252", "latin-1"):
        try:
            return trimmed.decode(encoding)
        except UnicodeDecodeError:
            continue
    return trimmed.decode("utf-8", errors="replace")


def _property_id(entry: Any) -> int | None:
    try:
        value = int(attribute(entry, "entry_type", -1))
    except (TypeError, ValueError):
        return None
    if value < 0:
        return None
    # entry_type packs the property id in the high word for tagged properties.
    return value >> 16 if value > 0xFFFF else value


def _values_of(entry: Any) -> dict[str, Any]:
    values: dict[str, Any] = {}
    for field in (
        "data_as_string",
        "data_as_integer",
        "data_as_boolean",
        "data_as_floating_point",
        "data",
    ):
        try:
            value = getattr(entry, field)
        except Exception:
            continue
        if value is not None:
            values[field] = value
    return values


def _record_set_properties(item: Any) -> dict[int, dict[str, Any]]:
    collected: dict[int, dict[str, Any]] = {}
    try:
        record_set_count = int(attribute(item, "number_of_record_sets", 0) or 0)
    except (TypeError, ValueError):
        return collected
    for record_index in range(record_set_count):
        try:
            record_set = item.get_record_set(record_index)
            entry_count = int(attribute(record_set, "number_of_entries", 0) or 0)
        except Exception:
            continue
        for entry_index in range(entry_count):
            try:
                entry = record_set.get_entry(entry_index)
            except Exception:
                continue
            property_id = _property_id(entry)
            if property_id is None:
                continue
            values = _values_of(entry)
            if values:
                collected[property_id] = values
    return collected


def properties(item: Any) -> dict[int, dict[str, Any]]:
    """Map property id -> available typed values for one pypff item.

    Messages and attachments expose record sets, but recipients do not: Outlook
    stores recipient properties as bare entries. Reading entries directly keeps
    the same property ids available for every item type.
    """
    collected = _record_set_properties(item)
    if collected:
        return collected
    try:
        entry_count = int(attribute(item, "number_of_entries", 0) or 0)
    except (TypeError, ValueError):
        return collected
    for entry_index in range(entry_count):
        try:
            entry = item.get_entry(entry_index)
        except Exception:
            continue
        property_id = _property_id(entry)
        if property_id is None:
            continue
        values = _values_of(entry)
        if values:
            collected[property_id] = values
    return collected


def named_property_ids(pst_file: Any) -> dict[tuple[str, str | int], int]:
    """Map (property-set GUID, long id) to the local property id of one archive.

    Outlook assigns ids in the 0x8000-0xFFFF range per file, so the same
    property can have a different id in another PST.  Reading the name-to-id map
    avoids hard-coding this archive's numbering.
    """
    output: dict[tuple[str, str | int], int] = {}
    try:
        name_map = pst_file.get_name_to_id_map()
        record_set = name_map.get_record_set(0)
    except Exception:
        return output

    blobs: dict[int, bytes] = {}
    try:
        entry_count = int(attribute(record_set, "number_of_entries", 0) or 0)
    except (TypeError, ValueError):
        return output
    for index in range(min(entry_count, 8)):
        try:
            entry = record_set.get_entry(index)
            entry_type = int(attribute(entry, "entry_type", -1))
            data = attribute(entry, "data")
        except Exception:
            continue
        if entry_type >= 0 and isinstance(data, bytes):
            blobs[entry_type] = data

    # 1 = next id, 2 = class identifiers (GUIDs), 3 = entries, 4 = strings.
    class_ids = blobs.get(2, b"")
    entries = blobs.get(3, b"")
    strings = blobs.get(4, b"")
    if not entries or len(entries) % 8 or not class_ids:
        return output

    def guid_at(position: int) -> str:
        chunk = class_ids[position * 16 : (position + 1) * 16]
        try:
            return str(uuid.UUID(bytes_le=chunk))
        except ValueError:
            return ""

    def string_at(offset: int) -> str:
        if offset + 4 > len(strings):
            return ""
        length = struct.unpack_from("<I", strings, offset)[0]
        if length <= 0 or offset + 4 + length > len(strings):
            return ""
        raw = strings[offset + 4 : offset + 4 + length]
        return raw.decode("utf-16-le", errors="replace").rstrip("\x00")

    for offset in range(0, len(entries), 8):
        value, entry_type, number = struct.unpack_from("<IHH", entries, offset)
        local_id = 0x8000 + number
        if entry_type & 1:
            name = string_at(value)
            if name:
                output[(PS_PUBLIC_STRINGS, value)] = local_id
                # A name lookup is easier to use than a string-table offset.
                output[(PS_PUBLIC_STRINGS, name.casefold())] = local_id
            continue
        if entry_type == 5:
            output[(PS_PUBLIC_STRINGS, value)] = local_id
            continue
        if entry_type <= 5:
            continue
        guid = guid_at(entry_type // 2 - 3)
        if guid:
            output[(guid, value)] = local_id
    return output


def float_of(raw: dict[str, Any] | None) -> float | None:
    if not raw:
        return None
    value = raw.get("data_as_floating_point")
    if value is not None:
        try:
            return float(value)
        except (TypeError, ValueError):
            pass
    data = raw.get("data")
    if isinstance(data, bytes) and len(data) == 8:
        try:
            return struct.unpack("<d", data)[0]
        except struct.error:
            return None
    return None


def text_of(raw: dict[str, Any] | None) -> str:
    if not raw:
        return ""
    value = raw.get("data_as_string")
    if value is not None:
        return as_text(value).strip()
    value = raw.get("data")
    if isinstance(value, bytes):
        return as_text(value).strip()
    return ""


def int_of(raw: dict[str, Any] | None) -> int | None:
    if not raw:
        return None
    for field in ("data_as_integer", "data_as_size", "data_as_boolean"):
        value = raw.get(field)
        if value is None:
            continue
        try:
            return int(value)
        except (TypeError, ValueError):
            continue
    return None


def prop_text(props: dict[int, dict[str, Any]], *ids: int) -> str:
    for property_id in ids:
        value = text_of(props.get(property_id))
        if value:
            return value
    return ""


def prop_int(props: dict[int, dict[str, Any]], *ids: int) -> int | None:
    for property_id in ids:
        value = int_of(props.get(property_id))
        if value is not None:
            return value
    return None


def filetime_to_datetime(value: int | None) -> datetime | None:
    if not value or value < 10**15:
        return None
    try:
        return FILETIME_EPOCH + timedelta(microseconds=value // 10)
    except (OverflowError, ValueError):
        return None


def as_datetime(value: Any) -> datetime | None:
    if isinstance(value, datetime):
        return value.replace(tzinfo=UTC) if value.tzinfo is None else value
    return None


def looks_like_email(value: str) -> bool:
    return "@" in value and "/" not in value and " " not in value.strip()


def strip_brackets(value: str) -> str:
    return value.strip().strip("<>").strip()
