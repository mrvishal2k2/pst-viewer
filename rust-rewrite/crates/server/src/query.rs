//! Filtering, sorting, and paging for messages and conversation threads.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use pst_core::MessageRecord;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct ListQuery {
    pub folder_ids: Option<Vec<String>>,
    pub kinds: Option<HashSet<String>>,
    pub query: String,
    pub unread: Option<bool>,
    pub has_attachments: Option<bool>,
    pub date_from: Option<DateTime<Utc>>,
    pub date_to: Option<DateTime<Utc>>,
    pub sort: String,
    pub offset: usize,
    pub limit: usize,
}

impl Default for ListQuery {
    fn default() -> Self {
        Self {
            folder_ids: None,
            kinds: None,
            query: String::new(),
            unread: None,
            has_attachments: None,
            date_from: None,
            date_to: None,
            sort: "newest".into(),
            offset: 0,
            limit: 200,
        }
    }
}

pub fn parse_date(value: &str, end_of_day: bool) -> Result<DateTime<Utc>, String> {
    let text = value.trim();
    if text.is_empty() {
        return Err("empty date".into());
    }
    let date_only = !text.contains('T') && !text.contains('t') && !text.contains(' ');
    if date_only {
        let date = parse_iso_date(text).ok_or_else(|| format!("Invalid date: {value}"))?;
        let (hour, minute, second, micros) = if end_of_day {
            (23, 59, 59, 999_999)
        } else {
            (0, 0, 0, 0)
        };
        let naive = date
            .and_hms_micro_opt(hour, minute, second, micros)
            .ok_or_else(|| format!("Invalid date: {value}"))?;
        return Ok(Utc.from_utc_datetime(&naive));
    }

    let sep = text
        .find(['T', 't', ' '])
        .ok_or_else(|| format!("Invalid date: {value}"))?;
    let date_str = &text[..sep];
    let rest = &text[sep + 1..];
    let date = parse_iso_date(date_str).ok_or_else(|| format!("Invalid date: {value}"))?;

    let (time_str, offset) = if let Some(stripped) = rest.strip_suffix(['Z', 'z']) {
        (stripped, Some(FixedOffset::east_opt(0).unwrap()))
    } else if let Some(pos) = rest.find(['+', '-']) {
        let tz = parse_iso_offset(&rest[pos..]).ok_or_else(|| format!("Invalid date: {value}"))?;
        (&rest[..pos], Some(tz))
    } else {
        (rest, None)
    };

    let time = parse_iso_time(time_str).ok_or_else(|| format!("Invalid date: {value}"))?;
    let mut naive = date.and_time(time);
    if end_of_day
        && naive.hour() == 23
        && naive.minute() == 59
        && naive.second() == 59
        && naive.nanosecond() == 0
    {
        naive = date
            .and_hms_micro_opt(23, 59, 59, 999_999)
            .ok_or_else(|| format!("Invalid date: {value}"))?;
    }
    match offset {
        Some(offset) => offset
            .from_local_datetime(&naive)
            .single()
            .map(|dt| dt.with_timezone(&Utc))
            .ok_or_else(|| format!("Invalid date: {value}")),
        None => Ok(Utc.from_utc_datetime(&naive)),
    }
}

fn parse_iso_date(text: &str) -> Option<NaiveDate> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !text[..4].bytes().all(|b| b.is_ascii_digit())
        || !text[5..7].bytes().all(|b| b.is_ascii_digit())
        || !text[8..10].bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()
}

fn parse_iso_time(text: &str) -> Option<NaiveTime> {
    let bytes = text.as_bytes();
    if bytes.len() == 5 && bytes[2] == b':' {
        if !bytes[..2].iter().all(u8::is_ascii_digit) || !bytes[3..].iter().all(u8::is_ascii_digit) {
            return None;
        }
        return NaiveTime::parse_from_str(text, "%H:%M").ok();
    }
    if bytes.len() >= 8 && bytes[2] == b':' && bytes[5] == b':' {
        if !bytes[..2].iter().all(u8::is_ascii_digit)
            || !bytes[3..5].iter().all(u8::is_ascii_digit)
            || !bytes[6..8].iter().all(u8::is_ascii_digit)
        {
            return None;
        }
        if bytes.len() == 8 {
            return NaiveTime::parse_from_str(text, "%H:%M:%S").ok();
        }
        if bytes[8] == b'.' && bytes.len() > 9 && bytes[9..].iter().all(u8::is_ascii_digit) {
            return NaiveTime::parse_from_str(text, "%H:%M:%S%.f").ok();
        }
    }
    None
}

