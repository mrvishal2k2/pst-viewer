#!/usr/bin/env python3
"""Generate deterministic synthetic .pst and .ost sample archives for PST Viewer.

Writes three self-contained Unicode MS-PST (wVer=23) archives under ``samples/``
containing 100% synthetic data across mail, threads, attachments (inline CID,
PNG, PDF, CSV, JSON, TXT), calendar (timed, all-day, recurring), contacts,
tasks, notes, NDB_CRYPT_PERMUTE encoding (.ost), and legacy password metadata.
"""

from __future__ import annotations

import hashlib
import struct
import uuid
import zlib
from dataclasses import dataclass, field
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
SAMPLES_DIR = ROOT / "samples"

FILETIME_EPOCH = datetime(1601, 1, 1, tzinfo=UTC)

# MS-PST section 5.1 forward decoding table for NDB_CRYPT_PERMUTE (mpbbR)
MPBB_DECODE = bytes(
    [
        0x47, 0xF1, 0xB4, 0xE6, 0x0B, 0x6A, 0x72, 0x48, 0x85, 0x4E, 0x9E, 0xEB, 0xE2, 0xF8, 0x94, 0x53,
        0xE0, 0xBB, 0xA0, 0x02, 0xE8, 0x5A, 0x09, 0xAB, 0xDB, 0xE3, 0xBA, 0xC6, 0x7C, 0xC3, 0x10, 0xDD,
        0x39, 0x05, 0x96, 0x30, 0xF5, 0x37, 0x60, 0x82, 0x8C, 0xC9, 0x13, 0x4A, 0x6B, 0x1D, 0xF3, 0xFB,
        0x8F, 0x26, 0x97, 0xCA, 0x91, 0x17, 0x01, 0xC4, 0x32, 0x2D, 0x6E, 0x31, 0x95, 0xFF, 0xD9, 0x23,
        0xD1, 0x00, 0x5E, 0x79, 0xDC, 0x44, 0x3B, 0x1A, 0x28, 0xC5, 0x61, 0x57, 0x20, 0x90, 0x3D, 0x83,
        0xB9, 0x43, 0xBE, 0x67, 0xD2, 0x46, 0x42, 0x76, 0xC0, 0x6D, 0x5B, 0x7E, 0xB2, 0x0F, 0x16, 0x29,
        0x3C, 0xA9, 0x03, 0x54, 0x0D, 0xDA, 0x5D, 0xDF, 0xF6, 0xB7, 0xC7, 0x62, 0xCD, 0x8D, 0x06, 0xD3,
        0x69, 0x5C, 0x86, 0xD6, 0x14, 0xF7, 0xA5, 0x66, 0x75, 0xAC, 0xB1, 0xE9, 0x45, 0x21, 0x70, 0x0C,
        0x87, 0x9F, 0x74, 0xA4, 0x22, 0x4C, 0x6F, 0xBF, 0x1F, 0x56, 0xAA, 0x2E, 0xB3, 0x78, 0x33, 0x50,
        0xB0, 0xA3, 0x92, 0xBC, 0xCF, 0x19, 0x1C, 0xA7, 0x63, 0xCB, 0x1E, 0x4D, 0x3E, 0x4B, 0x1B, 0x9B,
        0x4F, 0xE7, 0xF0, 0xEE, 0xAD, 0x3A, 0xB5, 0x59, 0x04, 0xEA, 0x40, 0x55, 0x25, 0x51, 0xE5, 0x7A,
        0x89, 0x38, 0x68, 0x52, 0x7B, 0xFC, 0x27, 0xAE, 0xD7, 0xBD, 0xFA, 0x07, 0xF4, 0xCC, 0x8E, 0x5F,
        0xEF, 0x35, 0x9C, 0x84, 0x2B, 0x15, 0xD5, 0x77, 0x34, 0x49, 0xB6, 0x12, 0x0A, 0x7F, 0x71, 0x88,
        0xFD, 0x9D, 0x18, 0x41, 0x7D, 0x93, 0xD8, 0x58, 0x2C, 0xCE, 0xFE, 0x24, 0xAF, 0xDE, 0xB8, 0x36,
        0xC8, 0xA1, 0x80, 0xA6, 0x99, 0x98, 0xA8, 0x2F, 0x0E, 0x81, 0x65, 0x73, 0xE4, 0xC2, 0xA2, 0x8A,
        0xD4, 0xE1, 0x11, 0xD0, 0x08, 0x8B, 0x2A, 0xF2, 0xED, 0x9A, 0x64, 0x3F, 0xC1, 0x6C, 0xF9, 0xEC,
    ]
)

# Build exact inverse: MPBB_ENCODE[decoded_byte] = encoded_byte
_inv = bytearray(256)
for _encoded, _decoded in enumerate(MPBB_DECODE):
    _inv[_decoded] = _encoded
MPBB_ENCODE = bytes(_inv)

PSETID_APPOINTMENT = uuid.UUID("00062002-0000-0000-c000-000000000046")
PSETID_TASK = uuid.UUID("00062003-0000-0000-c000-000000000046")
PSETID_ADDRESS = uuid.UUID("00062004-0000-0000-c000-000000000046")
PSETID_COMMON = uuid.UUID("00062008-0000-0000-c000-000000000046")

# MAPI property types
PT_LONG = 0x0003
PT_DOUBLE = 0x0005
PT_BOOLEAN = 0x000B
PT_SYSTIME = 0x0040
PT_UNICODE = 0x001F
PT_BINARY = 0x0102

AMAP_FIRST = 0x4400
AMAP_SPAN = 496 * 8 * 64  # 253,952 bytes covered per AMap page


def _build_crc_table() -> list[int]:
    table: list[int] = []
    for byte in range(256):
        crc = byte
        for _ in range(8):
            crc = ((crc >> 1) ^ 0xEDB88320) if (crc & 1) else (crc >> 1)
        table.append(crc & 0xFFFFFFFF)
    return table


_CRC_TABLE = _build_crc_table()


def pst_crc(data: bytes) -> int:
    """Compute MS-PST CRC-32 (init=0, poly=0xEDB88320, no final XOR)."""
    crc = 0
    for byte in data:
        crc = _CRC_TABLE[(crc ^ byte) & 0xFF] ^ (crc >> 8)
    return crc & 0xFFFFFFFF


def compute_sig(ib: int, bid: int) -> int:
    value = ib ^ bid
    return ((value >> 16) ^ value) & 0xFFFF


def dt_to_filetime(dt: datetime) -> int:
    delta = dt.astimezone(UTC) - FILETIME_EPOCH
    return int(delta.total_seconds() * 10_000_000)


def make_png(width: int, height: int, rgb: tuple[int, int, int], accent: tuple[int, int, int]) -> bytes:
    """Create a valid minimal RGB PNG image in pure Python."""

    def chunk(tag: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)

    rows = bytearray()
    for y in range(height):
        rows.append(0)  # filter type 0
        for x in range(width):
            use_accent = (x // 8 + y // 8) % 2 == 0 and 4 <= x < width - 4 and 4 <= y < height - 4
            r, g, b = accent if use_accent else rgb
            rows.extend((r, g, b))
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(rows), level=9)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


def make_pdf(title: str, lines: list[str]) -> bytes:
    """Create a valid minimal single-page PDF document with Helvetica text."""

    def esc(text: str) -> str:
        return text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")

    content_parts = ["BT", "/F1 14 Tf", "50 740 Td", f"({esc(title)}) Tj", "/F1 11 Tf", "0 -26 Td"]
    for line in lines:
        content_parts.append(f"({esc(line)}) Tj")
        content_parts.append("0 -18 Td")
    content_parts.append("ET")
    stream = "\n".join(content_parts).encode("latin-1", "replace")

    objects = [
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        (
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            b"/Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n"
        ),
        b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
        (
            f"5 0 obj\n<< /Length {len(stream)} >>\nstream\n".encode("ascii")
            + stream
            + b"\nendstream\nendobj\n"
        ),
    ]

    buf = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for obj in objects:
        offsets.append(len(buf))
        buf.extend(obj)
    xref_pos = len(buf)
    buf.extend(f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode("ascii"))
    for off in offsets[1:]:
        buf.extend(f"{off:010d} 00000 n \n".encode("ascii"))
    buf.extend(
        f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode(
            "ascii"
        )
    )
    return bytes(buf)


def build_hn(b_client_sig: int, allocations: list[bytes], hid_user_root: int) -> bytes:
    """Build a single-block Heap-on-Node (HN)."""
    header = bytearray(12)
    # 12 bytes HNHDR followed immediately by allocations
    cursor = 12
    offsets: list[int] = [cursor]
    payload = bytearray()
    for item in allocations:
        payload.extend(item)
        cursor += len(item)
        offsets.append(cursor)
    ib_hnpm = 12 + len(payload)
    # Align HNPAGEMAP to 2-byte boundary if needed
    if ib_hnpm % 2:
        payload.append(0)
        ib_hnpm += 1
    struct.pack_into("<HBBIHH", header, 0, ib_hnpm, 0xEC, b_client_sig, hid_user_root, 0, 0)
    hnpm = bytearray(4 + 2 * len(offsets))
    struct.pack_into("<HH", hnpm, 0, len(allocations), 0)
    struct.pack_into(f"<{len(offsets)}H", hnpm, 4, *offsets)
    return bytes(header) + bytes(payload) + bytes(hnpm)


