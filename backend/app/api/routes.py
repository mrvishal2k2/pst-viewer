from __future__ import annotations

import importlib.util
import json
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path
from typing import Annotated, BinaryIO, Literal, cast

from fastapi import APIRouter, Depends, HTTPException, Query, Request, Response
from fastapi.responses import StreamingResponse
from pydantic import BaseModel, Field
from starlette.background import BackgroundTask

from ..archives import ArchiveManager
from ..pst import batch, export, pdf, preview
from ..pst.errors import ArchiveOpenError
from ..pst.reader import PstArchive


def lease_archive(request: Request):
    manager = getattr(request.app.state, "archives", None)
    if manager is None or request.url.path in {"/api/open", "/api/health", "/api/pick"} or request.url.path.startswith("/api/archives"):
        yield
        return
    try:
        with manager.lease(request.query_params.get("archive_id")) as pst:
            request.state.archive = pst
            yield
    except ArchiveOpenError as error:
        raise HTTPException(status_code=error.status, detail=error.detail()) from error


router = APIRouter(prefix="/api", dependencies=[Depends(lease_archive)])

PREVIEW_INLINE = ("image/", "text/plain", "application/pdf", "application/json", "text/csv")
MAX_PREVIEW_BYTES = 50_000_000


def is_inline_preview(mime_type: str) -> bool:
    """SVG can carry script, so it is always downloaded instead of opened inline."""
    base = (mime_type or "").split(";", 1)[0].strip().lower()
    return base.startswith(PREVIEW_INLINE) and base != "image/svg+xml"


def archive(request: Request) -> PstArchive:
    if hasattr(request.state, "archive"):
        return request.state.archive
    return request.app.state.archive


def archive_manager(request: Request) -> ArchiveManager:
    return request.app.state.archives


def session_action(action):
    try:
        return action()
    except ArchiveOpenError as error:
        raise HTTPException(status_code=error.status, detail=error.detail()) from error


def _parse_date(value: str | None, *, end_of_day: bool = False) -> datetime | None:
    if not value:
        return None
    text = value.strip()
    date_only = "T" not in text and " " not in text
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    try:
        parsed = datetime.fromisoformat(text)
    except ValueError as error:
        raise HTTPException(status_code=422, detail=f"Invalid date: {value}") from error
    if end_of_day and (date_only or (parsed.hour == 23 and parsed.minute == 59 and parsed.second == 59 and parsed.microsecond == 0)):
        parsed = parsed.replace(hour=23, minute=59, second=59, microsecond=999999)
    return parsed.replace(tzinfo=UTC) if parsed.tzinfo is None else parsed


def _bool(value: bool | None) -> bool | None:
    return value


def _export_basename(pst: PstArchive, folder_id: str | None, query: str) -> str:
    if folder_id:
        folder = pst.folder(folder_id)
        if folder is not None:
            return export.safe_filename(folder.name, "mail-export")
    if query:
        return "search-export"
    return "all-mail"


def _render_eml(pst: PstArchive, record) -> bytes:
    detail = pst.detail(record.id, for_export=True)
    if detail is None or detail.get("unavailable"):
        raise HTTPException(status_code=422, detail="This item's source content is unavailable; export was stopped to avoid an incomplete mail file.")
    content_ids = {item.id: item.content_id for item in record.attachments}
    attachments = []
    for item in detail.get("attachments", []):
        content = pst.attachment(record.id, item["id"])
        if content is None:
            raise HTTPException(status_code=422, detail="An attachment could not be read; export was stopped to avoid dropping it silently.")
        name, mime_type, data = content
        attachments.append((name, mime_type, data, content_ids.get(item["id"], "")))
    body_text = "\n\n".join(
        part for part in (detail.get("body_text"), detail.get("quoted_text")) if part
    )
    body_html = "\n".join(
        part for part in (detail.get("body_html"), detail.get("quoted_html")) if part
    )
    return export.build_eml(
        record,
        body_text,
        body_html,
        attachments,
    )