fn parse_iso_offset(text: &str) -> Option<FixedOffset> {
    let sign = match text.as_bytes().first()? {
        b'+' => 1i32,
        b'-' => -1i32,
        _ => return None,
    };
    let rest = &text[1..];
    let bytes = rest.as_bytes();
    let (hours, mins, secs) = match bytes.len() {
        2 if bytes.iter().all(u8::is_ascii_digit) => (rest.parse::<i32>().ok()?, 0, 0),
        4 if bytes.iter().all(u8::is_ascii_digit) => {
            (rest[..2].parse::<i32>().ok()?, rest[2..4].parse::<i32>().ok()?, 0)
        }
        5 if bytes[2] == b':'
            && bytes[..2].iter().all(u8::is_ascii_digit)
            && bytes[3..].iter().all(u8::is_ascii_digit) =>
        {
            (rest[..2].parse::<i32>().ok()?, rest[3..5].parse::<i32>().ok()?, 0)
        }
        8 if bytes[2] == b':'
            && bytes[5] == b':'
            && bytes[..2].iter().all(u8::is_ascii_digit)
            && bytes[3..5].iter().all(u8::is_ascii_digit)
            && bytes[6..8].iter().all(u8::is_ascii_digit) =>
        {
            (
                rest[..2].parse::<i32>().ok()?,
                rest[3..5].parse::<i32>().ok()?,
                rest[6..8].parse::<i32>().ok()?,
            )
        }
        _ => return None,
    };
    if hours >= 24 || mins >= 60 || secs >= 60 {
        return None;
    }
    FixedOffset::east_opt(sign * (hours * 3600 + mins * 60 + secs))
}

pub fn messages_page(records: &[MessageRecord], query: &ListQuery) -> Value {
    let filtered = select(records, query, false);
    let total = filtered.len();
    let items: Vec<Value> = filtered.into_iter().skip(query.offset).take(query.limit).map(|record| record.summary()).collect();
    json!({"items": items, "total": total, "offset": query.offset, "limit": query.limit})
}

pub fn threads_page(records: &[MessageRecord], query: &ListQuery) -> Value {
    let mut scoped = query.clone();
    scoped.kinds = Some(HashSet::from(["mail".into(), "meeting".into()]));
    scoped.sort = "newest".into();
    let filtered = select(records, &scoped, true);
    let (terms, phrases) = query_parts(&query.query);
    let mut groups: HashMap<String, Vec<&MessageRecord>> = HashMap::new();
    let mut order = Vec::new();
    for record in &filtered {
        let key = record.conversation_key.clone();
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(record);
    }
    let floor = DateTime::<Utc>::MIN_UTC;
    let mut scored = Vec::new();
    for key in order {
        let messages = groups.remove(&key).unwrap_or_default();
        let summary = thread_summary(&key, &messages);
        let score = if terms.is_empty() && phrases.is_empty() {
            0
        } else {
            messages.iter().map(|record| relevance(record, &terms, &phrases)).max().unwrap_or(0)
        };
        let size: i64 = messages.iter().map(|record| record.size).sum();
        let latest = messages.iter().filter_map(|record| record.sent_at.or(record.received_at)).max().unwrap_or(floor);
        scored.push((latest, size, score, summary));
    }
    match query.sort.as_str() {
        "largest" => scored.sort_by(|left, right| right.1.cmp(&left.1).then(right.0.cmp(&left.0)).then(right.2.cmp(&left.2))),
        "oldest" => scored.sort_by(|left, right| (left.0 == floor).cmp(&(right.0 == floor)).then(left.0.cmp(&right.0)).then(right.2.cmp(&left.2))),
        _ => scored.sort_by(|left, right| right.0.cmp(&left.0).then(right.2.cmp(&left.2))),
    }
    let message_total: usize = scored.iter().filter_map(|(_, _, _, summary)| summary.get("message_count").and_then(|value| value.as_u64())).sum::<u64>() as usize;
    let total = scored.len();
    let items: Vec<Value> = scored.into_iter().skip(query.offset).take(query.limit).map(|(_, _, _, summary)| summary).collect();
    json!({"items": items, "total": total, "message_total": message_total, "offset": query.offset, "limit": query.limit})
}

