//! Text preview for Office Open XML attachments (`.docx`, `.xlsx`, `.pptx`).
//!
//! Mirrors `backend/app/pst/preview.py`: the same part-size cap, sheet, row,
//! cell, paragraph, and slide budgets, and the same DOCTYPE / entity rejection.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};
use std::sync::OnceLock;

use encoding_rs::{Encoding, REPLACEMENT, UTF_16BE, UTF_16LE, UTF_8};
use regex::bytes::Regex as BytesRegex;
use regex::Regex;
use roxmltree::{Document, Node};
use zip::result::ZipError;
use zip::ZipArchive;

pub const MAX_CHARS: usize = 120_000;
const MAX_PART_BYTES: u64 = 25_000_000;
const MAX_SHEETS: usize = 5;
const MAX_COLUMNS: usize = 1_024;
const MAX_ROWS_PER_SHEET: usize = 10_000;
const MAX_CELLS: usize = 100_000;
const MAX_PARAGRAPHS: usize = 10_000;
const MAX_SLIDES: usize = 200;

#[derive(Clone, Copy)]
struct Limits {
    max_chars: usize,
    max_part_bytes: u64,
    max_sheets: usize,
    max_columns: usize,
    max_rows_per_sheet: usize,
    max_cells: usize,
    max_paragraphs: usize,
    max_slides: usize,
}

impl Limits {
    const fn standard() -> Self {
        Self {
            max_chars: MAX_CHARS,
            max_part_bytes: MAX_PART_BYTES,
            max_sheets: MAX_SHEETS,
            max_columns: MAX_COLUMNS,
            max_rows_per_sheet: MAX_ROWS_PER_SHEET,
            max_cells: MAX_CELLS,
            max_paragraphs: MAX_PARAGRAPHS,
            max_slides: MAX_SLIDES,
        }
    }
}

#[derive(Debug)]
enum PreviewError {
    NotFound,
    Rejected,
}

impl From<ZipError> for PreviewError {
    fn from(err: ZipError) -> Self {
        match err {
            ZipError::FileNotFound => Self::NotFound,
            _ => Self::Rejected,
        }
    }
}

impl From<std::io::Error> for PreviewError {
    fn from(_: std::io::Error) -> Self {
        Self::Rejected
    }
}

/// Classify an attachment the same way as Python `office_kind(name, mime)`.
///
/// A `docx` / `xlsx` / `pptx` extension wins. Otherwise the MIME type is
/// checked, including the legacy `doc` / `xls` / `ppt` types (those are
/// recognized but not extracted).
pub fn office_kind(name: &str, mime_type: &str) -> Option<&'static str> {
    if let Some((_, extension)) = name.rsplit_once('.') {
        if extension.eq_ignore_ascii_case("docx") {
            return Some("docx");
        }
        if extension.eq_ignore_ascii_case("xlsx") {
            return Some("xlsx");
        }
        if extension.eq_ignore_ascii_case("pptx") {
            return Some("pptx");
        }
    }
    match mime_type {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some("docx"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some("pptx"),
        "application/msword" => Some("doc"),
        "application/vnd.ms-excel" => Some("xls"),
        "application/vnd.ms-powerpoint" => Some("ppt"),
        _ => None,
    }
}

/// Readable text for a Word, Excel, or PowerPoint Open XML file.
///
/// `None` when the type is unsupported or the package cannot be read
/// (bad zip, missing part, XML error, oversized part, or a DOCTYPE / entity
/// declaration). Successful text is truncated to [`MAX_CHARS`] Unicode scalars.
pub fn extract_text(name: &str, mime_type: &str, data: &[u8]) -> Option<String> {
    extract_text_with(name, mime_type, data, Limits::standard())
}

fn extract_text_with(name: &str, mime_type: &str, data: &[u8], limits: Limits) -> Option<String> {
    let extracted = match office_kind(name, mime_type)? {
        "docx" => docx_text(data, limits),
        "xlsx" => xlsx_text(data, limits),
        "pptx" => pptx_text(data, limits),
        _ => return None,
    };
    match extracted {
        Ok(text) => Some(truncate_chars(text, limits.max_chars)),
        Err(_) => None,
    }
}

fn truncate_chars(mut text: String, max_chars: usize) -> String {
    if text.len() <= max_chars {
        return text;
    }
    for (seen, (idx, _)) in text.char_indices().enumerate() {
        if seen == max_chars {
            text.truncate(idx);
            return text;
        }
    }
    text
}

fn char_count(text: &str) -> usize {
    text.chars().count()
}

fn open_zip(data: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, PreviewError> {
    Ok(ZipArchive::new(Cursor::new(data))?)
}

/// Read one XML part with a bound, so a crafted zip cannot exhaust memory.
///
/// Refuse the part when its declared uncompressed size, or the number of
/// bytes actually read, exceeds `max_part_bytes`.
fn read_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    max_part_bytes: u64,
) -> Result<Vec<u8>, PreviewError> {
    let mut file = archive.by_name(name)?;
    let declared = file.size();
    if declared > max_part_bytes {
        return Err(PreviewError::Rejected);
    }
    let mut data = Vec::new();
    if declared > 0 {
        if let Ok(cap) = usize::try_from(declared) {
            data.try_reserve(cap).map_err(|_| PreviewError::Rejected)?;
        }
    }
    let mut remaining = max_part_bytes.saturating_add(1);
    let mut chunk = [0_u8; 8192];
    while remaining > 0 {
        let chunk_len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        let want = usize::try_from(remaining.min(chunk_len)).unwrap_or(chunk.len());
        let n = file.read(&mut chunk[..want])?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n]);
        let n_u64 = u64::try_from(n).map_err(|_| PreviewError::Rejected)?;
        remaining = remaining.saturating_sub(n_u64);
    }
    if u64::try_from(data.len())
        .map(|n| n > max_part_bytes)
        .unwrap_or(true)
    {
        return Err(PreviewError::Rejected);
    }
    if disallowed_xml(&data) {
        return Err(PreviewError::Rejected);
    }
    Ok(data)
}

fn disallowed_xml(data: &[u8]) -> bool {
    // Python bytes regex: re.search(rb"<!\s*(?:doctype|entity)\b", data, re.IGNORECASE)
    // Byte-mode `\s` is [ \t\n\r\f\v], including vertical tab.
    static RE: OnceLock<BytesRegex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        BytesRegex::new(r"(?i)<![\t\n\x0b\x0c\r ]*(?:doctype|entity)\b").expect("doctype pattern")
    });
    re.is_match(data)
}

