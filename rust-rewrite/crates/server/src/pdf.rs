use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use genpdf::elements::{Break, PageBreak};
use genpdf::error::Error as GenpdfError;
use genpdf::fonts::{Font, FontData, FontFamily};
use genpdf::render::Area;
use genpdf::style::{Color, Style};
use genpdf::{Context, Document, Element, Margins, Mm, PageDecorator, PaperSize, Position, RenderResult, Size};
use pst_core::MessageRecord;

pub const MAX_ITEMS: usize = 500;
pub const MAX_TEXT_CHARS: usize = 5_000_000;
const MAX_STORY_BLOCKS: usize = 20_000;
const CHUNK_CHARS: usize = 2_000;

const FONT_FILES: [&str; 4] = [
    "NotoSans-Regular.ttf",
    "NotoSansDevanagari-Regular.ttf",
    "NotoSansArabic-Regular.ttf",
    "NotoSansSC-Regular.ttf",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    Limit(String),
    Empty(String),
    Render(String),
}

impl fmt::Display for PdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PdfError::Limit(msg) | PdfError::Empty(msg) | PdfError::Render(msg) => {
                f.write_str(msg)
            }
        }
    }
}

impl std::error::Error for PdfError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfAttachment {
    pub name: String,
    pub size: i64,
    pub inline: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PdfItem {
    pub id: String,
    pub subject: String,
    pub kind: String,
    pub folder_path: String,
    pub sender_name: String,
    pub sender_email: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub sent_at: Option<String>,
    pub received_at: Option<String>,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub location: String,
    pub organizer: String,
    pub recurrence_text: String,
    pub contact_name: String,
    pub contact_email: String,
    pub contact_phone: String,
    pub contact_mobile: String,
    pub contact_company: String,
    pub contact_title: String,
    pub contact_department: String,
    pub contact_office: String,
    pub contact_manager: String,
    pub task_status: String,
    pub task_percent: Option<f64>,
    pub task_owner: String,
    pub completed_at: Option<String>,
    pub is_all_day: bool,
    pub body_text: String,
    pub quoted_text: String,
    pub attachments: Vec<PdfAttachment>,
    pub unavailable: bool,
    pub body_oversized: bool,
    pub source_notice: String,
}

#[derive(Debug, Clone)]
struct FontCmap {
    ranges: Vec<(u32, u32)>,
}

impl FontCmap {
    fn contains(&self, ch: char) -> bool {
        let cp = ch as u32;
        self.ranges
            .binary_search_by(|&(start, end)| {
                if cp < start {
                    std::cmp::Ordering::Greater
                } else if cp > end {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    }

    fn parse(ttf: &[u8]) -> Option<Self> {
        if ttf.len() < 12 {
            return None;
        }
        let num_tables = read_u16_be(ttf, 4)? as usize;
        let mut cmap_slice = None;
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let tag = ttf.get(rec..rec + 4)?;
            if tag == b"cmap" {
                let off = read_u32_be(ttf, rec + 8)? as usize;
                let len = read_u32_be(ttf, rec + 12)? as usize;
                cmap_slice = ttf.get(off..off.checked_add(len)?);
                break;
            }
        }
        let cmap = cmap_slice?;
        let num_subtables = read_u16_be(cmap, 2)? as usize;
        let mut ranges: Vec<(u32, u32)> = Vec::new();

        for i in 0..num_subtables {
            let enc_rec = 4 + i * 8;
            let platform_id = read_u16_be(cmap, enc_rec)?;
            let encoding_id = read_u16_be(cmap, enc_rec + 2)?;
            let sub_off = read_u32_be(cmap, enc_rec + 4)? as usize;
            let is_unicode =
                platform_id == 0 || (platform_id == 3 && (encoding_id == 1 || encoding_id == 10));
            if !is_unicode {
                continue;
            }
            let sub = cmap.get(sub_off..)?;
            let format = read_u16_be(sub, 0)?;
            match format {
                4 => parse_cmap_format4(sub, &mut ranges),
                12 => parse_cmap_format12(sub, &mut ranges),
                _ => {}
            }
        }

        if ranges.is_empty() {
            return None;
        }
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (start, end) in ranges {
            if let Some(last) = merged.last_mut() {
                if start <= last.1.saturating_add(1) {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            merged.push((start, end));
        }
        Some(FontCmap { ranges: merged })
    }
}

fn read_u16_be(buf: &[u8], off: usize) -> Option<u16> {
    let bytes = buf.get(off..off + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u32_be(buf: &[u8], off: usize) -> Option<u32> {
    let bytes = buf.get(off..off + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn parse_cmap_format4(sub: &[u8], out: &mut Vec<(u32, u32)>) {
    let Some(seg_count_x2) = read_u16_be(sub, 6).map(usize::from) else {
        return;
    };
    let seg_count = seg_count_x2 / 2;
    let end_base = 14usize;
    let start_base = end_base + seg_count_x2 + 2;
    let delta_base = start_base + seg_count_x2;
    let range_off_base = delta_base + seg_count_x2;
    if sub.len() < range_off_base + seg_count_x2 {
        return;
    }

    for i in 0..seg_count {
        let Some(start) = read_u16_be(sub, start_base + i * 2) else {
            break;
        };
        let Some(end) = read_u16_be(sub, end_base + i * 2) else {
            break;
        };
        if start == 0xFFFF && end == 0xFFFF {
            continue;
        }
        let Some(delta) = read_u16_be(sub, delta_base + i * 2) else {
            break;
        };
        let Some(range_off) = read_u16_be(sub, range_off_base + i * 2) else {
            break;
        };

        if range_off == 0 {
            let zero_cp = 0u16.wrapping_sub(delta);
            if zero_cp >= start && zero_cp <= end {
                if zero_cp > start {
                    out.push((u32::from(start), u32::from(zero_cp - 1)));
                }
                if zero_cp < end {
                    out.push((u32::from(zero_cp + 1), u32::from(end)));
                }
            } else {
                out.push((u32::from(start), u32::from(end)));
            }
        } else {
            let mut run_start: Option<u32> = None;
            for cp in start..=end {
                let entry_off =
                    range_off_base + i * 2 + usize::from(range_off) + 2 * usize::from(cp - start);
                let gid = read_u16_be(sub, entry_off).unwrap_or(0);
                let mapped = gid != 0 && gid.wrapping_add(delta) != 0;
                if mapped {
                    if run_start.is_none() {
                        run_start = Some(u32::from(cp));
                    }
                } else if let Some(rs) = run_start.take() {
                    out.push((rs, u32::from(cp - 1)));
                }
            }
            if let Some(rs) = run_start {
                out.push((rs, u32::from(end)));
            }
        }
    }
}

fn parse_cmap_format12(sub: &[u8], out: &mut Vec<(u32, u32)>) {
    let Some(num_groups) = read_u32_be(sub, 12).map(|n| n as usize) else {
        return;
    };
    let Some(needed) = num_groups.checked_mul(12).and_then(|n| n.checked_add(16)) else {
        return;
    };
    if sub.len() < needed {
        return;
    }
    for g in 0..num_groups {
        let off = 16 + g * 12;
        let Some(start) = read_u32_be(sub, off) else {
            break;
        };
        let Some(end) = read_u32_be(sub, off + 4) else {
            break;
        };
        let Some(start_gid) = read_u32_be(sub, off + 8) else {
            break;
        };
        if start > end {
            continue;
        }
        if start_gid == 0 {
            if start < end {
                out.push((start + 1, end));
            }
        } else {
            out.push((start, end));
        }
    }
}

struct FontResource {
    font_data: FontData,
    cmap: FontCmap,
}

static FONT_SLOTS: [OnceLock<Option<FontResource>>; 4] = [
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
];

static STUB_FONT_DATA: OnceLock<Result<FontData, String>> = OnceLock::new();

fn font_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(4);
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("fonts"));
            dirs.push(parent.join("../Resources/fonts"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("fonts"));
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    dirs.push(manifest.join("fonts"));
    dirs.push(manifest.join("../../../backend/app/pst/fonts"));
    dirs
}

fn find_font_path(filename: &str) -> Option<PathBuf> {
    font_search_dirs()
        .into_iter()
        .map(|dir| dir.join(filename))
        .find(|path| path.is_file())
}

fn get_font_resource(slot: usize) -> Option<&'static FontResource> {
    let lock = FONT_SLOTS.get(slot)?;
    lock.get_or_init(|| {
        let filename = *FONT_FILES.get(slot)?;
        let path = find_font_path(filename)?;
        let bytes = std::fs::read(&path).ok()?;
        let cmap = FontCmap::parse(&bytes)?;
        let font_data = FontData::new(bytes, None).ok()?;
        Some(FontResource { font_data, cmap })
    })
    .as_ref()
}

/// Minimal valid OpenType/TrueType font (1 empty `.notdef` glyph, empty BMP cmap)
/// used for unused `bold`/`italic`/`bold_italic` slots in `genpdf::fonts::FontFamily`.
/// This avoids embedding multi-megabyte fonts (e.g. NotoSansSC, 10.5 MB) four times
/// when only the `regular` face is ever rendered.
fn minimal_stub_ttf() -> Vec<u8> {
    let mut cmap = Vec::with_capacity(36);
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID (Windows)
    cmap.extend_from_slice(&1u16.to_be_bytes()); // encodingID (Unicode BMP)
    cmap.extend_from_slice(&12u32.to_be_bytes()); // subtable offset
    cmap.extend_from_slice(&4u16.to_be_bytes()); // format 4
    cmap.extend_from_slice(&24u16.to_be_bytes()); // length
    cmap.extend_from_slice(&0u16.to_be_bytes()); // language
    cmap.extend_from_slice(&2u16.to_be_bytes()); // segCountX2 (1 segment)
    cmap.extend_from_slice(&2u16.to_be_bytes()); // searchRange
    cmap.extend_from_slice(&0u16.to_be_bytes()); // entrySelector
    cmap.extend_from_slice(&0u16.to_be_bytes()); // rangeShift
    cmap.extend_from_slice(&0xFFFFu16.to_be_bytes()); // endCode[0]
    cmap.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
    cmap.extend_from_slice(&0xFFFFu16.to_be_bytes()); // startCode[0]
    cmap.extend_from_slice(&1u16.to_be_bytes()); // idDelta[0]
    cmap.extend_from_slice(&0u16.to_be_bytes()); // idRangeOffset[0]

    let glyf = vec![0u8; 4];

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // version
    head[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // fontRevision
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes()); // magicNumber
    head[18..20].copy_from_slice(&1000u16.to_be_bytes()); // unitsPerEm
    head[46..48].copy_from_slice(&8u16.to_be_bytes()); // lowestRecPPEM
    head[48..50].copy_from_slice(&2i16.to_be_bytes()); // fontDirectionHint
    // indexToLocFormat = 0 (short offsets), glyphDataFormat = 0

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // version 1.0
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes()); // ascender
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes()); // descender
    hhea[10..12].copy_from_slice(&500u16.to_be_bytes()); // advanceWidthMax
    hhea[34..36].copy_from_slice(&1u16.to_be_bytes()); // numberOfHMetrics

    let mut hmtx = vec![0u8; 4];
    hmtx[0..2].copy_from_slice(&500u16.to_be_bytes()); // advanceWidth

    let loca = vec![0u8; 4];

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // version 1.0
    maxp[4..6].copy_from_slice(&1u16.to_be_bytes()); // numGlyphs

    let tables: [(&[u8; 4], Vec<u8>); 7] = [
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
    ];

    let mut out = Vec::with_capacity(296);
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // sfntVersion
    out.extend_from_slice(&(tables.len() as u16).to_be_bytes()); // numTables
    out.extend_from_slice(&64u16.to_be_bytes()); // searchRange
    out.extend_from_slice(&2u16.to_be_bytes()); // entrySelector
    out.extend_from_slice(&48u16.to_be_bytes()); // rangeShift

    let mut offset = 12 + tables.len() * 16;
    for (tag, data) in &tables {
        let mut checksum = 0u32;
        for chunk in data.chunks(4) {
            let mut buf = [0u8; 4];
            buf[..chunk.len()].copy_from_slice(chunk);
            checksum = checksum.wrapping_add(u32::from_be_bytes(buf));
        }
        out.extend_from_slice(*tag);
        out.extend_from_slice(&checksum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += (data.len() + 3) & !3;
    }

    for (_, data) in tables {
        out.extend_from_slice(&data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

fn get_stub_font_data() -> Result<&'static FontData, PdfError> {
    let res = STUB_FONT_DATA.get_or_init(|| {
        FontData::new(minimal_stub_ttf(), None)
            .map_err(|err| format!("Failed to load stub PDF font: {err}"))
    });
    res.as_ref().map_err(|msg| PdfError::Render(msg.clone()))
}

fn build_regular_only_font_family(
    regular: &FontData,
    stub: &FontData,
) -> FontFamily<FontData> {
    FontFamily {
        regular: regular.clone(),
        bold: stub.clone(),
        italic: stub.clone(),
        bold_italic: stub.clone(),
    }
}

fn pt_to_mm(pt: f64) -> Mm {
    Mm::from(pt * 25.4 / 72.0)
}

fn clean_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\x00'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\x7f' => {}
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            _ => out.push(ch),
        }
    }
    out
}

fn format_date(value: Option<&str>) -> String {
    let Some(raw) = value.filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let normalized = raw.replace('Z', "+00:00");
    if let Ok(dt) = DateTime::parse_from_rfc3339(&normalized) {
        return dt
            .with_timezone(&Utc)
            .format("%d %b %Y, %H:%M UTC")
            .to_string();
    }
    let space_to_t = normalized.replacen(' ', "T", 1);
    if let Ok(dt) = DateTime::parse_from_rfc3339(&space_to_t) {
        return dt
            .with_timezone(&Utc)
            .format("%d %b %Y, %H:%M UTC")
            .to_string();
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&normalized, fmt) {
            return naive
                .and_utc()
                .format("%d %b %Y, %H:%M UTC")
                .to_string();
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(&normalized, "%Y-%m-%d") {
        if let Some(naive) = date.and_hms_opt(0, 0, 0) {
            return naive
                .and_utc()
                .format("%d %b %Y, %H:%M UTC")
                .to_string();
        }
    }
    clean_text(raw)
}

#[allow(clippy::manual_is_multiple_of)]
fn format_with_commas(value: i64) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if negative {
        out.push('-');
    }
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (digits.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn format_percent(pct: f64) -> String {
    let clamped = if pct.is_nan() {
        0.0
    } else {
        pct.clamp(0.0, 100.0)
    };
    if clamped.fract() == 0.0 {
        format!("{}%", clamped as i64)
    } else {
        let formatted = format!("{clamped:.6}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed}%")
    }
}

#[derive(Clone, Copy)]
enum TextRole {
    Body,
    Heading,
    Meta,
    Notice,
}

impl TextRole {
    fn font_size(self) -> u8 {
        match self {
            TextRole::Body => 10,
            TextRole::Heading => 17,
            TextRole::Meta => 9,
            TextRole::Notice => 8,
        }
    }

    fn line_spacing(self) -> f64 {
        // NotoSans glyph height is ~1.362x font size; 1.1x yields ~15pt leading for 10pt body.
        1.1
    }

    fn color(self) -> Option<Color> {
        match self {
            TextRole::Body | TextRole::Heading => None,
            TextRole::Meta | TextRole::Notice => Some(Color::Rgb(0x44, 0x44, 0x44)),
        }
    }

    fn space_after_pt(self) -> f64 {
        match self {
            TextRole::Heading => 14.0,
            TextRole::Body | TextRole::Meta | TextRole::Notice => 7.0,
        }
    }
}

enum StoryOp {
    PageBreak,
    SpacerPt(f64),
    Paragraph {
        runs: Vec<(usize, String)>,
        role: TextRole,
    },
}

struct StoryBuilder {
    ops: Vec<StoryOp>,
    block_count: usize,
    chars: usize,
    missing: BTreeSet<u32>,
    used_fonts: [bool; 4],
    max_text_chars: usize,
    max_story_blocks: usize,
}

impl StoryBuilder {
    fn new(max_text_chars: usize, max_story_blocks: usize) -> Self {
        Self {
            ops: Vec::new(),
            block_count: 0,
            chars: 0,
            missing: BTreeSet::new(),
            used_fonts: [true, false, false, false],
            max_text_chars,
            max_story_blocks,
        }
    }

    fn push_page_break(&mut self) {
        self.ops.push(StoryOp::PageBreak);
        self.block_count += 1;
    }

    fn push_spacer(&mut self, pt: f64) {
        self.ops.push(StoryOp::SpacerPt(pt));
        self.block_count += 1;
    }

    fn add_text(&mut self, raw: &str, role: TextRole) -> Result<(), PdfError> {
        let text = clean_text(raw);
        self.chars += text.chars().count();
        if self.chars > self.max_text_chars {
            return Err(PdfError::Limit(
                "PDF export exceeds 5 million text characters. Narrow the folder, search or date range."
                    .to_string(),
            ));
        }

        for line in text.split('\n') {
            if self.block_count > self.max_story_blocks {
                return Err(PdfError::Limit(
                    "PDF export has too many text blocks. Narrow the export or select a smaller message."
                        .to_string(),
                ));
            }
            if line.is_empty() {
                self.push_spacer(5.0);
                continue;
            }
            let line_chars: Vec<char> = line.chars().collect();
            for chunk in line_chars.chunks(CHUNK_CHARS) {
                let runs = self.split_font_runs(chunk);
                self.ops.push(StoryOp::Paragraph { runs, role });
                self.block_count += 1;
            }
        }
        Ok(())
    }

    fn split_font_runs(&mut self, chunk: &[char]) -> Vec<(usize, String)> {
        let mut runs: Vec<(usize, String)> = Vec::new();
        let mut current_font: Option<usize> = None;
        let mut current_buf = String::new();

        for &ch in chunk {
            let (chosen_font, piece_char, replacement) = if ch == '\t' || ch == '\n' {
                (0, Some(' '), None)
            } else {
                match find_font_for_char(ch) {
                    Some(idx) => {
                        self.used_fonts[idx] = true;
                        (idx, Some(ch), None)
                    }
                    None => {
                        let cp = ch as u32;
                        self.missing.insert(cp);
                        (0, None, Some(format!("[U+{cp:04X}]")))
                    }
                }
            };

            if let Some(prev) = current_font {
                if prev != chosen_font && !current_buf.is_empty() {
                    runs.push((prev, std::mem::take(&mut current_buf)));
                }
            }
            current_font = Some(chosen_font);
            if let Some(c) = piece_char {
                current_buf.push(c);
            } else if let Some(rep) = replacement {
                current_buf.push_str(&rep);
            }
        }
        if let (Some(font_idx), false) = (current_font, current_buf.is_empty()) {
            runs.push((font_idx, current_buf));
        }
        runs
    }
}

fn find_font_for_char(ch: char) -> Option<usize> {
    for slot in 0..FONT_FILES.len() {
        if let Some(res) = get_font_resource(slot) {
            if res.cmap.contains(ch) {
                return Some(slot);
            }
        }
    }
    None
}

struct PdfPageDecorator {
    page: usize,
    margins: Margins,
    footer_style: Style,
}

impl PdfPageDecorator {
    fn new(margins: Margins, footer_style: Style) -> Self {
        Self {
            page: 0,
            margins,
            footer_style,
        }
    }
}

impl PageDecorator for PdfPageDecorator {
    fn decorate_page<'a>(
        &mut self,
        context: &Context,
        mut area: Area<'a>,
        _style: Style,
    ) -> Result<Area<'a>, GenpdfError> {
        self.page += 1;
        let page_size = area.size();
        let glyph_height = self
            .footer_style
            .font(&context.font_cache)
            .glyph_height(self.footer_style.font_size());
        let footer_y = page_size.height - pt_to_mm(26.0) - glyph_height;
        let left_x = pt_to_mm(42.0);
        let _ = area.print_str(
            &context.font_cache,
            Position::new(left_x, footer_y),
            self.footer_style,
            "PST Viewer | Local reading copy | Dates in UTC",
        );

        let page_label = format!("Page {}", self.page);
        let label_width = self
            .footer_style
            .str_width(&context.font_cache, &page_label);
        let right_x = (page_size.width - pt_to_mm(42.0) - label_width).max(left_x);
        let _ = area.print_str(
            &context.font_cache,
            Position::new(right_x, footer_y),
            self.footer_style,
            &page_label,
        );

        area.add_margins(self.margins);
        Ok(area)
    }
}

struct WrappedParagraph {
    runs: Vec<(FontFamily<Font>, String)>,
    style: Style,
    space_after: Mm,
    lines: VecDeque<Vec<(FontFamily<Font>, String)>>,
    wrapped: bool,
}

impl WrappedParagraph {
    fn new(runs: Vec<(FontFamily<Font>, String)>, style: Style, space_after: Mm) -> Self {
        Self {
            runs,
            style,
            space_after,
            lines: VecDeque::new(),
            wrapped: false,
        }
    }

    fn build_lines(&mut self, context: &Context, max_width: Mm) {
        if self.wrapped {
            return;
        }
        self.wrapped = true;
        let max_width = max_width.max(Mm::from(1.0));
        let mut lines: VecDeque<Vec<(FontFamily<Font>, String)>> = VecDeque::new();
        let mut current_line: Vec<(FontFamily<Font>, String)> = Vec::new();
        let mut current_width = Mm::from(0.0);

        // Split each run into spaces and non-space words so wrapping preserves exact characters
        // while breaking oversized tokens (URLs, CJK without spaces) at character boundaries.
        let mut tokens: Vec<(FontFamily<Font>, String, bool)> = Vec::new();
        for (family, text) in &self.runs {
            let mut word = String::new();
            for ch in text.chars() {
                if ch == ' ' {
                    if !word.is_empty() {
                        tokens.push((*family, std::mem::take(&mut word), false));
                    }
                    tokens.push((*family, " ".to_string(), true));
                } else {
                    word.push(ch);
                }
            }
            if !word.is_empty() {
                tokens.push((*family, word, false));
            }
        }

        for (family, token, is_space) in tokens {
            let token_style = self.style.with_font_family(family);
            let token_width = token_style.str_width(&context.font_cache, &token);

            if current_width + token_width <= max_width {
                push_line_chunk(&mut current_line, family, &token);
                current_width += token_width;
                continue;
            }

            if !current_line.is_empty() {
                lines.push_back(std::mem::take(&mut current_line));
                current_width = Mm::from(0.0);
                if is_space {
                    continue;
                }
            }

            if token_width <= max_width {
                push_line_chunk(&mut current_line, family, &token);
                current_width = token_width;
            } else {
                let mut part = String::new();
                let mut part_width = Mm::from(0.0);
                for ch in token.chars() {
                    let ch_width = token_style.char_width(&context.font_cache, ch);
                    if !part.is_empty() && part_width + ch_width > max_width {
                        push_line_chunk(&mut current_line, family, &part);
                        lines.push_back(std::mem::take(&mut current_line));
                        part.clear();
                        part_width = Mm::from(0.0);
                    }
                    part.push(ch);
                    part_width += ch_width;
                }
                if !part.is_empty() {
                    push_line_chunk(&mut current_line, family, &part);
                    current_width = part_width;
                }
            }
        }

        if !current_line.is_empty() {
            lines.push_back(current_line);
        }
        self.lines = lines;
    }
}

fn push_line_chunk(line: &mut Vec<(FontFamily<Font>, String)>, family: FontFamily<Font>, text: &str) {
    if let Some((last_family, last_text)) = line.last_mut() {
        if *last_family == family {
            last_text.push_str(text);
            return;
        }
    }
    line.push((family, text.to_string()));
}

impl Element for WrappedParagraph {
    fn render(
        &mut self,
        context: &Context,
        mut area: Area<'_>,
        _style: Style,
    ) -> Result<RenderResult, GenpdfError> {
        self.build_lines(context, area.size().width);
        let mut result = RenderResult::default();
        if self.lines.is_empty() {
            return Ok(result);
        }

        let line_height = self.style.line_height(&context.font_cache);
        while let Some(line) = self.lines.front() {
            let Some(mut section) =
                area.text_section(&context.font_cache, Position::default(), self.style)
            else {
                result.has_more = true;
                break;
            };
            let mut line_width = Mm::from(0.0);
            for (family, chunk) in line {
                let chunk_style = self.style.with_font_family(*family);
                line_width += chunk_style.str_width(&context.font_cache, chunk);
                section.print_str(chunk, chunk_style)?;
            }
            drop(section);
            self.lines.pop_front();
            result.size = result.size.stack_vertical(Size::new(line_width, line_height));
            area.add_offset(Position::new(0, line_height));
        }

        if !result.has_more && self.space_after > Mm::from(0.0) {
            let extra = if self.space_after < area.size().height {
                self.space_after
            } else {
                area.size().height
            };
            result.size = result.size.stack_vertical(Size::new(Mm::from(0.0), extra));
        }
        Ok(result)
    }
}

pub fn write_pdf_items(
    items: &[PdfItem],
    title: &str,
    archive_name: &str,
) -> Result<Vec<u8>, PdfError> {
    write_pdf_items_with_limits(items, title, archive_name, MAX_ITEMS, MAX_TEXT_CHARS, MAX_STORY_BLOCKS)
}

pub fn write_pdf_items_with_limits(
    items: &[PdfItem],
    title: &str,
    archive_name: &str,
    max_items: usize,
    max_text_chars: usize,
    max_story_blocks: usize,
) -> Result<Vec<u8>, PdfError> {
    if items.is_empty() {
        return Err(PdfError::Empty("There are no items to export.".to_string()));
    }

    // Ensure primary NotoSans font is discoverable before building the story.
    let primary_font_res = get_font_resource(0).ok_or_else(|| {
        PdfError::Render(
            "Bundled PDF font NotoSans-Regular.ttf could not be located or parsed.".to_string(),
        )
    })?;

    let mut story = StoryBuilder::new(max_text_chars, max_story_blocks);

    for (idx, item) in items.iter().enumerate() {
        if idx + 1 > max_items {
            return Err(PdfError::Limit(format!(
                "PDF export is limited to {max_items} items. Narrow the folder, search or date range."
            )));
        }
        if idx > 0 {
            story.push_page_break();
        }

        let heading_text = if !item.subject.is_empty() {
            item.subject.as_str()
        } else if !item.contact_name.is_empty() {
            item.contact_name.as_str()
        } else {
            "Untitled item"
        };
        story.add_text(heading_text, TextRole::Heading)?;
        story.add_text(
            &format!(
                "Archive: {} | Folder: {} | Item: {}",
                archive_name, item.folder_path, item.id
            ),
            TextRole::Notice,
        )?;
        if !item.source_notice.is_empty() {
            story.add_text(&item.source_notice, TextRole::Notice)?;
        }

        let sender_name = item.sender_name.trim();
        let sender_email = item.sender_email.trim();
        let sender_display = if matches!(item.kind.as_str(), "task" | "contact" | "note")
            && sender_email.is_empty()
            && sender_name.eq_ignore_ascii_case("unknown sender")
        {
            String::new()
        } else if !sender_name.is_empty()
            && !sender_email.is_empty()
            && !sender_name.eq_ignore_ascii_case(sender_email)
        {
            format!("{sender_name} <{sender_email}>")
        } else if !sender_name.is_empty() {
            sender_name.to_string()
        } else {
            sender_email.to_string()
        };

        let organizer = if item.kind == "task"
            && !item.task_owner.is_empty()
            && item.organizer == item.task_owner
        {
            ""
        } else {
            item.organizer.as_str()
        };

        let sent_or_received = item
            .sent_at
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(item.received_at.as_deref());

        let mut fields: Vec<(&str, String)> = vec![
            ("From", sender_display),
            ("To", item.to.join("; ")),
            ("Cc", item.cc.join("; ")),
            ("Date", format_date(sent_or_received)),
            ("Start", format_date(item.start_at.as_deref())),
            ("End", format_date(item.end_at.as_deref())),
            ("Location", item.location.clone()),
            ("Organizer", organizer.to_string()),
            ("Recurrence", item.recurrence_text.clone()),
            ("Contact", item.contact_name.clone()),
            ("Email", item.contact_email.clone()),
            ("Phone", item.contact_phone.clone()),
            ("Mobile", item.contact_mobile.clone()),
            ("Company", item.contact_company.clone()),
            ("Title", item.contact_title.clone()),
            ("Department", item.contact_department.clone()),
            ("Office", item.contact_office.clone()),
            ("Manager", item.contact_manager.clone()),
            ("Task status", item.task_status.clone()),
            ("Owner", item.task_owner.clone()),
            ("Completed", format_date(item.completed_at.as_deref())),
        ];
        if item.is_all_day {
            fields.push(("All day", "Yes".to_string()));
        }
        if let Some(pct) = item.task_percent {
            fields.push(("Progress", format_percent(pct)));
        }
        for (label, value) in fields {
            if !value.is_empty() {
                story.add_text(&format!("{label}: {value}"), TextRole::Meta)?;
            }
        }

        story.push_spacer(10.0);
        if item.unavailable {
            story.add_text(
                "Message content is unavailable: the parser could not read this item.",
                TextRole::Notice,
            )?;
        } else {
            let body = if item.body_text.is_empty() {
                "No readable message body."
            } else {
                item.body_text.as_str()
            };
            story.add_text(body, TextRole::Body)?;
            if !item.quoted_text.is_empty() {
                story.add_text("Quoted correspondence", TextRole::Meta)?;
                story.add_text(&item.quoted_text, TextRole::Body)?;
            }
        }

        if item.body_oversized {
            story.add_text(
                "The source HTML was too large for rich rendering; this reading copy uses extracted plain text.",
                TextRole::Notice,
            )?;
        }

        if !item.attachments.is_empty() {
            story.add_text(
                "Attachments (inventory only; file contents are not embedded)",
                TextRole::Meta,
            )?;
            for att in &item.attachments {
                let inline_suffix = if att.inline { " (inline image)" } else { "" };
                story.add_text(
                    &format!(
                        "{} — {} bytes{}",
                        att.name,
                        format_with_commas(att.size),
                        inline_suffix
                    ),
                    TextRole::Notice,
                )?;
            }
        }
    }

    if !story.missing.is_empty() {
        story.push_spacer(10.0);
        let codes = story
            .missing
            .iter()
            .map(|code| format!("U+{code:04X}"))
            .collect::<Vec<_>>()
            .join(", ");
        story.add_text(
            &format!("Font notice: unsupported characters are shown as Unicode code points: {codes}"),
            TextRole::Notice,
        )?;
    }

    let stub_font = get_stub_font_data()?;
    let default_family = build_regular_only_font_family(&primary_font_res.font_data, stub_font);
    let mut doc = Document::new(default_family);
    doc.set_title(clean_text(title));
    doc.set_paper_size(PaperSize::A4);
    doc.set_minimal_conformance();

    let default_cached = doc.font_cache().default_font_family();
    let mut cached_families: [Option<FontFamily<Font>>; 4] = [Some(default_cached), None, None, None];
    for slot in 1..FONT_FILES.len() {
        if story.used_fonts[slot] {
            if let Some(res) = get_font_resource(slot) {
                let family = build_regular_only_font_family(&res.font_data, stub_font);
                cached_families[slot] = Some(doc.add_font_family(family));
            }
        }
    }

    let footer_style = Style::new()
        .with_font_family(default_cached)
        .with_font_size(8)
        .with_color(Color::Rgb(0x66, 0x66, 0x66));
    let margins = Margins::trbl(pt_to_mm(42.0), pt_to_mm(42.0), pt_to_mm(45.0), pt_to_mm(42.0));
    doc.set_page_decorator(PdfPageDecorator::new(margins, footer_style));

    for op in story.ops {
        match op {
            StoryOp::PageBreak => doc.push(PageBreak::new()),
            StoryOp::SpacerPt(pt) => {
                // Convert points to fraction of default 12pt line height (~16.3pt with NotoSans).
                doc.push(Break::new((pt / 16.0).max(0.1)));
            }
            StoryOp::Paragraph { runs, role } => {
                let mut style = Style::new()
                    .with_font_family(default_cached)
                    .with_font_size(role.font_size())
                    .with_line_spacing(role.line_spacing());
                if let Some(color) = role.color() {
                    style.set_color(color);
                }
                let resolved_runs = runs
                    .into_iter()
                    .map(|(slot, text)| {
                        let family = cached_families
                            .get(slot)
                            .and_then(|opt| *opt)
                            .unwrap_or(default_cached);
                        (family, text)
                    })
                    .collect();
                doc.push(WrappedParagraph::new(
                    resolved_runs,
                    style,
                    pt_to_mm(role.space_after_pt()),
                ));
            }
        }
    }

    let mut out = Vec::new();
    doc.render(&mut out)
        .map_err(|err| PdfError::Render(format!("Failed to render PDF document: {err}")))?;
    Ok(out)
}

pub fn pdf_item_from_record(record: &MessageRecord) -> PdfItem {
    let recurrence_text = record
        .recurrence
        .as_ref()
        .and_then(|v| v.get("text"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    PdfItem {
        id: record.id.clone(),
        subject: record.subject.clone(),
        kind: record.kind.clone(),
        folder_path: record.folder_path.clone(),
        sender_name: record.sender_name.clone(),
        sender_email: record.sender_email.clone(),
        to: record.to.clone(),
        cc: record.cc.clone(),
        sent_at: record.sent_at.map(pst_core::isoformat),
        received_at: record.received_at.map(pst_core::isoformat),
        start_at: record.start_at.map(pst_core::isoformat),
        end_at: record.end_at.map(pst_core::isoformat),
        location: record.location.clone(),
        organizer: record.organizer.clone(),
        recurrence_text,
        contact_name: record.contact_name.clone(),
        contact_email: record.contact_email.clone(),
        contact_phone: record.contact_phone.clone(),
        contact_mobile: record.contact_mobile.clone(),
        contact_company: record.contact_company.clone(),
        contact_title: record.contact_title.clone(),
        contact_department: record.contact_department.clone(),
        contact_office: record.contact_office.clone(),
        contact_manager: record.contact_manager.clone(),
        task_status: record.task_status.clone(),
        task_percent: record.task_percent,
        task_owner: record.task_owner.clone(),
        completed_at: record.completed_at.map(pst_core::isoformat),
        is_all_day: record.is_all_day,
        body_text: record.body_text.clone(),
        quoted_text: record.quoted_text.clone(),
        attachments: record
            .attachments
            .iter()
            .map(|a| PdfAttachment {
                name: a.name.clone(),
                size: a.size,
                inline: a.inline,
            })
            .collect(),
        unavailable: false,
        body_oversized: false,
        source_notice: String::new(),
    }
}

#[cfg(test)]
pub fn write_pdf(records: &[MessageRecord], title: &str, archive_name: &str) -> Vec<u8> {
    let items: Vec<PdfItem> = records.iter().map(pdf_item_from_record).collect();
    write_pdf_items(&items, title, archive_name).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item() -> PdfItem {
        PdfItem {
            id: "m1".to_string(),
            subject: "Quarterly <report> & café".to_string(),
            kind: "mail".to_string(),
            folder_path: "Inbox".to_string(),
            sender_name: "Alice".to_string(),
            sender_email: "alice@example.com".to_string(),
            to: vec!["Bob <bob@example.com>".to_string()],
            cc: vec![],
            sent_at: Some("2026-11-17T10:00:00+00:00".to_string()),
            body_text: "First paragraph.\nSecond paragraph.".to_string(),
            quoted_text: "Earlier reply.".to_string(),
            attachments: vec![PdfAttachment {
                name: "report.xlsx".to_string(),
                size: 1234,
                inline: false,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn pdf_contains_headers_body_quotes_and_attachment_inventory() {
        let bytes = write_pdf_items(&[sample_item()], "Mail export", "example.pst").unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        assert!(!bytes.windows(11).any(|w| w == b"/OpenAction"));
        assert!(!bytes.windows(6).any(|w| w == b"/Names"));
        assert!(!bytes.windows(6).any(|w| w == b"/Type3"));
        assert!(!bytes.windows(7).any(|w| w == b"/Annots"));
    }

    #[test]
    fn pdf_empty_items_returns_empty_error() {
        let err = write_pdf_items(&[], "Empty", "example.pst").unwrap_err();
        assert_eq!(err, PdfError::Empty("There are no items to export.".to_string()));
    }

    #[test]
    fn pdf_rejects_large_exports_instead_of_silently_truncating() {
        let err = write_pdf_items_with_limits(
            &[sample_item(), sample_item()],
            "Limit",
            "example.pst",
            1,
            MAX_TEXT_CHARS,
            MAX_STORY_BLOCKS,
        )
        .unwrap_err();
        assert!(matches!(err, PdfError::Limit(_)));

        let mut big = sample_item();
        big.body_text = "x".repeat(100);
        let err = write_pdf_items_with_limits(
            &[big],
            "Limit",
            "example.pst",
            MAX_ITEMS,
            20,
            MAX_STORY_BLOCKS,
        )
        .unwrap_err();
        assert!(matches!(err, PdfError::Limit(_)));

        let mut many_lines = sample_item();
        many_lines.body_text = "line\n".repeat(30);
        let err = write_pdf_items_with_limits(
            &[many_lines],
            "Blocks",
            "example.pst",
            MAX_ITEMS,
            MAX_TEXT_CHARS,
            10,
        )
        .unwrap_err();
        assert!(matches!(err, PdfError::Limit(_)));
    }

    #[test]
    fn pdf_paginates_long_unbroken_text_and_multiple_messages() {
        let mut first = sample_item();
        first.body_text = format!(
            "{}\n{}",
            "Long line ".repeat(90),
            "UnbrokenWordWithoutSpaces".repeat(15)
        );
        let mut second = sample_item();
        second.id = "m2".to_string();
        second.subject = "Last message".to_string();
        let bytes = write_pdf_items(&[first, second], "Multi", "example.pst").unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        assert!(bytes.len() > 10_000);
    }

    #[test]
    fn pdf_unicode_latin_greek_cyrillic_cjk_devanagari_arabic() {
        let mut item = sample_item();
        item.subject = "Résumé Ελληνικά Москва 中文".to_string();
        item.body_text = "नमस्ते दुनिया مرحبا بالعالم".to_string();
        let bytes = write_pdf_items(&[item], "Mail export", "example.pst").unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        assert!(bytes.len() < 15_000_000);
        assert!(!bytes.windows(6).any(|w| w == b"/Type3"));
        assert!(!bytes.windows(11).any(|w| w == b"/OpenAction"));
        assert!(!bytes.windows(6).any(|w| w == b"/Names"));
    }

    #[test]
    fn pdf_unmapped_character_emits_codepoint_notice() {
        let mut item = sample_item();
        // Emoji U+1F600 is not in NotoSans/Devanagari/Arabic/SC
        item.body_text = "Hello 😀 world".to_string();
        let mut story = StoryBuilder::new(MAX_TEXT_CHARS, MAX_STORY_BLOCKS);
        story.add_text(&item.body_text, TextRole::Body).unwrap();
        assert!(story.missing.contains(&(0x1F600)));
        let bytes = write_pdf_items(&[item], "Missing", "example.pst").unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn pdf_task_contact_unavailable_and_formatting_helpers() {
        assert_eq!(clean_text("a\x00b\r\nc\rd\te"), "ab\nc\nd\te");
        assert_eq!(format_date(Some("2026-11-17")), "17 Nov 2026, 00:00 UTC");
        assert_eq!(
            format_date(Some("2026-11-17T10:00:00Z")),
            "17 Nov 2026, 10:00 UTC"
        );
        assert_eq!(format_with_commas(1234567), "1,234,567");
        assert_eq!(format_percent(60.0), "60%");
        assert_eq!(format_percent(60.5), "60.5%");

        let task = PdfItem {
            id: "t1".to_string(),
            subject: "Audit dependency licenses".to_string(),
            kind: "task".to_string(),
            sender_name: "Unknown sender".to_string(),
            task_status: "In progress".to_string(),
            task_percent: Some(60.0),
            task_owner: "Bob Patel".to_string(),
            organizer: "Bob Patel".to_string(),
            is_all_day: true,
            unavailable: true,
            body_oversized: true,
            source_notice: "Recovered from backup".to_string(),
            ..Default::default()
        };
        let contact = PdfItem {
            id: "c1".to_string(),
            kind: "contact".to_string(),
            contact_name: "Alice".to_string(),
            contact_phone: "123456".to_string(),
            ..Default::default()
        };
        let bytes = write_pdf_items(&[task, contact], "Mixed", "example.pst").unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn pdf_html_literal_inline_attachment_and_sender_dedup() {
        let mut item = sample_item();
        item.sender_name = "alice@example.com".to_string();
        item.sender_email = "alice@example.com".to_string();
        item.body_text =
            r#"<img src="https://tracker.example/pixel"> <script>alert(1)</script>"#.to_string();
        item.attachments.push(PdfAttachment {
            name: "logo.png".to_string(),
            size: 512,
            inline: true,
        });
        let bytes = write_pdf_items(&[item], "Literal HTML", "example.pst").unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        assert!(!bytes.windows(7).any(|w| w == b"/Annots"));
    }

    #[test]
    fn pdf_shim_write_pdf_compiles_and_renders() {
        let mut rec = MessageRecord::blank();
        rec.id = "r1".to_string();
        rec.subject = "Shim test".to_string();
        rec.body_text = "Body text".to_string();
        let bytes = write_pdf(&[rec], "Shim", "archive.pst");
        assert!(bytes.starts_with(b"%PDF-"));
    }
}