pub fn thread_messages<'a>(records: &'a [MessageRecord], key: &str) -> Vec<&'a MessageRecord> {
    let mut messages: Vec<&MessageRecord> = records.iter().filter(|record| record.conversation_key == key).collect();
    let floor = DateTime::<Utc>::MIN_UTC;
    messages.sort_by_key(|record| record.sent_at.or(record.received_at).unwrap_or(floor));
    messages
}

pub fn select<'a>(records: &'a [MessageRecord], query: &ListQuery, for_threads: bool) -> Vec<&'a MessageRecord> {
    let (terms, phrases) = query_parts(&query.query);
    let mut scores = HashMap::new();
    // Python's `_records_in` walks descendants in LIFO order, then keeps each
    // folder's messages in global order. Reproduce that input order before the
    // stable date sort so ties match.
    let folder_rank: Option<HashMap<&str, usize>> = query.folder_ids.as_ref().map(|folders| {
        folders
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), index))
            .collect()
    });
    let mut ordered: Vec<(usize, usize, &MessageRecord)> = records
        .iter()
        .enumerate()
        .filter_map(|(position, record)| {
            if let Some(rank) = &folder_rank {
                Some((*rank.get(record.folder_id.as_str())?, position, record))
            } else {
                Some((0, position, record))
            }
        })
        .collect();
    ordered.sort_by_key(|(rank, position, _)| (*rank, *position));
    let mut output = Vec::new();
    for (_, _, record) in ordered {
        if let Some(kinds) = &query.kinds {
            if !kinds.contains(&record.kind) {
                continue;
            }
        }
        if let Some(unread) = query.unread {
            if record.is_read == unread {
                continue;
            }
        }
        if let Some(has_attachments) = query.has_attachments {
            if record.has_attachments != has_attachments {
                continue;
            }
        }
        let when = record.sent_at.or(record.received_at);
        if (query.date_from.is_some() || query.date_to.is_some()) && when.is_none() {
            continue;
        }
        if let (Some(start), Some(when)) = (query.date_from, when) {
            if when < start {
                continue;
            }
        }
        if let (Some(end), Some(when)) = (query.date_to, when) {
            if when > end {
                continue;
            }
        }
        if !terms.iter().all(|term| record.search_text.contains(term)) || !phrases.iter().all(|phrase| record.search_text.contains(phrase)) {
            continue;
        }
        if !terms.is_empty() || !phrases.is_empty() {
            scores.insert(record.id.clone(), relevance(record, &terms, &phrases));
        }
        output.push(record);
    }
    sort_messages(&mut output, query, &scores, for_threads);
    output
}

