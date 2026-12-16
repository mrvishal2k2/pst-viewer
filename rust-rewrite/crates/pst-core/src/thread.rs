//! Subject normalization and conversation threading.
//!
//! Mail and meeting items share a key when References or In-Reply-To link them,
//! or when their normalized subjects match. Every other kind stays on its own.

use regex::Regex;
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

/// Strip reply, forward, status, and bracket prefixes, then casefold.
pub fn normalize_subject(subject: &str) -> String {
    let patterns = compiled_patterns();
    let mut value = trim_subject(subject);
    while !value.is_empty() {
        let previous = value.clone();
        value = patterns.prefix.replace(&value, "").into_owned();
        value = patterns.status.replace(&value, "").into_owned();
        value = patterns.tag.replace(&value, "").into_owned();
        value = trim_subject(&value);
        if value == previous {
            break;
        }
    }
    let collapsed = patterns.whitespace.replace_all(&value, " ");
    let folded = crate::casefold(&collapsed);
    if folded == "(no subject)" {
        String::new()
    } else {
        folded
    }
}

/// Conversation id for one item.
///
/// Mail and meeting use a subject hash. Any other kind, or an empty normalized
/// subject, is `solo:{message_id}`.
pub fn conversation_key(topic: &str, subject: &str, message_id: &str, kind: &str) -> String {
    if !is_threadable(kind) {
        return solo_key(message_id);
    }
    let from_topic = normalize_subject(topic);
    let basis = if from_topic.is_empty() {
        normalize_subject(subject)
    } else {
        from_topic
    };
    if basis.is_empty() {
        return solo_key(message_id);
    }
    format!("conv:{}", sha1_hex16(&basis))
}

/// Write a stable `conversation_key` onto every record.
///
/// References join replies even when the subject changed. Each threadable
/// component then takes the key of its earliest member (`sent_at`, otherwise
/// `received_at`; if nobody has a timestamp, the first record in the component).
/// Non-threadable records stay `solo:{id}`.
pub fn assign_thread_keys(records: &mut [super::MessageRecord]) {
    let mut by_internet_id: HashMap<String, usize> = HashMap::new();
    for (index, record) in records.iter().enumerate() {
        if is_threadable(&record.kind) && !record.internet_message_id.is_empty() {
            by_internet_id.insert(record.internet_message_id.clone(), index);
        }
    }

    let mut union_find = UnionFind::new(records.len());
    for (index, record) in records.iter().enumerate() {
        if !is_threadable(&record.kind) {
            continue;
        }
        for reference in &record.references {
            let Some(&linked) = by_internet_id.get(reference.as_str()) else {
                continue;
            };
            if is_threadable(&records[linked].kind) {
                union_find.union(index, linked);
            }
        }
    }

    let mut components: HashMap<usize, Vec<usize>> = HashMap::new();
    for index in 0..records.len() {
        let root = union_find.find(index);
        components.entry(root).or_default().push(index);
    }

    for members in components.into_values() {
        let threadable: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&index| is_threadable(&records[index].kind))
            .collect();
        for &index in &members {
            if !is_threadable(&records[index].kind) {
                let id = records[index].id.clone();
                records[index].conversation_key = solo_key(&id);
            }
        }
        if threadable.is_empty() {
            continue;
        }
        let earliest = earliest_index(records, &threadable);
        let key = {
            let root = &records[earliest];
            conversation_key(
                &root.conversation_topic,
                &root.subject,
                &root.id,
                &root.kind,
            )
        };
        for index in threadable {
            records[index].conversation_key = key.clone();
        }
    }
}

/// Group indices by `conversation_key`, keeping input order inside each group.
pub fn group_threads(records: &[super::MessageRecord]) -> BTreeMap<String, Vec<usize>> {
    let mut grouped: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, record) in records.iter().enumerate() {
        grouped
            .entry(record.conversation_key.clone())
            .or_default()
            .push(index);
    }
    grouped
}

struct Patterns {
    prefix: Regex,
    status: Regex,
    tag: Regex,
    whitespace: Regex,
}