def _stream(handle, media_type: str, filename: str, cleanup) -> StreamingResponse:
    def chunks():
        handle.seek(0)
        while chunk := handle.read(256 * 1024):
            yield chunk

    return StreamingResponse(
        chunks(),
        media_type=media_type,
        headers={
            "Content-Disposition": export.content_disposition("attachment", filename),
            "Cache-Control": "no-store",
        },
        background=BackgroundTask(cleanup),
    )


@router.get("/health")
def health() -> dict[str, str]:
    return {"status": "ok"}


@router.get("/overview")
def overview(request: Request) -> dict:
    pst = archive(request)
    return {"status": pst.status(), "folders": pst.folder_tree()}


class OpenArchive(BaseModel):
    path: str = Field(min_length=1, max_length=32768, strict=True)


@router.post("/open")
def open_pst(payload: OpenArchive, request: Request) -> dict:
    raw = payload.path.strip()
    if not raw:
        raise HTTPException(status_code=422, detail="Enter the path to a .pst or .ost file.")
    candidate = Path(raw)
    if not candidate.exists() and len(raw) >= 2 and raw[0] == raw[-1] and raw[0] in {"'", '"'}:
        unquoted = raw[1:-1].strip()
        if not unquoted:
            raise HTTPException(status_code=422, detail="Enter the path to a .pst or .ost file.")
        candidate = Path(unquoted)
    return session_action(lambda: archive_manager(request).open(candidate))


@router.get("/archives")
def list_archives(request: Request) -> dict:
    return archive_manager(request).snapshot()


@router.post("/archives/{archive_id}/activate")
def activate_archive(archive_id: str, request: Request) -> dict:
    return session_action(lambda: archive_manager(request).activate(archive_id))


@router.delete("/archives/{archive_id}", status_code=204)
def close_archive(archive_id: str, request: Request) -> Response:
    session_action(lambda: archive_manager(request).close(archive_id))
    return Response(status_code=204)


def _pick_tkinter() -> str:
    import tkinter
    from tkinter import filedialog

    root = tkinter.Tk()
    root.withdraw()
    root.attributes("-topmost", True)
    try:
        return filedialog.askopenfilename(
            title="Open Outlook data file",
            filetypes=[("Outlook data file", "*.pst *.ost"), ("All files", "*.*")],
        )
    finally:
        root.destroy()


def _has_macos_appkit() -> bool:
    return importlib.util.find_spec("AppKit") is not None


def _pick_macos_appkit() -> str:
    repo_root = Path(__file__).resolve().parents[3]
    result = subprocess.run(
        [sys.executable, "-m", "backend.app.api.macos_picker"],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        timeout=300,
    )
    if result.returncode != 0:
        raise RuntimeError(
            result.stderr.strip() or f"macOS file picker exited with status {result.returncode}"
        )
    lines = [line.strip() for line in result.stdout.splitlines() if line.strip()]
    if not lines:
        raise RuntimeError("macOS file picker returned no selection output")
    payload = json.loads(lines[-1])
    path = payload.get("path", "") if isinstance(payload, dict) else ""
    return str(path).strip()


def _pick_native_dialog() -> str:
    system = platform.system()
    if system == "Darwin":
        if _has_macos_appkit():
            return _pick_macos_appkit()
        script = 'POSIX path of (choose file with prompt "Open an Outlook .pst or .ost file")'
        result = subprocess.run(
            ["osascript", "-e", "activate", "-e", script],
            capture_output=True,
            text=True,
            timeout=300,
        )
        if result.returncode == 0:
            return result.stdout.rstrip("\r\n").strip()
        stderr = result.stderr.strip()
        if "-128" in stderr or "user canceled" in stderr.lower():
            return ""
        raise RuntimeError(stderr or f"osascript exited with status {result.returncode}")
    if system == "Windows":
        script = (
            "Add-Type -AssemblyName System.Windows.Forms;"
            "$dialog = New-Object System.Windows.Forms.OpenFileDialog;"
            "$dialog.Filter = 'Outlook data file|*.pst;*.ost|All files|*.*';"
            "$dialog.Title = 'Open Outlook data file';"
            "if ($dialog.ShowDialog() -eq 'OK') { $dialog.FileName }"
        )
        result = subprocess.run(
            ["powershell", "-NoProfile", "-Command", script],
            capture_output=True,
            text=True,
            timeout=300,
        )
        if result.returncode != 0:
            raise RuntimeError(
                result.stderr.strip() or f"PowerShell exited with status {result.returncode}"
            )
        return result.stdout.rstrip("\r\n").strip()

    if shutil.which("zenity"):
        result = subprocess.run(
            [
                "zenity",
                "--file-selection",
                "--title=Open Outlook data file",
                "--file-filter=Outlook data file | *.pst *.ost",
            ],
            capture_output=True,
            text=True,
            timeout=300,
        )
    else:
        result = subprocess.run(
            [
                "kdialog",
                "--getopenfilename",
                str(Path.home()),
                "*.pst *.ost|Outlook data file",
            ],
            capture_output=True,
            text=True,
            timeout=300,
        )
    if result.returncode == 0:
        return result.stdout.rstrip("\r\n").strip()
    stderr = result.stderr.strip()
    if result.returncode == 1 and not stderr:
        return ""
    raise RuntimeError(stderr or f"File dialog exited with status {result.returncode}")