fn sort_messages(output: &mut [&MessageRecord], query: &ListQuery, scores: &HashMap<String, i32>, for_threads: bool) {
    let floor = DateTime::<Utc>::MIN_UTC;
    let score = |record: &MessageRecord| scores.get(&record.id).copied().unwrap_or(0);
    if query.sort == "largest" {
        output.sort_by(|left, right| right.size.cmp(&left.size).then(right.sent_at.or(right.received_at).unwrap_or(floor).cmp(&left.sent_at.or(left.received_at).unwrap_or(floor))));
        return;
    }
    if query.sort == "oldest" {
        let appointments = query.kinds.as_ref().is_some_and(|kinds| kinds.len() == 1 && kinds.contains("appointment"));
        output.sort_by(|left, right| {
            let when = |record: &MessageRecord| {
                if appointments { record.start_at.or(record.sent_at).or(record.received_at) } else { record.sent_at.or(record.received_at) }
            };
            (when(left).is_none()).cmp(&(when(right).is_none())).then(when(left).unwrap_or(floor).cmp(&when(right).unwrap_or(floor))).then(score(right).cmp(&score(left)))
        });
        return;
    }
    output.sort_by(|left, right| {
        right.sent_at.or(right.received_at).unwrap_or(floor).cmp(&left.sent_at.or(left.received_at).unwrap_or(floor)).then(score(right).cmp(&score(left)))
    });
    if for_threads || !terms_empty(query) {
        return;
    }
    if query.kinds.as_ref().is_some_and(|kinds| kinds.len() == 1 && kinds.contains("contact")) {
        output.sort_by(|left, right| {
            pst_core::casefold(&contact_name(left)).cmp(&pst_core::casefold(&contact_name(right)))
        });
    } else if query.kinds.as_ref().is_some_and(|kinds| kinds.len() == 1 && kinds.contains("task")) {
        output.sort_by(|left, right| {
            left.is_complete.cmp(&right.is_complete)
                .then(left.end_at.is_none().cmp(&right.end_at.is_none()))
                .then(left.end_at.unwrap_or(floor).cmp(&right.end_at.unwrap_or(floor)))
                .then(pst_core::casefold(&left.subject).cmp(&pst_core::casefold(&right.subject)))
        });
    } else if query.kinds.as_ref().is_some_and(|kinds| kinds.len() == 1 && kinds.contains("appointment")) {
        output.sort_by(|left, right| {
            right.start_at.or(right.sent_at).or(right.received_at).unwrap_or(floor).cmp(&left.start_at.or(left.sent_at).or(left.received_at).unwrap_or(floor))
        });
    }
}

fn terms_empty(query: &ListQuery) -> bool {
    let (terms, phrases) = query_parts(&query.query);
    terms.is_empty() && phrases.is_empty()
}

fn contact_name(record: &MessageRecord) -> String {
    if record.contact_name.is_empty() { record.subject.clone() } else { record.contact_name.clone() }
}

fn thread_summary(key: &str, messages: &[&MessageRecord]) -> Value {
    let floor = DateTime::<Utc>::MIN_UTC;
    let mut ordered = messages.to_vec();
    ordered.sort_by_key(|record| record.sent_at.or(record.received_at).unwrap_or(floor));
    let latest = ordered.last().copied();
    let mut participants = Vec::new();
    for record in &ordered {
        let name = if record.sender_name.is_empty() { record.sender_email.clone() } else { record.sender_name.clone() };
        if !name.is_empty() && !participants.contains(&name) {
            participants.push(name);
        }
    }
    let unread = ordered.iter().filter(|record| !record.is_read).count();
    json!({
        "key": key,
        "subject": latest.map(|record| record.subject.clone()).unwrap_or_default(),
        "message_count": ordered.len(),
        "unread_count": unread,
        "participants": participants.into_iter().take(6).collect::<Vec<_>>(),
        "snippet": latest.map(|record| record.snippet.clone()).unwrap_or_default(),
        "latest_at": latest.and_then(|record| record.sent_at.or(record.received_at)).map(pst_core::isoformat),
        "has_attachments": ordered.iter().any(|record| record.has_attachments),
        "attachment_names": ordered.iter().flat_map(|record| record.attachment_names.clone()).take(6).collect::<Vec<_>>(),
        "message_ids": ordered.iter().map(|record| record.id.clone()).collect::<Vec<_>>(),
        "folder_path": latest.map(|record| record.folder_path.clone()).unwrap_or_default(),
        "is_read": unread == 0,
        "important": ordered.iter().any(|record| record.importance == "high"),
    })
}

fn query_parts(query: &str) -> (Vec<String>, Vec<String>) {
    let phrases = quoted_phrase().captures_iter(query).filter_map(|caps| {
        let phrase = pst_core::casefold(caps[1].trim());
        (!phrase.is_empty()).then_some(phrase)
    }).collect::<Vec<_>>();
    let remainder = quoted_phrase().replace_all(query, " ");
    let terms = pst_core::casefold(remainder.trim())
        .split_whitespace()
        .map(str::to_string)
        .filter(|term| !term.is_empty())
        .collect();
    (terms, phrases)
}

