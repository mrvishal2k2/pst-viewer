use chrono::{Datelike, DateTime, Duration, Timelike, Utc, Weekday};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use pst_core::MessageRecord;
use serde_json::Value;
use std::collections::HashSet;
use std::io::{Cursor, Write};

/// `urllib.parse.quote(value, safe="")`: every byte outside RFC 3986 unreserved.
const QUOTE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

const WEEKDAYS: [&str; 7] = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

const CSV_COLUMNS: [&str; 13] = [
    "id",
    "folder",
    "subject",
    "from_name",
    "from_email",
    "to",
    "cc",
    "sent_at",
    "received_at",
    "kind",
    "size_bytes",
    "attachments",
    "message_id",
];

#[derive(Debug, Clone)]
pub struct EmlPart {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
    pub content_id: String, // non-empty means inline
}

pub fn clean_header(value: &str) -> String {
    let mut spaced = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch == '\r' || ch == '\n' || is_control(ch) {
            spaced.push(' ');
        } else {
            spaced.push(ch);
        }
    }
    collapse_whitespace(&spaced)
}

pub fn media_type(value: &str) -> String {
    let base = value.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if is_media_type(&base) {
        base
    } else {
        "application/octet-stream".to_string()
    }
}

pub fn safe_filename(value: &str, fallback: &str) -> String {
    let mut cleaned = String::with_capacity(value.len());
    for ch in value.chars() {
        if is_control(ch) || is_reserved_filename_char(ch) {
            continue;
        }
        cleaned.push(ch);
    }
    let cleaned = collapse_whitespace(cleaned.trim().trim_matches('.'));
    let truncated: String = cleaned.chars().take(120).collect();
    if truncated.is_empty() {
        fallback.to_string()
    } else {
        truncated
    }
}

pub fn content_disposition(disposition: &str, filename: &str) -> String {
    let safe = safe_filename(filename, "file");
    let ascii_name: String = safe.chars().filter(|ch| ch.is_ascii()).collect();
    let ascii_name = ascii_name.trim();
    let ascii_name = if ascii_name.is_empty() { "file" } else { ascii_name };
    format!(
        "{disposition}; filename=\"{ascii_name}\"; filename*=UTF-8''{}",
        percent_quote(&safe)
    )
}

pub fn build_eml(
    record: &MessageRecord,
    body_text: &str,
    body_html: &str,
    attachments: &[EmlPart],
) -> Vec<u8> {
    let mut inline = Vec::new();
    let mut regular = Vec::new();
    for part in attachments {
        if part.content_id.is_empty() {
            regular.push(part);
        } else {
            inline.push(part);
        }
    }
    let root = message_tree(body_text, body_html, &inline, &regular);
    render_node(&root, mail_headers(record), &mut 0)
}

pub fn build_csv(records: &[MessageRecord]) -> Vec<u8> {
    let mut text = String::from("\u{feff}");
    write_csv_row(&mut text, &CSV_COLUMNS.map(|column| column.to_string()));
    for record in records {
        write_csv_row(
            &mut text,
            &[
                record.id.clone(),
                record.folder_path.clone(),
                record.subject.clone(),
                record.sender_name.clone(),
                record.sender_email.clone(),
                record.to.join("; "),
                record.cc.join("; "),
                record.sent_at.map(pst_core::isoformat).unwrap_or_default(),
                record
                    .received_at
                    .map(pst_core::isoformat)
                    .unwrap_or_default(),
                record.kind.clone(),
                record.size.to_string(),
                record.attachment_names.join("; "),
                record.internet_message_id.clone(),
            ],
        );
    }
    text.into_bytes()
}

pub fn build_ics(records: &[MessageRecord]) -> String {
    build_ics_named(records, "PST Viewer")
}

pub fn build_ics_named(records: &[MessageRecord], calendar_name: &str) -> String {
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//PST Viewer//EN".to_string(),
        "CALSCALE:GREGORIAN".to_string(),
        "METHOD:PUBLISH".to_string(),
        format!("X-WR-CALNAME:{}", structured_text(calendar_name)),
    ];
    for record in records {
        let Some(start) = record.start_at.or(record.sent_at).or(record.received_at) else {
            continue;
        };
        let all_day = record.is_all_day;
        let end = record.end_at.unwrap_or_else(|| {
            if all_day {
                start + Duration::days(1)
            } else {
                start + Duration::hours(1)
            }
        });
        let value = if all_day { ";VALUE=DATE" } else { "" };
        let mut event = vec![
            "BEGIN:VEVENT".to_string(),
            format!("UID:{}@pst-viewer", structured_text(&event_uid(record))),
            format!("DTSTAMP:{stamp}"),
            format!("DTSTART{value}:{}", ics_datetime(start, all_day)),
            format!("DTEND{value}:{}", ics_datetime(end, all_day)),
            format!("SUMMARY:{}", structured_text(&record.subject)),
            "STATUS:CONFIRMED".to_string(),
            "TRANSP:OPAQUE".to_string(),
        ];
        if !record.location.is_empty() {
            event.push(format!("LOCATION:{}", structured_text(&record.location)));
        }
        let organizer = ics_person(&record.organizer);
        if !organizer.is_empty() {
            event.push(format!("ORGANIZER:{organizer}"));
        }
        for attendee in record.to.iter().take(50) {
            let person = ics_person(attendee);
            if !person.is_empty() {
                event.push(format!("ATTENDEE;ROLE=REQ-PARTICIPANT:{person}"));
            }
        }
        if let Some(rule) = recurrence_rule(record) {
            event.push(format!("RRULE:{rule}"));
        }
        if !record.snippet.is_empty() {
            event.push(format!("DESCRIPTION:{}", structured_text(&record.snippet)));
        }
        event.push("END:VEVENT".to_string());
        lines.extend(event);
    }
    lines.push("END:VCALENDAR".to_string());
    let mut out = lines.iter().map(|line| fold_line(line)).collect::<Vec<_>>().join("\r\n");
    out.push_str("\r\n");
    out
}

pub fn build_vcf(records: &[MessageRecord]) -> String {
    let mut lines = Vec::new();
    for record in records {
        let name = if !record.contact_name.is_empty() {
            record.contact_name.clone()
        } else if !record.subject.is_empty() {
            record.subject.clone()
        } else {
            "Unknown contact".to_string()
        };
        let words: Vec<&str> = name.split_whitespace().collect();
        let (family, given) = if words.len() > 1 {
            (words[words.len() - 1].to_string(), words[..words.len() - 1].join(" "))
        } else {
            (String::new(), name.clone())
        };
        let mut card = vec![
            "BEGIN:VCARD".to_string(),
            "VERSION:3.0".to_string(),
            "PRODID:-//PST Viewer//EN".to_string(),
            format!("UID:{}@pst-viewer", structured_text(&record.id)),
            format!("FN:{}", structured_text(&name)),
            format!("N:{};{};;;", structured_text(&family), structured_text(&given)),
        ];
        push_vcard(&mut card, &record.contact_email, "EMAIL;TYPE=INTERNET:");
        push_vcard(&mut card, &record.contact_phone, "TEL;TYPE=WORK,VOICE:");
        push_vcard(&mut card, &record.contact_mobile, "TEL;TYPE=CELL:");
        push_vcard(&mut card, &record.contact_company, "ORG:");
        push_vcard(&mut card, &record.contact_title, "TITLE:");
        push_vcard(&mut card, &record.contact_department, "X-DEPARTMENT:");
        push_vcard(&mut card, &record.contact_office, "X-OFFICE:");
        push_vcard(&mut card, &record.contact_manager, "X-MANAGER:");
        card.push("END:VCARD".to_string());
        lines.extend(card.iter().map(|line| fold_line(line)));
    }
    if lines.is_empty() {
        String::new()
    } else {
        let mut out = lines.join("\r\n");
        out.push_str("\r\n");
        out
    }
}

pub fn write_eml_zip(
    records: &[MessageRecord],
    render: impl Fn(&MessageRecord) -> Vec<u8>,
) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut used = HashSet::new();
    for record in records {
        let name = zip_entry_name(record, &mut used);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(name, options).expect("start eml zip entry");
        zip.write_all(&render(record)).expect("write eml zip entry");
    }
    zip.finish().expect("finish eml zip").into_inner()
}

pub fn write_mbox(
    records: &[MessageRecord],
    render: impl Fn(&MessageRecord) -> Vec<u8>,
) -> Vec<u8> {
    let mut out = Vec::new();
    for record in records {
        let stamp = asctime_utc(Utc::now());
        out.extend_from_slice(format!("From MAILER-DAEMON {stamp}\n").as_bytes());
        let body = escape_mbox_from(&render(record));
        out.extend_from_slice(&body);
        if !out.ends_with(b"\n") {
            out.push(b'\n');
        }
        out.push(b'\n');
    }
    out
}

fn is_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{0000}'..='\u{0008}' | '\u{000b}' | '\u{000c}' | '\u{000e}'..='\u{001f}' | '\u{007f}'
    )
}

fn is_reserved_filename_char(ch: char) -> bool {
    matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\r' | '\n')
}

fn collapse_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_media_type(value: &str) -> bool {
    let Some((main, sub)) = value.split_once('/') else {
        return false;
    };
    !sub.contains('/') && is_type_token(main) && is_type_token(sub)
}

fn is_type_token(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(ch) if ch.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '+' | '-'))
}

fn percent_quote(value: &str) -> String {
    utf8_percent_encode(value, QUOTE_SET).to_string()
}

