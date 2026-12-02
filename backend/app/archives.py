from __future__ import annotations

import contextlib
import json
import logging
import threading
import uuid
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

from .paths import data_dir, protect_file
from .pst.errors import ArchiveOpenError, validate_archive
from .pst.reader import PstArchive

logger = logging.getLogger(__name__)


@dataclass
class Session:
    archive: PstArchive
    users: int = 0
    closing: bool = False


class ArchiveManager:
    """Own independent readers; request leases keep closing files alive until work finishes."""

    max_open = 5

    def __init__(self) -> None:
        self._lock = threading.RLock()
        self._sessions: dict[str, Session] = {}
        self._active: str | None = None
        self.empty = PstArchive()
        self.startup_error: dict[str, str] | None = None
        self._recent: list[str] = []
        try:
            saved = json.loads((data_dir() / "recent_archives.json").read_text(encoding="utf-8"))
            if isinstance(saved, list):
                self._recent = list(dict.fromkeys(x for x in saved if isinstance(x, str)))[:10]
        except (OSError, ValueError):
            pass

    def _remember(self, path: Path) -> None:
        value = str(path)
        self._recent = [value, *(p for p in self._recent if p != value)][:10]
        try:
            target = data_dir() / "recent_archives.json"
            temporary = target.with_suffix(f".{uuid.uuid4().hex}.tmp")
            try:
                with temporary.open("x", encoding="utf-8") as handle:
                    protect_file(temporary)
                    json.dump(self._recent, handle, ensure_ascii=False)
                temporary.replace(target)
            finally:
                temporary.unlink(missing_ok=True)
            marker = data_dir() / "last_path"
            with marker.open("w", encoding="utf-8") as handle:
                protect_file(marker)
                handle.write(value)
        except OSError:
            logger.warning("Could not save recent archive paths")

    def open(self, path: Path) -> dict:
        try:
            path = path.expanduser().resolve()
        except (OSError, ValueError, RuntimeError) as error:
            raise ArchiveOpenError(
                "unreadable_file", "The archive path cannot be resolved."
            ) from error
        with self._lock:
            for key, session in self._sessions.items():
                if session.archive.path == path:
                    return self.activate(key)
            if len(self._sessions) >= self.max_open:
                raise ArchiveOpenError(
                    "archive_limit",
                    f"Up to {self.max_open} archives can be open. Close one before opening another.",
                    409,
                )
            validate_archive(path)
            candidate = PstArchive()
            try:
                candidate.open(path)
            except Exception as error:
                candidate.close()
                if isinstance(error, ArchiveOpenError):
                    raise
                if isinstance(error, PermissionError):
                    raise ArchiveOpenError(
                        "permission_denied",
                        "The archive is not readable. Check its file permissions.",
                        403,
                    ) from error
                raise ArchiveOpenError(
                    "corrupt_archive",
                    "The parser could not open this archive. It may be damaged or unsupported. Try a complete copy or repair a copy with Outlook SCANPST; your open archives are unchanged.",
                ) from error
            key = uuid.uuid4().hex
            candidate.session_id = key
            self._sessions[key] = Session(candidate)
            self._active = key
            self.startup_error = None
            candidate.start_index()
            self._remember(path)
            return candidate.status()

    def activate(self, key: str) -> dict:
        with self._lock:
            session = self._sessions.get(key)
            if session is None:
                raise ArchiveOpenError(
                    "archive_closed",
                    "This archive has been closed. Open it again to continue.",
                    404,
                )
            self._active = key
            if session.archive.path:
                self._remember(session.archive.path)
            return session.archive.status()

    def snapshot(self) -> dict:
        with self._lock:
            return {
                "active_id": self._active,
                "archives": [session.archive.status() for session in self._sessions.values()],
                "recent": [{"path": path, "name": Path(path).name} for path in self._recent],
                "startup_error": self.startup_error,
                "max_open": self.max_open,
            }

    @contextlib.contextmanager
    def lease(self, key: str | None = None) -> Iterator[PstArchive]:
        with self._lock:
            selected = key if key is not None else self._active
            session = self._sessions.get(selected or "")
            if session is None and key is not None:
                raise ArchiveOpenError(
                    "archive_closed",
                    "This archive has been closed. Open it again to continue.",
                    404,
                )
            if session:
                session.users += 1
        try:
            yield session.archive if session else self.empty
        finally:
            if session:
                with self._lock:
                    session.users -= 1
                    dispose = session.closing and session.users == 0
                if dispose:
                    session.archive.close()

    def close(self, key: str) -> None:
        with self._lock:
            session = self._sessions.pop(key, None)
            if session is None:
                raise ArchiveOpenError("archive_closed", "This archive is already closed.", 404)
            session.closing = True
            if self._active == key:
                self._active = next(reversed(self._sessions), None)
            dispose = session.users == 0
            if self._active:
                path = self._sessions[self._active].archive.path
                if path:
                    self._remember(path)
            else:
                # Explicitly closing the last file should not reopen it on next startup.
                with contextlib.suppress(OSError):
                    (data_dir() / "last_path").unlink(missing_ok=True)
        if dispose:
            session.archive.close()

    def close_all(self) -> None:
        with self._lock:
            sessions = list(self._sessions.values())
            self._sessions.clear()
            self._active = None
            for session in sessions:
                session.closing = True
        for session in sessions:
            if session.users == 0:
                session.archive.close()