fn relevance(record: &MessageRecord, terms: &[String], phrases: &[String]) -> i32 {
    let subject = pst_core::casefold(&record.subject);
    let people = pst_core::casefold(&format!(
        "{} {} {} {}",
        record.sender_name,
        record.sender_email,
        record.to.join(" "),
        record.cc.join(" ")
    ));
    let attachments = pst_core::casefold(&record.attachment_names.join(" "));
    let details = pst_core::casefold(&format!(
        "{} {} {} {} {} {} {}",
        record.location,
        record.contact_name,
        record.contact_email,
        record.contact_company,
        record.contact_title,
        record.task_status,
        record.task_owner
    ));
    let mut score = 0;
    for phrase in phrases {
        score += if subject.contains(phrase) { 40 } else if people.contains(phrase) { 18 } else if attachments.contains(phrase) { 10 } else if details.contains(phrase) { 8 } else { 4 };
    }
    for term in terms {
        score += if subject.contains(term.as_str()) { 10 } else if people.contains(term.as_str()) { 6 } else if attachments.contains(term.as_str()) { 4 } else if details.contains(term.as_str()) { 3 } else { 1 };
    }
    if !terms.is_empty() && terms.iter().all(|term| subject.contains(term)) {
        score += 8;
    }
    score
}

fn quoted_phrase() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r#""([^"]+)""#).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, min, sec).unwrap()
    }

    fn make_record(id: &str, kind: &str, subject: &str) -> MessageRecord {
        let mut r = MessageRecord::blank();
        r.id = id.into();
        r.kind = kind.into();
        r.subject = subject.into();
        r.conversation_key = format!("solo:{id}");
        r.search_text = pst_core::casefold(subject);
        r
    }

    #[test]
    fn parse_date_supports_python_fromisoformat_variants_and_end_of_day() {
        assert_eq!(parse_date("2026-05-05", false).unwrap(), dt(2026, 5, 5, 0, 0, 0));
        assert_eq!(
            parse_date("2026-05-05", true).unwrap(),
            Utc.from_utc_datetime(&NaiveDate::from_ymd_opt(2026, 5, 5).unwrap().and_hms_micro_opt(23, 59, 59, 999_999).unwrap())
        );
        assert_eq!(parse_date("2026-05-05 12:00:00", false).unwrap(), dt(2026, 5, 5, 12, 0, 0));
        assert_eq!(parse_date("2026-05-05t12:00:00", false).unwrap(), dt(2026, 5, 5, 12, 0, 0));
        assert_eq!(parse_date("2026-05-05T12:00", false).unwrap(), dt(2026, 5, 5, 12, 0, 0));
        assert_eq!(parse_date("2026-05-05T12:00", true).unwrap(), dt(2026, 5, 5, 12, 0, 0));
        assert_eq!(parse_date("2026-05-05T12:00:00Z", false).unwrap(), dt(2026, 5, 5, 12, 0, 0));
        assert_eq!(parse_date("2026-05-05T12:00:00z", false).unwrap(), dt(2026, 5, 5, 12, 0, 0));
        assert_eq!(parse_date("2026-05-05T12:00:00+00:00", false).unwrap(), dt(2026, 5, 5, 12, 0, 0));
        assert_eq!(parse_date("2026-05-05T12:00:00-05:00", false).unwrap(), dt(2026, 5, 5, 17, 0, 0));
        assert_eq!(
            parse_date(" 2026-05-05 23:59:59 ", true).unwrap(),
            Utc.from_utc_datetime(&NaiveDate::from_ymd_opt(2026, 5, 5).unwrap().and_hms_micro_opt(23, 59, 59, 999_999).unwrap())
        );
        assert_eq!(
            parse_date("2026-05-05T23:59:59.123000Z", true).unwrap(),
            Utc.from_utc_datetime(&NaiveDate::from_ymd_opt(2026, 5, 5).unwrap().and_hms_micro_opt(23, 59, 59, 123_000).unwrap())
        );
        assert!(parse_date("", false).is_err());
        assert!(parse_date("not-a-date", false).is_err());
        assert!(parse_date("2026-13-99", false).is_err());
        assert!(parse_date("2026-05-05T12:00:00+99:00", false).is_err());
    }

    #[test]
    fn casefold_search_relevance_and_sorting() {
        let mut a = make_record("1", "mail", "Große Straße");
        a.sent_at = Some(dt(2026, 5, 1, 10, 0, 0));
        let mut b = make_record("2", "mail", "Other");
        b.sent_at = Some(dt(2026, 5, 1, 10, 0, 0));
        b.search_text = pst_core::casefold("body mentions grosse strasse");

        let query = ListQuery {
            query: "\"GROẞE\" Strasse".into(),
            ..Default::default()
        };
        let mail_records = [b, a];
        let results = select(&mail_records, &query, false);
        assert_eq!(results.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["1", "2"]);

        let mut c1 = make_record("c1", "contact", "");
        c1.contact_name = "Straße".into();
        let mut c2 = make_record("c2", "contact", "");
        c2.contact_name = "strasbourg".into();
        let mut c3 = make_record("c3", "contact", "");
        c3.contact_name = "Strass".into();
        let contact_query = ListQuery {
            kinds: Some(HashSet::from(["contact".into()])),
            ..Default::default()
        };
        let contact_records = [c1, c2, c3];
        let contacts = select(&contact_records, &contact_query, false);
        assert_eq!(
            contacts.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["c2", "c3", "c1"]
        );

        let mut t1 = make_record("t1", "task", "Straße task");
        t1.end_at = Some(dt(2026, 5, 2, 0, 0, 0));
        let mut t2 = make_record("t2", "task", "Strass task");
        t2.end_at = Some(dt(2026, 5, 2, 0, 0, 0));
        let task_query = ListQuery {
            kinds: Some(HashSet::from(["task".into()])),
            ..Default::default()
        };
        let task_records = [t1, t2];
        let tasks = select(&task_records, &task_query, false);
        assert_eq!(tasks.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["t2", "t1"]);
    }

    #[test]
    fn date_filters_exclude_undated_items() {
        let undated = make_record("undated", "mail", "Undated");
        let mut before = make_record("before", "mail", "Before");
        before.sent_at = Some(dt(2026, 5, 4, 23, 59, 59));
        let mut inside = make_record("inside", "mail", "Inside");
        inside.received_at = Some(dt(2026, 5, 5, 15, 0, 0));
        let mut after = make_record("after", "mail", "After");
        after.sent_at = Some(dt(2026, 5, 6, 0, 0, 0));

        let query = ListQuery {
            date_from: Some(parse_date("2026-05-05", false).unwrap()),
            date_to: Some(parse_date("2026-05-05", true).unwrap()),
            ..Default::default()
        };
        let date_records = [undated, before, inside, after];
        let results = select(&date_records, &query, false);
        assert_eq!(results.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["inside"]);
    }

    #[test]
    fn threads_page_uses_newest_pre_order_for_tie_breaking() {
        let mut m1 = make_record("m1", "mail", "Thread A");
        m1.conversation_key = "thread-a".into();
        m1.sent_at = Some(dt(2026, 5, 1, 10, 0, 0));
        m1.size = 100;

        let mut m2 = make_record("m2", "mail", "Thread B");
        m2.conversation_key = "thread-b".into();
        m2.sent_at = Some(dt(2026, 5, 2, 10, 0, 0));
        m2.size = 100;

        let mut m3 = make_record("m3", "mail", "Thread C");
        m3.conversation_key = "thread-c".into();
        m3.sent_at = Some(dt(2026, 5, 3, 10, 0, 0));
        m3.size = 100;

        // With `sort = "largest"`, all sizes are 100, so `latest` breaks the tie: C, B, A.
        let largest = threads_page(&[m1.clone(), m2.clone(), m3.clone()], &ListQuery { sort: "largest".into(), ..Default::default() });
        let largest_keys: Vec<&str> = largest["items"].as_array().unwrap().iter().map(|v| v["key"].as_str().unwrap()).collect();
        assert_eq!(largest_keys, vec!["thread-c", "thread-b", "thread-a"]);

        // Now give two threads identical timestamps AND identical sizes, in reverse input order.
        // Python's `threads()` pre-sorts by `sort="newest"`, preserving the newer/input-first order
        // for `scored` even when `query.sort == "oldest"`.
        let mut t1 = make_record("t1", "mail", "First");
        t1.conversation_key = "k1".into();
        t1.sent_at = Some(dt(2026, 5, 5, 12, 0, 0));
        let mut t2 = make_record("t2", "mail", "Second");
        t2.conversation_key = "k2".into();
        t2.sent_at = Some(dt(2026, 5, 5, 12, 0, 0));

        // Undated threads under `sort="oldest"` also tie on `floor`, preserving newest pre-order.
        let mut u1 = make_record("u1", "mail", "Undated 1");
        u1.conversation_key = "u1".into();
        let mut u2 = make_record("u2", "mail", "Undated 2");
        u2.conversation_key = "u2".into();

        let oldest = threads_page(&[t1, t2, u1, u2], &ListQuery { sort: "oldest".into(), ..Default::default() });
        let keys: Vec<&str> = oldest["items"].as_array().unwrap().iter().map(|v| v["key"].as_str().unwrap()).collect();
        assert_eq!(keys, vec!["k1", "k2", "u1", "u2"]);
    }

    #[test]
    fn select_sorts_all_modes() {
        let mut m1 = make_record("m1", "mail", "M1");
        m1.sent_at = Some(dt(2026, 5, 1, 10, 0, 0));
        m1.size = 500;
        let mut m2 = make_record("m2", "mail", "M2");
        m2.sent_at = Some(dt(2026, 5, 3, 10, 0, 0));
        m2.size = 100;
        let mut m3 = make_record("m3", "mail", "M3");
        m3.size = 300; // undated

        let records = [m1.clone(), m2.clone(), m3.clone()];
        let ids = |q: ListQuery| select(&records, &q, false).into_iter().map(|r| r.id.clone()).collect::<Vec<_>>();

        assert_eq!(ids(ListQuery { sort: "newest".into(), ..Default::default() }), vec!["m2", "m1", "m3"]);
        assert_eq!(ids(ListQuery { sort: "oldest".into(), ..Default::default() }), vec!["m1", "m2", "m3"]);
        assert_eq!(ids(ListQuery { sort: "largest".into(), ..Default::default() }), vec!["m1", "m3", "m2"]);

        let c1 = make_record("c1", "contact", "Fallback Subject");
        let mut c2 = make_record("c2", "contact", "Ignored");
        c2.contact_name = "Alice".into();
        let contacts = [c1, c2];
        assert_eq!(
            select(&contacts, &ListQuery { kinds: Some(HashSet::from(["contact".into()])), ..Default::default() }, false)
                .into_iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["c2", "c1"]
        );

        let mut t1 = make_record("t1", "task", "Done early");
        t1.is_complete = true;
        t1.end_at = Some(dt(2026, 5, 1, 0, 0, 0));
        let t2 = make_record("t2", "task", "Open no due");
        let mut t3 = make_record("t3", "task", "Open due");
        t3.end_at = Some(dt(2026, 5, 2, 0, 0, 0));
        let tasks = [t1, t2, t3];
        assert_eq!(
            select(&tasks, &ListQuery { kinds: Some(HashSet::from(["task".into()])), ..Default::default() }, false)
                .into_iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t3", "t2", "t1"]
        );

        let mut a1 = make_record("a1", "appointment", "Earlier start");
        a1.start_at = Some(dt(2026, 5, 1, 9, 0, 0));
        a1.sent_at = Some(dt(2026, 5, 10, 9, 0, 0));
        let mut a2 = make_record("a2", "appointment", "Later start");
        a2.start_at = Some(dt(2026, 5, 5, 9, 0, 0));
        let appts = [a1, a2];
        assert_eq!(
            select(&appts, &ListQuery { kinds: Some(HashSet::from(["appointment".into()])), ..Default::default() }, false)
                .into_iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a2", "a1"]
        );
        assert_eq!(
            select(&appts, &ListQuery { kinds: Some(HashSet::from(["appointment".into()])), sort: "oldest".into(), ..Default::default() }, false)
                .into_iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a1", "a2"]
        );
    }
}
