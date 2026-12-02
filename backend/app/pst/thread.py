from __future__ import annotations

import hashlib
import re
from typing import Any

PREFIX = re.compile(
    r"^\s*(?:(?:re|fw|fwd|aw|sv|vs|enc|tr|ref|antw|rv)\s*(?:\[\d+\])?\s*:\s*)+",
    re.IGNORECASE,
)
STATUS_PREFIX = re.compile(
    r"^\s*(?:accepted|declined|tentative|canceled|cancelled|updated|new time|"
    r"meeting request|automatic reply|auto[- ]?reply|out of office|undeliverable|"
    r"read receipt|delivered|delivery status notification)\s*:\s*",
    re.IGNORECASE,
)
TAG_PREFIX = re.compile(r"^\s*(?:\[[^\]]{1,40}\]\s*)+")

THREADABLE_KINDS = {"mail", "meeting"}


def normalize_subject(subject: str) -> str:
    value = (subject or "").strip()
    previous = None
    while value and value != previous:
        previous = value
        value = PREFIX.sub("", value)
        value = STATUS_PREFIX.sub("", value)
        value = TAG_PREFIX.sub("", value)
        value = value.strip()
    value = re.sub(r"\s+", " ", value).casefold()
    return "" if value == "(no subject)" else value


def conversation_key(topic: str, subject: str, message_id: str, kind: str) -> str:
    if kind not in THREADABLE_KINDS:
        return f"solo:{message_id}"
    basis = normalize_subject(topic) or normalize_subject(subject)
    if not basis:
        return f"solo:{message_id}"
    return "conv:" + hashlib.sha1(basis.encode("utf-8", "replace")).hexdigest()[:16]


def _earliest(records: list[Any]) -> Any:
    dated = [
        (record.sent_at or record.received_at, record)
        for record in records
    ]
    dated = [entry for entry in dated if entry[0] is not None]
    if not dated:
        return records[0]
    return min(dated, key=lambda entry: entry[0])[1]


def assign_thread_keys(records: list) -> None:
    """Give every record a stable conversation key.

    References/In-Reply-To link replies to an earlier message even when the
    subject changed; everything else falls back to the subject grouping. Keys
    are written onto the records so a filtered query never splits a thread that
    the full index joined.
    """
    by_internet_id = {
        record.internet_message_id: record
        for record in records
        if record.kind in THREADABLE_KINDS and record.internet_message_id
    }

    parent: dict[str, str] = {}

    def find(node: str) -> str:
        root = node
        while parent.get(root, root) != root:
            root = parent[root]
        while parent.get(node, node) != root:
            parent[node], node = root, parent[node]
        return root

    def union(left: str, right: str) -> None:
        left_root, right_root = find(left), find(right)
        if left_root != right_root:
            parent[right_root] = left_root

    for record in records:
        parent.setdefault(record.id, record.id)
        if record.kind not in THREADABLE_KINDS:
            continue
        for reference in record.references:
            linked = by_internet_id.get(reference)
            if linked is not None and linked.kind in THREADABLE_KINDS:
                union(record.id, linked.id)

    components: dict[str, list] = {}
    for record in records:
        components.setdefault(find(record.id), []).append(record)

    for members in components.values():
        threadable = [record for record in members if record.kind in THREADABLE_KINDS]
        for record in members:
            if record.kind not in THREADABLE_KINDS:
                record.conversation_key = f"solo:{record.id}"
        if not threadable:
            continue
        root = _earliest(threadable)
        key = conversation_key(root.conversation_topic, root.subject, root.id, root.kind)
        for record in threadable:
            record.conversation_key = key


def group_threads(records: list) -> dict[str, list]:
    grouped: dict[str, list] = {}
    for record in records:
        grouped.setdefault(record.conversation_key, []).append(record)
    return grouped