fn compiled_patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| Patterns {
        prefix: Regex::new(&with_ws(
            r"(?i)^{WS}*(?:(?:re|fw|fwd|aw|sv|vs|enc|tr|ref|antw|rv){WS}*(?:\[\d+\])?{WS}*:{WS}*)+",
        ))
        .expect("prefix pattern"),
        status: Regex::new(&with_ws(concat!(
            r"(?i)^{WS}*(?:accepted|declined|tentative|canceled|cancelled|updated|new time|",
            r"meeting request|automatic reply|auto[- ]?reply|out of office|undeliverable|",
            r"read receipt|delivered|delivery status notification){WS}*:{WS}*"
        )))
        .expect("status pattern"),
        tag: Regex::new(&with_ws(r"^{WS}*(?:\[[^\]]{1,40}\]{WS}*)+")).expect("tag pattern"),
        whitespace: Regex::new(&with_ws(r"{WS}+")).expect("whitespace pattern"),
    })
}

/// Python `re` `\s` / `str.isspace`: Unicode White_Space plus U+001C..=U+001F.
const PY_WS: &str = r"[\s\x1C-\x1F]";

fn with_ws(template: &str) -> String {
    template.replace("{WS}", PY_WS)
}

fn is_python_space(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '\u{1c}'..='\u{1f}')
}

fn trim_subject(value: &str) -> String {
    value.trim_matches(is_python_space).to_string()
}

fn is_threadable(kind: &str) -> bool {
    matches!(kind, "mail" | "meeting")
}

fn solo_key(message_id: &str) -> String {
    format!("solo:{message_id}")
}

fn sha1_hex16(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha1::digest(text.as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        hex.push(HEX[(*byte >> 4) as usize] as char);
        hex.push(HEX[(*byte & 0x0f) as usize] as char);
    }
    hex
}