fn mail_headers(record: &MessageRecord) -> Vec<(String, String)> {
    let mut headers = vec![("Subject".to_string(), clean_header(&record.subject))];
    if !record.sender_email.is_empty() {
        let sender = if !record.sender_name.is_empty() && record.sender_name != record.sender_email {
            format!("{} <{}>", record.sender_name, record.sender_email)
        } else {
            record.sender_email.clone()
        };
        headers.push(("From".to_string(), clean_header(&sender)));
    }
    if !record.to.is_empty() {
        headers.push(("To".to_string(), clean_header(&record.to.join(", "))));
    }
    if !record.cc.is_empty() {
        headers.push(("Cc".to_string(), clean_header(&record.cc.join(", "))));
    }
    if let Some(when) = record.sent_at.or(record.received_at) {
        headers.push(("Date".to_string(), format_rfc5322(when)));
    }
    let cleaned_id = clean_header(&record.internet_message_id);
    let message_id = cleaned_id.trim_matches(|ch| ch == '<' || ch == '>');
    if !message_id.is_empty() {
        headers.push(("Message-ID".to_string(), format!("<{message_id}>")));
    }
    headers
}

fn format_rfc5322(stamp: DateTime<Utc>) -> String {
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} +0000",
        weekday_name(stamp.weekday()),
        stamp.day(),
        month_name(stamp.month()),
        stamp.year(),
        stamp.hour(),
        stamp.minute(),
        stamp.second(),
    )
}

fn asctime_utc(stamp: DateTime<Utc>) -> String {
    format!(
        "{} {} {:2} {:02}:{:02}:{:02} {}",
        weekday_name(stamp.weekday()),
        month_name(stamp.month()),
        stamp.day(),
        stamp.hour(),
        stamp.minute(),
        stamp.second(),
        stamp.year(),
    )
}

fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "Mon",
        Weekday::Tue => "Tue",
        Weekday::Wed => "Wed",
        Weekday::Thu => "Thu",
        Weekday::Fri => "Fri",
        Weekday::Sat => "Sat",
        Weekday::Sun => "Sun",
    }
}

fn month_name(month: u32) -> &'static str {
    MONTHS.get(month.wrapping_sub(1) as usize).copied().unwrap_or("Jan")
}

enum Node<'a> {
    Text {
        subtype: &'static str,
        body: &'a str,
        mime_version: bool,
    },
    File {
        part: &'a EmlPart,
        disposition: &'static str,
        include_cid: bool,
    },
    Multi {
        subtype: &'static str,
        children: Vec<Node<'a>>,
        mime_version: bool,
    },
}

/// Reproduce the tree that Python's `EmailMessage.add_*` helpers build:
///
/// * `set_content` creates the plain leaf and puts `MIME-Version` on the root.
/// * Converting that root to a multipart moves its `content-*` headers into a
///   new child, so the converted child loses `MIME-Version` while the new
///   multipart root keeps it.
/// * Every part created by `add_alternative`/`add_attachment` starts as a
///   fresh leaf carrying `MIME-Version`; converting the HTML leaf to
///   `multipart/related` keeps it on the related root.
fn message_tree<'a>(
    body_text: &'a str,
    body_html: &'a str,
    inline: &[&'a EmlPart],
    regular: &[&'a EmlPart],
) -> Node<'a> {
    let plain = Node::Text {
        subtype: "plain",
        body: body_text,
        mime_version: false,
    };
    if !body_html.is_empty() {
        let html = Node::Text {
            subtype: "html",
            body: body_html,
            mime_version: inline.is_empty(),
        };
        let body = if inline.is_empty() {
            html
        } else {
            let mut children = vec![html];
            for part in inline {
                children.push(Node::File {
                    part,
                    disposition: "inline",
                    include_cid: true,
                });
            }
            Node::Multi {
                subtype: "related",
                children,
                mime_version: true,
            }
        };
        let alternative = Node::Multi {
            subtype: "alternative",
            children: vec![plain, body],
            mime_version: true,
        };
        if regular.is_empty() {
            alternative
        } else {
            let alternative = match alternative {
                Node::Multi { subtype, children, .. } => Node::Multi {
                    subtype,
                    children,
                    mime_version: false,
                },
                other => other,
            };
            let mut children = vec![alternative];
            for part in regular {
                children.push(Node::File {
                    part,
                    disposition: "attachment",
                    include_cid: false,
                });
            }
            Node::Multi {
                subtype: "mixed",
                children,
                mime_version: true,
            }
        }
    } else if inline.is_empty() && regular.is_empty() {
        Node::Text {
            subtype: "plain",
            body: body_text,
            mime_version: true,
        }
    } else {
        let mut children = vec![plain];
        // Without HTML Python's add_attachment path marks CID parts as
        // ordinary attachments.
        for part in inline {
            children.push(Node::File {
                part,
                disposition: "attachment",
                include_cid: true,
            });
        }
        for part in regular {
            children.push(Node::File {
                part,
                disposition: "attachment",
                include_cid: false,
            });
        }
        Node::Multi {
            subtype: "mixed",
            children,
            mime_version: true,
        }
    }
}

fn render_node(node: &Node, base_headers: Vec<(String, String)>, seed: &mut u64) -> Vec<u8> {
    let mut out = Vec::new();
    match node {
        Node::Text {
            subtype,
            body,
            mime_version,
        } => {
            let (encoding, payload) = encode_text_payload(body);
            let mut headers = base_headers;
            headers.push((
                "Content-Type".to_string(),
                format!("text/{subtype}; charset=\"utf-8\""),
            ));
            headers.push(("Content-Transfer-Encoding".to_string(), encoding.to_string()));
            if *mime_version {
                headers.push(("MIME-Version".to_string(), "1.0".to_string()));
            }
            write_headers(&mut out, &headers);
            out.extend_from_slice(b"\n");
            out.extend_from_slice(&payload);
        }
        Node::File { part, disposition, include_cid } => {
            let filename = safe_filename(&part.name, "attachment");
            let mut headers = base_headers;
            headers.push(("Content-Type".to_string(), media_type(&part.mime)));
            headers.push(("Content-Transfer-Encoding".to_string(), "base64".to_string()));
            headers.push((
                "Content-Disposition".to_string(),
                mime_disposition(disposition, &filename),
            ));
            if *include_cid {
                headers.push(("Content-ID".to_string(), format_content_id(&part.content_id)));
            }
            headers.push(("MIME-Version".to_string(), "1.0".to_string()));
            write_headers(&mut out, &headers);
            out.extend_from_slice(b"\n");
            write_base64(&mut out, &part.data);
            if !out.ends_with(b"\n") {
                out.extend_from_slice(b"\n");
            }
        }
        Node::Multi { subtype, children, mime_version } => {
            let rendered: Vec<Vec<u8>> = children
                .iter()
                .map(|child| render_node(child, Vec::new(), seed))
                .collect();
            let refs: Vec<&[u8]> = rendered.iter().map(|child| child.as_slice()).collect();
            let boundary = fresh_boundary(&refs, seed);
            let mut headers = base_headers;
            if *mime_version {
                headers.push(("MIME-Version".to_string(), "1.0".to_string()));
            }
            headers.push((
                "Content-Type".to_string(),
                format!("multipart/{subtype}; boundary=\"{boundary}\""),
            ));
            write_headers(&mut out, &headers);
            out.extend_from_slice(b"\n");
            for (index, child) in rendered.iter().enumerate() {
                if index > 0 {
                    out.extend_from_slice(b"\n");
                }
                out.extend_from_slice(b"--");
                out.extend_from_slice(boundary.as_bytes());
                out.extend_from_slice(b"\n");
                out.extend_from_slice(child);
            }
            out.extend_from_slice(b"\n--");
            out.extend_from_slice(boundary.as_bytes());
            out.extend_from_slice(b"--\n");
        }
    }
    out
}

/// Python's `email.contentmanager._encode_text`.
fn encode_text_payload(body: &str) -> (&'static str, Vec<u8>) {
    let normalized = normalize_newlines(body);
    let lines = python_splitlines(normalized.as_bytes());
    let mut normal = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            normal.push(b'\n');
        }
        normal.extend_from_slice(line);
    }
    normal.push(b'\n');
    let max_line = lines.iter().map(|line| line.len()).max().unwrap_or(0);
    if max_line <= 78 {
        if normal.is_ascii() {
            return ("7bit", normal);
        }
        return ("8bit", normal);
    }
    let sniff_lines = &lines[..lines.len().min(10)];
    let mut sniff = Vec::new();
    for (index, line) in sniff_lines.iter().enumerate() {
        if index > 0 {
            sniff.push(b'\n');
        }
        sniff.extend_from_slice(line);
    }
    sniff.push(b'\n');
    let quoted = quoted_printable(&sniff, 78);
    let base64_len = 4 * sniff.len().div_ceil(3) + 1;
    if quoted.len() > base64_len {
        let mut encoded = Vec::new();
        write_base64(&mut encoded, &normal);
        ("base64", encoded)
    } else if lines.len() <= 10 {
        ("quoted-printable", quoted.into_bytes())
    } else {
        ("quoted-printable", quoted_printable(&normal, 78).into_bytes())
    }
}

/// `bytes.splitlines()` as used by Python's email package.
fn python_splitlines(data: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < data.len() {
        let byte = data[index];
        let end_of_line = matches!(byte, 0x0a | 0x0d);
        if end_of_line {
            lines.push(&data[start..index]);
            if byte == 0x0d && data.get(index + 1) == Some(&0x0a) {
                index += 2;
            } else {
                index += 1;
            }
            start = index;
        } else {
            index += 1;
        }
    }
    if start < data.len() {
        lines.push(&data[start..]);
    }
    lines
}

