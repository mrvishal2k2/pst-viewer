from __future__ import annotations

from pathlib import Path


class ArchiveOpenError(Exception):
    def __init__(self, code: str, message: str, status: int = 422):
        super().__init__(message)
        self.code = code
        self.status = status

    def detail(self) -> dict[str, str]:
        return {"code": self.code, "message": str(self)}


def validate_archive(path: Path) -> None:
    if path.suffix.casefold() not in {".pst", ".ost"}:
        raise ArchiveOpenError("invalid_format", "Select an Outlook .pst or .ost file.")
    try:
        with path.open("rb") as stream:
            header = stream.read(564)
    except FileNotFoundError as error:
        raise ArchiveOpenError(
            "not_found", "That archive no longer exists. Check its location.", 404
        ) from error
    except PermissionError as error:
        raise ArchiveOpenError(
            "permission_denied",
            "Permission denied. Grant read access or copy the archive to a readable location.",
            403,
        ) from error
    except (OSError, ValueError) as error:
        raise ArchiveOpenError(
            "unreadable_file",
            "The archive cannot be read. Select a local file and check access permissions.",
        ) from error
    if header[:4] != b"!BDN":
        raise ArchiveOpenError(
            "invalid_format",
            "This is not an Outlook PST/OST archive, or its file header is damaged.",
        )
    if len(header) < 12:
        raise ArchiveOpenError(
            "corrupt_archive",
            "The archive is truncated. Restore a complete copy or repair a copy with Outlook SCANPST.",
        )
    version = int.from_bytes(header[10:12], "little")
    if version not in {14, 15, 23, 36}:
        raise ArchiveOpenError(
            "unsupported_version",
            f"This archive format (version {version}) is not supported by the parser.",
        )
    if len(header) < (512 if version in {14, 15} else 564):
        raise ArchiveOpenError(
            "corrupt_archive",
            "The archive is truncated. Restore a complete copy or repair a copy with Outlook SCANPST.",
        )
    encryption = header[0x1CD if version in {14, 15} else 0x201]
    if encryption not in {0, 1, 2}:
        raise ArchiveOpenError(
            "unsupported_encryption",
            "This archive uses an unsupported encryption method, or has a damaged header. Export a new PST with Outlook.",
        )