fn earliest_index(records: &[super::MessageRecord], indices: &[usize]) -> usize {
    let mut best: Option<(chrono::DateTime<chrono::Utc>, usize)> = None;
    for &index in indices {
        let Some(when) = records[index].sent_at.or(records[index].received_at) else {
            continue;
        };
        match best {
            Some((best_when, _)) if when >= best_when => {}
            _ => best = Some((when, index)),
        }
    }
    best.map(|(_, index)| index).unwrap_or(indices[0])
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(len: usize) -> Self {
        Self {
            parent: (0..len).collect(),
        }
    }

    fn find(&mut self, mut node: usize) -> usize {
        let mut root = node;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        while self.parent[node] != root {
            let next = self.parent[node];
            self.parent[node] = root;
            node = next;
        }
        root
    }

    fn union(&mut self, left: usize, right: usize) {
        let left_root = self.find(left);
        let right_root = self.find(right);
        if left_root != right_root {
            self.parent[right_root] = left_root;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn empty_record() -> crate::MessageRecord {
        crate::MessageRecord {
            id: String::new(),
            folder_id: String::new(),
            folder_path: String::new(),
            index: 0,
            subject: String::new(),
            sender_name: String::new(),
            sender_email: String::new(),
            to: Vec::new(),
            cc: Vec::new(),
            sent_at: None,
            received_at: None,
            is_read: false,
            importance: String::new(),
            kind: String::new(),
            message_class: String::new(),
            size: 0,
            has_attachments: false,
            attachment_names: Vec::new(),
            attachments: Vec::new(),
            attachments_bytes: std::collections::BTreeMap::new(),
            conversation_key: String::new(),
            conversation_topic: String::new(),
            snippet: String::new(),
            search_text: String::new(),
            body_html: String::new(),
            body_text: String::new(),
            quoted_text: String::new(),
            body_kind: String::new(),
            internet_message_id: String::new(),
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
            node: 0,
        }
    }

    fn record(
        subject: &str,
        id: &str,
        internet_message_id: &str,
        references: &[&str],
        kind: &str,
    ) -> crate::MessageRecord {
        crate::MessageRecord {
            id: id.to_string(),
            subject: subject.to_string(),
            kind: kind.to_string(),
            internet_message_id: internet_message_id.to_string(),
            references: references.iter().map(|value| value.to_string()).collect(),
            ..empty_record()
        }
    }

    fn utc(year: i32, month: u32, day: u32) -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, 0, 0, 0).unwrap()
    }

    #[test]
    fn test_normalize_subject_strips_reply_prefixes() {
        assert_eq!(
            normalize_subject("Re: Fwd:  Budget  review "),
            "budget review"
        );
        assert_eq!(
            normalize_subject("Accepted: Budget review"),
            "budget review"
        );
        assert_eq!(
            normalize_subject("[External] Budget review"),
            "budget review"
        );
        assert_eq!(
            normalize_subject("Re: [External] Accepted: Budget review"),
            "budget review"
        );
        assert_eq!(
            normalize_subject("AW: SV: VS: Enc: TR: Ref: Antw: RV: Topic"),
            "topic"
        );
        assert_eq!(
            normalize_subject("Automatic reply: Out of office: away"),
            "away"
        );
        assert_eq!(
            normalize_subject("Delivery Status Notification: failure"),
            "failure"
        );
        assert_eq!(normalize_subject("Delivered: Hello"), "hello");
        assert_eq!(normalize_subject("  (No Subject)  "), "");
        assert_eq!(normalize_subject("Re:\u{00a0}Budget"), "budget");
        assert_eq!(normalize_subject("research: keep"), "research: keep");
        assert_eq!(normalize_subject("Stra\u{00df}e"), "strasse");
        assert_eq!(normalize_subject("STRASSE"), "strasse");
        assert_eq!(normalize_subject("Of\u{fb01}ce"), "office");
        assert_eq!(
            normalize_subject(&format!("[{}] Hello", "x".repeat(40))),
            "hello"
        );
        assert_eq!(
            normalize_subject(&format!("[{}] Hello", "x".repeat(41))),
            format!("[{}] hello", "x".repeat(41))
        );
        assert_eq!(normalize_subject("\u{00a0}Budget\u{00a0}"), "budget");
        assert_eq!(normalize_subject("Budget\u{00a0}review"), "budget review");
        assert_eq!(normalize_subject("\u{001c}Re:\u{001d}Budget\u{001e}"), "budget");
        assert_eq!(normalize_subject("(No  subject)"), "");
        assert_eq!(normalize_subject("Re:Fwd:NoSpace"), "nospace");
        assert_eq!(normalize_subject("reply: keep me"), "reply: keep me");
    }

    #[test]
    fn test_conversation_key_groups_replies_and_separates_items() {
        let first = conversation_key("Budget review", "Budget review", "m1", "mail");
        let reply = conversation_key("Budget review", "Re: Budget review", "m2", "mail");
        let other = conversation_key("Payroll", "Payroll", "m3", "mail");
        let appointment = conversation_key("Budget review", "Budget review", "m4", "appointment");
        let no_subject_a = conversation_key("", "(No subject)", "m5", "mail");
        let no_subject_b = conversation_key("", "(No subject)", "m6", "mail");
        assert_eq!(first, reply);
        assert_ne!(first, other);
        assert_eq!(appointment, "solo:m4");
        assert_eq!(no_subject_a, "solo:m5");
        assert_eq!(no_subject_b, "solo:m6");
        assert_ne!(no_subject_a, no_subject_b);
        assert_eq!(first, "conv:fb977ccde04ed79e");
        assert_eq!(
            conversation_key("Budget review", "Budget review", "m7", "meeting"),
            first
        );
        assert_eq!(
            conversation_key("", "(No subject)", "m8", "meeting"),
            "solo:m8"
        );
        assert_eq!(
            conversation_key("Payroll", "Re: Budget review", "m9", "mail"),
            other
        );
        assert_eq!(
            conversation_key("", "Re: Budget review", "m10", "mail"),
            first
        );
        assert_eq!(
            conversation_key("Re:", "Budget review", "m11", "mail"),
            first
        );
    }

    #[test]
    fn test_references_join_replies_whose_subject_changed() {
        let root = record("Budget", "a", "root@example.com", &[], "mail");
        let reply = record(
            "Numbers for Q1",
            "b",
            "reply@example.com",
            &["root@example.com"],
            "mail",
        );
        let mut records = [root, reply];
        assign_thread_keys(&mut records);
        assert_eq!(records[0].conversation_key, records[1].conversation_key);
        assert_eq!(
            records[0].conversation_key,
            conversation_key("", "Budget", "a", "mail")
        );
    }

    #[test]
    fn test_references_to_unknown_ids_fall_back_to_subject() {
        let mut records = [record(
            "Budget",
            "c",
            "orphan@example.com",
            &["missing@example.com"],
            "mail",
        )];
        assign_thread_keys(&mut records);
        assert_eq!(
            records[0].conversation_key,
            conversation_key("", "Budget", "c", "mail")
        );
    }

    #[test]
    fn test_non_mail_items_stay_solo() {
        let root = record("Budget", "d", "d@example.com", &[], "mail");
        let contact = record(
            "Budget",
            "e",
            "e@example.com",
            &["d@example.com"],
            "contact",
        );
        let mut records = [root, contact];
        assign_thread_keys(&mut records);
        assert_eq!(records[1].conversation_key, "solo:e");
        assert_eq!(
            records[0].conversation_key,
            conversation_key("", "Budget", "d", "mail")
        );
    }

    #[test]
    fn test_conversation_topic_overrides_subject() {
        let mut root = record("Subj", "a", "a@example.com", &[], "mail");
        root.conversation_topic = "Topic".to_string();
        let reply = record("Other", "b", "b@example.com", &["a@example.com"], "mail");
        let mut records = [root, reply];
        assign_thread_keys(&mut records);
        let expected = conversation_key("Topic", "Subj", "a", "mail");
        assert_eq!(records[0].conversation_key, expected);
        assert_eq!(records[1].conversation_key, expected);
        assert_ne!(expected, conversation_key("", "Subj", "a", "mail"));
    }

    #[test]
    fn test_earliest_dated_member_supplies_the_key() {
        let mut later_sent = record("Later sent", "a", "a@example.com", &[], "mail");
        later_sent.sent_at = Some(utc(2024, 1, 1));
        later_sent.received_at = Some(utc(2010, 1, 1));
        let mut earlier_received = record(
            "Earlier received",
            "b",
            "b@example.com",
            &["a@example.com"],
            "mail",
        );
        earlier_received.received_at = Some(utc(2015, 1, 1));
        let mut records = [later_sent, earlier_received];
        assign_thread_keys(&mut records);
        let expected = conversation_key("", "Earlier received", "b", "mail");
        assert_eq!(records[0].conversation_key, expected);
        assert_eq!(records[1].conversation_key, expected);

        // sent_at wins over an earlier received_at on the same record.
        let mut sent = record("A", "a", "a@example.com", &[], "mail");
        sent.sent_at = Some(utc(2020, 1, 1));
        sent.received_at = Some(utc(2030, 1, 1));
        let mut other = record("B", "b", "b@example.com", &["a@example.com"], "mail");
        other.sent_at = Some(utc(2021, 1, 1));
        other.received_at = Some(utc(2010, 1, 1));
        let mut records = [sent, other];
        assign_thread_keys(&mut records);
        let expected = conversation_key("", "A", "a", "mail");
        assert_eq!(records[0].conversation_key, expected);
        assert_eq!(records[1].conversation_key, expected);

        // No timestamps: the first record in the component supplies the key.
        let reply = record("Beta", "b", "b@example.com", &["a@example.com"], "mail");
        let root = record("Alpha", "a", "a@example.com", &[], "mail");
        let mut records = [reply, root];
        assign_thread_keys(&mut records);
        let expected = conversation_key("", "Beta", "b", "mail");
        assert_eq!(records[0].conversation_key, expected);
        assert_eq!(records[1].conversation_key, expected);

        // A dated member beats an undated one listed earlier.
        let undated = record("Alpha", "a", "a@example.com", &[], "mail");
        let mut dated = record("Beta", "b", "b@example.com", &["a@example.com"], "mail");
        dated.received_at = Some(utc(2020, 5, 1));
        let mut records = [undated, dated];
        assign_thread_keys(&mut records);
        let expected = conversation_key("", "Beta", "b", "mail");
        assert_eq!(records[0].conversation_key, expected);
        assert_eq!(records[1].conversation_key, expected);

        // Equal timestamps keep the earlier record.
        let mut first = record("First", "a", "a@example.com", &[], "mail");
        first.sent_at = Some(utc(2020, 1, 1));
        let mut second = record("Second", "b", "b@example.com", &["a@example.com"], "mail");
        second.sent_at = Some(utc(2020, 1, 1));
        let mut records = [first, second];
        assign_thread_keys(&mut records);
        let expected = conversation_key("", "First", "a", "mail");
        assert_eq!(records[0].conversation_key, expected);
        assert_eq!(records[1].conversation_key, expected);

        // References are transitive; the oldest dated member wins.
        let mut leaf = record("Leaf", "c", "c@example.com", &["b@example.com"], "mail");
        leaf.sent_at = Some(utc(2021, 6, 1));
        let mut mid = record("Mid", "b", "b@example.com", &["a@example.com"], "mail");
        mid.sent_at = Some(utc(2020, 6, 1));
        let mut root = record("Root", "a", "a@example.com", &[], "mail");
        root.sent_at = Some(utc(2019, 6, 1));
        let mut records = [leaf, mid, root];
        assign_thread_keys(&mut records);
        let expected = conversation_key("", "Root", "a", "mail");
        assert_eq!(records[0].conversation_key, expected);
        assert_eq!(records[1].conversation_key, expected);
        assert_eq!(records[2].conversation_key, expected);
    }

    #[test]
    fn test_duplicate_internet_message_id_last_threadable_wins() {
        let first = record("Old", "a", "dup@example.com", &[], "mail");
        let second = record("New", "c", "dup@example.com", &[], "mail");
        let reply = record(
            "Reply",
            "b",
            "reply@example.com",
            &["dup@example.com"],
            "mail",
        );
        let mut records = [first, second, reply];
        assign_thread_keys(&mut records);
        assert_ne!(records[0].conversation_key, records[1].conversation_key);
        assert_eq!(records[1].conversation_key, records[2].conversation_key);
        assert_eq!(
            records[1].conversation_key,
            conversation_key("", "New", "c", "mail")
        );
    }

    #[test]
    fn test_empty_internet_message_id_does_not_link() {
        let one = record("One", "a", "", &[], "mail");
        let two = record("Two", "b", "", &[""], "mail");
        let mut records = [one, two];
        assign_thread_keys(&mut records);
        assert_ne!(records[0].conversation_key, records[1].conversation_key);
        assert_eq!(
            records[0].conversation_key,
            conversation_key("", "One", "a", "mail")
        );
    }

    #[test]
    fn test_group_threads_keeps_encounter_order() {
        let budget = record("Budget", "1", "1@example.com", &[], "mail");
        let note = record("Budget", "note", "note@example.com", &[], "note");
        let reply = record("Re: Budget", "3", "3@example.com", &[], "mail");
        let mut records = [budget, note, reply];
        assign_thread_keys(&mut records);
        let grouped = group_threads(&records);
        assert_eq!(grouped.get(&records[0].conversation_key), Some(&vec![0, 2]));
        assert_eq!(records[1].conversation_key, "solo:note");
        assert_eq!(grouped.get(&records[1].conversation_key), Some(&vec![1]));
        assert_eq!(
            records[0].conversation_key,
            conversation_key("", "Budget", "1", "mail")
        );

        let mut empty: [crate::MessageRecord; 0] = [];
        assign_thread_keys(&mut empty);
        assert!(group_threads(&empty).is_empty());
    }
}