def hid_for(index: int) -> int:
    """Return 1-based HID in block 0."""
    return (index + 1) << 5


def build_bth(allocations: list[bytes], cb_key: int, cb_ent: int, entries: list[tuple[bytes, bytes]]) -> int:
    """Append a single-level BTH to `allocations` and return its BTHHEADER HID."""
    entries_sorted = sorted(entries, key=lambda pair: pair[0])
    if entries_sorted:
        data_blob = b"".join(key + val for key, val in entries_sorted)
        hid_root = hid_for(len(allocations))
        allocations.append(data_blob)
    else:
        hid_root = 0
    bth_header = struct.pack("<BBBBI", 0xB5, cb_key, cb_ent, 0, hid_root)
    hid_header = hid_for(len(allocations))
    allocations.append(bth_header)
    return hid_header


def build_pc(props: list[tuple[int, int, bytes | int]], subnodes: dict[int, bytes] | None = None) -> tuple[bytes, dict[int, bytes]]:
    """Build a Property Context HN block and any large-value subnodes."""
    allocations: list[bytes] = []
    bth_entries: list[tuple[bytes, bytes]] = []
    extra_subnodes: dict[int, bytes] = dict(subnodes or {})
    next_sub_idx = 0x100

    for prop_id, prop_type, value in props:
        if prop_type == PT_LONG:
            hnid = int(value) & 0xFFFFFFFF
        elif prop_type == PT_BOOLEAN:
            hnid = 1 if value else 0
        elif prop_type == PT_SYSTIME:
            raw = struct.pack("<Q", int(value))
            hnid = hid_for(len(allocations))
            allocations.append(raw)
        elif prop_type == PT_DOUBLE:
            raw = struct.pack("<d", float(value))
            hnid = hid_for(len(allocations))
            allocations.append(raw)
        elif prop_type in (PT_UNICODE, PT_BINARY):
            raw = value if isinstance(value, (bytes, bytearray)) else str(value).encode("utf-16-le")
            if len(raw) == 0:
                hnid = 0
            elif len(raw) <= 3500:
                hnid = hid_for(len(allocations))
                allocations.append(bytes(raw))
            else:
                sub_nid = (next_sub_idx << 5) | 0x1F
                next_sub_idx += 1
                extra_subnodes[sub_nid] = bytes(raw)
                hnid = sub_nid
        else:
            raise ValueError(f"Unsupported property type 0x{prop_type:04x}")

        key = struct.pack("<H", prop_id)
        ent = struct.pack("<HI", prop_type, hnid)
        bth_entries.append((key, ent))

    # Reserve HID index 0 (0x20) for BTHHEADER if needed, or put BTHHEADER at its natural HID
    hid_root = build_bth(allocations, 2, 6, bth_entries)
    return build_hn(0xBC, allocations, hid_root), extra_subnodes


def build_tc(
    columns: list[tuple[int, int]],
    rows: list[tuple[int, dict[int, Any]]],
) -> bytes:
    """Build a Table Context HN block from (prop_id, prop_type) columns and row dicts."""
    # Always include dwRowID (0x67F2) and dwRowIndex (0x67F3)
    full_cols = list(columns)
    tags_seen = {pid for pid, _ in full_cols}
    if 0x67F2 not in tags_seen:
        full_cols.append((0x67F2, PT_LONG))
    if 0x67F3 not in tags_seen:
        full_cols.append((0x67F3, PT_LONG))

    # MS-PST 2.3.4.1 requires TCOLDESC entries sorted ascending by 32-bit tag,
    # while dwRowID (0x67F2) and dwRowIndex (0x67F3) occupy ib=0, iBit=0 and ib=4, iBit=1.
    col_defs = sorted(
        [((pid << 16) | ptype, pid, ptype) for pid, ptype in full_cols],
        key=lambda item: item[0],
    )

    def width_of(ptype: int) -> int:
        if ptype == PT_BOOLEAN:
            return 1
        if ptype == PT_SYSTIME:
            return 8
        return 4  # PT_LONG or HNID for variable-length values

    special_cols = [c for c in col_defs if c[1] in (0x67F2, 0x67F3)]
    special_cols.sort(key=lambda item: item[1])  # 0x67F2 first, then 0x67F3
    other_eight_four = [
        c for c in col_defs if c[1] not in (0x67F2, 0x67F3) and width_of(c[2]) in (4, 8)
    ]
    # Place 8-byte columns before 4-byte columns or keep natural order; ib >= 8
    other_eight_four.sort(key=lambda item: (-width_of(item[2]), item[0]))
    one_byte = [c for c in col_defs if width_of(c[2]) == 1]

    ib_cursor = 0
    ibit_cursor = 0
    col_layout: list[tuple[int, int, int, int, int, int]] = []  # (tag, pid, ptype, ib, cb, iBit)

    for tag, pid, ptype in special_cols + other_eight_four:
        cb = width_of(ptype)
        col_layout.append((tag, pid, ptype, ib_cursor, cb, ibit_cursor))
        ib_cursor += cb
        ibit_cursor += 1
    rgib0 = ib_cursor
    rgib1 = ib_cursor
    for tag, pid, ptype in one_byte:
        col_layout.append((tag, pid, ptype, ib_cursor, 1, ibit_cursor))
        ib_cursor += 1
        ibit_cursor += 1
    rgib2 = ib_cursor
    ceb_size = (len(col_defs) + 7) // 8
    rgib3 = rgib2 + ceb_size

    # Restore sorted tag order for TCOLDESC array
    col_layout.sort(key=lambda item: item[0])

    allocations: list[bytes] = []
    row_index_entries: list[tuple[bytes, bytes]] = []
    row_bytes = bytearray()

    for row_idx, (row_id, row_values) in enumerate(rows):
        row_buf = bytearray(rgib3)
        values = dict(row_values)
        values[0x67F2] = row_id
        values[0x67F3] = row_idx
        for _tag, pid, ptype, ib_data, _cb_data, ibit in col_layout:
            if pid not in values or values[pid] is None:
                continue
            val = values[pid]
            row_buf[rgib2 + (ibit >> 3)] |= 1 << (7 - (ibit & 7))
            if ptype == PT_LONG:
                struct.pack_into("<I", row_buf, ib_data, int(val) & 0xFFFFFFFF)
            elif ptype == PT_BOOLEAN:
                struct.pack_into("<B", row_buf, ib_data, 1 if val else 0)
            elif ptype == PT_SYSTIME:
                struct.pack_into("<Q", row_buf, ib_data, int(val))
            elif ptype in (PT_UNICODE, PT_BINARY):
                raw = val if isinstance(val, (bytes, bytearray)) else str(val).encode("utf-16-le")
                if raw:
                    hid_val = hid_for(len(allocations))
                    allocations.append(bytes(raw))
                    struct.pack_into("<I", row_buf, ib_data, hid_val)
        row_bytes.extend(row_buf)
        row_index_entries.append((struct.pack("<I", row_id), struct.pack("<I", row_idx)))

    hid_row_index = build_bth(allocations, 4, 4, row_index_entries)
    if row_bytes:
        hnid_rows = hid_for(len(allocations))
        allocations.append(bytes(row_bytes))
    else:
        hnid_rows = 0

    tcinfo = bytearray(22 + 8 * len(col_layout))
    struct.pack_into(
        "<BBHHHHIII",
        tcinfo,
        0,
        0x7C,
        len(col_layout),
        rgib0,
        rgib1,
        rgib2,
        rgib3,
        hid_row_index,
        hnid_rows,
        0,
    )
    for idx, (tag, _pid, _ptype, ib_data, cb_data, ibit) in enumerate(col_layout):
        struct.pack_into("<IHBB", tcinfo, 22 + idx * 8, tag, ib_data, cb_data, ibit)

    hid_tcinfo = hid_for(len(allocations))
    allocations.append(bytes(tcinfo))
    return build_hn(0x7C, allocations, hid_tcinfo)