# The desktop shell installs a picker that runs on the GUI main thread. Tk cannot
# be created from a request thread on macOS: it instantiates an NSWindow and
# aborts the process rather than raising, so it is never tried there.
_desktop_picker: Callable[[], str] | None = None


def set_file_picker(picker: Callable[[], str]) -> None:
    global _desktop_picker
    _desktop_picker = picker


def _available_picker() -> Callable[[], str] | None:
    if _desktop_picker is not None:
        return _desktop_picker
    if platform.system() == "Darwin" and (_has_macos_appkit() or shutil.which("osascript")):
        return _pick_native_dialog
    if platform.system() == "Windows" and shutil.which("powershell"):
        return _pick_native_dialog
    if platform.system() == "Linux":
        if shutil.which("zenity") or shutil.which("kdialog"):
            return _pick_native_dialog
        return _pick_tkinter
    return None


@router.post("/pick")
def pick_file() -> dict:
    picker = _available_picker()
    if picker is None:
        raise HTTPException(
            status_code=501,
            detail="No native picker is available here. Type the file path instead.",
        )
    try:
        selected = picker()
    except Exception as error:  # a missing dialog tool should not fail the request
        raise HTTPException(
            status_code=501,
            detail=f"The file picker could not open. Type the file path instead. ({error})",
        ) from error
    return {"path": selected or ""}


@router.post("/close", status_code=204)
def close_pst(request: Request) -> Response:
    pst = archive(request)
    if pst.session_id:
        session_action(lambda: archive_manager(request).close(pst.session_id))
    else:
        pst.close()
    return Response(status_code=204)


@router.get("/status")
def status(request: Request) -> dict:
    return archive(request).status()


@router.get("/folders")
def folders(request: Request) -> list[dict]:
    return archive(request).folder_tree()


@router.get("/threads")
def threads(
    request: Request,
    folder_id: str | None = None,
    query: str = "",
    unread: bool | None = None,
    has_attachments: bool | None = None,
    date_from: str | None = None,
    date_to: str | None = None,
    sort: Literal["newest", "oldest", "largest"] = "newest",
    offset: Annotated[int, Query(ge=0)] = 0,
    limit: Annotated[int, Query(ge=1, le=5000)] = 200,
) -> dict:
    pst = archive(request)
    items = pst.threads(
        folder_id,
        query=query,
        unread=_bool(unread),
        has_attachments=_bool(has_attachments),
        date_from=_parse_date(date_from),
        date_to=_parse_date(date_to, end_of_day=True),
        sort=sort,
    )
    total = len(items)
    message_total = sum(item["message_count"] for item in items)
    window = items[offset : offset + limit]
    return {
        "items": window,
        "total": total,
        "message_total": message_total,
        "offset": offset,
        "limit": limit,
    }