fn xml_encoding_label(data: &[u8]) -> Option<&str> {
    if !data.starts_with(b"<?xml") {
        return None;
    }
    let after_prefix = data.get(5).copied()?;
    if !matches!(after_prefix, b' ' | b'\t' | b'\r' | b'\n') {
        return None;
    }
    let head = &data[..data.len().min(512)];
    let end = head.windows(2).position(|window| window == b"?>")?;
    let decl = std::str::from_utf8(&head[..end]).ok()?;
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"[\t\r\n ]encoding[\t\r\n ]*=[\t\r\n ]*(?:"([^"]*)"|'([^']*)')"#)
            .expect("encoding decl pattern")
    });
    let caps = re.captures(decl)?;
    caps.get(1).or_else(|| caps.get(2)).map(|m| m.as_str())
}

fn decode_xml(data: &[u8]) -> Result<Cow<'_, str>, PreviewError> {
    let (encoding, bytes) = if let Some((encoding, bom_len)) = Encoding::for_bom(data) {
        (encoding, &data[bom_len..])
    } else if data.starts_with(b"\x3C\x00") {
        (UTF_16LE, data)
    } else if data.starts_with(b"\x00\x3C") {
        (UTF_16BE, data)
    } else if let Some(label) = xml_encoding_label(data) {
        let encoding = Encoding::for_label(label.as_bytes())
            .filter(|enc| *enc != REPLACEMENT)
            .ok_or(PreviewError::Rejected)?;
        (encoding, data)
    } else {
        (UTF_8, data)
    };

    let decoded = encoding
        .decode_without_bom_handling_and_without_replacement(bytes)
        .ok_or(PreviewError::Rejected)?;
    let decoded = match decoded {
        Cow::Borrowed(text) => Cow::Borrowed(text.strip_prefix('\u{feff}').unwrap_or(text)),
        Cow::Owned(text) => {
            if let Some(stripped) = text.strip_prefix('\u{feff}') {
                Cow::Owned(stripped.to_string())
            } else {
                Cow::Owned(text)
            }
        }
    };
    if disallowed_xml(decoded.as_bytes()) {
        return Err(PreviewError::Rejected);
    }
    Ok(decoded)
}

fn parse_xml(xml: &str) -> Result<Document<'_>, PreviewError> {
    Document::parse(xml).map_err(|_| PreviewError::Rejected)
}

/// Local name: the tag after `}` in Clark notation (`{namespace}tag`).
///
/// `roxmltree` already returns the local part from [`roxmltree::ExpandedName::name`].
fn local_name<'input>(node: Node<'_, 'input>) -> &'input str {
    let name = node.tag_name().name();
    match name.rsplit_once('}') {
        Some((_, local)) => local,
        None => name,
    }
}

fn is_tag(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element() && local_name(node) == name
}

/// Characters Python `str.isspace` / `str.strip` / `int()` treat as whitespace.
fn is_python_space(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'
            | '\u{000a}'
            | '\u{000b}'
            | '\u{000c}'
            | '\u{000d}'
            | '\u{001c}'
            | '\u{001d}'
            | '\u{001e}'
            | '\u{001f}'
            | '\u{0020}'
            | '\u{0085}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

fn trim_python(text: &str) -> &str {
    text.trim_matches(is_python_space)
}

/// ElementTree `.text`: characters before the first child element.
fn append_direct_text(node: Node<'_, '_>, out: &mut String) {
    for child in node.children() {
        if child.is_element() {
            break;
        }
        if child.is_text() {
            if let Some(text) = child.text() {
                out.push_str(text);
            }
        }
    }
}

fn direct_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    append_direct_text(node, &mut out);
    out
}

fn joined_t_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for desc in node.descendants() {
        if is_tag(desc, "t") {
            append_direct_text(desc, &mut out);
        }
    }
    out
}

fn sheet_name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\Axl/worksheets/sheet\d+\.xml\z").expect("sheet pattern"))
}

fn slide_name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\Appt/slides/slide\d+\.xml\z").expect("slide pattern"))
}

fn part_number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(\d+)\.xml\z").expect("part number pattern"))
}

/// Significant decimal digits of a part number, without leading zeros.
/// An empty string means zero. Ordering is numeric, including values that
/// do not fit in `u128`, matching Python `int`.
#[derive(Clone, Eq, PartialEq, Debug)]
struct PartKey {
    digits: String,
}

impl PartKey {
    fn zero() -> Self {
        Self {
            digits: String::new(),
        }
    }
}

impl PartialOrd for PartKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PartKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.digits
            .len()
            .cmp(&other.digits.len())
            .then_with(|| self.digits.cmp(&other.digits))
    }
}

fn part_key(name: &str) -> Result<PartKey, PreviewError> {
    let Some(raw) = part_number_re()
        .captures(name)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str())
    else {
        return Ok(PartKey::zero());
    };
    let mut digits = String::new();
    for ch in raw.chars() {
        let Some(value) = decimal_digit_value(ch) else {
            return Err(PreviewError::Rejected);
        };
        let Some(ascii) = char::from_digit(value, 10) else {
            return Err(PreviewError::Rejected);
        };
        digits.push(ascii);
    }
    Ok(PartKey {
        digits: digits.trim_start_matches('0').to_string(),
    })
}

fn numbered_parts<R: Read + Seek>(
    archive: &ZipArchive<R>,
    pattern: &Regex,
) -> Result<Vec<String>, PreviewError> {
    let mut names = Vec::new();
    for entry in archive.file_names() {
        let name = entry.map_err(|_| PreviewError::Rejected)?;
        if pattern.is_match(&name) {
            names.push(name.into_owned());
        }
    }
    let mut keyed = Vec::with_capacity(names.len());
    for name in names {
        keyed.push((part_key(&name)?, name));
    }
    keyed.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(keyed.into_iter().map(|(_, name)| name).collect())
}

fn docx_text(data: &[u8], limits: Limits) -> Result<String, PreviewError> {
    let mut archive = open_zip(data)?;
    let markup = read_part(&mut archive, "word/document.xml", limits.max_part_bytes)?;
    let xml = decode_xml(&markup)?;
    let doc = parse_xml(&xml)?;
    let mut paragraphs = Vec::new();
    let mut total_chars = 0usize;
    for node in doc.root_element().descendants() {
        if !is_tag(node, "p") {
            continue;
        }
        let mut pieces = String::new();
        for child in node.descendants() {
            if !child.is_element() {
                continue;
            }
            match local_name(child) {
                "t" => append_direct_text(child, &mut pieces),
                "tab" => pieces.push('\t'),
                "br" | "cr" => pieces.push('\n'),
                _ => {}
            }
        }
        let text = trim_python(&pieces);
        if text.is_empty() {
            continue;
        }
        total_chars = total_chars.saturating_add(char_count(text).saturating_add(2));
        paragraphs.push(text.to_string());
        if paragraphs.len() >= limits.max_paragraphs || total_chars >= limits.max_chars {
            break;
        }
    }
    Ok(paragraphs.join("\n\n"))
}