/// Python's `email.quoprimime.body_encode` with `eol="\n"`.
fn quoted_printable(data: &[u8], maxlinelen: usize) -> String {
    let mut translated = String::with_capacity(data.len() * 2);
    for byte in data {
        match *byte {
            b'\t' | b'\n' | b'\r' | b' '..=b'<' | b'>'..=b'~' => translated.push(*byte as char),
            _ => translated.push_str(&format!("={byte:02X}")),
        }
    }
    let mut encoded_lines: Vec<String> = Vec::new();
    let maxlinelen1 = maxlinelen - 1;
    let soft_break = "=\n";
    let mut source_lines: Vec<&str> = translated.split('\n').collect();
    if source_lines.last() == Some(&"") {
        source_lines.pop();
    }
    for line in source_lines {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut start = 0usize;
        let laststart = line.len() as isize - 1 - maxlinelen as isize;
        while (start as isize) <= laststart {
            let stop = start + maxlinelen1;
            let bytes = line.as_bytes();
            if bytes[stop - 2] == b'=' {
                encoded_lines.push(line[start..stop - 1].to_string());
                start = stop - 2;
            } else if bytes[stop - 1] == b'=' {
                encoded_lines.push(line[start..stop].to_string());
                start = stop - 1;
            } else {
                encoded_lines.push(format!("{}=", &line[start..stop]));
                start = stop;
            }
        }
        if !line.is_empty() && matches!(line.as_bytes()[line.len() - 1], b' ' | b'\t') {
            let room = start as isize - laststart;
            let last = line.as_bytes()[line.len() - 1];
            if room >= 3 {
                encoded_lines.push(format!("{}{}", &line[start..line.len() - 1], quote_byte(last)));
            } else if room == 2 {
                encoded_lines.push(format!("{}{}{}", &line[start..line.len() - 1], last as char, soft_break));
            } else {
                encoded_lines.push(format!("{}{}{}", &line[start..line.len() - 1], soft_break, quote_byte(last)));
            }
        } else {
            encoded_lines.push(line[start..].to_string());
        }
    }
    if matches!(data.last(), Some(b'\r' | b'\n')) {
        encoded_lines.push(String::new());
    }
    encoded_lines.join("\n")
}

fn quote_byte(byte: u8) -> String {
    format!("={byte:02X}")
}

fn write_headers(out: &mut Vec<u8>, headers: &[(String, String)]) {
    for (name, value) in headers {
        write_folded_header(out, name, value);
    }
}

/// Header values are ASCII encoded words where needed. Values are folded
/// with a direct port of Python's `email._header_value_parser` refolding so
/// header bytes match `email.policy.default`.
fn write_folded_header(out: &mut Vec<u8>, name: &str, value: &str) {
    let address = matches!(
        name.to_ascii_lowercase().as_str(),
        "from" | "to" | "cc" | "bcc" | "reply-to" | "sender"
    );
    let folded = if address {
        fold_address_header(name, value)
    } else if matches!(name.to_ascii_lowercase().as_str(), "content-type" | "content-disposition") {
        fold_mime_header(name, value)
    } else {
        fold_unstructured_header(name, value)
    };
    out.extend_from_slice(folded.as_bytes());
    out.extend_from_slice(b"\n");
}

/// Fold a MIME header at its parameters. Python never encodes or breaks the
/// media type itself; each parameter moves to a continuation line when the
/// current line plus a space cannot hold it.
fn fold_mime_header(name: &str, value: &str) -> String {
    const MAX: usize = 78;
    let parts = split_mime_parts(value);
    let mut lines: Vec<String> = Vec::new();
    let media = parts.first().map(String::as_str).unwrap_or("");
    lines.push(format!("{name}: {media}"));
    for parameter in parts.iter().skip(1) {
        let line = lines.last_mut().unwrap();
        if !line.trim_end().ends_with(';') {
            line.push(';');
        }
        let line_len = line.chars().count();
        let parameter_len = parameter.chars().count();
        if line_len + parameter_len + 1 < MAX {
            line.push(' ');
            line.push_str(parameter);
        } else {
            lines.push(format!(" {parameter}"));
        }
    }
    lines.join("\n")
}

fn split_mime_parts(value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => {
                current.push(ch);
                escaped = true;
            }
            '"' => {
                quoted = !quoted;
                current.push(ch);
            }
            ';' if !quoted => {
                parts.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(ch),
        }
    }
    parts.push(current.trim().to_string());
    parts
}

/// Python's address header folding breaks between mailbox entries first,
/// then inside long entries at whitespace. This mirror is sufficient for
/// the plain mailbox lists PST records carry.
fn fold_address_header(name: &str, value: &str) -> String {
    const MAX: usize = 78;
    let encoded = encode_address_value(value);
    let words = split_addresses(&encoded);
    if name.len() + 2 + encoded.chars().count() <= MAX || words.len() <= 1 {
        return format!("{name}: {encoded}");
    }
    let mut lines: Vec<String> = Vec::new();
    let mut line = format!("{name}: ");
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            if line.chars().count() + 2 + word.chars().count() > MAX
                && line.chars().count() > name.len() + 2
            {
                line.push(',');
                lines.push(line.trim_end().to_string());
                line = " ".to_string();
            } else {
                line.push_str(", ");
            }
        }
        line.push_str(word);
    }
    lines.push(line);
    lines.join("\n")
}

/// Split an address list on commas that are outside quoted strings and angle
/// brackets, matching the break points of Python's address-header folder.
fn split_addresses(value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut angle = false;
    let mut escaped = false;
    for character in value.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => {
                current.push(character);
                escaped = true;
            }
            '"' => {
                quoted = !quoted;
                current.push(character);
            }
            '<' if !quoted => {
                angle = true;
                current.push(character);
            }
            '>' if !quoted => {
                angle = false;
                current.push(character);
            }
            ',' if !quoted && !angle => {
                parts.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(character),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_string());
    }
    parts
}

fn unquote_display_name(phrase: &str) -> String {
    let trimmed = phrase.trim();
    if !trimmed.starts_with('"') || !trimmed.ends_with('"') || trimmed.len() < 2 {
        return trimmed.to_string();
    }
    let mut chars = trimmed.char_indices();
    chars.next();
    let mut escaped = false;
    let mut out = String::with_capacity(trimmed.len() - 2);
    for (idx, ch) in chars {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            if idx == trimmed.len() - 1 {
                return out;
            }
            return trimmed.to_string();
        } else {
            out.push(ch);
        }
    }
    trimmed.to_string()
}

/// Encode non-ASCII display names in an address list the way Python's
/// header registry does, leaving the actual mailbox syntax alone.
fn encode_address_value(value: &str) -> String {
    if value.is_ascii() {
        return value.to_string();
    }
    let mut out = String::new();
    for (index, part) in split_addresses(value).iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        if let Some(open) = part.rfind('<') {
            let (phrase, address) = part.split_at(open);
            let phrase = phrase.trim();
            if !phrase.is_empty() && !phrase.is_ascii() {
                let unquoted = unquote_display_name(phrase);
                if !unquoted.is_empty() {
                    out.push_str(&ew_encode(&unquoted, "utf-8"));
                    out.push(' ');
                }
            } else if !phrase.is_empty() {
                out.push_str(phrase);
                out.push(' ');
            }
            out.push_str(address);
        } else if !part.is_ascii() {
            let unquoted = unquote_display_name(part);
            out.push_str(&ew_encode(&unquoted, "utf-8"));
        } else {
            out.push_str(part);
        }
    }
    out
}

fn fold_unstructured_header(name: &str, value: &str) -> String {
    const MAX: usize = 78;
    let mut lines = vec![format!("{name}: ")];
    let mut last_ew: Option<usize> = None;
    let mut last_charset: Option<&'static str> = None;
    let mut leading_whitespace = String::new();
    let mut want_encoding = false;

    let mut tokens: Vec<(bool, String)> = Vec::new();
    let mut current = String::new();
    let mut current_wsp: Option<bool> = None;
    for ch in value.chars() {
        let wsp = ch == ' ' || ch == '\t';
        if current_wsp == Some(wsp) {
            current.push(ch);
        } else {
            if let Some(flag) = current_wsp {
                tokens.push((flag, std::mem::take(&mut current)));
            }
            current_wsp = Some(wsp);
            current.push(ch);
        }
    }
    if let Some(flag) = current_wsp {
        tokens.push((flag, current));
    }

    let mut index = 0;
    while index < tokens.len() {
        let (is_wsp, token) = &tokens[index];
        index += 1;
        let tstr = token.as_str();
        let ascii = tstr.is_ascii();
        let charset: &'static str = if ascii { "us-ascii" } else { "utf-8" };
        if !want_encoding && !ascii {
            want_encoding = true;
        }
        if want_encoding {
            if let (Some(_), Some(previous)) = (last_ew, last_charset) {
                if charset != previous
                    && (previous == "unknown-8bit"
                        || (previous == "utf-8" && charset != "us-ascii"))
                {
                    last_ew = None;
                }
            }
            last_ew = fold_as_ew(
                tstr,
                &mut lines,
                MAX,
                last_ew,
                charset,
                &leading_whitespace,
            );
            leading_whitespace.clear();
            last_charset = Some(charset);
            want_encoding = false;
            continue;
        }
        let line_len = lines.last().map_or(0, |line| line.chars().count());
        let token_len = tstr.chars().count();
        if line_len + token_len <= MAX {
            lines.last_mut().unwrap().push_str(tstr);
            continue;
        }
        leading_whitespace.clear();
        if token_len < MAX {
            let newline = steal_trailing_wsp(&mut lines);
            if !newline.is_empty() || *is_wsp {
                lines.push(format!("{newline}{tstr}"));
                leading_whitespace = lines
                    .last()
                    .unwrap()
                    .chars()
                    .take_while(|ch| *ch == ' ' || *ch == '\t')
                    .collect();
                last_ew = None;
                continue;
            }
        }
        // The token is a terminal that may be encoded; wrap it as an
        // encoded word even though it is ASCII so the line can be folded.
        want_encoding = true;
        index -= 1;
    }
    lines.join("\n")
}