@router.get("/threads/{key}")
def thread(key: str, request: Request) -> dict:
    pst = archive(request)
    records = pst.thread(key)
    if not records and key.startswith("solo:"):
        single = pst.record(key[len("solo:") :])
        records = [single] if single else []
    if not records:
        raise HTTPException(status_code=404, detail="Conversation not found.")
    details = [detail for detail in (pst.detail(record.id) for record in records) if detail]
    return {"key": key, "subject": details[-1]["subject"] if details else "", "messages": details}


@router.get("/messages")
def messages(
    request: Request,
    folder_id: str | None = None,
    kind: str | None = None,
    query: str = "",
    unread: bool | None = None,
    has_attachments: bool | None = None,
    date_from: str | None = None,
    date_to: str | None = None,
    sort: Literal["newest", "oldest", "largest"] = "newest",
    offset: Annotated[int, Query(ge=0)] = 0,
    limit: Annotated[int, Query(ge=1, le=5000)] = 200,
) -> dict:
    pst = archive(request)
    kinds = {value.strip() for value in (kind or "").split(",") if value.strip()} or None
    items = pst.messages(
        folder_id,
        kinds=kinds,
        query=query,
        unread=_bool(unread),
        has_attachments=_bool(has_attachments),
        date_from=_parse_date(date_from),
        date_to=_parse_date(date_to, end_of_day=True),
        sort=sort,
    )
    total = len(items)
    window = items[offset : offset + limit]
    return {
        "items": [item.summary() for item in window],
        "total": total,
        "offset": offset,
        "limit": limit,
    }


@router.get("/messages/{message_id}")
def message(message_id: str, request: Request) -> dict:
    detail = archive(request).detail(message_id)
    if detail is None:
        raise HTTPException(status_code=404, detail="Message not found.")
    return detail


def _pdf_response(pst: PstArchive, records: list, title: str) -> StreamingResponse:
    state = pst.status()
    if state["indexing"]:
        raise HTTPException(status_code=409, detail="Wait for archive indexing to finish before exporting a PDF.")
    if not records:
        raise HTTPException(status_code=404, detail="No readable items match this PDF export.")
    if len(records) > pdf.MAX_ITEMS:
        raise HTTPException(status_code=413, detail=f"PDF export is limited to {pdf.MAX_ITEMS} items. Narrow the folder, search or date range.")
    handle = tempfile.SpooledTemporaryFile(max_size=8 * 1024 * 1024)  # noqa: SIM115
    try:
        def details():
            for record in records:
                item = pst.detail(record.id, for_export=True)
                if item is None:
                    raise HTTPException(status_code=422, detail="An item became unreadable. Refresh the archive and try again.")
                if state.get("warnings") or state.get("error"):
                    item["source_notice"] = "This archive was only partially readable. Skipped or unindexed items are not included."
                yield item

        pdf.write_pdf(details(), cast(BinaryIO, handle), title=title, archive_name=pst.path.name if pst.path else "Archive")
    except pdf.PdfLimitError as error:
        handle.close()
        raise HTTPException(status_code=413, detail=str(error)) from error
    except BaseException:
        handle.close()
        raise
    return _stream(handle, "application/pdf", export.safe_filename(title, "mail-export") + ".pdf", handle.close)


@router.get("/messages/{message_id}/pdf")
def message_pdf(message_id: str, request: Request) -> StreamingResponse:
    pst = archive(request)
    record = pst.record(message_id)
    return _pdf_response(pst, [record] if record else [], record.subject if record else "Message")


@router.get("/threads/{key}/pdf")
def thread_pdf(key: str, request: Request) -> StreamingResponse:
    pst = archive(request)
    records = pst.thread(key)
    if not records and key.startswith("solo:"):
        single = pst.record(key[len("solo:"):])
        records = [single] if single else []
    return _pdf_response(pst, records, records[0].subject if records else "Conversation")


@router.get("/messages/{message_id}/attachments/{attachment_id}/content")
def attachment(message_id: str, attachment_id: str, request: Request) -> Response:
    result = archive(request).attachment(message_id, attachment_id)
    if result is None:
        raise HTTPException(status_code=404, detail="Attachment not found.")
    name, mime_type, data = result
    mime_type = export.media_type(mime_type)
    inline = is_inline_preview(mime_type)
    disposition = "inline" if inline else "attachment"
    return Response(
        content=data,
        media_type=mime_type,
        headers={
            "Content-Disposition": export.content_disposition(disposition, name),
            "Cache-Control": "private, max-age=600",
        },
    )


