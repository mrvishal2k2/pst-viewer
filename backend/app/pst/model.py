from __future__ import annotations

from dataclasses import dataclass, field
from datetime import UTC, datetime
from typing import Any, Literal

ItemKind = Literal["mail", "meeting", "appointment", "contact", "task", "note", "other"]


@dataclass(slots=True)
class AttachmentSummary:
    id: str
    name: str
    size: int
    mime_type: str
    content_id: str
    inline: bool

    def to_dict(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "name": self.name,
            "size": self.size,
            "mime_type": self.mime_type,
            "inline": self.inline,
        }


@dataclass(slots=True)
class MessageRecord:
    id: str
    folder_id: str
    folder_path: str
    index: int
    subject: str
    sender_name: str
    sender_email: str
    to: list[str]
    cc: list[str]
    sent_at: datetime | None
    received_at: datetime | None
    is_read: bool
    importance: str
    kind: ItemKind
    message_class: str
    size: int
    has_attachments: bool
    attachment_names: list[str]
    attachments: list[AttachmentSummary]
    conversation_key: str
    conversation_topic: str
    snippet: str
    search_text: str
    body_kind: str
    internet_message_id: str
    start_at: datetime | None = None
    end_at: datetime | None = None
    location: str = ""
    organizer: str = ""
    is_recurring: bool = False
    is_all_day: bool = False
    flag_status: str = ""
    contact_name: str = ""
    contact_email: str = ""
    contact_phone: str = ""
    contact_mobile: str = ""
    contact_company: str = ""
    contact_title: str = ""
    contact_department: str = ""
    contact_office: str = ""
    contact_manager: str = ""
    task_status: str = ""
    task_percent: float | None = None
    task_owner: str = ""
    is_complete: bool = False
    completed_at: datetime | None = None
    references: list[str] = field(default_factory=list)
    recurrence: dict[str, Any] | None = None

    def summary(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "folder_id": self.folder_id,
            "folder_path": self.folder_path,
            "subject": self.subject,
            "sender_name": self.sender_name,
            "sender_email": self.sender_email,
            "sent_at": self.sent_at.isoformat() if self.sent_at else None,
            "received_at": self.received_at.isoformat() if self.received_at else None,
            "is_read": self.is_read,
            "importance": self.importance,
            "kind": self.kind,
            "message_class": self.message_class,
            "size": self.size,
            "has_attachments": self.has_attachments,
            "attachment_count": sum(1 for item in self.attachments if not item.inline),
            "inline_attachment_count": sum(1 for item in self.attachments if item.inline),
            "attachment_names": self.attachment_names,
            "snippet": self.snippet,
            "to": self.to,
            "cc": self.cc,
            "start_at": self.start_at.isoformat() if self.start_at else None,
            "end_at": self.end_at.isoformat() if self.end_at else None,
            "location": self.location,
            "organizer": self.organizer,
            "is_recurring": self.is_recurring,
            "is_all_day": self.is_all_day,
            "flag_status": self.flag_status,
            "contact_name": self.contact_name,
            "contact_email": self.contact_email,
            "contact_phone": self.contact_phone,
            "contact_mobile": self.contact_mobile,
            "contact_company": self.contact_company,
            "contact_title": self.contact_title,
            "contact_department": self.contact_department,
            "contact_office": self.contact_office,
            "contact_manager": self.contact_manager,
            "task_status": self.task_status,
            "task_percent": self.task_percent,
            "task_owner": self.task_owner,
            "is_complete": self.is_complete,
            "completed_at": self.completed_at.isoformat() if self.completed_at else None,
            "recurrence": self.recurrence,
        }


@dataclass(slots=True)
class FolderRecord:
    id: str
    name: str
    path: str
    parent_id: str | None
    index_path: tuple[int, ...]
    children: list[FolderRecord] = field(default_factory=list)
    message_count: int = 0
    unread_count: int = 0
    kind_counts: dict[str, int] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "name": self.name,
            "path": self.path,
            "parent_id": self.parent_id,
            "message_count": self.message_count,
            "unread_count": self.unread_count,
            "kind_counts": self.kind_counts,
            "children": [child.to_dict() for child in self.children],
        }


@dataclass(slots=True)
class ThreadGroup:
    key: str
    subject: str
    messages: list[MessageRecord]

    def summary(self) -> dict[str, Any]:
        floor = datetime.min.replace(tzinfo=UTC)
        ordered = sorted(self.messages, key=lambda m: (m.sent_at or m.received_at or floor))
        latest = ordered[-1]
        participants: list[str] = []
        for message in ordered:
            name = message.sender_name or message.sender_email
            if name and name not in participants:
                participants.append(name)
        unread = sum(1 for message in ordered if not message.is_read)
        latest_at = latest.sent_at or latest.received_at
        return {
            "key": self.key,
            "subject": latest.subject,
            "message_count": len(ordered),
            "unread_count": unread,
            "participants": participants[:6],
            "snippet": latest.snippet,
            "latest_at": latest_at.isoformat() if latest_at else None,
            "has_attachments": any(message.has_attachments for message in ordered),
            "attachment_names": [name for message in ordered for name in message.attachment_names][:6],
            "message_ids": [message.id for message in ordered],
            "folder_path": latest.folder_path,
            "is_read": unread == 0,
            "important": any(message.importance == "high" for message in ordered),
        }