/// Port of `email._header_value_parser._fold_as_ew`.
fn fold_as_ew(
    to_encode: &str,
    lines: &mut Vec<String>,
    maxlen: usize,
    last_ew: Option<usize>,
    charset: &str,
    leading_whitespace: &str,
) -> Option<usize> {
    let mut to_encode = to_encode.to_string();
    let mut leading_whitespace = leading_whitespace.to_string();
    let mut new_last_ew;
    if let Some(position) = last_ew {
        let existing = lines.last().unwrap()[position..].to_string();
        to_encode = decode_unstructured(&format!("{existing}{to_encode}"));
        lines.last_mut().unwrap().truncate(position);
        new_last_ew = position;
    } else {
        if to_encode.starts_with([' ', '\t']) {
            let leading = to_encode.remove(0);
            if lines.last().unwrap().chars().count() == maxlen {
                let stolen = steal_trailing_wsp(lines);
                lines.push(stolen);
            }
            lines.last_mut().unwrap().push(leading);
        }
        new_last_ew = lines.last().unwrap().len();
    }

    let mut trailing_wsp = String::new();
    if to_encode.ends_with([' ', '\t']) {
        trailing_wsp.push(to_encode.pop().unwrap());
    }

    let encode_as = if charset == "us-ascii" { "utf-8" } else { charset };
    let chrome_len = encode_as.chars().count() + 7;

    while !to_encode.is_empty() {
        let remaining_space = maxlen.saturating_sub(lines.last().unwrap().chars().count());
        let text_space = remaining_space as isize
            - chrome_len as isize
            - leading_whitespace.chars().count() as isize;
        let is_blank_continuation = lines.len() > 1 && lines.last().unwrap().trim().is_empty();
        if text_space <= 0 {
            if !is_blank_continuation {
                lines.push(" ".to_string());
                new_last_ew = lines.last().unwrap().len();
                continue;
            }
            if !leading_whitespace.is_empty() {
                let encoded_word = ew_encode(&leading_whitespace, encode_as);
                lines.last_mut().unwrap().push_str(&encoded_word);
                leading_whitespace.clear();
            }
            if let Some(ch) = to_encode.chars().next() {
                let mut word = String::new();
                word.push(ch);
                let encoded_word = ew_encode(&word, encode_as);
                lines.last_mut().unwrap().push_str(&encoded_word);
                to_encode.drain(..word.len());
            }
            if !to_encode.is_empty() {
                lines.push(" ".to_string());
                new_last_ew = lines.last().unwrap().len();
            }
            continue;
        }
        if lines.len() > 1 && lines.last().unwrap().chars().count() == 1 && !leading_whitespace.is_empty()
        {
            let encoded_word = ew_encode(&leading_whitespace, encode_as);
            lines.last_mut().unwrap().push_str(&encoded_word);
            leading_whitespace.clear();
        }
        let avail_space = maxlen.saturating_sub(lines.last().unwrap().chars().count());
        let take = (text_space as usize).min(to_encode.chars().count());
        let mut word: String = to_encode.chars().take(take).collect();
        let mut encoded_word = ew_encode(&word, encode_as);
        while encoded_word.chars().count() > avail_space && !word.is_empty() {
            word.pop();
            if word.is_empty() {
                break;
            }
            encoded_word = ew_encode(&word, encode_as);
        }
        if word.is_empty() {
            if !lines.last().unwrap().trim().is_empty() {
                lines.push(" ".to_string());
                new_last_ew = lines.last().unwrap().len();
                continue;
            }
            if let Some(ch) = to_encode.chars().next() {
                word.push(ch);
                encoded_word = ew_encode(&word, encode_as);
            }
        }
        lines.last_mut().unwrap().push_str(&encoded_word);
        let consumed = word.len();
        to_encode.drain(..consumed);
        leading_whitespace.clear();
        if !to_encode.is_empty() {
            lines.push(" ".to_string());
            new_last_ew = lines.last().unwrap().len();
        }
    }
    lines.last_mut().unwrap().push_str(&trailing_wsp);
    Some(new_last_ew)
}

fn steal_trailing_wsp(lines: &mut [String]) -> String {
    if let Some(line) = lines.last_mut() {
        if line.ends_with([' ', '\t']) {
            return line.pop().map(String::from).unwrap_or_default();
        }
    }
    String::new()
}

/// Decode the encoded words this module emits when combining adjacent
/// encoded segments, leaving other text untouched.
fn decode_unstructured(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("=?") {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let Some(end) = encoded_word_end(tail) else {
            out.push_str(tail);
            return out;
        };
        let encoded = &tail[..end + 2];
        let decoded = decode_encoded_word(encoded);
        out.push_str(decoded.as_deref().unwrap_or(encoded));
        rest = &tail[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Locate the closing `?=` of an encoded word. A q-encoded payload often
/// starts with `=XX`, which makes the introducer `?q?=XX` look like a
/// terminator; Python's parser re-joins those candidates.
fn encoded_word_end(value: &str) -> Option<usize> {
    let mut search_from = 0;
    loop {
        let relative = value[search_from..].find("?=")?;
        let end = search_from + relative;
        let head = &value[2..end];
        let remainder = &value[end + 2..];
        let bytes = remainder.as_bytes();
        if bytes.len() >= 2
            && bytes[0].is_ascii_hexdigit()
            && bytes[1].is_ascii_hexdigit()
            && head.matches('?').count() < 2
        {
            search_from = end + 2;
            continue;
        }
        return Some(end);
    }
}

fn decode_encoded_word(value: &str) -> Option<String> {
    let inner = value.strip_prefix("=?")?.strip_suffix("?=")?;
    let mut pieces = inner.splitn(3, '?');
    let charset = pieces.next()?;
    let encoding = pieces.next()?;
    let payload = pieces.next()?;
    let bytes = match encoding.to_ascii_lowercase().as_str() {
        "q" => {
            let mut bytes = Vec::new();
            let mut chars = payload.bytes().peekable();
            while let Some(byte) = chars.next() {
                match byte {
                    b'_' => bytes.push(b' '),
                    b'=' => {
                        let high = chars.next()?;
                        let low = chars.next()?;
                        bytes.push(hex_value(high)? * 16 + hex_value(low)?);
                    }
                    other => bytes.push(other),
                }
            }
            bytes
        }
        "b" => base64_decode(payload)?,
        _ => return None,
    };
    if !charset.eq_ignore_ascii_case("utf-8") && !charset.eq_ignore_ascii_case("us-ascii") {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn base64_decode(value: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in value.bytes() {
        let digit = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        buffer = (buffer << 6) | digit as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(bytes)
}

/// Port of `email._encoded_words.encode`: pick the shorter of q/b, with a
/// five character bias toward q, and add the RFC 2047 chrome.
fn ew_encode(value: &str, charset: &str) -> String {
    let bytes = value.as_bytes();
    let qlen: usize = bytes.iter().map(|byte| if q_safe(*byte) || *byte == b' ' { 1 } else { 3 }).sum();
    let blen = 4 * bytes.len().div_ceil(3);
    let encoding = if (qlen as isize - blen as isize) < 5 { 'q' } else { 'b' };
    let payload = if encoding == 'q' {
        q_encode(value)
    } else {
        base64_flat(bytes)
    };
    format!("=?{charset}?{encoding}?{payload}?=")
}

fn q_safe(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'!' | b'*' | b'+' | b'/')
}

fn q_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        match byte {
            b' ' => encoded.push('_'),
            _ if q_safe(*byte) => encoded.push(*byte as char),
            _ => encoded.push_str(&format!("={byte:02X}")),
        }
    }
    encoded
}

fn base64_flat(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        let triple = ((first as u32) << 16) | ((second as u32) << 8) | third as u32;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn normalize_newlines(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                out.push('\n');
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            '\n' => out.push('\n'),
            other => out.push(other),
        }
    }
    out
}

fn format_content_id(content_id: &str) -> String {
    let cleaned = clean_header(content_id);
    let stripped = cleaned.trim_matches(|ch| ch == '<' || ch == '>');
    format!("<{stripped}>")
}

fn mime_disposition(disposition: &str, filename: &str) -> String {
    if filename.is_ascii() {
        format!("{disposition}; filename=\"{filename}\"")
    } else {
        format!("{disposition}; filename*=utf-8''{}", percent_quote(filename))
    }
}

fn fresh_boundary(blobs: &[&[u8]], seed: &mut u64) -> String {
    loop {
        *seed = seed.wrapping_add(1);
        let boundary = format!("===============pst{seed:016x}==");
        if blobs.iter().all(|blob| !contains_bytes(blob, boundary.as_bytes())) {
            return boundary;
        }
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|window| window == needle)
}

fn write_base64(out: &mut Vec<u8>, data: &[u8]) {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut column = 0usize;
    let mut index = 0usize;
    while index < data.len() {
        let first = data[index];
        let second = if index + 1 < data.len() { data[index + 1] } else { 0 };
        let third = if index + 2 < data.len() { data[index + 2] } else { 0 };
        let triple = ((first as u32) << 16) | ((second as u32) << 8) | third as u32;
        let chars = [
            TABLE[((triple >> 18) & 0x3f) as usize],
            TABLE[((triple >> 12) & 0x3f) as usize],
            if index + 1 < data.len() { TABLE[((triple >> 6) & 0x3f) as usize] } else { b'=' },
            if index + 2 < data.len() { TABLE[(triple & 0x3f) as usize] } else { b'=' },
        ];
        for ch in chars {
            out.push(ch);
            column += 1;
            if column == 76 {
                out.extend_from_slice(b"\n");
                column = 0;
            }
        }
        index += 3;
    }
    if column != 0 {
        out.extend_from_slice(b"\n");
    }
}

fn csv_field(value: &str) -> String {
    let protected = match value.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r') => format!("'{value}"),
        _ => value.to_string(),
    };
    if protected.chars().any(|ch| matches!(ch, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", protected.replace('"', "\"\""))
    } else {
        protected
    }
}

fn write_csv_row(out: &mut String, fields: &[String]) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&csv_field(field));
    }
    out.push_str("\r\n");
}