@router.get("/messages/{message_id}/attachments/{attachment_id}/raw")
def attachment_download(message_id: str, attachment_id: str, request: Request) -> Response:
    result = archive(request).attachment(message_id, attachment_id)
    if result is None:
        raise HTTPException(status_code=404, detail="Attachment not found.")
    name, _mime_type, data = result
    return Response(
        content=data,
        media_type="application/octet-stream",
        headers={"Content-Disposition": export.content_disposition("attachment", name)},
    )


@router.get("/messages/{message_id}/attachments/{attachment_id}/preview")
def attachment_preview(message_id: str, attachment_id: str, request: Request) -> dict:
    pst = archive(request)
    record = pst.record(message_id)
    summary = next(
        (item for item in record.attachments if item.id == attachment_id),
        None,
    ) if record else None
    if summary is not None and summary.size > MAX_PREVIEW_BYTES:
        raise HTTPException(status_code=413, detail="This attachment is too large to preview.")
    result = pst.attachment(message_id, attachment_id)
    if result is None:
        raise HTTPException(status_code=404, detail="Attachment not found.")
    name, mime_type, data = result
    if len(data) > MAX_PREVIEW_BYTES:
        raise HTTPException(status_code=413, detail="This attachment is too large to preview.")
    text = preview.extract_text(name, mime_type, data)
    if text is None:
        raise HTTPException(status_code=415, detail="This file type cannot be previewed as text.")
    return {"name": name, "text": text, "truncated": len(text) >= preview.MAX_CHARS}


@router.get("/messages/{message_id}/eml")
def message_eml(message_id: str, request: Request) -> Response:
    pst = archive(request)
    record = pst.record(message_id)
    if record is None:
        raise HTTPException(status_code=404, detail="Message not found.")
    handle = tempfile.SpooledTemporaryFile(max_size=64 * 1024 * 1024)  # noqa: SIM115
    try:
        handle.write(_render_eml(pst, record))
        handle.seek(0)
    except Exception:
        handle.close()
        raise
    filename = export.safe_filename(record.subject, "message") + ".eml"
    return _stream(handle, "message/rfc822", filename, handle.close)


@router.get("/messages/{message_id}/attachments.zip")
def message_attachments_zip(message_id: str, request: Request) -> Response:
    pst = archive(request)
    detail = pst.detail(message_id)
    if detail is None:
        raise HTTPException(status_code=404, detail="Message not found.")
    handle = tempfile.SpooledTemporaryFile(max_size=64 * 1024 * 1024)  # noqa: SIM115
    used: set[str] = set()
    try:
        with zipfile.ZipFile(handle, "w", zipfile.ZIP_DEFLATED) as bundle:
            for item in detail.get("attachments", []):
                content = pst.attachment(message_id, item["id"])
                if content is None:
                    continue
                name, _mime_type, data = content
                unique = export.safe_filename(name, "attachment")
                counter = 2
                while unique.casefold() in used:
                    unique = f"{counter}-{export.safe_filename(name, 'attachment')}"
                    counter += 1
                used.add(unique.casefold())
                bundle.writestr(unique, data)
        if not used:
            raise HTTPException(status_code=404, detail="This item has no attachments.")
        handle.seek(0)
    except Exception:
        handle.close()
        raise
    filename = export.safe_filename(detail.get("subject") or "attachments", "attachments")
    return _stream(handle, "application/zip", f"{filename}.zip", handle.close)