fn shared_strings<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    max_part_bytes: u64,
) -> Result<Vec<String>, PreviewError> {
    let markup = match read_part(archive, "xl/sharedStrings.xml", max_part_bytes) {
        Ok(markup) => markup,
        Err(PreviewError::NotFound) => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let xml = decode_xml(&markup)?;
    let doc = parse_xml(&xml)?;
    let mut values = Vec::new();
    for item in doc.root_element().children() {
        if is_tag(item, "si") {
            values.push(joined_t_text(item));
        }
    }
    Ok(values)
}

/// Column index from a cell reference. `A` is 0. A missing or non-letter
/// reference is column 0, matching Python `_column`.
fn column_index(reference: &str) -> usize {
    let mut value: u128 = 0;
    let mut seen = false;
    for ch in reference.chars() {
        let upper = ch.to_ascii_uppercase();
        if !upper.is_ascii_uppercase() {
            break;
        }
        seen = true;
        let digit = u128::from(upper as u8 - b'A' + 1);
        value = match value.checked_mul(26).and_then(|v| v.checked_add(digit)) {
            Some(next) => next,
            None => return usize::MAX,
        };
    }
    if !seen || value == 0 {
        return 0;
    }
    usize::try_from(value - 1).unwrap_or(usize::MAX)
}

/// Python `int()` used for shared-string indexes: surrounding whitespace,
/// one sign, Unicode decimal digits, and underscores between digits.
fn parse_python_int(raw: &str) -> Option<i64> {
    let trimmed = trim_python(raw);
    if trimmed.is_empty() {
        return None;
    }
    let (negative, body) = if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else {
        (false, trimmed)
    };
    let digits = python_digits(body)?;
    let magnitude = digits_to_i64(&digits)?;
    if negative {
        magnitude.checked_neg()
    } else {
        Some(magnitude)
    }
}

fn python_digits(body: &str) -> Option<String> {
    if body.is_empty() {
        return None;
    }
    let mut digits = String::new();
    // An underscore cannot lead, trail, or repeat. Starting as "previous was
    // an underscore" rejects a leading underscore.
    let mut prev_underscore = true;
    for ch in body.chars() {
        if ch == '_' {
            if prev_underscore {
                return None;
            }
            prev_underscore = true;
            continue;
        }
        let value = decimal_digit_value(ch)?;
        let ascii = char::from_digit(value, 10)?;
        prev_underscore = false;
        digits.push(ascii);
    }
    if prev_underscore {
        return None;
    }
    Some(digits)
}

/// Python `str.isdecimal()` / `int()` digit value for every Unicode `Nd`
/// character, not just ASCII. Rust's `char::to_digit` only understands ASCII.
fn decimal_digit_value(ch: char) -> Option<u32> {
    const RANGES: &[(char, char)] = &[
        ('\u{30}', '\u{39}'),
        ('\u{660}', '\u{669}'),
        ('\u{6F0}', '\u{6F9}'),
        ('\u{7C0}', '\u{7C9}'),
        ('\u{966}', '\u{96F}'),
        ('\u{9E6}', '\u{9EF}'),
        ('\u{A66}', '\u{A6F}'),
        ('\u{AE6}', '\u{AEF}'),
        ('\u{B66}', '\u{B6F}'),
        ('\u{BE6}', '\u{BEF}'),
        ('\u{C66}', '\u{C6F}'),
        ('\u{CE6}', '\u{CEF}'),
        ('\u{D66}', '\u{D6F}'),
        ('\u{DE6}', '\u{DEF}'),
        ('\u{E50}', '\u{E59}'),
        ('\u{ED0}', '\u{ED9}'),
        ('\u{F20}', '\u{F29}'),
        ('\u{1040}', '\u{1049}'),
        ('\u{1090}', '\u{1099}'),
        ('\u{17E0}', '\u{17E9}'),
        ('\u{1810}', '\u{1819}'),
        ('\u{1946}', '\u{194F}'),
        ('\u{19D0}', '\u{19D9}'),
        ('\u{1A80}', '\u{1A89}'),
        ('\u{1A90}', '\u{1A99}'),
        ('\u{1B50}', '\u{1B59}'),
        ('\u{1BB0}', '\u{1BB9}'),
        ('\u{1C40}', '\u{1C49}'),
        ('\u{1C50}', '\u{1C59}'),
        ('\u{A620}', '\u{A629}'),
        ('\u{A8D0}', '\u{A8D9}'),
        ('\u{A900}', '\u{A909}'),
        ('\u{A9D0}', '\u{A9D9}'),
        ('\u{A9F0}', '\u{A9F9}'),
        ('\u{AA50}', '\u{AA59}'),
        ('\u{ABF0}', '\u{ABF9}'),
        ('\u{FF10}', '\u{FF19}'),
        ('\u{104A0}', '\u{104A9}'),
        ('\u{10D30}', '\u{10D39}'),
        ('\u{11066}', '\u{1106F}'),
        ('\u{110F0}', '\u{110F9}'),
        ('\u{11136}', '\u{1113F}'),
        ('\u{111D0}', '\u{111D9}'),
        ('\u{112F0}', '\u{112F9}'),
        ('\u{11450}', '\u{11459}'),
        ('\u{114D0}', '\u{114D9}'),
        ('\u{11650}', '\u{11659}'),
        ('\u{116C0}', '\u{116C9}'),
        ('\u{11730}', '\u{11739}'),
        ('\u{118E0}', '\u{118E9}'),
        ('\u{11950}', '\u{11959}'),
        ('\u{11C50}', '\u{11C59}'),
        ('\u{11D50}', '\u{11D59}'),
        ('\u{11DA0}', '\u{11DA9}'),
        ('\u{11F50}', '\u{11F59}'),
        ('\u{16A60}', '\u{16A69}'),
        ('\u{16AC0}', '\u{16AC9}'),
        ('\u{16B50}', '\u{16B59}'),
        ('\u{1D7CE}', '\u{1D7FF}'),
        ('\u{1E140}', '\u{1E149}'),
        ('\u{1E2F0}', '\u{1E2F9}'),
        ('\u{1E4F0}', '\u{1E4F9}'),
        ('\u{1E950}', '\u{1E959}'),
        ('\u{1FBF0}', '\u{1FBF9}'),
    ];
    let code = ch as u32;
    for &(start, end) in RANGES {
        let start = start as u32;
        let end = end as u32;
        if code >= start && code <= end {
            return Some(code - start);
        }
    }
    None
}

fn digits_to_i64(digits: &str) -> Option<i64> {
    let mut value: i64 = 0;
    for byte in digits.bytes() {
        let digit = i64::from(byte - b'0');
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    Some(value)
}

fn lookup_shared(shared: &[String], raw: &str) -> String {
    let Some(index) = parse_python_int(raw) else {
        return raw.to_string();
    };
    let resolved = if index < 0 {
        let Ok(len) = i64::try_from(shared.len()) else {
            return raw.to_string();
        };
        match len.checked_add(index) {
            Some(value) if value >= 0 => value,
            _ => return raw.to_string(),
        }
    } else {
        index
    };
    match usize::try_from(resolved)
        .ok()
        .and_then(|idx| shared.get(idx))
    {
        Some(value) => value.clone(),
        None => raw.to_string(),
    }
}

fn cell_value(cell: Node<'_, '_>, shared: &[String]) -> String {
    if cell.attribute("t") == Some("inlineStr") {
        return joined_t_text(cell);
    }
    let Some(value) = cell.children().find(|child| is_tag(*child, "v")) else {
        return String::new();
    };
    let raw = direct_text(value);
    if cell.attribute("t") == Some("s") {
        lookup_shared(shared, &raw)
    } else {
        raw
    }
}

fn format_row(values: &HashMap<usize, String>) -> String {
    let Some(max_col) = values.keys().copied().max() else {
        return String::new();
    };
    let mut line = String::new();
    for col in 0..=max_col {
        if col > 0 {
            line.push('\t');
        }
        if let Some(value) = values.get(&col) {
            line.push_str(value);
        }
    }
    let end = line.trim_end_matches('\t').len();
    line.truncate(end);
    line
}

fn xlsx_text(data: &[u8], limits: Limits) -> Result<String, PreviewError> {
    let mut archive = open_zip(data)?;
    let shared = shared_strings(&mut archive, limits.max_part_bytes)?;
    let sheets = numbered_parts(&archive, sheet_name_re())?;
    let mut blocks = Vec::new();
    let mut total_chars = 0usize;
    let mut total_cells = 0usize;

    for (index, name) in sheets.iter().take(limits.max_sheets).enumerate() {
        if total_chars >= limits.max_chars || total_cells >= limits.max_cells {
            break;
        }
        let markup = read_part(&mut archive, name, limits.max_part_bytes)?;
        let xml = decode_xml(&markup)?;
        let doc = parse_xml(&xml)?;
        let mut rendered = Vec::new();
        let mut row_count = 0usize;
        for row in doc.root_element().descendants() {
            if !is_tag(row, "row") {
                continue;
            }
            row_count += 1;
            if row_count > limits.max_rows_per_sheet
                || total_chars >= limits.max_chars
                || total_cells >= limits.max_cells
            {
                break;
            }
            let mut values = HashMap::new();
            for cell in row.children() {
                if !is_tag(cell, "c") {
                    continue;
                }
                total_cells += 1;
                // The cell that reaches the budget is counted and then dropped,
                // matching the Python loop.
                if total_cells >= limits.max_cells {
                    break;
                }
                let column = column_index(cell.attribute("r").unwrap_or(""));
                // The cell reference is attacker-controlled. Keep it inside a
                // sane width instead of filling the gaps with empty strings.
                if column >= limits.max_columns {
                    continue;
                }
                let value = cell_value(cell, &shared);
                if !value.is_empty() {
                    values.insert(column, value);
                }
            }
            if values.is_empty() {
                continue;
            }
            let line = format_row(&values);
            total_chars = total_chars.saturating_add(char_count(&line).saturating_add(1));
            rendered.push(line);
        }
        if !rendered.is_empty() {
            let mut block = format!("\u{2014} Sheet {} \u{2014}\n", index + 1);
            block.push_str(&rendered.join("\n"));
            blocks.push(block);
        }
    }
    Ok(blocks.join("\n\n"))
}

fn pptx_text(data: &[u8], limits: Limits) -> Result<String, PreviewError> {
    let mut archive = open_zip(data)?;
    let slides = numbered_parts(&archive, slide_name_re())?;
    let mut blocks = Vec::new();
    for (index, name) in slides.iter().take(limits.max_slides).enumerate() {
        let markup = read_part(&mut archive, name, limits.max_part_bytes)?;
        let xml = decode_xml(&markup)?;
        let doc = parse_xml(&xml)?;
        let mut lines = Vec::new();
        for node in doc.root_element().descendants() {
            if !is_tag(node, "t") {
                continue;
            }
            let owned = direct_text(node);
            let line = trim_python(&owned);
            if line.is_empty() {
                continue;
            }
            lines.push(line.to_string());
        }
        if !lines.is_empty() {
            let mut block = format!("Slide {}\n", index + 1);
            block.push_str(&lines.join("\n"));
            blocks.push(block);
        }
    }
    Ok(blocks.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, contents) in files {
            let options =
                zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            writer.start_file(*name, options).expect("start zip entry");
            writer.write_all(contents).expect("write zip entry");
        }
        writer.finish().expect("finish zip").into_inner()
    }

    fn zip_files<S: AsRef<str>>(files: &[(&str, S)]) -> Vec<u8> {
        zip_with(files, zip::CompressionMethod::Stored)
    }

    fn zip_with<S: AsRef<str>>(files: &[(&str, S)], method: zip::CompressionMethod) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, contents) in files {
            let options = zip::write::SimpleFileOptions::default().compression_method(method);
            writer.start_file(*name, options).expect("start zip entry");
            writer
                .write_all(contents.as_ref().as_bytes())
                .expect("write zip entry");
        }
        writer.finish().expect("finish zip").into_inner()
    }

    fn preview(name: &str, data: &[u8]) -> Option<String> {
        extract_text(name, "application/octet-stream", data)
    }

    fn worksheet(rows: &str) -> String {
        format!(
            "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>{rows}</sheetData></worksheet>"
        )
    }

    #[test]
    fn test_docx_preview_reads_paragraphs() {
        let data = zip_files(&[(
            "word/document.xml",
            concat!(
                "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
                "<w:body><w:p><w:r><w:t>Quarterly report</w:t></w:r></w:p>",
                "<w:p><w:r><w:t>Revenue</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>42</w:t></w:r></w:p>",
                "</w:body></w:document>"
            ),
        )]);
        let text = preview("report.docx", &data).expect("preview");
        assert!(text.contains("Quarterly report"));
        assert!(text.contains("Revenue\t42"));
        assert_eq!(text, "Quarterly report\n\nRevenue\t42");
    }

    #[test]
    fn test_docx_preview_strips_blank_paragraphs_and_keeps_breaks() {
        let data = zip_files(&[(
            "word/document.xml",
            concat!(
                "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
                "<w:body><w:p><w:r><w:t>   </w:t></w:r></w:p>",
                "<w:p><w:r><w:t>A</w:t><w:br/><w:t>B</w:t><w:cr/><w:t>C</w:t></w:r></w:p>",
                "</w:body></w:document>"
            ),
        )]);
        assert_eq!(preview("breaks.docx", &data).as_deref(), Some("A\nB\nC"));
    }

    #[test]
    fn test_docx_preview_strips_python_whitespace() {
        let data = zip_files(&[(
            "word/document.xml",
            "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>\u{00a0}Hi\u{00a0}</w:t></w:r></w:p><w:p><w:r><w:tab/></w:r><w:r><w:t>Go</w:t></w:r></w:p></w:body></w:document>",
        )]);
        assert_eq!(preview("space.docx", &data).as_deref(), Some("Hi\n\nGo"));
    }

    #[test]
    fn test_docx_preview_reads_deflated_parts() {
        let data = zip_with(
            &[(
                "word/document.xml",
                "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>",
            )],
            zip::CompressionMethod::Deflated,
        );
        assert_eq!(preview("deflated.docx", &data).as_deref(), Some("Hello"));
    }

    #[test]
    fn test_xlsx_preview_reads_shared_strings_and_numbers() {
        // sheet10 is stored first so a missing numeric sort would reverse the text.
        let data = zip_files(&[
            (
                "xl/sharedStrings.xml",
                concat!(
                    "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<si><t>Name</t></si><si><t>Alice</t></si></sst>"
                ),
            ),
            (
                "xl/worksheets/sheet10.xml",
                concat!(
                    "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<sheetData><row r=\"2\"><c r=\"A2\"><v>7</v></c><c r=\"B2\"><v>8</v></c></row>",
                    "</sheetData></worksheet>"
                ),
            ),
            (
                "xl/worksheets/sheet2.xml",
                concat!(
                    "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c></row>",
                    "</sheetData></worksheet>"
                ),
            ),
        ]);
        let text = preview("book.xlsx", &data).expect("preview");
        assert!(text.find("Name\tAlice").unwrap() < text.find("7\t8").unwrap());
        assert_eq!(
            text,
            "\u{2014} Sheet 1 \u{2014}\nName\tAlice\n\n\u{2014} Sheet 2 \u{2014}\n7\t8"
        );
    }

    #[test]
    fn test_xlsx_preview_ignores_absurd_cell_references() {
        let data = zip_files(&[(
            "xl/worksheets/sheet1.xml",
            concat!(
                "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                "<sheetData><row r=\"1\"><c r=\"ZZZZZZZ1\"><v>1</v></c></row>",
                "<row r=\"2\"><c r=\"A2\"><v>2</v></c></row></sheetData></worksheet>"
            ),
        )]);
        let text = preview("wide.xlsx", &data).expect("preview");
        assert!(text.contains('2'));
        assert!(text.chars().count() < 1_000);
        assert_eq!(text, "\u{2014} Sheet 1 \u{2014}\n2");
    }

    #[test]
    fn test_xlsx_preview_keeps_gaps_and_skips_empty_rows() {
        let data = zip_files(&[(
            "xl/worksheets/sheet1.xml",
            concat!(
                "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                "<sheetData>",
                "<row r=\"1\"><c r=\"A1\"><v></v></c></row>",
                "<row r=\"2\"><c r=\"A2\"><v>a</v></c><c r=\"C2\"><v>c</v></c></row>",
                "<row r=\"3\"><c r=\"C3\"><v>z</v></c></row>",
                "</sheetData></worksheet>"
            ),
        )]);
        assert_eq!(
            preview("gaps.xlsx", &data).as_deref(),
            Some("\u{2014} Sheet 1 \u{2014}\na\t\tc\n\t\tz")
        );
    }

    #[test]
    fn test_xlsx_preview_reads_rich_text_and_inline_strings() {
        let data = zip_files(&[
            (
                "xl/sharedStrings.xml",
                concat!(
                    "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<si><r><t>Ann</t></r><r><t>a</t></r></si></sst>"
                ),
            ),
            (
                "xl/worksheets/sheet1.xml",
                concat!(
                    "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<sheetData><row r=\"1\">",
                    "<c r=\"A1\" t=\"inlineStr\"><is><t>Hi</t><t>!</t></is></c>",
                    "<c r=\"B1\" t=\"s\"><v>0</v></c>",
                    "</row></sheetData></worksheet>"
                ),
            ),
        ]);
        assert_eq!(
            preview("rich.xlsx", &data).as_deref(),
            Some("\u{2014} Sheet 1 \u{2014}\nHi!\tAnna")
        );
    }

    #[test]
    fn test_xlsx_shared_string_indexes_match_python_int() {
        let sheet = worksheet(concat!(
            "<row r=\"1\">",
            "<c r=\"A1\" t=\"s\"><v> 0 </v></c>",
            "<c r=\"B1\" t=\"s\"><v>-1</v></c>",
            "<c r=\"C1\" t=\"s\"><v>0_1</v></c>",
            "<c r=\"D1\" t=\"s\"><v>nope</v></c>",
            "<c r=\"E1\" t=\"s\"><v>\u{0661}</v></c>",
            "<c r=\"F1\" t=\"s\"><v>1_0</v></c>",
            "<c r=\"G1\" t=\"s\"><v>\u{00a0}0</v></c>",
            "</row>"
        ));
        let data = zip_files(&[
            (
                "xl/sharedStrings.xml",
                concat!(
                    "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<si><t>A</t></si><si><t>B</t></si></sst>"
                ),
            ),
            ("xl/worksheets/sheet1.xml", sheet.as_str()),
        ]);
        assert_eq!(
            preview("indexes.xlsx", &data).as_deref(),
            Some("\u{2014} Sheet 1 \u{2014}\nA\tB\tB\tnope\tB\t1_0\tA")
        );
    }

    #[test]
    fn test_xlsx_preview_stops_at_the_cell_budget() {
        let data = zip_files(&[(
            "xl/worksheets/sheet1.xml",
            concat!(
                "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                "<sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row>",
                "<row r=\"2\"><c r=\"A2\"><v>2</v></c></row>",
                "<row r=\"3\"><c r=\"A3\"><v>3</v></c></row></sheetData></worksheet>"
            ),
        )]);
        let mut limits = Limits::standard();
        limits.max_cells = 2;
        let text = extract_text_with("long.xlsx", "application/octet-stream", &data, limits)
            .expect("preview");
        assert!(text.contains('1'));
        assert!(!text.contains('3'));
        assert_eq!(text, "\u{2014} Sheet 1 \u{2014}\n1");
    }

    #[test]
    fn test_xlsx_preview_stops_at_the_row_sheet_and_column_budgets() {
        let rows = zip_files(&[(
            "xl/worksheets/sheet1.xml",
            concat!(
                "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                "<sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row>",
                "<row r=\"2\"><c r=\"A2\"><v>2</v></c></row></sheetData></worksheet>"
            ),
        )]);
        let mut limits = Limits::standard();
        limits.max_rows_per_sheet = 1;
        let text = extract_text_with("rows.xlsx", "application/octet-stream", &rows, limits)
            .expect("preview");
        assert_eq!(text, "\u{2014} Sheet 1 \u{2014}\n1");

        let sheets = zip_files(&[
            (
                "xl/worksheets/sheet2.xml",
                concat!(
                    "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<sheetData><row r=\"1\"><c r=\"A1\"><v>Beta</v></c></row></sheetData></worksheet>"
                ),
            ),
            (
                "xl/worksheets/sheet1.xml",
                concat!(
                    "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<sheetData><row r=\"1\"><c r=\"A1\"><v>Alpha</v></c></row></sheetData></worksheet>"
                ),
            ),
        ]);
        let mut limits = Limits::standard();
        limits.max_sheets = 1;
        let text = extract_text_with("sheets.xlsx", "application/octet-stream", &sheets, limits)
            .expect("preview");
        assert!(text.contains("Alpha"));
        assert!(!text.contains("Beta"));
        assert_eq!(text, "\u{2014} Sheet 1 \u{2014}\nAlpha");

        let wide = zip_files(&[(
            "xl/worksheets/sheet1.xml",
            concat!(
                "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                "<sheetData><row r=\"1\"><c r=\"A1\"><v>a</v></c><c r=\"B1\"><v>b</v></c></row>",
                "</sheetData></worksheet>"
            ),
        )]);
        let mut limits = Limits::standard();
        limits.max_columns = 1;
        let text = extract_text_with("cols.xlsx", "application/octet-stream", &wide, limits)
            .expect("preview");
        assert_eq!(text, "\u{2014} Sheet 1 \u{2014}\na");
        assert!(!text.contains('b'));
    }

    #[test]
    fn test_xlsx_empty_sheet_keeps_later_sheet_number() {
        let data = zip_files(&[
            (
                "xl/worksheets/sheet1.xml",
                concat!(
                    "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<sheetData><row r=\"1\"><c r=\"A1\"><v></v></c></row></sheetData></worksheet>"
                ),
            ),
            (
                "xl/worksheets/sheet2.xml",
                concat!(
                    "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<sheetData><row r=\"1\"><c r=\"A1\"><v>Z</v></c></row></sheetData></worksheet>"
                ),
            ),
        ]);
        assert_eq!(
            preview("sheets.xlsx", &data).as_deref(),
            Some("\u{2014} Sheet 2 \u{2014}\nZ")
        );
    }

    #[test]
    fn test_xlsx_sheet_numbers_sort_like_python_int() {
        let sheet2 = worksheet("<row r=\"1\"><c r=\"A1\"><v>C</v></c></row>");
        let sheet1 = worksheet("<row r=\"1\"><c r=\"A1\"><v>B</v></c></row>");
        let sheet01 = worksheet("<row r=\"1\"><c r=\"A1\"><v>A</v></c></row>");
        let data = zip_files(&[
            ("xl/worksheets/sheet2.xml", sheet2.as_str()),
            ("xl/worksheets/sheet1.xml", sheet1.as_str()),
            ("xl/worksheets/sheet01.xml", sheet01.as_str()),
        ]);
        assert_eq!(
            preview("order.xlsx", &data).as_deref(),
            Some("\u{2014} Sheet 1 \u{2014}\nB\n\n\u{2014} Sheet 2 \u{2014}\nA\n\n\u{2014} Sheet 3 \u{2014}\nC")
        );

        let huge_name = format!("xl/worksheets/sheet{}.xml", "9".repeat(40));
        let huge = worksheet("<row r=\"1\"><c r=\"A1\"><v>Huge</v></c></row>");
        let small = worksheet("<row r=\"1\"><c r=\"A1\"><v>Small</v></c></row>");
        let data = zip_files(&[
            (huge_name.as_str(), huge.as_str()),
            ("xl/worksheets/sheet2.xml", small.as_str()),
        ]);
        assert_eq!(
            preview("huge.xlsx", &data).as_deref(),
            Some("\u{2014} Sheet 1 \u{2014}\nSmall\n\n\u{2014} Sheet 2 \u{2014}\nHuge")
        );

        let arabic = "xl/worksheets/sheet\u{0662}.xml".to_string();
        let second = worksheet("<row r=\"1\"><c r=\"A1\"><v>Second</v></c></row>");
        let first = worksheet("<row r=\"1\"><c r=\"A1\"><v>First</v></c></row>");
        let data = zip_files(&[
            (arabic.as_str(), second.as_str()),
            ("xl/worksheets/sheet1.xml", first.as_str()),
        ]);
        assert_eq!(
            preview("arabic.xlsx", &data).as_deref(),
            Some("\u{2014} Sheet 1 \u{2014}\nFirst\n\n\u{2014} Sheet 2 \u{2014}\nSecond")
        );
    }

    #[test]
    fn test_xlsx_char_budget_skips_a_later_broken_sheet() {
        let data = zip_files(&[
            (
                "xl/worksheets/sheet1.xml",
                concat!(
                    "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
                    "<sheetData><row r=\"1\"><c r=\"A1\"><v>0123456789</v></c></row></sheetData></worksheet>"
                ),
            ),
            ("xl/worksheets/sheet2.xml", "<worksheet>"),
        ]);
        let mut limits = Limits::standard();
        limits.max_chars = 10;
        let text = extract_text_with("budget.xlsx", "application/octet-stream", &data, limits)
            .expect("later sheet is not read");
        assert_eq!(text, "\u{2014} Sheet 1 ");
    }

    #[test]
    fn test_pptx_preview_reads_slide_text() {
        let data = zip_files(&[
            (
                "ppt/slides/slide2.xml",
                concat!(
                    "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"",
                    " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">",
                    "<a:t>Closing</a:t></p:sld>"
                ),
            ),
            (
                "ppt/slides/slide1.xml",
                concat!(
                    "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"",
                    " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">",
                    "<a:t>Welcome</a:t><a:t>Agenda</a:t></p:sld>"
                ),
            ),
        ]);
        let text = preview("deck.pptx", &data).expect("preview");
        assert!(text.contains("Slide 1") && text.contains("Welcome"));
        assert!(text.contains("Slide 2") && text.contains("Closing"));
        assert_eq!(text, "Slide 1\nWelcome\nAgenda\n\nSlide 2\nClosing");
    }

    #[test]
    fn test_pptx_blank_slide_keeps_later_slide_number() {
        let data = zip_files(&[
            (
                "ppt/slides/slide1.xml",
                concat!(
                    "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"",
                    " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">",
                    "<a:t>   </a:t></p:sld>"
                ),
            ),
            (
                "ppt/slides/slide2.xml",
                concat!(
                    "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"",
                    " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">",
                    "<a:t>Hi</a:t></p:sld>"
                ),
            ),
        ]);
        assert_eq!(preview("deck.pptx", &data).as_deref(), Some("Slide 2\nHi"));
    }

    #[test]
    fn test_docx_preview_stops_at_the_paragraph_budget() {
        let data = zip_files(&[(
            "word/document.xml",
            concat!(
                "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
                "<w:body><w:p><w:r><w:t>One</w:t></w:r></w:p>",
                "<w:p><w:r><w:t>Two</w:t></w:r></w:p>",
                "<w:p><w:r><w:t>Three</w:t></w:r></w:p></w:body></w:document>"
            ),
        )]);
        let mut limits = Limits::standard();
        limits.max_paragraphs = 2;
        let text = extract_text_with("many.docx", "application/octet-stream", &data, limits)
            .expect("preview");
        assert!(text.contains("One") && text.contains("Two"));
        assert!(!text.contains("Three"));
        assert_eq!(text, "One\n\nTwo");
    }

    #[test]
    fn test_pptx_preview_stops_at_the_slide_budget() {
        let data = zip_files(&[
            (
                "ppt/slides/slide1.xml",
                concat!(
                    "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"",
                    " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">",
                    "<a:t>First</a:t></p:sld>"
                ),
            ),
            (
                "ppt/slides/slide2.xml",
                concat!(
                    "<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"",
                    " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">",
                    "<a:t>Second</a:t></p:sld>"
                ),
            ),
        ]);
        let mut limits = Limits::standard();
        limits.max_slides = 1;
        let text = extract_text_with("deck.pptx", "application/octet-stream", &data, limits)
            .expect("preview");
        assert!(text.contains("First"));
        assert!(!text.contains("Second"));
        assert_eq!(text, "Slide 1\nFirst");
    }

    #[test]
    fn test_preview_rejects_broken_and_unsupported_files() {
        assert!(preview("broken.docx", b"not a zip").is_none());
        assert!(extract_text("photo.png", "image/png", b"\x89PNG").is_none());
        let missing = zip_files(&[("word/other.xml", "<a/>")]);
        assert!(preview("missing.docx", &missing).is_none());
        let broken_xml = zip_files(&[("word/document.xml", "<w:document>")]);
        assert!(preview("bad.docx", &broken_xml).is_none());
    }

    #[test]
    fn test_preview_rejects_oversized_parts() {
        let xml = format!(
            concat!(
                "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
                "<w:body><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:body></w:document>"
            ),
            "x".repeat(500)
        );
        let data = zip_files(&[("word/document.xml", xml.as_str())]);
        let mut limits = Limits::standard();
        limits.max_part_bytes = 200;
        assert!(extract_text_with("big.docx", "application/octet-stream", &data, limits).is_none());
    }

    #[test]
    fn test_preview_accepts_a_part_at_the_size_boundary() {
        let prefix = concat!(
            "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
            "<w:body><w:p><w:r><w:t>"
        );
        let suffix = "</w:t></w:r></w:p></w:body></w:document>";
        let overhead = prefix.len() + suffix.len();
        assert!(overhead < 200);
        let xml = format!("{prefix}{}{suffix}", "x".repeat(200 - overhead));
        assert_eq!(xml.len(), 200);
        let data = zip_files(&[("word/document.xml", xml.as_str())]);
        let mut limits = Limits::standard();
        limits.max_part_bytes = 200;
        let text = extract_text_with("edge.docx", "application/octet-stream", &data, limits)
            .expect("exact limit is readable");
        assert!(text.contains('x'));

        limits.max_part_bytes = 199;
        assert!(
            extract_text_with("edge.docx", "application/octet-stream", &data, limits).is_none()
        );
    }

    #[test]
    fn test_preview_rejects_xml_entity_declarations() {
        let data = zip_files(&[(
            "word/document.xml",
            concat!(
                "<?xml version=\"1.0\"?>",
                "<!DOCTYPE lolz [<!ENTITY lol \"lol\">]>",
                "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
                "<w:body><w:p><w:r><w:t>&lol;</w:t></w:r></w:p></w:body></w:document>"
            ),
        )]);
        assert!(preview("bomb.docx", &data).is_none());
        assert!(disallowed_xml(b"<!DOCTYPE foo>"));
        assert!(disallowed_xml(b"<!entity x>"));
        assert!(disallowed_xml(b"<! ENTITY x>"));
        assert!(disallowed_xml(b"<!DoCtYpE x>"));
        assert!(disallowed_xml(b"<!\nENTITY x>"));
        assert!(disallowed_xml(b"<!\x0bDOCTYPE x>"));
        assert!(!disallowed_xml(b"<!DOCTYPEX>"));
        assert!(!disallowed_xml(b"<w:document/>"));
        assert!(!disallowed_xml(b"<!-- comment -->"));
    }

    #[test]
    fn test_extract_text_truncates_to_max_chars() {
        let data = zip_files(&[(
            "word/document.xml",
            concat!(
                "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
                "<w:body><w:p><w:r><w:t>\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}</w:t></w:r></w:p></w:body></w:document>"
            ),
        )]);
        let mut limits = Limits::standard();
        limits.max_chars = 3;
        let text = extract_text_with("chars.docx", "application/octet-stream", &data, limits)
            .expect("preview");
        assert_eq!(text, "\u{e9}\u{e9}\u{e9}");
        assert_eq!(text.chars().count(), 3);
    }

    #[test]
    fn test_office_kind_matches_mime_when_extension_is_missing() {
        let mime = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
        assert_eq!(office_kind("attachment", mime), Some("xlsx"));
        assert_eq!(
            office_kind("Report.DOCX", "application/octet-stream"),
            Some("docx")
        );
        assert_eq!(office_kind("folder/Q3.XLSX", mime), Some("xlsx"));
        assert_eq!(
            office_kind(".pptx", "application/octet-stream"),
            Some("pptx")
        );
        assert_eq!(
            office_kind(
                "book.xlsx",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            ),
            Some("xlsx")
        );
        assert_eq!(office_kind("file.docx.txt", mime), Some("xlsx"));
        assert_eq!(office_kind("notes.doc", "application/msword"), Some("doc"));
        assert_eq!(
            office_kind("notes.xls", "application/vnd.ms-excel"),
            Some("xls")
        );
        assert_eq!(
            office_kind("notes.ppt", "application/vnd.ms-powerpoint"),
            Some("ppt")
        );
        assert_eq!(office_kind("notes.doc", "application/octet-stream"), None);
        assert_eq!(office_kind("notes.xls", "application/octet-stream"), None);
        assert_eq!(
            office_kind(
                "file.docx.",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            ),
            Some("docx")
        );
        assert_eq!(
            office_kind("attachment", &format!("{mime}; charset=utf-8")),
            None
        );
        assert!(extract_text("notes.doc", "application/msword", b"not-a-zip").is_none());
    }

    #[test]
    fn column_index_matches_excel_letters() {
        assert_eq!(column_index("A1"), 0);
        assert_eq!(column_index("b2"), 1);
        assert_eq!(column_index("Z9"), 25);
        assert_eq!(column_index("AA1"), 26);
        assert_eq!(column_index(""), 0);
        assert_eq!(column_index("10"), 0);
        assert!(column_index("ZZZZZZZ1") >= MAX_COLUMNS);
    }

    #[test]
    fn part_key_matches_python_int_order() {
        let key = |name: &str| part_key(name).expect("digits");
        assert!(key("xl/worksheets/sheet2.xml") < key("xl/worksheets/sheet10.xml"));
        assert_eq!(
            key("xl/worksheets/sheet01.xml"),
            key("xl/worksheets/sheet1.xml")
        );
        assert_eq!(key("nope"), key("xl/worksheets/sheet0.xml"));
        assert_eq!(
            key("ppt/slides/slide\u{0662}.xml"),
            key("ppt/slides/slide2.xml")
        );
        let huge = format!("xl/worksheets/sheet{}.xml", "9".repeat(40));
        assert!(key("xl/worksheets/sheet2.xml") < key(&huge));
    }

    #[test]
    fn python_int_accepts_signs_underscores_and_unicode_digits() {
        assert_eq!(parse_python_int("0_1"), Some(1));
        assert_eq!(parse_python_int("  -1\n"), Some(-1));
        assert_eq!(parse_python_int("-0"), Some(0));
        assert_eq!(parse_python_int("\u{0661}"), Some(1));
        assert_eq!(parse_python_int("\u{0661}_\u{0662}"), Some(12));
        assert_eq!(parse_python_int("\u{ff11}\u{ff10}"), Some(10));
        assert_eq!(parse_python_int("\u{00a0}+2"), Some(2));
        assert_eq!(parse_python_int("1_"), None);
        assert_eq!(parse_python_int("_1"), None);
        assert_eq!(parse_python_int("1__0"), None);
        assert_eq!(parse_python_int("1.0"), None);
        assert_eq!(parse_python_int("+ 1"), None);
        assert_eq!(parse_python_int(""), None);
    }

    fn utf16le_bytes(text: &str, with_bom: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        if with_bom {
            bytes.extend_from_slice(b"\xFF\xFE");
        }
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn utf16be_bytes(text: &str, with_bom: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        if with_bom {
            bytes.extend_from_slice(b"\xFE\xFF");
        }
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        bytes
    }

    #[test]
    fn test_docx_preview_supports_iso_8859_1_and_utf16() {
        let mut latin1 = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>Caf".to_vec();
        latin1.push(0xE9);
        latin1.extend_from_slice(b" M");
        latin1.push(0xFC);
        latin1.extend_from_slice(b"ller</w:t></w:r></w:p></w:body></w:document>");
        let docx_latin1 = zip_bytes(&[("word/document.xml", &latin1)]);
        assert_eq!(preview("latin1.docx", &docx_latin1).as_deref(), Some("Caf\u{e9} M\u{fc}ller"));

        let utf16_doc = utf16le_bytes(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>R\u{e9}sum\u{e9}</w:t></w:r></w:p></w:body></w:document>",
            true,
        );
        let docx_utf16 = zip_bytes(&[("word/document.xml", &utf16_doc)]);
        assert_eq!(preview("utf16.docx", &docx_utf16).as_deref(), Some("R\u{e9}sum\u{e9}"));

        let utf16_no_bom = utf16le_bytes(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>NoBOM</w:t></w:r></w:p></w:body></w:document>",
            false,
        );
        let docx_no_bom = zip_bytes(&[("word/document.xml", &utf16_no_bom)]);
        assert_eq!(preview("nobom.docx", &docx_no_bom).as_deref(), Some("NoBOM"));
    }

    #[test]
    fn test_xlsx_preview_supports_iso_8859_1_and_utf16() {
        let mut shared = b"<?xml version='1.0' encoding='ISO-8859-1'?><sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><si><t>Na".to_vec();
        shared.push(0xEF);
        shared.extend_from_slice(b"ve</t></si></sst>");

        let sheet = utf16be_bytes(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\"><v>99</v></c></row></sheetData></worksheet>",
            true,
        );
        let xlsx = zip_bytes(&[
            ("xl/sharedStrings.xml", &shared),
            ("xl/worksheets/sheet1.xml", &sheet),
        ]);
        assert_eq!(
            preview("encoded.xlsx", &xlsx).as_deref(),
            Some("\u{2014} Sheet 1 \u{2014}\nNa\u{ef}ve\t99")
        );
    }

    #[test]
    fn test_pptx_preview_supports_iso_8859_1_and_utf16() {
        let mut slide1 = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:t>Espa".to_vec();
        slide1.push(0xF1);
        slide1.extend_from_slice(b"a</a:t></p:sld>");
        let slide2 = utf16le_bytes(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?><p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:t>Z\u{fc}rich</a:t></p:sld>",
            true,
        );
        let pptx = zip_bytes(&[
            ("ppt/slides/slide1.xml", &slide1),
            ("ppt/slides/slide2.xml", &slide2),
        ]);
        assert_eq!(
            preview("encoded.pptx", &pptx).as_deref(),
            Some("Slide 1\nEspa\u{f1}a\n\nSlide 2\nZ\u{fc}rich")
        );
    }

    #[test]
    fn test_preview_rejects_invalid_encodings_and_utf16_doctype() {
        let bad_utf8 = zip_bytes(&[(
            "word/document.xml",
            b"<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>\xFF</w:t></w:r></w:p></w:body></w:document>",
        )]);
        assert!(preview("badutf8.docx", &bad_utf8).is_none());

        let unknown_enc = zip_bytes(&[(
            "word/document.xml",
            b"<?xml version=\"1.0\" encoding=\"no-such-encoding\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>Hi</w:t></w:r></w:p></w:body></w:document>",
        )]);
        assert!(preview("unknown.docx", &unknown_enc).is_none());

        let replacement_enc = zip_bytes(&[(
            "word/document.xml",
            b"<?xml version=\"1.0\" encoding=\"replacement\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>Hi</w:t></w:r></w:p></w:body></w:document>",
        )]);
        assert!(preview("replacement.docx", &replacement_enc).is_none());

        let mut odd_utf16 = utf16le_bytes("<w:document/>", true);
        odd_utf16.push(0x00);
        let truncated_utf16 = zip_bytes(&[("word/document.xml", &odd_utf16)]);
        assert!(preview("odd.docx", &truncated_utf16).is_none());

        let utf16_bomb = utf16le_bytes(
            "<?xml version=\"1.0\"?><!DOCTYPE lolz [<!ENTITY lol \"lol\">]><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>&lol;</w:t></w:r></w:p></w:body></w:document>",
            true,
        );
        let docx_bomb = zip_bytes(&[("word/document.xml", &utf16_bomb)]);
        assert!(preview("bomb_utf16.docx", &docx_bomb).is_none());
    }
}