fn structured_text(value: &str) -> String {
    clean_header(value)
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
}

fn fold_line(line: &str) -> String {
    if line.len() <= 75 {
        return line.to_string();
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    for ch in line.chars() {
        if !current.is_empty() && current.len() + ch.len_utf8() > 75 {
            chunks.push(std::mem::take(&mut current));
            current.push(' ');
            current.push(ch);
        } else {
            current.push(ch);
        }
    }
    chunks.push(current);
    chunks.join("\r\n")
}

fn ics_datetime(value: DateTime<Utc>, all_day: bool) -> String {
    if all_day {
        value.format("%Y%m%d").to_string()
    } else {
        value.format("%Y%m%dT%H%M%SZ").to_string()
    }
}

fn event_uid(record: &MessageRecord) -> String {
    let raw = if record.internet_message_id.is_empty() {
        record.id.as_str()
    } else {
        record.internet_message_id.as_str()
    };
    let stripped = raw.trim_matches(|ch| ch == '<' || ch == '>');
    if stripped.is_empty() { record.id.clone() } else { stripped.to_string() }
}

fn ics_person(value: &str) -> String {
    if let Some(address) = extract_address(value) {
        if address.contains('@') {
            return format!("mailto:{address}");
        }
    }
    let trimmed = value.trim();
    if trimmed.contains('@') && !trimmed.contains(' ') {
        let stripped = trimmed.trim_matches(|ch| ch == '<' || ch == '>');
        let stripped = stripped.strip_prefix("mailto:").unwrap_or(stripped);
        return format!("mailto:{stripped}");
    }
    String::new()
}

fn extract_address(value: &str) -> Option<String> {
    if !check_parenthesis(value) {
        return None;
    }
    let mut addrs = AddrlistParser::new(value).getaddrlist();
    for entry in &mut addrs {
        if entry.1.contains('[') {
            *entry = (String::new(), String::new());
        }
    }
    if addrs.len() != 1 {
        return None;
    }
    let address = &addrs[0].1;
    if address.is_empty() {
        None
    } else {
        Some(address.clone())
    }
}

fn strip_quoted_realnames(addr: &str) -> String {
    if !addr.contains('"') {
        return addr.to_string();
    }
    let chars: Vec<char> = addr.chars().collect();
    let mut start = 0usize;
    let mut open_pos: Option<usize> = None;
    let mut result = String::new();
    let mut escape = false;
    for (pos, &ch) in chars.iter().enumerate() {
        if escape {
            escape = false;
        } else if ch == '\\' {
            escape = true;
        } else if ch == '"' {
            match open_pos {
                None => open_pos = Some(pos),
                Some(op) => {
                    if start != op {
                        result.extend(&chars[start..op]);
                    }
                    start = pos + 1;
                    open_pos = None;
                }
            }
        }
    }
    if start < chars.len() {
        result.extend(&chars[start..]);
    }
    result
}

fn check_parenthesis(addr: &str) -> bool {
    let stripped = strip_quoted_realnames(addr);
    let mut opens = 0isize;
    let mut escape = false;
    for ch in stripped.chars() {
        if escape {
            escape = false;
        } else if ch == '\\' {
            escape = true;
        } else if ch == '(' {
            opens += 1;
        } else if ch == ')' {
            opens -= 1;
            if opens < 0 {
                return false;
            }
        }
    }
    opens == 0
}

struct AddrlistParser {
    chars: Vec<char>,
    pos: usize,
    commentlist: Vec<String>,
}

impl AddrlistParser {
    const SPECIALS: &'static str = "()<>@,:;.\\\"[]";
    const ATOMENDS: &'static str = "()<>@,:;.\\\"[] \t\r\n";
    const PHRASEENDS: &'static str = "()<>@,:;\\\"[] \t\r\n";

    fn new(field: &str) -> Self {
        Self {
            chars: field.chars().collect(),
            pos: 0,
            commentlist: Vec::new(),
        }
    }

    fn gotonext(&mut self) -> String {
        let mut ws = String::new();
        while self.pos < self.chars.len() {
            let ch = self.chars[self.pos];
            if matches!(ch, ' ' | '\t' | '\r' | '\n') {
                if !matches!(ch, '\r' | '\n') {
                    ws.push(ch);
                }
                self.pos += 1;
            } else if ch == '(' {
                let comment = self.getcomment();
                self.commentlist.push(comment);
            } else {
                break;
            }
        }
        ws
    }

    fn getaddrlist(&mut self) -> Vec<(String, String)> {
        let mut result = Vec::new();
        while self.pos < self.chars.len() {
            let ad = self.getaddress();
            if ad.is_empty() {
                result.push((String::new(), String::new()));
            } else {
                result.extend(ad);
            }
        }
        result
    }

    fn getaddress(&mut self) -> Vec<(String, String)> {
        self.commentlist.clear();
        self.gotonext();

        let oldpos = self.pos;
        let oldcl = self.commentlist.clone();
        let plist = self.getphraselist();

        self.gotonext();
        let mut returnlist = Vec::new();

        if self.pos >= self.chars.len() {
            if let Some(first) = plist.first() {
                returnlist.push((self.commentlist.join(" "), first.clone()));
            }
        } else if matches!(self.chars[self.pos], '.' | '@') {
            self.pos = oldpos;
            self.commentlist = oldcl;
            let addrspec = self.getaddrspec();
            returnlist.push((self.commentlist.join(" "), addrspec));
        } else if self.chars[self.pos] == ':' {
            self.pos += 1;
            while self.pos < self.chars.len() {
                self.gotonext();
                if self.pos < self.chars.len() && self.chars[self.pos] == ';' {
                    self.pos += 1;
                    break;
                }
                returnlist.extend(self.getaddress());
            }
        } else if self.chars[self.pos] == '<' {
            let routeaddr = self.getrouteaddr();
            let name = if self.commentlist.is_empty() {
                plist.join(" ")
            } else {
                format!("{} ({})", plist.join(" "), self.commentlist.join(" "))
            };
            returnlist.push((name, routeaddr));
        } else if let Some(first) = plist.first() {
            returnlist.push((self.commentlist.join(" "), first.clone()));
        } else if Self::SPECIALS.contains(self.chars[self.pos]) {
            self.pos += 1;
        }

        self.gotonext();
        if self.pos < self.chars.len() && self.chars[self.pos] == ',' {
            self.pos += 1;
        }
        returnlist
    }

    fn getrouteaddr(&mut self) -> String {
        if self.pos >= self.chars.len() || self.chars[self.pos] != '<' {
            return String::new();
        }
        let mut expectroute = false;
        self.pos += 1;
        self.gotonext();
        let mut adlist = String::new();
        while self.pos < self.chars.len() {
            let ch = self.chars[self.pos];
            if expectroute {
                self.getdomain();
                expectroute = false;
            } else if ch == '>' {
                self.pos += 1;
                break;
            } else if ch == '@' {
                self.pos += 1;
                expectroute = true;
            } else if ch == ':' {
                self.pos += 1;
            } else {
                adlist = self.getaddrspec();
                self.pos += 1;
                break;
            }
            self.gotonext();
        }
        adlist
    }

    fn getaddrspec(&mut self) -> String {
        let mut aslist: Vec<String> = Vec::new();
        self.gotonext();
        while self.pos < self.chars.len() {
            let mut preserve_ws = true;
            let ch = self.chars[self.pos];
            if ch == '.' {
                if let Some(last) = aslist.last() {
                    if last.trim().is_empty() {
                        aslist.pop();
                    }
                }
                aslist.push(".".to_string());
                self.pos += 1;
                preserve_ws = false;
            } else if ch == '"' {
                let q = self.getquote();
                aslist.push(format!("\"{}\"", q.replace('\\', "\\\\").replace('"', "\\\"")));
            } else if Self::ATOMENDS.contains(ch) {
                if let Some(last) = aslist.last() {
                    if last.trim().is_empty() {
                        aslist.pop();
                    }
                }
                break;
            } else {
                aslist.push(self.getatom(Self::ATOMENDS));
            }
            let ws = self.gotonext();
            if preserve_ws && !ws.is_empty() {
                aslist.push(ws);
            }
        }
        if self.pos >= self.chars.len() || self.chars[self.pos] != '@' {
            return aslist.concat();
        }
        aslist.push("@".to_string());
        self.pos += 1;
        self.gotonext();
        let domain = self.getdomain();
        if domain.is_empty() {
            return String::new();
        }
        format!("{}{}", aslist.concat(), domain)
    }

    fn getdomain(&mut self) -> String {
        let mut sdlist = Vec::new();
        while self.pos < self.chars.len() {
            let ch = self.chars[self.pos];
            if ch == ' ' || ch == '\t' {
                self.pos += 1;
            } else if ch == '(' {
                let comment = self.getcomment();
                self.commentlist.push(comment);
            } else if ch == '[' {
                sdlist.push(self.getdomainliteral());
            } else if ch == '.' {
                self.pos += 1;
                sdlist.push(".".to_string());
            } else if ch == '@' {
                return String::new();
            } else if Self::ATOMENDS.contains(ch) {
                break;
            } else {
                sdlist.push(self.getatom(Self::ATOMENDS));
            }
        }
        sdlist.concat()
    }

    fn getdelimited(&mut self, beginchar: char, endchars: &str, allowcomments: bool) -> String {
        if self.pos >= self.chars.len() || self.chars[self.pos] != beginchar {
            return String::new();
        }
        let mut out = String::new();
        let mut quote = false;
        self.pos += 1;
        while self.pos < self.chars.len() {
            let ch = self.chars[self.pos];
            if quote {
                out.push(ch);
                quote = false;
            } else if endchars.contains(ch) {
                self.pos += 1;
                break;
            } else if allowcomments && ch == '(' {
                out.push_str(&self.getcomment());
                continue;
            } else if ch == '\\' {
                quote = true;
            } else {
                out.push(ch);
            }
            self.pos += 1;
        }
        out
    }

    fn getquote(&mut self) -> String {
        self.getdelimited('"', "\"\r", false)
    }

    fn getcomment(&mut self) -> String {
        self.getdelimited('(', ")\r", true)
    }

    fn getdomainliteral(&mut self) -> String {
        format!("[{}]", self.getdelimited('[', "]\r", false))
    }

    fn getatom(&mut self, atomends: &str) -> String {
        let mut out = String::new();
        while self.pos < self.chars.len() {
            let ch = self.chars[self.pos];
            if atomends.contains(ch) {
                break;
            }
            out.push(ch);
            self.pos += 1;
        }
        out
    }

    fn getphraselist(&mut self) -> Vec<String> {
        let mut plist = Vec::new();
        while self.pos < self.chars.len() {
            let ch = self.chars[self.pos];
            if matches!(ch, ' ' | '\t' | '\r' | '\n') {
                self.pos += 1;
            } else if ch == '"' {
                plist.push(self.getquote());
            } else if ch == '(' {
                let comment = self.getcomment();
                self.commentlist.push(comment);
            } else if Self::PHRASEENDS.contains(ch) {
                break;
            } else {
                plist.push(self.getatom(Self::PHRASEENDS));
            }
        }
        plist
    }
}

fn recurrence_rule(record: &MessageRecord) -> Option<String> {
    let rule = record.recurrence.as_ref().filter(|value| value.is_object())?;
    let interval = rule_interval(rule);
    let mut parts = match rule.get("kind").and_then(Value::as_str)? {
        "daily" => vec!["FREQ=DAILY".to_string(), format!("INTERVAL={interval}")],
        "weekdays" => vec![
            "FREQ=WEEKLY".to_string(),
            "BYDAY=MO,TU,WE,TH,FR".to_string(),
            format!("INTERVAL={interval}"),
        ],
        "weekly" => {
            let days = rule_weekdays(rule);
            if days.is_empty() {
                return None;
            }
            let names = days.iter().map(|index| WEEKDAYS[*index]).collect::<Vec<_>>().join(",");
            vec![
                "FREQ=WEEKLY".to_string(),
                format!("BYDAY={names}"),
                format!("INTERVAL={interval}"),
            ]
        }
        "yearly" => {
            let month = rule_component(rule, "month")?;
            let day = rule_component(rule, "day")?;
            vec![
                "FREQ=YEARLY".to_string(),
                format!("BYMONTH={month}"),
                format!("BYMONTHDAY={day}"),
                format!("INTERVAL={interval}"),
            ]
        }
        _ => return None,
    };
    if let Some(until) = rule_until(rule) {
        let suffix = if record.is_all_day { "" } else { "T235959Z" };
        parts.push(format!("UNTIL={until}{suffix}"));
    }
    Some(parts.join(";"))
}

fn rule_interval(rule: &Value) -> i64 {
    match rule.get("interval") {
        Some(value) if json_truthy(value) => json_int(value).unwrap_or(1).max(1),
        _ => 1,
    }
}

fn rule_component(rule: &Value, key: &str) -> Option<String> {
    let value = rule.get(key)?;
    if !json_truthy(value) {
        return None;
    }
    match value {
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) => Some(text.clone()),
        Value::Bool(true) => Some("True".to_string()),
        _ => None,
    }
}