@router.get("/export")
def export_view(
    request: Request,
    folder_id: str | None = None,
    query: str = "",
    unread: bool | None = None,
    has_attachments: bool | None = None,
    date_from: str | None = None,
    date_to: str | None = None,
    kind: str = "",
    format: str = "csv",
    limit: Annotated[int, Query(ge=1, le=5000)] = 5000,
) -> Response:
    pst = archive(request)
    selected = format.strip().lower()
    aliases = {"ical": "ics", "vcard": "vcf"}
    selected = aliases.get(selected, selected)
    if selected not in {"csv", "eml-zip", "eml", "zip", "mbox", "mbx", "ics", "vcf", "pdf"}:
        raise HTTPException(status_code=400, detail="Unknown export format.")

    requested = {value.strip() for value in kind.split(",") if value.strip()}
    if selected == "ics":
        kinds = requested or {"appointment", "meeting"}
    elif selected == "vcf":
        kinds = {"contact"}
    else:
        kinds = requested or {"mail", "meeting"}
    records = pst.messages(
        folder_id,
        kinds=kinds,
        query=query,
        unread=_bool(unread),
        has_attachments=_bool(has_attachments),
        date_from=_parse_date(date_from),
        date_to=_parse_date(date_to, end_of_day=True),
    )
    if selected == "pdf":
        if len(records) > limit:
            raise HTTPException(status_code=413, detail="The matching view exceeds the export limit. Narrow the folder, search or date range.")
        return _pdf_response(pst, records, _export_basename(pst, folder_id, query))
    records = records[:limit]
    if not records:
        raise HTTPException(status_code=404, detail="Nothing matches this export.")

    basename = _export_basename(pst, folder_id, query)

    if selected == "ics":
        if basename in {"all-mail", "search-export"}:
            basename = "calendar-export"
        return Response(
            content=export.build_ics(records).encode("utf-8"),
            media_type="text/calendar; charset=utf-8",
            headers={
                "Content-Disposition": export.content_disposition(
                    "attachment", f"{basename}.ics"
                ),
                "Cache-Control": "no-store",
            },
        )

    if selected == "vcf":
        if basename in {"all-mail", "search-export"}:
            basename = "contacts-export"
        return Response(
            content=export.build_vcf(records).encode("utf-8"),
            media_type="text/vcard; charset=utf-8",
            headers={
                "Content-Disposition": export.content_disposition(
                    "attachment", f"{basename}.vcf"
                ),
                "Cache-Control": "no-store",
            },
        )

    if selected == "csv":
        return Response(
            content=batch.build_csv(records),
            media_type="text/csv; charset=utf-8",
            headers={
                "Content-Disposition": export.content_disposition(
                    "attachment", f"{basename}.csv"
                ),
                "Cache-Control": "no-store",
            },
        )

    render = lambda record: _render_eml(pst, record)  # noqa: E731

    if selected in {"eml-zip", "eml", "zip"}:
        buffer = tempfile.SpooledTemporaryFile(max_size=64 * 1024 * 1024)  # noqa: SIM115
        try:
            batch.write_eml_zip(records, render, cast(BinaryIO, buffer))
        except BaseException:
            buffer.close()
            raise
        return _stream(buffer, "application/zip", f"{basename}.zip", buffer.close)

    if selected in {"mbox", "mbx"}:
        temporary = tempfile.TemporaryDirectory(prefix="pst-export-")
        path = Path(temporary.name) / "mailbox.mbox"
        try:
            batch.write_mbox(records, render, path)
            handle = path.open("rb")
        except Exception:
            temporary.cleanup()
            raise

        def cleanup() -> None:
            handle.close()
            temporary.cleanup()

        return _stream(handle, "application/mbox", f"{basename}.mbox", cleanup)

    raise HTTPException(status_code=400, detail="Unknown export format.")


@router.get("/search")
def search(
    request: Request,
    q: str = "",
    folder_id: str | None = None,
    unread: bool | None = None,
    has_attachments: bool | None = None,
    date_from: str | None = None,
    date_to: str | None = None,
    offset: Annotated[int, Query(ge=0)] = 0,
    limit: Annotated[int, Query(ge=1, le=5000)] = 100,
) -> dict:
    pst = archive(request)
    results = pst.threads(
        folder_id,
        query=q,
        unread=unread,
        has_attachments=has_attachments,
        date_from=_parse_date(date_from),
        date_to=_parse_date(date_to, end_of_day=True),
    )
    return {
        "items": results[offset : offset + limit],
        "total": len(results),
        "message_total": sum(item["message_count"] for item in results),
        "query": q,
    }