@dataclass
class PstWriter:
    """Writes a compliant Unicode PST file (wVer=23) with multi-level NBT/BBT."""

    crypt_method: int = 0  # 0 = none, 1 = NDB_CRYPT_PERMUTE
    next_bid_seq: int = 1
    next_ib: int = AMAP_FIRST + 512  # reserve first AMap page at 0x4400
    amap_offsets: list[int] = field(default_factory=lambda: [AMAP_FIRST])
    blocks: list[tuple[int, int, int, bytes]] = field(default_factory=list)  # (bid, ib, cb, raw_bytes)
    nbt_entries: list[tuple[int, int, int, int]] = field(default_factory=list)  # (nid, bidData, bidSub, nidParent)

    def _next_bid(self, *, internal: bool) -> int:
        seq = self.next_bid_seq
        self.next_bid_seq += 1
        return (seq << 2) | (0x02 if internal else 0x00)

    def _ensure_amap_for(self, end_ib: int) -> None:
        while end_ib > self.amap_offsets[-1] + AMAP_SPAN:
            next_amap = self.amap_offsets[-1] + AMAP_SPAN
            self.amap_offsets.append(next_amap)
            if self.next_ib < next_amap + 512:
                self.next_ib = next_amap + 512

    def _alloc_block_space(self, size_with_trailer: int) -> int:
        aligned = ((size_with_trailer + 63) // 64) * 64
        # Never let a block straddle an AMap page boundary
        next_amap = self.amap_offsets[-1] + AMAP_SPAN
        if self.next_ib + aligned > next_amap:
            self.amap_offsets.append(next_amap)
            self.next_ib = next_amap + 512
        ib = self.next_ib
        self.next_ib += aligned
        self._ensure_amap_for(self.next_ib)
        return ib

    def add_block(self, data: bytes, *, internal: bool = False) -> int:
        if not internal and len(data) > 8176:
            return self._add_xblock(data)
        bid = self._next_bid(internal=internal)
        cb = len(data)
        payload = (
            bytes(MPBB_ENCODE[b] for b in data)
            if (self.crypt_method == 1 and not internal)
            else data
        )
        ib = self._alloc_block_space(cb + 16)
        self.blocks.append((bid, ib, cb, payload))
        return bid

    def _add_xblock(self, data: bytes) -> int:
        chunks = [data[i : i + 8176] for i in range(0, len(data), 8176)]
        chunk_bids = [self.add_block(chunk, internal=False) for chunk in chunks]
        xblock = struct.pack("<BBHI", 0x01, 0x01, len(chunk_bids), len(data)) + b"".join(
            struct.pack("<Q", b) for b in chunk_bids
        )
        return self.add_block(xblock, internal=True)

    def add_subnodes(self, subnodes: dict[int, bytes]) -> int:
        if not subnodes:
            return 0
        items = sorted(subnodes.items())
        # Keep single-level SLBLOCK (up to 340 entries, more than enough for samples)
        entries_bytes = bytearray()
        for snid, sdata in items:
            sbid = self.add_block(sdata, internal=False)
            entries_bytes.extend(struct.pack("<QQQ", snid, sbid, 0))
        slblock = struct.pack("<BBHI", 0x02, 0x00, len(items), 0) + bytes(entries_bytes)
        return self.add_block(slblock, internal=True)

    def add_node(
        self,
        nid: int,
        data: bytes,
        *,
        nid_parent: int = 0,
        subnodes: dict[int, bytes] | None = None,
    ) -> None:
        bid_data = self.add_block(data, internal=False) if data else 0
        bid_sub = self.add_subnodes(subnodes) if subnodes else 0
        self.nbt_entries.append((nid, bid_data, bid_sub, nid_parent))

    def _alloc_page(self) -> tuple[int, int]:
        bid = self._next_bid(internal=True)
        next_amap = self.amap_offsets[-1] + AMAP_SPAN
        if self.next_ib + 512 > next_amap:
            self.amap_offsets.append(next_amap)
            self.next_ib = next_amap + 512
        ib = self.next_ib
        self.next_ib += 512
        self._ensure_amap_for(self.next_ib)
        return bid, ib

    def _build_btree_pages(
        self,
        entries: list[tuple[int, bytes]],
        *,
        cb_leaf_ent: int,
        ptype: int,
    ) -> tuple[int, int, list[tuple[int, bytes]]]:
        """Build multi-level NBT or BBT pages and return (root_bid, root_ib, [(ib, page_bytes)])."""
        pages: list[tuple[int, bytes]] = []
        leaf_max = 488 // cb_leaf_ent
        branch_max = 488 // 24

        # Build leaf level
        level_nodes: list[tuple[int, int, int]] = []  # (min_key, bid, ib)
        sorted_entries = sorted(entries, key=lambda item: item[0])
        for start in range(0, max(1, len(sorted_entries)), leaf_max):
            chunk = sorted_entries[start : start + leaf_max]
            bid, ib = self._alloc_page()
            buf = bytearray(512)
            for idx, (_key, raw_ent) in enumerate(chunk):
                buf[idx * cb_leaf_ent : (idx + 1) * cb_leaf_ent] = raw_ent
            struct.pack_into("<BBBB", buf, 488, len(chunk), leaf_max, cb_leaf_ent, 0)
            sig = compute_sig(ib, bid)
            crc = pst_crc(buf[:496])
            struct.pack_into("<BBHIQ", buf, 496, ptype, ptype, sig, crc, bid)
            pages.append((ib, bytes(buf)))
            min_key = chunk[0][0] if chunk else 0
            level_nodes.append((min_key, bid, ib))

        c_level = 1
        while len(level_nodes) > 1:
            next_level: list[tuple[int, int, int]] = []
            for start in range(0, len(level_nodes), branch_max):
                chunk = level_nodes[start : start + branch_max]
                bid, ib = self._alloc_page()
                buf = bytearray(512)
                for idx, (k, c_bid, c_ib) in enumerate(chunk):
                    struct.pack_into("<QQQ", buf, idx * 24, k, c_bid, c_ib)
                struct.pack_into("<BBBB", buf, 488, len(chunk), branch_max, 24, c_level)
                sig = compute_sig(ib, bid)
                crc = pst_crc(buf[:496])
                struct.pack_into("<BBHIQ", buf, 496, ptype, ptype, sig, crc, bid)
                pages.append((ib, bytes(buf)))
                next_level.append((chunk[0][0], bid, ib))
            level_nodes = next_level
            c_level += 1

        _, root_bid, root_ib = level_nodes[0]
        return root_bid, root_ib, pages

    def serialize(self) -> bytes:
        bbt_raw_entries = [
            (bid, struct.pack("<QQHHI", bid, ib, cb, 2, 0)) for bid, ib, cb, _ in self.blocks
        ]
        nbt_raw_entries = [
            (nid, struct.pack("<QQQII", nid, bd, bs, np, 0))
            for nid, bd, bs, np in self.nbt_entries
        ]
        bbt_bid, bbt_ib, bbt_pages = self._build_btree_pages(
            bbt_raw_entries, cb_leaf_ent=24, ptype=0x80
        )
        nbt_bid, nbt_ib, nbt_pages = self._build_btree_pages(
            nbt_raw_entries, cb_leaf_ent=32, ptype=0x81
        )

        # Pad file size to 512-byte boundary
        file_eof = ((self.next_ib + 511) // 512) * 512
        out = bytearray(file_eof)

        # Write data/subnode/btree blocks + trailers
        allocated_ranges: list[tuple[int, int]] = []
        for bid, ib, cb, payload in self.blocks:
            aligned = ((cb + 16 + 63) // 64) * 64
            out[ib : ib + cb] = payload
            trailer = struct.pack("<HHIQ", cb, compute_sig(ib, bid), pst_crc(payload), bid)
            out[ib + aligned - 16 : ib + aligned] = trailer
            allocated_ranges.append((ib, aligned))

        for ib, page in bbt_pages + nbt_pages:
            out[ib : ib + 512] = page
            allocated_ranges.append((ib, 512))

        # Populate AMap pages
        for amap_ib in self.amap_offsets:
            amap = bytearray(512)
            # First 64 bytes of AMap cover the AMap page itself (512 bytes = 8 slots -> 0xFF)
            amap[0] = 0xFF
            allocated_ranges.append((amap_ib, 512))
            amap_end = min(file_eof, amap_ib + AMAP_SPAN)
            # Mark allocated 64-byte slots
            for r_ib, r_len in allocated_ranges:
                start = max(r_ib, amap_ib)
                end = min(r_ib + r_len, amap_end)
                if start >= end:
                    continue
                slot_start = (start - amap_ib) // 64
                slot_end = (end - amap_ib + 63) // 64
                for slot in range(slot_start, slot_end):
                    amap[slot // 8] |= 1 << (7 - (slot % 8))
            crc = pst_crc(amap[:496])
            struct.pack_into("<BBHIQ", amap, 496, 0x84, 0x84, 0, crc, amap_ib)
            out[amap_ib : amap_ib + 512] = amap

        # Calculate free AMap bytes
        total_slots = (file_eof - AMAP_FIRST) // 64
        used_slots = sum(r_len // 64 for _r_ib, r_len in allocated_ranges)
        cb_amap_free = max(0, (total_slots - used_slots) * 64)

        # Build 564-byte Unicode PST header
        hdr = bytearray(564)
        hdr[0:4] = b"!BDN"
        hdr[8:10] = b"SM"
        struct.pack_into("<HHBB", hdr, 10, 23, 19, 1, 1)  # wVer=23, wVerClient=19
        struct.pack_into("<QQI", hdr, 0x18, 0, 0x1000, 1)  # bidUnused, bidNextP, dwUnique
        for idx in range(32):
            struct.pack_into("<I", hdr, 0x2C + idx * 4, 0x400)
        struct.pack_into(
            "<IQQQQQQQQBBH",
            hdr,
            0xB4,
            0,  # dwReserved
            file_eof,
            self.amap_offsets[-1],
            cb_amap_free,
            0,
            nbt_bid,
            nbt_ib,
            bbt_bid,
            bbt_ib,
            2,  # fAMapValid = NDB_AMAP_VALID2
            0,
            0,
        )
        hdr[0x100:0x180] = b"\xff" * 128  # rgbFM
        hdr[0x180:0x200] = b"\xff" * 128  # rgbFP
        hdr[0x200] = 0x80  # bSentinel
        hdr[0x201] = self.crypt_method
        struct.pack_into("<Q", hdr, 0x204, (self.next_bid_seq + 1) << 2)
        struct.pack_into("<I", hdr, 4, pst_crc(hdr[8 : 8 + 471]))
        struct.pack_into("<I", hdr, 0x20C, pst_crc(hdr[8 : 8 + 516]))
        out[0:564] = hdr
        return bytes(out)


# ------------------------------------------------------------------ high-level archive builder


NAMED_PROP_SPECS: list[tuple[str, uuid.UUID, int]] = [
    ("appt_start", PSETID_APPOINTMENT, 0x820D),
    ("appt_end", PSETID_APPOINTMENT, 0x820E),
    ("appt_location", PSETID_APPOINTMENT, 0x8208),
    ("appt_recurring", PSETID_APPOINTMENT, 0x8223),
    ("appt_all_day", PSETID_APPOINTMENT, 0x8215),
    ("appt_recur_text", PSETID_APPOINTMENT, 0x8232),
    ("task_status", PSETID_TASK, 0x8101),
    ("task_percent", PSETID_TASK, 0x8102),
    ("task_start", PSETID_TASK, 0x8104),
    ("task_due", PSETID_TASK, 0x8105),
    ("task_complete", PSETID_TASK, 0x811C),
    ("task_completed_at", PSETID_TASK, 0x810F),
    ("task_owner", PSETID_TASK, 0x811F),
    ("task_recurring", PSETID_TASK, 0x8126),
    ("contact_email", PSETID_ADDRESS, 0x8084),
    ("common_start", PSETID_COMMON, 0x8516),
    ("common_end", PSETID_COMMON, 0x8517),
]

NAMED_PID: dict[str, int] = {
    name: 0x8000 + idx for idx, (name, _guid, _lid) in enumerate(NAMED_PROP_SPECS)
}


@dataclass
class AttachmentSpec:
    filename: str
    mime_type: str
    data: bytes
    content_id: str = ""


@dataclass
class RecipientSpec:
    name: str
    email: str
    recip_type: int = 1  # 1=To, 2=Cc


@dataclass
class ItemSpec:
    folder_path: str
    subject: str
    message_class: str = "IPM.Note"
    sender_name: str = ""
    sender_email: str = ""
    recipients: list[RecipientSpec] = field(default_factory=list)
    sent_at: datetime | None = None
    received_at: datetime | None = None
    is_read: bool = True
    importance: int = 1  # 0=low, 1=normal, 2=high
    body_html: str = ""
    body_text: str = ""
    internet_message_id: str = ""
    in_reply_to: str = ""
    references: str = ""
    attachments: list[AttachmentSpec] = field(default_factory=list)
    # Appointment / meeting
    start_at: datetime | None = None
    end_at: datetime | None = None
    location: str = ""
    is_all_day: bool = False
    is_recurring: bool = False
    recurrence_text: str = ""
    # Contact
    given_name: str = ""
    surname: str = ""
    contact_name: str = ""
    contact_email: str = ""
    contact_phone: str = ""
    contact_mobile: str = ""
    contact_company: str = ""
    contact_title: str = ""
    contact_department: str = ""
    contact_office: str = ""
    contact_manager: str = ""
    # Task
    task_status: int | None = None
    task_percent: float | None = None
    task_owner: str = ""
    is_complete: bool = False
    completed_at: datetime | None = None


def _build_name_to_id_map() -> bytes:
    guids = [PSETID_APPOINTMENT, PSETID_TASK, PSETID_ADDRESS, PSETID_COMMON]
    guid_stream = b"".join(guid.bytes_le for guid in guids)
    guid_index = {guid: idx for idx, guid in enumerate(guids)}
    entries = bytearray()
    for idx, (_name, guid, lid) in enumerate(NAMED_PROP_SPECS):
        entry_type = (3 + guid_index[guid]) * 2
        entries.extend(struct.pack("<IHH", lid, entry_type, idx))
    pc_bytes, _ = build_pc(
        [
            (0x0001, PT_LONG, 0),
            (0x0002, PT_BINARY, guid_stream),
            (0x0003, PT_BINARY, bytes(entries)),
            (0x0004, PT_BINARY, b""),
        ]
    )
    return pc_bytes


def _entry_id(record_key: bytes, nid: int) -> bytes:
    return b"\x00\x00\x00\x00" + record_key + struct.pack("<I", nid)


def _format_rfc2822_headers(item: ItemSpec) -> str:
    lines: list[str] = []
    if item.sender_email:
        from_hdr = f'"{item.sender_name}" <{item.sender_email}>' if item.sender_name else item.sender_email
        lines.append(f"From: {from_hdr}")
    to_list = [f'"{r.name}" <{r.email}>' if r.name else r.email for r in item.recipients if r.recip_type == 1]
    cc_list = [f'"{r.name}" <{r.email}>' if r.name else r.email for r in item.recipients if r.recip_type == 2]
    if to_list:
        lines.append(f"To: {', '.join(to_list)}")
    if cc_list:
        lines.append(f"Cc: {', '.join(cc_list)}")
    if item.subject:
        lines.append(f"Subject: {item.subject}")
    if item.sent_at:
        lines.append(f"Date: {item.sent_at.strftime('%a, %d %b %Y %H:%M:%S +0000')}")
    if item.internet_message_id:
        lines.append(f"Message-ID: <{item.internet_message_id}>")
    if item.in_reply_to:
        lines.append(f"In-Reply-To: <{item.in_reply_to}>")
    if item.references:
        lines.append(f"References: {item.references}")
    return "\r\n".join(lines) + ("\r\n" if lines else "")


def build_pst(
    store_name: str,
    folder_paths: list[str],
    items: list[ItemSpec],
    *,
    crypt_method: int = 0,
    password_flag: int = 0,
) -> bytes:
    writer = PstWriter(crypt_method=crypt_method)
    record_key = hashlib.md5(store_name.encode("utf-8")).digest()

    # Core special NIDs: 0x0021 (Store), 0x0061 (Name-to-ID), 0x0122 (Root Folder)
    top_nid = 0x8022
    store_pc, _ = build_pc(
        [
            (0x0FF9, PT_BINARY, record_key),
            (0x3001, PT_UNICODE, store_name),
            (0x35DF, PT_LONG, 0x000000FF),
            (0x35E0, PT_BINARY, _entry_id(record_key, top_nid)),
            (0x67FF, PT_LONG, password_flag),
        ]
    )
    writer.add_node(0x0021, store_pc)
    writer.add_node(0x0061, _build_name_to_id_map())

    # Allocate folder NIDs under Top of Personal Folders (0x8022)
    folder_nids: dict[str, int] = {"": 0x0122, "Top of Personal Folders": top_nid}
    folder_names: dict[int, str] = {0x0122: "Root", top_nid: "Top of Personal Folders"}
    folder_parent: dict[int, int] = {0x0122: 0x0122, top_nid: 0x0122}
    folder_children: dict[int, list[int]] = {0x0122: [top_nid], top_nid: []}

    next_folder_seq = 0x402  # 0x8042, 0x8062, ...
    for path in folder_paths:
        parts = [part for part in path.split("/") if part]
        parent_key = "Top of Personal Folders"
        for part in parts:
            full_key = f"{parent_key}/{part}"
            if full_key not in folder_nids:
                nid = (next_folder_seq << 5) | 0x02
                next_folder_seq += 1
                parent_nid = folder_nids[parent_key]
                folder_nids[full_key] = nid
                folder_names[nid] = part
                folder_parent[nid] = parent_nid
                folder_children.setdefault(parent_nid, []).append(nid)
                folder_children.setdefault(nid, [])
            parent_key = full_key

    # Assign items to folders and build message nodes
    folder_messages: dict[int, list[tuple[int, dict[int, Any]]]] = {nid: [] for nid in folder_names}
    next_msg_seq = 0x10000  # 0x200004, 0x200024, ...

    for item in items:
        folder_key = (
            item.folder_path
            if item.folder_path.startswith("Top of Personal Folders")
            else f"Top of Personal Folders/{item.folder_path}"
        )
        folder_nid = folder_nids[folder_key]
        msg_nid = (next_msg_seq << 5) | 0x04
        next_msg_seq += 1

        flags = 0x0001 if item.is_read else 0x0000
        if item.attachments:
            flags |= 0x0010  # MSGFLAG_HASATTACH

        headers = _format_rfc2822_headers(item)
        size_estimate = (
            len(item.body_html.encode("utf-8"))
            + len(item.body_text.encode("utf-8"))
            + sum(len(att.data) for att in item.attachments)
            + 512
        )

        props: list[tuple[int, int, Any]] = [
            (0x0017, PT_LONG, item.importance),
            (0x001A, PT_UNICODE, item.message_class),
            (0x0037, PT_UNICODE, item.subject),
            (0x0070, PT_UNICODE, item.subject),
            (0x0E07, PT_LONG, flags),
            (0x0E08, PT_LONG, size_estimate),
        ]
        if item.sender_name:
            props.append((0x0042, PT_UNICODE, item.sender_name))
            props.append((0x0C1A, PT_UNICODE, item.sender_name))
        if item.sender_email:
            props.append((0x0C1F, PT_UNICODE, item.sender_email))
            props.append((0x5D01, PT_UNICODE, item.sender_email))
        to_names = "; ".join(r.name or r.email for r in item.recipients if r.recip_type == 1)
        cc_names = "; ".join(r.name or r.email for r in item.recipients if r.recip_type == 2)
        if to_names:
            props.append((0x0E04, PT_UNICODE, to_names))
        if cc_names:
            props.append((0x0E03, PT_UNICODE, cc_names))
        if item.sent_at:
            props.append((0x0039, PT_SYSTIME, dt_to_filetime(item.sent_at)))
        if item.received_at:
            props.append((0x0E06, PT_SYSTIME, dt_to_filetime(item.received_at)))
        if headers:
            props.append((0x007D, PT_UNICODE, headers))
        if item.internet_message_id:
            props.append((0x1035, PT_UNICODE, f"<{item.internet_message_id}>"))
        if item.body_text:
            props.append((0x1000, PT_UNICODE, item.body_text))
        if item.body_html:
            props.append((0x1013, PT_BINARY, item.body_html.encode("utf-8")))

        # Appointment / meeting props
        if item.message_class.startswith(("IPM.Appointment", "IPM.Schedule.Meeting")):
            if item.start_at:
                props.append((NAMED_PID["appt_start"], PT_SYSTIME, dt_to_filetime(item.start_at)))
            if item.end_at:
                props.append((NAMED_PID["appt_end"], PT_SYSTIME, dt_to_filetime(item.end_at)))
            if item.location:
                props.append((NAMED_PID["appt_location"], PT_UNICODE, item.location))
            props.append((NAMED_PID["appt_recurring"], PT_BOOLEAN, item.is_recurring))
            props.append((NAMED_PID["appt_all_day"], PT_BOOLEAN, item.is_all_day))
            if item.recurrence_text:
                props.append((NAMED_PID["appt_recur_text"], PT_UNICODE, item.recurrence_text))

        # Task props
        if item.message_class.startswith("IPM.Task"):
            if item.start_at:
                props.append((NAMED_PID["task_start"], PT_SYSTIME, dt_to_filetime(item.start_at)))
            if item.end_at:
                props.append((NAMED_PID["task_due"], PT_SYSTIME, dt_to_filetime(item.end_at)))
            if item.completed_at:
                props.append(
                    (NAMED_PID["task_completed_at"], PT_SYSTIME, dt_to_filetime(item.completed_at))
                )
            if item.task_status is not None:
                props.append((NAMED_PID["task_status"], PT_LONG, item.task_status))
            if item.task_percent is not None:
                props.append((NAMED_PID["task_percent"], PT_DOUBLE, item.task_percent))
            props.append((NAMED_PID["task_complete"], PT_BOOLEAN, item.is_complete))
            if item.task_owner:
                props.append((NAMED_PID["task_owner"], PT_UNICODE, item.task_owner))
            props.append((NAMED_PID["task_recurring"], PT_BOOLEAN, item.is_recurring))

        # Contact props
        if item.message_class.startswith("IPM.Contact"):
            if item.given_name:
                props.append((0x3A06, PT_UNICODE, item.given_name))
            if item.surname:
                props.append((0x3A11, PT_UNICODE, item.surname))
            if item.contact_name:
                props.append((0x3001, PT_UNICODE, item.contact_name))
            if item.contact_email:
                props.append((NAMED_PID["contact_email"], PT_UNICODE, item.contact_email))
            if item.contact_phone:
                props.append((0x3A08, PT_UNICODE, item.contact_phone))
            if item.contact_mobile:
                props.append((0x3A1C, PT_UNICODE, item.contact_mobile))
            if item.contact_company:
                props.append((0x3A16, PT_UNICODE, item.contact_company))
            if item.contact_title:
                props.append((0x3A17, PT_UNICODE, item.contact_title))
            if item.contact_department:
                props.append((0x3A18, PT_UNICODE, item.contact_department))
            if item.contact_office:
                props.append((0x3A19, PT_UNICODE, item.contact_office))
            if item.contact_manager:
                props.append((0x3A4E, PT_UNICODE, item.contact_manager))

        subnodes: dict[int, bytes] = {}
        if item.recipients:
            recip_rows = [
                (
                    idx + 1,
                    {
                        0x0C15: recip.recip_type,
                        0x3001: recip.name or recip.email,
                        0x3002: "SMTP",
                        0x3003: recip.email,
                        0x39FE: recip.email,
                    },
                )
                for idx, recip in enumerate(item.recipients)
            ]
            subnodes[0x0692] = build_tc(
                [
                    (0x0C15, PT_LONG),
                    (0x3001, PT_UNICODE),
                    (0x3002, PT_UNICODE),
                    (0x3003, PT_UNICODE),
                    (0x39FE, PT_UNICODE),
                ],
                recip_rows,
            )

        if item.attachments:
            att_rows: list[tuple[int, dict[int, Any]]] = []
            for idx, att in enumerate(item.attachments):
                att_nid = ((0x400 + idx) << 5) | 0x05
                ext = Path(att.filename).suffix or ""
                att_props: list[tuple[int, int, Any]] = [
                    (0x0E20, PT_LONG, len(att.data)),
                    (0x3001, PT_UNICODE, att.filename),
                    (0x3701, PT_BINARY, att.data),
                    (0x3703, PT_UNICODE, ext),
                    (0x3704, PT_UNICODE, att.filename[:12]),
                    (0x3705, PT_LONG, 1),  # ATTACH_BY_VALUE
                    (0x3707, PT_UNICODE, att.filename),
                    (0x370B, PT_LONG, 0xFFFFFFFF),
                    (0x370E, PT_UNICODE, att.mime_type),
                    (0x3714, PT_LONG, 4 if att.content_id else 0),
                ]
                if att.content_id:
                    att_props.append((0x3712, PT_UNICODE, att.content_id))
                att_pc, att_sub = build_pc(att_props)
                subnodes[att_nid] = att_pc
                for sub_id, sub_blob in att_sub.items():
                    # Remap large binary attachment subnode to unique subnode NID
                    unique_sub = ((0x800 + idx) << 5) | 0x1F
                    if sub_id != unique_sub:
                        # If attachment data > 3500 bytes, patch the NID reference inside att_pc
                        att_pc = att_pc.replace(
                            struct.pack("<I", sub_id), struct.pack("<I", unique_sub), 1
                        )
                        subnodes[att_nid] = att_pc
                    subnodes[unique_sub] = sub_blob

                att_rows.append(
                    (
                        att_nid,
                        {
                            0x0E20: len(att.data),
                            0x3001: att.filename,
                            0x3703: ext,
                            0x3705: 1,
                            0x3707: att.filename,
                            0x370B: 0xFFFFFFFF,
                            0x370E: att.mime_type,
                            0x3712: att.content_id or None,
                            0x3714: 4 if att.content_id else 0,
                        },
                    )
                )
            subnodes[0x0671] = build_tc(
                [
                    (0x0E20, PT_LONG),
                    (0x3001, PT_UNICODE),
                    (0x3703, PT_UNICODE),
                    (0x3705, PT_LONG),
                    (0x3707, PT_UNICODE),
                    (0x370B, PT_LONG),
                    (0x370E, PT_UNICODE),
                    (0x3712, PT_UNICODE),
                    (0x3714, PT_LONG),
                ],
                att_rows,
            )

        msg_pc, msg_sub = build_pc(props, subnodes)
        writer.add_node(msg_nid, msg_pc, nid_parent=folder_nid, subnodes=msg_sub)

        folder_messages[folder_nid].append(
            (
                msg_nid,
                {
                    0x0017: item.importance,
                    0x001A: item.message_class,
                    0x0037: item.subject,
                    0x0042: item.sender_name or None,
                    0x0E06: dt_to_filetime(item.received_at) if item.received_at else None,
                    0x0E07: flags,
                    0x0E08: size_estimate,
                },
            )
        )

    # Emit folder nodes (PC, Hierarchy TC, Contents TC, Associated Contents TC)
    for folder_nid, name in folder_names.items():
        children = folder_children.get(folder_nid, [])
        msgs = folder_messages.get(folder_nid, [])
        unread_count = sum(1 for _mid, row in msgs if not (row[0x0E07] & 0x0001))

        folder_pc, _ = build_pc(
            [
                (0x3001, PT_UNICODE, name),
                (0x3602, PT_LONG, len(msgs)),
                (0x3603, PT_LONG, unread_count),
                (0x360A, PT_BOOLEAN, bool(children)),
            ]
        )
        writer.add_node(folder_nid, folder_pc, nid_parent=folder_parent[folder_nid])

        hier_rows = [
            (
                child_nid,
                {
                    0x3001: folder_names[child_nid],
                    0x3602: len(folder_messages.get(child_nid, [])),
                    0x3603: sum(
                        1
                        for _mid, row in folder_messages.get(child_nid, [])
                        if not (row[0x0E07] & 0x0001)
                    ),
                    0x360A: bool(folder_children.get(child_nid, [])),
                    0x3613: "IPF.Note",
                },
            )
            for child_nid in children
        ]
        hier_tc = build_tc(
            [
                (0x3001, PT_UNICODE),
                (0x3602, PT_LONG),
                (0x3603, PT_LONG),
                (0x360A, PT_BOOLEAN),
                (0x3613, PT_UNICODE),
            ],
            hier_rows,
        )
        writer.add_node((folder_nid & ~0x1F) | 0x0D, hier_tc)

        contents_tc = build_tc(
            [
                (0x0017, PT_LONG),
                (0x001A, PT_UNICODE),
                (0x0037, PT_UNICODE),
                (0x0042, PT_UNICODE),
                (0x0E06, PT_SYSTIME),
                (0x0E07, PT_LONG),
                (0x0E08, PT_LONG),
            ],
            msgs,
        )
        writer.add_node((folder_nid & ~0x1F) | 0x0E, contents_tc)

        assoc_tc = build_tc([(0x001A, PT_UNICODE)], [])
        writer.add_node((folder_nid & ~0x1F) | 0x0F, assoc_tc)

    return writer.serialize()


# ------------------------------------------------------------------ sample definitions


def _workplace_full() -> bytes:
    png_badge = make_png(32, 32, (28, 78, 216), (255, 255, 255))
    png_chart = make_png(64, 48, (15, 118, 110), (240, 253, 250))
    pdf_brief = make_pdf(
        "Q4 Release Brief (Synthetic Sample)",
        [
            "Prepared by: Example Engineering Team",
            "Status: Green for staging cutover on December 15, 2026.",
            "Checklist: Smoke tests, export PDF verification, offline OST check.",
        ],
    )
    csv_metrics = (
        b"service,p95_ms,error_rate,owner\n"
        b"mail-index,42,0.001,Alice Chen\n"
        b"search-api,18,0.000,Bob Patel\n"
        b"pdf-export,190,0.002,Carol Wu\n"
    )
    json_config = (
        b'{\n  "release": "2026.12.1",\n  "channel": "preview",\n'
        b'  "features": ["threads", "calendar-recurrence", "multi-archive"]\n}\n'
    )

    items = [
        # 3-message thread across Inbox and Sent Items
        ItemSpec(
            folder_path="Inbox",
            subject="Q4 Release Readiness",
            sender_name="Alice Chen",
            sender_email="alice.chen@example.test",
            recipients=[
                RecipientSpec("Dev Team", "dev-team@example.test", 1),
                RecipientSpec("QA Lead", "qa-lead@example.test", 2),
            ],
            sent_at=datetime(2026, 12, 1, 9, 15, tzinfo=UTC),
            received_at=datetime(2026, 12, 1, 9, 15, tzinfo=UTC),
            is_read=False,
            importance=2,
            internet_message_id="msg-q4-1@example.test",
            body_html="<p>Team,</p><p>Please confirm sign-off on the Q4 release checklist by Thursday.</p>",
            body_text="Team,\n\nPlease confirm sign-off on the Q4 release checklist by Thursday.",
        ),
        ItemSpec(
            folder_path="Sent Items",
            subject="Re: Q4 Release Readiness",
            sender_name="Bob Patel",
            sender_email="bob.patel@example.test",
            recipients=[
                RecipientSpec("Alice Chen", "alice.chen@example.test", 1),
                RecipientSpec("QA Lead", "qa-lead@example.test", 2),
            ],
            sent_at=datetime(2026, 12, 1, 11, 30, tzinfo=UTC),
            received_at=datetime(2026, 12, 1, 11, 30, tzinfo=UTC),
            is_read=True,
            importance=1,
            internet_message_id="msg-q4-2@example.test",
            in_reply_to="msg-q4-1@example.test",
            references="<msg-q4-1@example.test>",
            body_html=(
                "<p>Backend benchmarks look solid and all export routes are green.</p>"
                "<hr><div><b>From:</b> Alice Chen<br><b>Sent:</b> Dec 1, 2026 9:15 AM<br>"
                "<p>Please confirm sign-off on the Q4 release checklist by Thursday.</p></div>"
            ),
            body_text=(
                "Backend benchmarks look solid and all export routes are green.\n\n"
                "From: Alice Chen\nSent: Dec 1, 2026 9:15 AM\n"
                "Please confirm sign-off on the Q4 release checklist by Thursday."
            ),
        ),
        ItemSpec(
            folder_path="Inbox",
            subject="Re: Q4 Release Readiness",
            sender_name="Alice Chen",
            sender_email="alice.chen@example.test",
            recipients=[
                RecipientSpec("Bob Patel", "bob.patel@example.test", 1),
                RecipientSpec("QA Lead", "qa-lead@example.test", 2),
            ],
            sent_at=datetime(2026, 12, 2, 8, 45, tzinfo=UTC),
            received_at=datetime(2026, 12, 2, 8, 45, tzinfo=UTC),
            is_read=False,
            importance=1,
            internet_message_id="msg-q4-3@example.test",
            in_reply_to="msg-q4-2@example.test",
            references="<msg-q4-1@example.test> <msg-q4-2@example.test>",
            body_html=(
                "<p>Thanks Bob — locking the release branch tonight.</p>"
                "<hr><div><b>From:</b> Bob Patel<br><b>Sent:</b> Dec 1, 2026 11:30 AM<br>"
                "<p>Backend benchmarks look solid and all export routes are green.</p></div>"
            ),
            body_text=(
                "Thanks Bob — locking the release branch tonight.\n\n"
                "From: Bob Patel\nSent: Dec 1, 2026 11:30 AM\n"
                "Backend benchmarks look solid and all export routes are green."
            ),
        ),
        # HTML email with inline CID + 4 downloadable attachments
        ItemSpec(
            folder_path="Inbox",
            subject="Q4 Product Update & Launch Kit",
            sender_name="Carol Wu",
            sender_email="carol.wu@example.test",
            recipients=[RecipientSpec("Product Engineering", "eng@example.test", 1)],
            sent_at=datetime(2026, 12, 3, 14, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 3, 14, 0, tzinfo=UTC),
            is_read=True,
            importance=1,
            internet_message_id="msg-launch-kit@example.test",
            body_html=(
                '<div><img src="cid:brand-badge@example" alt="Brand badge" width="32" height="32">'
                "<h3>Q4 Launch Kit</h3>"
                "<p>Attached are the roadmap chart, PDF brief, CSV latency metrics, and JSON manifest.</p>"
                "</div>"
            ),
            body_text="Q4 Launch Kit: attached roadmap chart, PDF brief, CSV metrics, and JSON manifest.",
            attachments=[
                AttachmentSpec("brand-badge.png", "image/png", png_badge, content_id="brand-badge@example"),
                AttachmentSpec("roadmap-chart.png", "image/png", png_chart),
                AttachmentSpec("q4-brief.pdf", "application/pdf", pdf_brief),
                AttachmentSpec("launch-metrics.csv", "text/csv", csv_metrics),
                AttachmentSpec("release-config.json", "application/json", json_config),
            ],
        ),
        # Plain-text-only mail in nested subfolder
        ItemSpec(
            folder_path="Projects/Q4 Launch",
            subject="Launch Checklist Notes",
            sender_name="David Kim",
            sender_email="david.kim@example.test",
            recipients=[RecipientSpec("Alice Chen", "alice.chen@example.test", 1)],
            sent_at=datetime(2026, 12, 4, 16, 20, tzinfo=UTC),
            received_at=datetime(2026, 12, 4, 16, 20, tzinfo=UTC),
            is_read=True,
            internet_message_id="msg-plain-notes@example.test",
            body_text=(
                "Plain-text note for Q4 Launch:\n"
                "1. Verify sample archives open cleanly.\n"
                "2. Check attachment text preview for CSV and JSON.\n"
                "3. Confirm print & PDF export layout."
            ),
        ),
        # Meeting request (counted under mail/meeting, not duplicated in Calendar)
        ItemSpec(
            folder_path="Inbox",
            subject="Invitation: Q4 Go/No-Go Sync",
            message_class="IPM.Schedule.Meeting.Request",
            sender_name="Alice Chen",
            sender_email="alice.chen@example.test",
            recipients=[RecipientSpec("Bob Patel", "bob.patel@example.test", 1)],
            sent_at=datetime(2026, 12, 4, 18, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 4, 18, 0, tzinfo=UTC),
            start_at=datetime(2026, 12, 9, 17, 0, tzinfo=UTC),
            end_at=datetime(2026, 12, 9, 17, 45, tzinfo=UTC),
            location="Conf Room Horizon",
            is_read=False,
            internet_message_id="msg-meeting-req@example.test",
            body_text="Final go/no-go review before production rollout.",
        ),
        # Calendar appointments (timed, all-day, recurring)
        ItemSpec(
            folder_path="Calendar",
            subject="Architecture Review",
            message_class="IPM.Appointment",
            sender_name="Carol Wu",
            sender_email="carol.wu@example.test",
            sent_at=datetime(2026, 12, 10, 15, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 10, 15, 0, tzinfo=UTC),
            start_at=datetime(2026, 12, 10, 15, 0, tzinfo=UTC),
            end_at=datetime(2026, 12, 10, 16, 0, tzinfo=UTC),
            location="Room 4B / Bridge",
            body_text="Walk through multi-archive lease lifecycle and parser memory bounds.",
        ),
        ItemSpec(
            folder_path="Calendar",
            subject="Annual Engineering Offsite",
            message_class="IPM.Appointment",
            sender_name="Alice Chen",
            sender_email="alice.chen@example.test",
            sent_at=datetime(2026, 12, 14, 0, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 14, 0, 0, tzinfo=UTC),
            start_at=datetime(2026, 12, 14, 0, 0, tzinfo=UTC),
            end_at=datetime(2026, 12, 15, 0, 0, tzinfo=UTC),
            location="North Campus Auditorium",
            is_all_day=True,
            body_text="Full-day planning workshop and roadmap retrospective.",
        ),
        ItemSpec(
            folder_path="Calendar",
            subject="Platform Standup",
            message_class="IPM.Appointment",
            sender_name="Bob Patel",
            sender_email="bob.patel@example.test",
            sent_at=datetime(2026, 12, 1, 10, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 1, 10, 0, tzinfo=UTC),
            start_at=datetime(2026, 12, 1, 10, 0, tzinfo=UTC),
            end_at=datetime(2026, 12, 1, 10, 30, tzinfo=UTC),
            location="Online / Standup Room",
            is_recurring=True,
            recurrence_text="Occurs every Monday and Wednesday effective 12/01/2026 until 12/31/2026 from 10:00 AM to 10:30 AM.",
            body_text="Bi-weekly engineering triage and status check-in.",
        ),
        # Contacts
        ItemSpec(
            folder_path="Contacts",
            subject="Priya Nair",
            message_class="IPM.Contact",
            given_name="Priya",
            surname="Nair",
            contact_name="Priya Nair",
            contact_email="priya.nair@example.test",
            contact_phone="+1-555-0104",
            contact_mobile="+1-555-0192",
            contact_company="Example Corp",
            contact_title="Staff Systems Engineer",
            contact_department="Core Infrastructure",
            contact_office="Building 3, Floor 5",
            contact_manager="Alice Chen",
            body_text="Primary escalation point for storage and indexing issues.",
        ),
        ItemSpec(
            folder_path="Contacts",
            subject="David Kim",
            message_class="IPM.Contact",
            given_name="David",
            surname="Kim",
            contact_name="David Kim",
            contact_email="david.kim@example.test",
            contact_phone="+1-555-0148",
            contact_mobile="+1-555-0177",
            contact_company="Example Corp",
            contact_title="Product Lead",
            contact_department="Desktop Applications",
            contact_office="Building 1, Floor 2",
            contact_manager="Carol Wu",
            body_text="Coordinates release notes and cross-platform QA.",
        ),
        # Tasks
        ItemSpec(
            folder_path="Tasks",
            subject="Audit dependency licenses",
            message_class="IPM.Task",
            sent_at=datetime(2026, 12, 2, 12, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 2, 12, 0, tzinfo=UTC),
            start_at=datetime(2026, 12, 1, 9, 0, tzinfo=UTC),
            end_at=datetime(2026, 12, 12, 17, 0, tzinfo=UTC),
            task_status=1,  # In progress
            task_percent=0.6,
            task_owner="Bob Patel",
            is_complete=False,
            body_text="Confirm THIRD-PARTY notices match pinned wheels and npm lockfile.",
        ),
        ItemSpec(
            folder_path="Tasks",
            subject="Publish release notes draft",
            message_class="IPM.Task",
            sent_at=datetime(2026, 11, 28, 12, 0, tzinfo=UTC),
            received_at=datetime(2026, 11, 28, 12, 0, tzinfo=UTC),
            start_at=datetime(2026, 11, 20, 9, 0, tzinfo=UTC),
            end_at=datetime(2026, 11, 30, 17, 0, tzinfo=UTC),
            completed_at=datetime(2026, 11, 29, 15, 30, tzinfo=UTC),
            task_status=2,  # Complete
            task_percent=1.0,
            task_owner="Alice Chen",
            is_complete=True,
            body_text="Drafted changelog and contributor acknowledgements.",
        ),
        # Notes
        ItemSpec(
            folder_path="Notes",
            subject="Deployment window reminder",
            message_class="IPM.StickyNote",
            sent_at=datetime(2026, 12, 3, 9, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 3, 9, 0, tzinfo=UTC),
            body_text="Maintenance window starts Saturday 02:00 UTC. Keep backup snapshots for 14 days.",
        ),
        ItemSpec(
            folder_path="Notes",
            subject="API deprecation checklist",
            message_class="IPM.StickyNote",
            sent_at=datetime(2026, 12, 4, 10, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 4, 10, 0, tzinfo=UTC),
            body_text="Verify legacy endpoint aliases return 410 only after v2 clients reach 98% adoption.",
        ),
    ]

    return build_pst(
        "Workplace Full (Sample)",
        ["Inbox", "Sent Items", "Projects/Q4 Launch", "Calendar", "Contacts", "Tasks", "Notes"],
        items,
    )


def _support_desk() -> bytes:
    trace_log = (
        b"[2026-12-01T14:12:03Z] ERROR checkout-gateway: upstream timeout after 5000ms\n"
        b"[2026-12-01T14:12:04Z] WARN retry-worker: scheduling attempt 2 for order #88412\n"
    )
    latency_csv = (
        b"region,p50_ms,p99_ms,timeouts\n"
        b"us-east,19,210,14\n"
        b"eu-west,24,145,2\n"
    )
    banner_png = make_png(48, 24, (220, 38, 38), (254, 226, 226))

    items = [
        # Conv 1: 3-message incident escalation across Inbox -> Escalations -> Resolved
        ItemSpec(
            folder_path="Inbox",
            subject="Timeout spikes on checkout API",
            sender_name="Monitor Bot",
            sender_email="alerts@example.test",
            recipients=[RecipientSpec("Support Triage", "triage@example.test", 1)],
            sent_at=datetime(2026, 12, 1, 14, 15, tzinfo=UTC),
            received_at=datetime(2026, 12, 1, 14, 15, tzinfo=UTC),
            is_read=False,
            importance=2,
            internet_message_id="inc-101-a@example.test",
            body_html="<p>Alert: checkout API p99 exceeded 200ms in us-east. See attached trace.</p>",
            body_text="Alert: checkout API p99 exceeded 200ms in us-east. See attached trace.",
            attachments=[AttachmentSpec("error-trace.txt", "text/plain", trace_log)],
        ),
        ItemSpec(
            folder_path="Escalations",
            subject="Re: Timeout spikes on checkout API",
            sender_name="Elena Rostova",
            sender_email="elena@example.test",
            recipients=[
                RecipientSpec("On-Call SRE", "sre@example.test", 1),
                RecipientSpec("Support Triage", "triage@example.test", 2),
            ],
            sent_at=datetime(2026, 12, 1, 14, 42, tzinfo=UTC),
            received_at=datetime(2026, 12, 1, 14, 42, tzinfo=UTC),
            is_read=True,
            importance=2,
            internet_message_id="inc-101-b@example.test",
            in_reply_to="inc-101-a@example.test",
            references="<inc-101-a@example.test>",
            body_html=(
                "<p>Isolated the connection pool exhaustion in us-east. Attaching regional latency metrics.</p>"
                "<hr><div><b>From:</b> Monitor Bot<br><b>Sent:</b> Dec 1, 2026 2:15 PM<br>"
                "<p>Alert: checkout API p99 exceeded 200ms in us-east.</p></div>"
            ),
            body_text="Isolated the connection pool exhaustion in us-east.",
            attachments=[AttachmentSpec("latency-report.csv", "text/csv", latency_csv)],
        ),
        ItemSpec(
            folder_path="Resolved",
            subject="Re: Timeout spikes on checkout API",
            sender_name="On-Call SRE",
            sender_email="sre@example.test",
            recipients=[RecipientSpec("Support Triage", "triage@example.test", 1)],
            sent_at=datetime(2026, 12, 1, 16, 5, tzinfo=UTC),
            received_at=datetime(2026, 12, 1, 16, 5, tzinfo=UTC),
            is_read=True,
            importance=1,
            internet_message_id="inc-101-c@example.test",
            in_reply_to="inc-101-b@example.test",
            references="<inc-101-a@example.test> <inc-101-b@example.test>",
            body_html="<p>Pool size bumped and healthy for 60 minutes. Marking resolved.</p>",
            body_text="Pool size bumped and healthy for 60 minutes. Marking resolved.",
        ),
        # Conv 2: 2 messages
        ItemSpec(
            folder_path="Inbox",
            subject="SSO certificate renewal confirmation",
            sender_name="Identity Ops",
            sender_email="iam@example.test",
            recipients=[RecipientSpec("Support Desk", "support@example.test", 1)],
            sent_at=datetime(2026, 11, 18, 10, 0, tzinfo=UTC),
            received_at=datetime(2026, 11, 18, 10, 0, tzinfo=UTC),
            is_read=True,
            importance=1,
            internet_message_id="sso-201-a@example.test",
            body_html="<p>Scheduled SAML metadata certificate rotation completes November 20.</p>",
            body_text="Scheduled SAML metadata certificate rotation completes November 20.",
        ),
        ItemSpec(
            folder_path="Resolved",
            subject="Re: SSO certificate renewal confirmation",
            sender_name="Support Desk",
            sender_email="support@example.test",
            recipients=[RecipientSpec("Identity Ops", "iam@example.test", 1)],
            sent_at=datetime(2026, 11, 20, 17, 10, tzinfo=UTC),
            received_at=datetime(2026, 11, 20, 17, 10, tzinfo=UTC),
            is_read=True,
            importance=1,
            internet_message_id="sso-201-b@example.test",
            in_reply_to="sso-201-a@example.test",
            references="<sso-201-a@example.test>",
            body_html="<p>Confirmed new certificate active across all tenant logins.</p>",
            body_text="Confirmed new certificate active across all tenant logins.",
        ),
        # Conv 3: Digest with PNG attachment
        ItemSpec(
            folder_path="Inbox",
            subject="Weekly incident digest — Nov 2026",
            sender_name="Reliability Lead",
            sender_email="reliability@example.test",
            recipients=[RecipientSpec("Support Desk", "support@example.test", 1)],
            sent_at=datetime(2026, 11, 12, 9, 0, tzinfo=UTC),
            received_at=datetime(2026, 11, 12, 9, 0, tzinfo=UTC),
            is_read=False,
            importance=0,
            internet_message_id="digest-301@example.test",
            body_html="<p>99.98% uptime for the week. Two minor webhook delays resolved.</p>",
            body_text="99.98% uptime for the week. Two minor webhook delays resolved.",
            attachments=[AttachmentSpec("status-banner.png", "image/png", banner_png)],
        ),
        # Conv 4: Older Oct message for date-filter testing
        ItemSpec(
            folder_path="Escalations",
            subject="Webhook retry queue alert",
            sender_name="Monitor Bot",
            sender_email="alerts@example.test",
            recipients=[RecipientSpec("Support Triage", "triage@example.test", 1)],
            sent_at=datetime(2026, 10, 15, 7, 30, tzinfo=UTC),
            received_at=datetime(2026, 10, 15, 7, 30, tzinfo=UTC),
            is_read=False,
            importance=2,
            internet_message_id="webhook-401@example.test",
            body_text="Retry queue depth exceeded 500 messages due to downstream maintenance.",
        ),
    ]

    return build_pst("Support Desk (Sample)", ["Inbox", "Escalations", "Resolved"], items)


def _offline_cache_ost() -> bytes:
    itinerary = (
        b"Flight OA-412 | Departs 09:15 UTC -> Arrives 12:45 UTC\n"
        b"Hotel: Downtown Conference Center (Confirmation #EX-9042)\n"
    )
    items = [
        ItemSpec(
            folder_path="Inbox",
            subject="Q1 Conference Travel Itinerary",
            sender_name="Travel Desk",
            sender_email="travel@example.test",
            recipients=[RecipientSpec("Samira Khan", "samira.khan@example.test", 1)],
            sent_at=datetime(2026, 12, 4, 13, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 4, 13, 0, tzinfo=UTC),
            is_read=False,
            importance=1,
            internet_message_id="ost-travel-1@example.test",
            body_html="<p>Your offline OST copy contains your flight and hotel itinerary.</p>",
            body_text="Your offline OST copy contains your flight and hotel itinerary.",
            attachments=[AttachmentSpec("itinerary.txt", "text/plain", itinerary)],
        ),
        ItemSpec(
            folder_path="Drafts",
            subject="Draft: Travel Expense Summary",
            sender_name="Samira Khan",
            sender_email="samira.khan@example.test",
            recipients=[RecipientSpec("Finance Team", "finance@example.test", 1)],
            sent_at=datetime(2026, 12, 5, 11, 20, tzinfo=UTC),
            received_at=datetime(2026, 12, 5, 11, 20, tzinfo=UTC),
            is_read=True,
            importance=1,
            internet_message_id="ost-draft-2@example.test",
            body_text="Draft itemized receipts for airfare, transit pass, and conference registration.",
        ),
        ItemSpec(
            folder_path="Inbox",
            subject="Security Advisory: Rotate Dev Tokens",
            sender_name="Security Team",
            sender_email="security@example.test",
            recipients=[RecipientSpec("Engineering All", "eng-all@example.test", 1)],
            sent_at=datetime(2026, 12, 5, 16, 45, tzinfo=UTC),
            received_at=datetime(2026, 12, 5, 16, 45, tzinfo=UTC),
            is_read=True,
            importance=2,
            internet_message_id="ost-sec-3@example.test",
            body_html="<p>Reminder: rotate local sandbox API tokens before year-end freeze.</p>",
            body_text="Reminder: rotate local sandbox API tokens before year-end freeze.",
        ),
        ItemSpec(
            folder_path="Calendar",
            subject="Flight OA-412 to Austin",
            message_class="IPM.Appointment",
            sender_name="Samira Khan",
            sender_email="samira.khan@example.test",
            sent_at=datetime(2026, 12, 18, 9, 15, tzinfo=UTC),
            received_at=datetime(2026, 12, 18, 9, 15, tzinfo=UTC),
            start_at=datetime(2026, 12, 18, 9, 15, tzinfo=UTC),
            end_at=datetime(2026, 12, 18, 12, 45, tzinfo=UTC),
            location="Terminal 2 Gate B4",
            body_text="Boarding begins at 08:40 UTC. Offline ticket saved in Inbox.",
        ),
        ItemSpec(
            folder_path="Notes",
            subject="Offline travel checklist",
            message_class="IPM.StickyNote",
            sent_at=datetime(2026, 12, 5, 12, 0, tzinfo=UTC),
            received_at=datetime(2026, 12, 5, 12, 0, tzinfo=UTC),
            body_text="1. Download slides locally.\n2. Pack USB-C adapter.\n3. Check gate terminal.",
        ),
    ]

    return build_pst(
        "Offline Cache (Sample OST)",
        ["Inbox", "Drafts", "Calendar", "Notes"],
        items,
        crypt_method=1,  # NDB_CRYPT_PERMUTE (compressible)
        password_flag=0x12345678,  # Legacy Outlook password protection metadata flag
    )


def generate(output_dir: Path = SAMPLES_DIR) -> dict[str, str]:
    output_dir.mkdir(parents=True, exist_ok=True)
    builders = {
        "workplace-full.pst": _workplace_full,
        "support-desk.pst": _support_desk,
        "offline-cache.ost": _offline_cache_ost,
    }
    hashes: dict[str, str] = {}
    for filename, builder in builders.items():
        data = builder()
        target = output_dir / filename
        target.write_bytes(data)
        digest = hashlib.sha256(data).hexdigest()
        hashes[filename] = digest
        print(f"Wrote {target} ({len(data):,} bytes, sha256={digest})")
    return hashes


if __name__ == "__main__":
    generate()