fn rule_weekdays(rule: &Value) -> Vec<usize> {
    let Some(Value::Array(items)) = rule.get("weekdays") else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let index = json_int(item)?;
            usize::try_from(index).ok().filter(|index| *index < 7)
        })
        .collect()
}

fn rule_until(rule: &Value) -> Option<String> {
    match rule.get("until")? {
        Value::String(text) if !text.is_empty() => Some(text.replace('-', "")),
        _ => None,
    }
}

fn json_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().map(|float| float != 0.0).unwrap_or(true),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

fn json_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64().or_else(|| {
            number
                .as_u64()
                .and_then(|wide| i64::try_from(wide).ok())
                .or_else(|| number.as_f64().map(|float| float.trunc() as i64))
        }),
        Value::String(text) => {
            let text = text.trim();
            text.parse::<i64>()
                .ok()
                .or_else(|| text.parse::<f64>().ok().map(|float| float.trunc() as i64))
        }
        Value::Bool(true) => Some(1),
        Value::Bool(false) => Some(0),
        _ => None,
    }
}

fn push_vcard(card: &mut Vec<String>, value: &str, prefix: &str) {
    if !value.is_empty() {
        card.push(format!("{prefix}{}", structured_text(value)));
    }
}

fn zip_entry_name(record: &MessageRecord, used: &mut HashSet<String>) -> String {
    let base = safe_filename(&record.subject, &record.id);
    let folders = record
        .folder_path
        .split('/')
        .filter(|part| !part.trim().is_empty())
        .map(|part| safe_filename(part, "folder"))
        .collect::<Vec<_>>()
        .join("/");
    let name = if folders.is_empty() {
        format!("{base}.eml")
    } else {
        format!("{folders}/{base}.eml")
    };
    unique_name(&name, used)
}

fn unique_name(name: &str, used: &mut HashSet<String>) -> String {
    let (stem, extension, has_dot) = match name.rfind('.') {
        Some(index) => (&name[..index], &name[index + 1..], true),
        None => ("", name, false),
    };
    let mut candidate = name.to_string();
    let mut counter = 2u32;
    while used.contains(&casefold(&candidate)) {
        candidate = if has_dot {
            format!("{stem}-{counter}.{extension}")
        } else {
            format!("{name}-{counter}")
        };
        counter += 1;
    }
    used.insert(casefold(&candidate));
    candidate
}

fn casefold(value: &str) -> String {
    let mut folded = String::new();
    for ch in value.chars() {
        if ch == 'ß' {
            folded.push_str("ss");
            continue;
        }
        for lower in ch.to_lowercase() {
            match lower {
                'ς' => folded.push('σ'),
                'ß' => folded.push_str("ss"),
                other => folded.push(other),
            }
        }
    }
    folded
}

