from __future__ import annotations

import io
import re
import xml.etree.ElementTree as ElementTree
import zipfile

MAX_CHARS = 120_000
MAX_PART_BYTES = 25_000_000
MAX_SHEETS = 5
MAX_COLUMNS = 1_024
MAX_ROWS_PER_SHEET = 10_000
MAX_CELLS = 100_000
MAX_PARAGRAPHS = 10_000
MAX_SLIDES = 200

OFFICE_MIME = {
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document": "docx",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet": "xlsx",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation": "pptx",
    "application/msword": "doc",
    "application/vnd.ms-excel": "xls",
    "application/vnd.ms-powerpoint": "ppt",
}


def _local(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def _archive(data: bytes) -> zipfile.ZipFile:
    return zipfile.ZipFile(io.BytesIO(data))


def _read_part(archive: zipfile.ZipFile, name: str) -> bytes:
    """Read one XML part with a bound, so a crafted zip cannot exhaust memory."""
    info = archive.getinfo(name)
    if info.file_size > MAX_PART_BYTES:
        raise ValueError(f"{name} is too large to preview")
    with archive.open(name) as handle:
        data = handle.read(MAX_PART_BYTES + 1)
    if len(data) > MAX_PART_BYTES:
        raise ValueError(f"{name} is too large to preview")
    if re.search(rb"<!\s*(?:doctype|entity)\b", data, re.IGNORECASE):
        raise ValueError(f"{name} contains disallowed XML declarations")
    return data


def _docx_text(data: bytes) -> str:
    with _archive(data) as archive:
        markup = _read_part(archive, "word/document.xml")
    root = ElementTree.fromstring(markup)
    paragraphs: list[str] = []
    total_chars = 0
    for node in root.iter():
        if _local(node.tag) != "p":
            continue
        pieces: list[str] = []
        for child in node.iter():
            name = _local(child.tag)
            if name == "t" and child.text:
                pieces.append(child.text)
            elif name == "tab":
                pieces.append("\t")
            elif name in {"br", "cr"}:
                pieces.append("\n")
        text = "".join(pieces).strip()
        if text:
            paragraphs.append(text)
            total_chars += len(text) + 2
            if len(paragraphs) >= MAX_PARAGRAPHS or total_chars >= MAX_CHARS:
                break
    return "\n\n".join(paragraphs)


def _shared_strings(archive: zipfile.ZipFile) -> list[str]:
    try:
        markup = _read_part(archive, "xl/sharedStrings.xml")
    except KeyError:
        return []
    root = ElementTree.fromstring(markup)
    values: list[str] = []
    for item in root:
        if _local(item.tag) != "si":
            continue
        values.append("".join(node.text or "" for node in item.iter() if _local(node.tag) == "t"))
    return values


def _column(ref: str) -> int:
    letters = re.match(r"[A-Z]+", ref.upper())
    if not letters:
        return 0
    value = 0
    for letter in letters.group(0):
        value = value * 26 + (ord(letter) - 64)
    return value - 1


def _cell_value(cell: ElementTree.Element, shared: list[str]) -> str:
    kind = cell.get("t")
    if kind == "inlineStr":
        return "".join(node.text or "" for node in cell.iter() if _local(node.tag) == "t")
    value = next((node for node in cell if _local(node.tag) == "v"), None)
    if value is None:
        return ""
    raw = value.text or ""
    if kind == "s":
        try:
            return shared[int(raw)]
        except (ValueError, IndexError):
            return raw
    return raw


def _part_number(name: str) -> int:
    match = re.search(r"(\d+)\.xml$", name)
    return int(match.group(1)) if match else 0


def _xlsx_text(data: bytes) -> str:
    with _archive(data) as archive:
        shared = _shared_strings(archive)
        sheets = sorted(
            (name for name in archive.namelist() if re.fullmatch(r"xl/worksheets/sheet\d+\.xml", name)),
            key=_part_number,
        )
        blocks: list[str] = []
        total_chars = 0
        total_cells = 0
        for index, name in enumerate(sheets[:MAX_SHEETS]):
            if total_chars >= MAX_CHARS or total_cells >= MAX_CELLS:
                break
            root = ElementTree.fromstring(_read_part(archive, name))
            rows: list[str] = []
            row_count = 0
            for row in root.iter():
                if _local(row.tag) != "row":
                    continue
                row_count += 1
                if (
                    row_count > MAX_ROWS_PER_SHEET
                    or total_chars >= MAX_CHARS
                    or total_cells >= MAX_CELLS
                ):
                    break
                values: dict[int, str] = {}
                for cell in row:
                    if _local(cell.tag) != "c":
                        continue
                    total_cells += 1
                    if total_cells >= MAX_CELLS:
                        break
                    column = _column(cell.get("r", ""))
                    # The cell reference is attacker-controlled. Keep it inside a
                    # sane width instead of filling the gaps with empty strings.
                    if column >= MAX_COLUMNS:
                        continue
                    value = _cell_value(cell, shared)
                    if value:
                        values[column] = value
                if not values:
                    continue
                line = "\t".join(values.get(i, "") for i in range(max(values) + 1)).rstrip("\t")
                rows.append(line)
                total_chars += len(line) + 1
            if rows:
                blocks.append(f"— Sheet {index + 1} —\n" + "\n".join(rows))
    return "\n\n".join(blocks)


def _pptx_text(data: bytes) -> str:
    with _archive(data) as archive:
        slides = sorted(
            (name for name in archive.namelist() if re.fullmatch(r"ppt/slides/slide\d+\.xml", name)),
            key=_part_number,
        )
        blocks: list[str] = []
        for index, name in enumerate(slides[:MAX_SLIDES]):
            root = ElementTree.fromstring(_read_part(archive, name))
            lines = [
                node.text.strip()
                for node in root.iter()
                if _local(node.tag) == "t" and node.text and node.text.strip()
            ]
            if lines:
                blocks.append(f"Slide {index + 1}\n" + "\n".join(lines))
    return "\n\n".join(blocks)


EXTRACTORS = {"docx": _docx_text, "xlsx": _xlsx_text, "pptx": _pptx_text}


def office_kind(name: str, mime_type: str) -> str | None:
    extension = name.rsplit(".", 1)[-1].lower() if "." in name else ""
    if extension in EXTRACTORS:
        return extension
    return OFFICE_MIME.get(mime_type)


def extract_text(name: str, mime_type: str, data: bytes) -> str | None:
    """Return readable text for Office documents; None when unsupported."""
    extractor = EXTRACTORS.get(office_kind(name, mime_type) or "")
    if extractor is None:
        return None
    try:
        text = extractor(data)
    except (zipfile.BadZipFile, KeyError, ElementTree.ParseError, ValueError, OSError):
        return None
    if len(text) > MAX_CHARS:
        return text[:MAX_CHARS]
    return text