fn escape_mbox_from(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut line_start = true;
    let mut index = 0;
    while index < data.len() {
        if line_start && data[index..].starts_with(b"From ") {
            out.push(b'>');
        }
        let byte = data[index];
        out.push(byte);
        line_start = byte == b'\n';
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::collections::BTreeMap;
    use std::io::Read;

    fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, minute, second).single().unwrap()
    }

    fn sample() -> MessageRecord {
        MessageRecord {
            id: "m1".to_string(),
            folder_id: "f1".to_string(),
            folder_path: "Inbox".to_string(),
            index: 0,
            node: 0,
            subject: "Quarterly report".to_string(),
            sender_name: "Alice".to_string(),
            sender_email: "alice@example.com".to_string(),
            to: vec!["Bob <bob@example.com>".to_string()],
            cc: Vec::new(),
            sent_at: Some(utc(2026, 5, 5, 10, 0, 0)),
            received_at: None,
            is_read: true,
            importance: "normal".to_string(),
            kind: "mail".to_string(),
            message_class: "IPM.Note".to_string(),
            size: 10,
            has_attachments: false,
            attachment_names: Vec::new(),
            attachments: Vec::new(),
            attachments_bytes: BTreeMap::new(),
            conversation_key: String::new(),
            conversation_topic: String::new(),
            snippet: "Hello".to_string(),
            search_text: String::new(),
            body_html: String::new(),
            body_text: String::new(),
            quoted_text: String::new(),
            body_kind: "text".to_string(),
            internet_message_id: "m1@example.com".to_string(),
            start_at: None,
            end_at: None,
            location: String::new(),
            organizer: String::new(),
            is_recurring: false,
            is_all_day: false,
            flag_status: String::new(),
            contact_name: String::new(),
            contact_email: String::new(),
            contact_phone: String::new(),
            contact_mobile: String::new(),
            contact_company: String::new(),
            contact_title: String::new(),
            contact_department: String::new(),
            contact_office: String::new(),
            contact_manager: String::new(),
            task_status: String::new(),
            task_percent: None,
            task_owner: String::new(),
            is_complete: false,
            completed_at: None,
            references: Vec::new(),
            recurrence: None,
        }
    }

    fn assert_lf(raw: &[u8]) {
        assert!(!raw.contains(&b'\r'));
        for (index, byte) in raw.iter().enumerate() {
            if *byte == b'\n' {
                assert!(index < raw.len());
            }
        }
    }

    #[test]
    fn safe_filename_strips_reserved_characters_and_limits_length() {
        assert_eq!(safe_filename("a/b\\c:d*e?f\"g<h>i|j", "fallback"), "abcdefghij");
        assert_eq!(safe_filename("   ", "fallback"), "fallback");
        assert_eq!(safe_filename("...", "fallback"), "fallback");
        assert_eq!(safe_filename(".hidden", "fallback"), "hidden");
        assert_eq!(safe_filename("foo\nbar", "fallback"), "foobar");
        assert_eq!(safe_filename("a\tb  c", "fallback"), "a b c");
        assert_eq!(safe_filename("café.txt", "fallback"), "café.txt");
        assert_eq!(safe_filename(&"x".repeat(300), "fallback").chars().count(), 120);
    }

    #[test]
    fn content_disposition_percent_encodes_unicode_names() {
        let header = content_disposition("attachment", "Q4 Résumé");
        assert!(header.contains("filename*=UTF-8''Q4%20R%C3%A9sum%C3%A9"));
        assert!(header.contains("filename=\"Q4 Rsum\""));
        assert!(!header.contains('\n') && !header.contains('\r'));

        let dashed = content_disposition("attachment", "BOTP \u{2013} Goal.xlsx");
        assert!(dashed.contains("filename*=UTF-8''BOTP%20%E2%80%93%20Goal.xlsx"));
        assert!(dashed.contains("filename=\"BOTP  Goal.xlsx\""));

        let hostile = content_disposition("inline", "evil\"\r\nX-Test 1");
        assert_eq!(
            hostile,
            "inline; filename=\"evilX-Test 1\"; filename*=UTF-8''evilX-Test%201"
        );
        assert_eq!(media_type("IMAGE/PNG; name=x.png"), "image/png");
        assert_eq!(media_type("text/plain\r\nX: y"), "application/octet-stream");
    }

    #[test]
    fn csv_prefixes_formula_cells_and_uses_the_batch_columns() {
        let mut record = sample();
        record.subject = "=1+1".to_string();
        record.sender_name = "+cmd".to_string();
        record.folder_path = "@folder".to_string();
        record.size = -5;
        record.attachment_names = vec!["n,1".to_string(), "n2".to_string()];
        let csv = build_csv(&[record]);
        assert_eq!(&csv[..3], b"\xef\xbb\xbf");
        let text = String::from_utf8(csv[3..].to_vec()).unwrap();
        assert!(text.starts_with(
            "id,folder,subject,from_name,from_email,to,cc,sent_at,received_at,kind,size_bytes,attachments,message_id\r\n"
        ));
        assert!(text.contains(",'@folder,'=1+1,'+cmd,"));
        assert!(text.contains(",'-5,"));
        assert!(text.contains("\"n,1; n2\""));
        assert!(text.contains("2026-05-05T10:00:00+00:00"));
    }

    #[test]
    fn ics_weekly_rule_uses_weekday_index_and_until() {
        let mut record = sample();
        record.subject = "Standup".to_string();
        record.start_at = Some(utc(2026, 1, 5, 9, 0, 0));
        record.end_at = Some(utc(2026, 1, 5, 9, 30, 0));
        record.location = "Room 1".to_string();
        record.organizer = "Alice <alice@example.com>".to_string();
        record.snippet = "Hello, world; it's a test \\ path".to_string();
        record.recurrence = Some(serde_json::json!({
            "kind": "weekly",
            "interval": 2,
            "weekdays": [1],
            "month": null,
            "day": null,
            "effective": null,
            "until": "2026-03-30",
            "text": "every 2 weeks on Monday"
        }));
        let ics = build_ics(&[record]);
        assert!(ics.contains("BEGIN:VCALENDAR\r\n"));
        assert!(ics.contains("PRODID:-//PST Viewer//EN"));
        assert!(ics.contains("METHOD:PUBLISH"));
        assert!(ics.contains("DTSTART:20260105T090000Z"));
        assert!(ics.contains("DTEND:20260105T093000Z"));
        assert!(ics.contains("RRULE:FREQ=WEEKLY;BYDAY=MO;INTERVAL=2;UNTIL=20260330T235959Z"));
        assert!(ics.contains("ORGANIZER:mailto:alice@example.com"));
        assert!(ics.contains("ATTENDEE;ROLE=REQ-PARTICIPANT:mailto:bob@example.com"));
        assert!(ics.contains("DESCRIPTION:Hello\\, world\\; it's a test \\\\ path"));
        assert!(ics.ends_with("END:VCALENDAR\r\n"));
    }

    #[test]
    fn ics_all_day_dates_default_end_and_skip_undated_records() {
        let mut holiday = sample();
        holiday.subject = "Holiday".to_string();
        holiday.start_at = Some(utc(2026, 11, 26, 0, 0, 0));
        holiday.end_at = None;
        holiday.sent_at = None;
        holiday.received_at = None;
        holiday.is_all_day = true;
        holiday.snippet.clear();
        holiday.to.clear();
        holiday.recurrence = Some(serde_json::json!({
            "kind": "daily",
            "interval": 1,
            "until": "2026-12-01"
        }));
        let mut undated = sample();
        undated.start_at = None;
        undated.sent_at = None;
        undated.received_at = None;
        let ics = build_ics(&[holiday, undated]);
        assert_eq!(ics.matches("BEGIN:VEVENT").count(), 1);
        assert!(ics.contains("DTSTART;VALUE=DATE:20261126"));
        assert!(ics.contains("DTEND;VALUE=DATE:20261127"));
        assert!(ics.contains("RRULE:FREQ=DAILY;INTERVAL=1;UNTIL=20261201"));
        assert!(!ics.contains("T235959Z"));

        let mut timed = sample();
        timed.start_at = Some(utc(2026, 1, 5, 9, 0, 0));
        timed.end_at = None;
        timed.sent_at = None;
        timed.received_at = None;
        timed.snippet.clear();
        timed.to.clear();
        let timed_ics = build_ics(&[timed]);
        assert!(timed_ics.contains("DTEND:20260105T100000Z"));
    }

    #[test]
    fn ics_folds_long_lines_at_75_octets() {
        let mut record = sample();
        record.subject = "S".repeat(100);
        record.start_at = Some(utc(2026, 1, 5, 9, 0, 0));
        record.snippet.clear();
        record.to.clear();
        let ics = build_ics(&[record]);
        let lines: Vec<&str> = ics.split("\r\n").collect();
        let index = lines.iter().position(|line| line.starts_with("SUMMARY:")).unwrap();
        assert_eq!(lines[index].len(), 75);
        assert!(lines[index + 1].starts_with(' '));
    }

    #[test]
    fn vcf_emits_one_card_per_record() {
        let mut alice = sample();
        alice.contact_name = "Alice Smith".to_string();
        alice.contact_email = "alice@example.com".to_string();
        alice.contact_phone = "+1 555 0100".to_string();
        alice.contact_company = "Example Corp".to_string();
        alice.contact_title = "Engineer".to_string();
        alice.contact_department = "Platform".to_string();
        alice.contact_office = "Building 1".to_string();
        alice.contact_manager = "Bob".to_string();
        let mut unknown = sample();
        unknown.id = "z".to_string();
        unknown.contact_name.clear();
        unknown.subject.clear();
        let records = [alice, unknown];
        let vcf = build_vcf(&records);
        assert_eq!(vcf.matches("BEGIN:VCARD").count(), records.len());
        assert!(vcf.contains("VERSION:3.0"));
        assert!(vcf.contains("FN:Alice Smith"));
        assert!(vcf.contains("N:Smith;Alice;;;"));
        assert!(vcf.contains("EMAIL;TYPE=INTERNET:alice@example.com"));
        assert!(vcf.contains("TEL;TYPE=WORK,VOICE:+1 555 0100"));
        assert!(vcf.contains("ORG:Example Corp"));
        assert!(vcf.contains("TITLE:Engineer"));
        assert!(vcf.contains("X-DEPARTMENT:Platform"));
        assert!(vcf.contains("X-OFFICE:Building 1"));
        assert!(vcf.contains("X-MANAGER:Bob"));
        assert!(vcf.contains("FN:Unknown contact"));
        assert!(vcf.ends_with("END:VCARD\r\n"));
        assert_eq!(build_vcf(&[]), "");
    }

    #[test]
    fn eml_inline_cid_is_multipart_related_with_content_id() {
        let record = sample();
        let parts = vec![
            EmlPart {
                name: "logo.png".to_string(),
                mime: "image/png".to_string(),
                data: b"\x89PNG".to_vec(),
                content_id: "<img1@example.com>".to_string(),
            },
            EmlPart {
                name: "report.txt".to_string(),
                mime: "text/plain".to_string(),
                data: b"hello".to_vec(),
                content_id: String::new(),
            },
        ];
        let raw = build_eml(
            &record,
            "Hello inline",
            "<p>Hello <img src=\"cid:img1@example.com\"></p>",
            &parts,
        );
        assert_lf(&raw);
        let text = String::from_utf8(raw).unwrap();
        assert!(text.contains("Subject: Quarterly report\n"));
        assert!(text.contains("From: Alice <alice@example.com>\n"));
        assert!(text.contains("To: Bob <bob@example.com>\n"));
        assert!(text.contains("Date: Tue, 05 May 2026 10:00:00 +0000\n"));
        assert!(text.contains("Message-ID: <m1@example.com>\n"));
        assert!(text.contains("MIME-Version: 1.0\n"));
        let mixed = text.find("multipart/mixed").unwrap();
        let related = text.find("multipart/related").unwrap();
        let alternative = text.find("multipart/alternative").unwrap();
        let content_id = text.find("Content-ID: <img1@example.com>").unwrap();
        let attachment = text.find("filename=\"report.txt\"").unwrap();
        assert!(mixed < alternative && alternative < related && related < content_id && content_id < attachment);
        assert!(text.contains("Content-Disposition: inline; filename=\"logo.png\""));
        assert!(text.contains("Content-Disposition: attachment; filename=\"report.txt\""));
        assert!(text.contains("aGVsbG8="));
        assert!(text.contains("iVBORw=="));
        assert!(!text.contains("<<img1@example.com>>"));
        assert_eq!(text.matches("multipart/related").count(), 1);
    }

    #[test]
    fn eml_without_html_stays_plain_or_mixed() {
        let plain = build_eml(&sample(), "Hello", "", &[]);
        assert_lf(&plain);
        let text = String::from_utf8(plain).unwrap();
        assert!(text.contains("Content-Type: text/plain; charset=\"utf-8\"\n"));
        assert!(!text.contains("multipart/"));

        let html_only = build_eml(&sample(), "Hello", "<p>Hello</p>", &[]);
        let html_text = String::from_utf8(html_only).unwrap();
        assert!(html_text.contains("multipart/alternative"));
        assert!(!html_text.contains("multipart/mixed"));
        assert!(!html_text.contains("multipart/related"));

        let mut dirty = sample();
        dirty.subject = "Hello\r\nBcc: evil@example.com".to_string();
        dirty.internet_message_id = "x\r\ny".to_string();
        let hostile = build_eml(
            &dirty,
            "héllo",
            "",
            &[EmlPart {
                name: "bad\r\nname.txt".to_string(),
                mime: "text/plain\r\nX: y".to_string(),
                data: b"x".to_vec(),
                content_id: String::new(),
            }],
        );
        assert_lf(&hostile);
        let hostile_text = String::from_utf8(hostile).unwrap();
        assert!(hostile_text.contains("Subject: Hello Bcc: evil@example.com\n"));
        assert!(hostile_text.contains("Message-ID: <x y>\n"));
        assert!(hostile_text.contains("Content-Type: application/octet-stream\n"));
        assert!(hostile_text.contains("filename=\"badname.txt\""));
        assert!(hostile_text.contains("héllo"));
        assert!(hostile_text.contains("Content-Transfer-Encoding: 8bit\n"));
        assert!(hostile_text.contains("multipart/mixed"));
    }

    #[test]
    fn eml_zip_uses_folder_paths_and_casefold_suffixes() {
        let mut first = sample();
        first.folder_path = "Inbox/2026".to_string();
        let mut second = sample();
        second.id = "m2".to_string();
        second.subject = "quarterly report".to_string();
        second.folder_path = "Inbox/2026".to_string();
        let mut third = sample();
        third.id = "m3".to_string();
        third.subject = "   ".to_string();
        third.folder_path = " /Weird:Name/ ".to_string();
        let bytes = write_eml_zip(&[first, second, third], |_| b"message".to_vec());
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut names = Vec::new();
        for index in 0..archive.len() {
            names.push(archive.by_index(index).unwrap().name().unwrap().into_owned());
        }
        assert_eq!(
            names,
            vec![
                "Inbox/2026/Quarterly report.eml".to_string(),
                "Inbox/2026/quarterly report-2.eml".to_string(),
                "WeirdName/m3.eml".to_string(),
            ]
        );
        let mut stored = String::new();
        archive.by_name("Inbox/2026/Quarterly report.eml").unwrap().read_to_string(&mut stored).unwrap();
        assert_eq!(stored, "message");
    }

    #[test]
    fn mbox_starts_with_from_and_escapes_body_lines() {
        let mut second = sample();
        second.id = "m2".to_string();
        second.subject = "Second".to_string();
        let raw = write_mbox(&[sample(), second], |record| {
            format!("Subject: {}\r\n\r\nFrom the body\r\n", record.subject).into_bytes()
        });
        assert!(raw.starts_with(b"From "));
        let text = String::from_utf8(raw).unwrap();
        assert!(text.contains(">From the body"));
        assert_eq!(text.matches("\nFrom MAILER-DAEMON ").count(), 1);
        assert!(text.starts_with("From MAILER-DAEMON "));
        assert!(text.contains("\n\nFrom MAILER-DAEMON "));
    }

    #[test]
    fn encode_address_value_unquotes_non_ascii_display_names() {
        assert_eq!(
            encode_address_value("\"Müller, Hans\" <hans@example.com>"),
            "=?utf-8?q?M=C3=BCller=2C_Hans?= <hans@example.com>"
        );
        assert_eq!(
            encode_address_value("\"Alice \\\"Ali\\\" Müller\" <ali@example.com>"),
            "=?utf-8?q?Alice_=22Ali=22_M=C3=BCller?= <ali@example.com>"
        );
        assert_eq!(
            encode_address_value("\"Plain, ASCII\" <ascii@example.com>"),
            "\"Plain, ASCII\" <ascii@example.com>"
        );
        let mut record = sample();
        record.sender_name = "\"Müller, Hans\"".to_string();
        record.sender_email = "hans@example.com".to_string();
        let eml = String::from_utf8(build_eml(&record, "Hello", "", &[])).unwrap();
        assert!(eml.contains("From: =?utf-8?q?M=C3=BCller=2C_Hans?= <hans@example.com>\n"));
    }

    #[test]
    fn fold_as_ew_avoids_blank_continuation_lines_for_short_remaining_space() {
        for remaining in 13..=19 {
            let prefix_len = 78 - remaining;
            let first = format!("Subject: {}", "a".repeat(prefix_len - 9));
            let mut lines = vec![first.clone()];
            assert_eq!(78 - lines[0].chars().count(), remaining);
            fold_as_ew("中文テスト", &mut lines, 78, None, "utf-8", "");
            assert!(
                lines.iter().all(|line| !line.trim().is_empty()),
                "blank continuation line for CJK at remaining={remaining}: {lines:?}"
            );
            assert!(
                !lines[0].contains("=?utf-8?q??="),
                "unexpected empty encoded word at remaining={remaining}: {lines:?}"
            );
            assert_eq!(lines.len(), 2);
            let unfolded = format!("{}{}", lines[0], &lines[1][1..]);
            assert_eq!(decode_unstructured(&unfolded), format!("{first}中文テスト"));

            let mut emoji_lines = vec![first.clone()];
            fold_as_ew("😀🎉", &mut emoji_lines, 78, None, "utf-8", "");
            assert!(
                emoji_lines.iter().all(|line| !line.trim().is_empty()),
                "blank continuation line for emoji at remaining={remaining}: {emoji_lines:?}"
            );
            assert!(
                !emoji_lines[0].contains("=?utf-8?q??="),
                "unexpected empty encoded word for emoji at remaining={remaining}: {emoji_lines:?}"
            );
            assert_eq!(emoji_lines[0], first);
            assert_eq!(emoji_lines.len(), 2);
            assert_eq!(decode_unstructured(emoji_lines[1].trim()), "😀🎉");

            // Also verify end-to-end unstructured header folding when remaining space is 13..=19.
            let subject_text = format!("{} 中文テスト", "a".repeat(prefix_len - 10));
            let folded = fold_unstructured_header("Subject", &subject_text);
            let folded_lines: Vec<&str> = folded.split('\n').collect();
            assert!(folded_lines.iter().all(|line| !line.trim().is_empty()));
            assert!(!folded.contains("=?utf-8?q??="));
        }

        // Even if already on a fresh continuation line with short maxlen, never push another blank line.
        let mut tiny = vec!["Subject: ".to_string(), " ".to_string()];
        fold_as_ew("😀", &mut tiny, 20, None, "utf-8", "");
        assert!(tiny.iter().all(|line| !line.trim().is_empty()), "tiny={tiny:?}");
        assert_eq!(tiny.len(), 2);
    }

    #[test]
    fn build_ics_named_and_extract_address_match_python() {
        let mut record = sample();
        record.start_at = Some(utc(2026, 1, 5, 9, 0, 0));
        record.organizer = "\"Alice, B.\" <alice@example.com>".to_string();
        record.to = vec![
            "bob@example.com (Bob Smith)".to_string(),
            "\"Alice <fake@evil.com>\" <alice@example.com>".to_string(),
            "Alice <alice@example.com>, Bob <bob@example.com>".to_string(),
        ];
        let default_ics = build_ics(&[record.clone()]);
        assert!(default_ics.contains("X-WR-CALNAME:PST Viewer\r\n"));

        let custom_ics = build_ics_named(&[record], "Team, Calendar; Q1\\2");
        assert!(custom_ics.contains("X-WR-CALNAME:Team\\, Calendar\\; Q1\\\\2\r\n"));
        assert!(custom_ics.contains("ORGANIZER:mailto:alice@example.com\r\n"));
        assert!(custom_ics.contains("ATTENDEE;ROLE=REQ-PARTICIPANT:mailto:bob@example.com\r\n"));

        assert_eq!(extract_address("\"Alice <fake@evil.com>\" <alice@example.com>").as_deref(), Some("alice@example.com"));
        assert_eq!(extract_address("Alice <alice@example.com> (comment <x@y>)").as_deref(), Some("alice@example.com"));
        assert_eq!(extract_address("alice@example.com (Alice)").as_deref(), Some("alice@example.com"));
        assert_eq!(extract_address("\"john doe\"@example.com").as_deref(), Some("\"john doe\"@example.com"));
        assert_eq!(extract_address("mailto:alice@example.com").as_deref(), Some("alice@example.com"));
        assert_eq!(extract_address("Alice <alice@example.com>, Bob <bob@example.com>"), None);
        assert_eq!(extract_address("bob@example.com (Bob) <other@example.com>"), None);
        assert_eq!(extract_address("Alice (unclosed <alice@example.com>"), None);
    }
}
