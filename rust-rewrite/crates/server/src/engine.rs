//! Read a PST or OST with outlook-pst into the same records the Python backend builds.
//!
//! Bodies and attachment bytes are read on demand. The index keeps metadata,
//! a snippet, and search text.

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use encoding_rs::Encoding;
use outlook_pst::ltp::prop_context::{GuidValue, PropertyValue};
use outlook_pst::ltp::table_context::{TableContext, TableRowId};
use outlook_pst::messaging::attachment::{
    AnsiAttachment, Attachment, AttachmentData, AttachmentProperties, UnicodeAttachment,
};
use outlook_pst::messaging::folder::{Folder, FolderProperties};
use outlook_pst::messaging::message::{AnsiMessage, Message, MessageProperties, UnicodeMessage};
use outlook_pst::messaging::named_prop::{NamedPropertyGuid, NamedPropertyId};
use outlook_pst::messaging::store::{AnsiStore, EntryId, Store, UnicodeStore};
use outlook_pst::ndb::node_id::{NodeId, NID_ROOT_FOLDER};
use outlook_pst::{AnsiPstFile, UnicodePstFile};
use pst_core::{AttachmentSummary, FolderRecord, MessageRecord};
use regex::Regex;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::rc::Rc;
use std::sync::OnceLock;

const PSETID_APPOINTMENT: &str = "00062002-0000-0000-c000-000000000046";
const PSETID_TASK: &str = "00062003-0000-0000-c000-000000000046";
const PSETID_ADDRESS: &str = "00062004-0000-0000-c000-000000000046";
const PSETID_COMMON: &str = "00062008-0000-0000-c000-000000000046";
const PS_MAPI: &str = "00020328-0000-0000-c000-000000000046";
const PS_PUBLIC: &str = "00020329-0000-0000-c000-000000000046";
const SEARCH_TEXT_LIMIT: usize = 65_536;
const SEARCH_PEOPLE_LIMIT: usize = 16_000;
const SEARCH_ATTACHMENT_LIMIT: usize = 8_000;

#[derive(Debug)]
pub struct OpenFail {
    pub code: &'static str,
    pub message: String,
    pub http_status: u16,
}

impl OpenFail {
    fn new(code: &'static str, message: impl Into<String>, http_status: u16) -> Self {
        Self { code, message: message.into(), http_status }
    }
}

#[derive(Clone)]
pub struct FlatFolder {
    pub id: String,
    pub child_ids: Vec<String>,
    pub node: u32,
    pub record: FolderRecord,
}

pub struct Catalog {
    pub folders: HashMap<String, FlatFolder>,
    pub roots: Vec<String>,
    pub total: usize,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
pub struct RawBody {
    pub kind: String,
    pub html: String,
    pub text: String,
    pub headers: String,
}

pub struct Session {
    opened: Opened,
    named: NamedMap,
    pub encryption: String,
    pub password_protected: Option<bool>,
}

enum Opened {
    Unicode(Rc<UnicodeStore>),
    Ansi(Rc<AnsiStore>),
}

enum Held {
    Unicode(Rc<UnicodeMessage>),
    Ansi(Rc<AnsiMessage>),
}

struct NamedMap {
    by_lid: HashMap<(String, u32), u16>,
}

impl NamedMap {
    fn empty() -> Self {
        Self { by_lid: HashMap::new() }
    }

    fn id(&self, guid: &str, lid: u32, fallback: u16) -> u16 {
        self.by_lid.get(&(guid.to_string(), lid)).copied().unwrap_or(fallback)
    }
}

impl Opened {
    fn store(&self) -> &dyn Store {
        match self {
            Opened::Unicode(store) => store.as_ref(),
            Opened::Ansi(store) => store.as_ref(),
        }
    }

    fn entry(&self, node: u32) -> Result<EntryId, String> {
        self.store().properties().make_entry_id(NodeId::from(node)).map_err(|err| err.to_string())
    }

    fn message(&self, node: u32) -> Result<Held, String> {
        let entry = self.entry(node)?;
        match self {
            Opened::Unicode(store) => {
                UnicodeMessage::read(store.clone(), &entry, None).map(Held::Unicode).map_err(|err| err.to_string())
            }
            Opened::Ansi(store) => {
                AnsiMessage::read(store.clone(), &entry, None).map(Held::Ansi).map_err(|err| err.to_string())
            }
        }
    }
}

impl Held {
    fn message(&self) -> &dyn Message {
        match self {
            Held::Unicode(message) => message.as_ref(),
            Held::Ansi(message) => message.as_ref(),
        }
    }

    fn attachments(&self, code_page: u32) -> Vec<AttachmentSummary> {
        let Some(table) = self.message().attachment_table() else {
            return Vec::new();
        };
        let ids = row_ids(table.as_ref());
        ids.into_iter()
            .enumerate()
            .map(|(index, node)| {
                let opened = match self {
                    Held::Unicode(message) => UnicodeAttachment::read(message.clone(), NodeId::from(node), None)
                        .map(|item| item as Rc<dyn Attachment>),
                    Held::Ansi(message) => AnsiAttachment::read(message.clone(), NodeId::from(node), None)
                        .map(|item| item as Rc<dyn Attachment>),
                };
                match opened {
                    Ok(item) => summary_from(index, item.properties(), item.data(), code_page),
                    Err(_) => {
                        let fallback = table_row_map(
                            table.as_ref(),
                            TableRowId::new(node),
                            &[0x3707, 0x3704, 0x3001, 0x370E, 0x3712, 0x0E20],
                        );
                        summary_from_lookup(index, |id| fallback.get(&id), None, code_page)
                    }
                }
            })
            .collect()
    }

    fn bytes(&self, index: usize) -> Result<Vec<u8>, String> {
        let ids = attachment_ids(self.message());
        let node = *ids.get(index).ok_or_else(|| "attachment missing".to_string())?;
        let opened = match self {
            Held::Unicode(message) => UnicodeAttachment::read(message.clone(), NodeId::from(node), None)
                .map(|item| item as Rc<dyn Attachment>)
                .map_err(|err| err.to_string())?,
            Held::Ansi(message) => AnsiAttachment::read(message.clone(), NodeId::from(node), None)
                .map(|item| item as Rc<dyn Attachment>)
                .map_err(|err| err.to_string())?,
        };
        Ok(match opened.data() {
            Some(AttachmentData::Binary(value)) => value.buffer().to_vec(),
            _ => Vec::new(),
        })
    }
}

impl Session {
    pub fn open(path: &Path) -> Result<(Self, Catalog), OpenFail> {
        let header = validate(path)?;
        let opened = match header.version {
            14 | 15 => AnsiPstFile::open(path)
                .and_then(|file| AnsiStore::read(Rc::new(file)))
                .map(Opened::Ansi)
                .map_err(open_fail_from_io)?,
            _ => UnicodePstFile::open(path)
                .and_then(|file| UnicodeStore::read(Rc::new(file)))
                .map(Opened::Unicode)
                .map_err(open_fail_from_io)?,
        };
        let store = opened.store();
        let named = NamedMap::load(store);
        let password_protected = password_flag(store);
        let mut warnings = Vec::new();
        let root_entry = store.properties().make_entry_id(NID_ROOT_FOLDER).map_err(open_fail_from_io)?;
        let root = store.open_folder(&root_entry).map_err(open_fail_from_io)?;
        let mut folders = HashMap::new();
        let roots = scan(store, root.as_ref(), None, "", &mut folders, &mut warnings);
        let total = folders.values().map(|folder| folder.record.message_count).sum();
        let session = Self { opened, named, encryption: header.encryption, password_protected };
        Ok((session, Catalog { folders, roots, total, warnings }))
    }

    pub fn message_ids(&self, folder_node: u32) -> Result<Vec<u32>, String> {
        let folder = self.opened.store().open_folder(&self.opened.entry(folder_node)?).map_err(|err| err.to_string())?;
        Ok(folder.contents_table().map(|table| row_ids(table.as_ref())).unwrap_or_default())
    }

    pub fn read_message(&self, folder: &FlatFolder, index: usize, node: u32) -> Result<MessageRecord, String> {
        let held = self.opened.message(node)?;
        Ok(build_record(&held, &self.named, folder, index, node))
    }

    pub fn read_body(&self, node: u32) -> Result<RawBody, String> {
        let held = self.opened.message(node)?;
        let props = held.message().properties();
        let code_page = code_page(props);
        let headers = unfold_headers(&prop_text_any(props, &[0x007D, 0x64F0], code_page));
        let (kind, html, text) = read_body(props, code_page);
        Ok(RawBody { kind, html, text, headers })
    }

    pub fn read_bytes(&self, node: u32, index: usize) -> Result<Vec<u8>, String> {
        self.opened.message(node)?.bytes(index)
    }
}

#[derive(Debug)]
struct HeaderInfo {
    version: u16,
    encryption: String,
}

fn open_fail_from_io(err: std::io::Error) -> OpenFail {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        OpenFail::new("permission_denied", "The archive is not readable. Check its file permissions.", 403)
    } else {
        OpenFail::new(
            "corrupt_archive",
            "The parser could not open this archive. It may be damaged or unsupported. Try a complete copy or repair a copy with Outlook SCANPST; your open archives are unchanged.",
            422,
        )
    }
}

fn read_exact_or_eof(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(count) => total += count,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(total)
}

fn validate(path: &Path) -> Result<HeaderInfo, OpenFail> {
    let suffix = path.extension().and_then(|ext| ext.to_str()).unwrap_or("").to_ascii_lowercase();
    if suffix != "pst" && suffix != "ost" {
        return Err(OpenFail::new("invalid_format", "Select an Outlook .pst or .ost file.", 422));
    }
    let mut file = File::open(path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => OpenFail::new("not_found", "That archive no longer exists. Check its location.", 404),
        std::io::ErrorKind::PermissionDenied => {
            OpenFail::new("permission_denied", "The archive is not readable. Check its file permissions.", 403)
        }
        _ => OpenFail::new("unreadable_file", "The archive cannot be read. Select a local file and check access permissions.", 422),
    })?;
    let mut header = [0u8; 564];
    let read = read_exact_or_eof(&mut file, &mut header).map_err(|err| match err.kind() {
        std::io::ErrorKind::PermissionDenied => {
            OpenFail::new("permission_denied", "The archive is not readable. Check its file permissions.", 403)
        }
        _ => OpenFail::new("unreadable_file", "The archive cannot be read. Select a local file and check access permissions.", 422),
    })?;
    if &header[..4.min(read)] != b"!BDN" {
        return Err(OpenFail::new("invalid_format", "This is not an Outlook PST/OST archive, or its file header is damaged.", 422));
    }
    if read < 12 {
        return Err(OpenFail::new(
            "corrupt_archive",
            "The archive is truncated. Restore a complete copy or repair a copy with Outlook SCANPST.",
            422,
        ));
    }
    let version = u16::from_le_bytes([header[10], header[11]]);
    if !matches!(version, 14 | 15 | 23 | 36) {
        return Err(OpenFail::new(
            "unsupported_version",
            format!("This archive format (version {version}) is not supported by the parser."),
            422,
        ));
    }
    let minimum = if matches!(version, 14 | 15) { 512 } else { 564 };
    if read < minimum {
        return Err(OpenFail::new(
            "corrupt_archive",
            "The archive is truncated. Restore a complete copy or repair a copy with Outlook SCANPST.",
            422,
        ));
    }
    let encryption_at = if matches!(version, 14 | 15) { 0x1CD } else { 0x201 };
    let encryption = header[encryption_at];
    let encryption = match encryption {
        0 => "none",
        1 => "compressible",
        2 => "high",
        _ => {
            return Err(OpenFail::new(
                "unsupported_encryption",
                "This archive uses an unsupported encryption method, or has a damaged header. Export a new PST with Outlook.",
                422,
            ))
        }
    };
    Ok(HeaderInfo { version, encryption: encryption.to_string() })
}

fn password_flag(store: &dyn Store) -> Option<bool> {
    match store.properties().get(0x67FF)? {
        PropertyValue::Integer16(value) => Some(*value != 0),
        PropertyValue::Integer32(value) => Some(*value != 0),
        PropertyValue::Integer64(value) => Some(*value != 0),
        PropertyValue::Boolean(value) => Some(*value),
        _ => None,
    }
}

fn folder_code_page(props: &FolderProperties) -> u32 {
    props
        .get(0x3FFD)
        .or_else(|| props.get(0x3FDE))
        .and_then(prop_integer)
        .filter(|value| *value > 0)
        .unwrap_or(1252) as u32
}

fn scan(
    store: &dyn Store,
    folder: &dyn Folder,
    parent_id: Option<String>,
    parent_path: &str,
    folders: &mut HashMap<String, FlatFolder>,
    warnings: &mut Vec<String>,
) -> Vec<String> {
    let ids = folder.hierarchy_table().map(|table| row_ids(table.as_ref())).unwrap_or_default();
    let mut child_ids = Vec::new();
    for (index, node) in ids.into_iter().enumerate() {
        let entry = match store.properties().make_entry_id(NodeId::from(node)) {
            Ok(entry) => entry,
            Err(err) => {
                warnings.push(format!("Folder {} could not be read ({err})", index + 1));
                continue;
            }
        };
        let sub = match store.open_folder(&entry) {
            Ok(sub) => sub,
            Err(err) => {
                warnings.push(format!("Folder {} could not be read ({err})", index + 1));
                continue;
            }
        };
        let folder_cp = folder_code_page(sub.properties());
        let raw_name = sub.properties().get(0x3001).and_then(|value| prop_string(value, folder_cp)).unwrap_or_default();
        let mut name = clean_text(&raw_name);
        if name.is_empty() {
            name = format!("Folder {}", index + 1);
        }
        let path = if parent_path.is_empty() { name.clone() } else { format!("{parent_path}/{name}") };
        // Python derives ids from the parent id, the sibling index, and the name.
        let id = digest("f", &format!("{}:{}:{}", parent_id.as_deref().unwrap_or("None"), index, name), 16);
        let message_count = sub.contents_table().map(|table| row_ids(table.as_ref()).len()).unwrap_or(0);
        let grandchildren = scan(store, sub.as_ref(), Some(id.clone()), &path, folders, warnings);
        child_ids.push(id.clone());
        folders.insert(
            id.clone(),
            FlatFolder {
                id: id.clone(),
                child_ids: grandchildren,
                node,
                record: FolderRecord {
                    id,
                    name,
                    path,
                    parent_id: parent_id.clone(),
                    index_path: Vec::new(),
                    children: Vec::new(),
                    message_count,
                    unread_count: 0,
                    kind_counts: std::collections::BTreeMap::new(),
                },
            },
        );
    }
    child_ids
}

fn row_ids(table: &dyn TableContext) -> Vec<u32> {
    // pypff walks rows in row-index BTH storage order. That order differs from
    // both physical row order and numeric id order depending on the producer.
    table.row_ids_in_index_order().into_iter().map(u32::from).collect()
}

fn digest(prefix: &str, value: &str, length: usize) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha1::digest(value.as_bytes());
    let mut output = String::with_capacity(prefix.len() + 1 + length);
    output.push_str(prefix);
    output.push('_');
    for byte in digest.iter() {
        if output.len() >= prefix.len() + 1 + length {
            break;
        }
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

fn attachment_ids(message: &dyn Message) -> Vec<u32> {
    message.attachment_table().map(|table| row_ids(table.as_ref())).unwrap_or_default()
}

fn build_record(held: &Held, named: &NamedMap, folder: &FlatFolder, index: usize, node: u32) -> MessageRecord {
    let message = held.message();
    let props = message.properties();
    let code_page = code_page(props);
    let message_class = {
        let value = clean_text(&prop_text(props, 0x001A, code_page));
        if value.is_empty() { "IPM.Note".to_string() } else { value }
    };
    let kind = kind_of(&message_class);
    let id = digest("m", &format!("{}:{}", folder.id, index), 16);
    let mut subject = clean_text(&strip_subject_prefix(&prop_text(props, 0x0037, code_page)));
    if subject.is_empty() {
        subject = clean_text(&prop_text(props, 0x0070, code_page));
    }
    if subject.is_empty() {
        subject = "(No subject)".to_string();
    }
    if matches!(kind.as_str(), "mail" | "meeting") {
        subject = strip_display_prefix(&subject);
    }
    let conversation_topic = clean_text(&prop_text(props, 0x0070, code_page));
    let headers = unfold_headers(&prop_text_any(props, &[0x007D, 0x64F0], code_page));
    let sender_name = clean_text(&prop_text_any(props, &[0x0C1A, 0x0042, 0x3FF8, 0x8014], code_page));
    let sender_email = resolve_sender_email(props, &headers, code_page);
    let (mut to, mut cc) = (header_addresses(&headers, "To"), header_addresses(&headers, "Cc"));
    if to.iter().all(|item| !item.contains('<')) {
        to = Vec::new();
    }
    if cc.iter().all(|item| !item.contains('<')) {
        cc = Vec::new();
    }
    if to.is_empty() || cc.is_empty() {
        let (table_to, table_cc) = recipients(message, code_page);
        if to.is_empty() {
            to = if table_to.is_empty() { header_addresses(&headers, "To") } else { table_to };
            if to.is_empty() {
                to = split_address_list(&prop_text(props, 0x0E04, code_page), ";");
            }
        }
        if cc.is_empty() {
            cc = if table_cc.is_empty() { header_addresses(&headers, "Cc") } else { table_cc };
            if cc.is_empty() {
                cc = split_address_list(&prop_text(props, 0x0E03, code_page), ";");
            }
        }
    }
    let received = prop_time_any(props, &[0x0E06, 0x0039]);
    let sent = prop_time_any(props, &[0x0039, 0x0F0A, 0x3007]).or(received);
    let flags = prop_int(props, 0x0E07).unwrap_or(1);
    let importance_value = prop_int(props, 0x0017);
    let importance = if importance_value == Some(0) {
        "low"
    } else if importance_value == Some(2) {
        "high"
    } else {
        "normal"
    };
    let size = prop_int(props, 0x0E08).unwrap_or(0).max(0);
    let attachments = held.attachments(code_page);
    let (body_kind, html, text) = read_body(props, code_page);
    let plain = if !html.is_empty() {
        pst_core::render::to_plain_text(&html)
    } else if body_kind == "empty" {
        String::new()
    } else {
        text
    };
    let mut record = MessageRecord::blank();
    record.id = id.clone();
    record.node = node;
    record.folder_id = folder.id.clone();
    record.folder_path = folder.record.path.clone();
    record.index = index;
    record.subject = subject.clone();
    record.sender_name = if !sender_name.is_empty() {
        sender_name.clone()
    } else if !sender_email.is_empty() {
        sender_email.clone()
    } else {
        "Unknown sender".to_string()
    };
    record.sender_email = sender_email.clone();
    record.to = to.clone();
    record.cc = cc.clone();
    record.sent_at = sent;
    record.received_at = received;
    record.is_read = flags & 1 != 0;
    record.importance = importance.to_string();
    record.kind = kind.clone();
    record.message_class = message_class;
    record.size = size;
    record.body_kind = body_kind;
    record.internet_message_id = prop_text(props, 0x1035, code_page).trim().trim_matches(|ch| ch == '<' || ch == '>').to_string();
    record.conversation_topic = conversation_topic.clone();
    record.references = message_ids_from_headers(&headers);
    record.snippet = pst_core::render::summarize(&plain);
    fill_kind_fields(&mut record, props, named, code_page);
    let file_names: Vec<String> = attachments.iter().filter(|item| !item.inline).map(|item| item.name.clone()).collect();
    record.has_attachments = !file_names.is_empty();
    record.attachment_names = file_names.into_iter().take(6).collect();
    record.attachments = attachments;
    record.conversation_key = pst_core::thread::conversation_key(&conversation_topic, &subject, &id, &kind);
    record.search_text = search_blob(&record, &sender_name, &plain);
    record
}

fn fill_kind_fields(record: &mut MessageRecord, props: &MessageProperties, named: &NamedMap, code_page: u32) {
    let text = |guid, lid, fallback| clean_text(&prop_text(props, named.id(guid, lid, fallback), code_page));
    let number = |guid, lid, fallback| prop_int(props, named.id(guid, lid, fallback));
    let when = |guid, lid, fallback| prop_time(props, named.id(guid, lid, fallback));
    match record.kind.as_str() {
        "appointment" | "meeting" => {
            record.start_at = when(PSETID_APPOINTMENT, 0x820D, 0x8004).or_else(|| prop_time(props, 0x0060));
            record.end_at = when(PSETID_APPOINTMENT, 0x820E, 0x8005).or_else(|| prop_time(props, 0x0061));
            record.location = text(PSETID_APPOINTMENT, 0x8208, 0x80EB);
            record.organizer = clean_text(&prop_text_any(props, &[0x0C1A, 0x0042], code_page));
            record.is_recurring = number(PSETID_APPOINTMENT, 0x8223, 0x8001).unwrap_or(0) != 0;
            record.is_all_day = number(PSETID_APPOINTMENT, 0x8215, 0x80E9).unwrap_or(0) != 0;
            if record.is_recurring {
                let description = text(PSETID_APPOINTMENT, 0x8232, 0x810A);
                record.recurrence = pst_core::recurrence::parse(&description).and_then(|rule| serde_json::to_value(rule).ok());
            }
        }
        "task" => {
            record.start_at = when(PSETID_TASK, 0x8104, 0x805B).or_else(|| when(PSETID_COMMON, 0x8516, 0x810E));
            record.end_at = when(PSETID_TASK, 0x8105, 0x8054).or_else(|| when(PSETID_COMMON, 0x8517, 0x8053));
            record.completed_at = when(PSETID_TASK, 0x810F, 0x8010);
            let status = number(PSETID_TASK, 0x8101, 0x801C);
            record.task_status = match status {
                Some(0) => "Not started",
                Some(1) => "In progress",
                Some(2) => "Complete",
                Some(3) => "Waiting on someone",
                Some(4) => "Deferred",
                _ => "",
            }
            .to_string();
            if let Some(percent) = prop_float(props, named.id(PSETID_TASK, 0x8102, 0x801A)) {
                record.task_percent = Some(clamp_task_percent(percent));
            }
            record.is_complete = number(PSETID_TASK, 0x811C, 0x8018).unwrap_or(0) != 0;
            if status == Some(2) {
                record.is_complete = true;
                if record.task_percent.is_none() {
                    record.task_percent = Some(100.0);
                }
            }
            record.task_owner = text(PSETID_TASK, 0x811F, 0x8014);
            record.organizer = record.task_owner.clone();
            record.is_recurring = number(PSETID_TASK, 0x8126, 0x802B).unwrap_or(0) != 0;
            record.flag_status = clean_text(&prop_text(props, 0x1090, code_page));
        }
        "contact" => {
            let given = clean_text(&prop_text(props, 0x3A06, code_page));
            let surname = clean_text(&prop_text(props, 0x3A11, code_page));
            let mut name = clean_text(&prop_text(props, 0x3001, code_page));
            if name.is_empty() || name.contains(',') {
                name = [given, surname].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
                if name.is_empty() {
                    name = record.subject.clone();
                }
            }
            record.contact_name = name;
            let email = text(PSETID_ADDRESS, 0x8084, 0x81C0);
            record.contact_email = if email.is_empty() { text(PSETID_ADDRESS, 0x8083, 0x81B8) } else { email };
            record.contact_phone = clean_text(&prop_text(props, 0x3A08, code_page));
            record.contact_mobile = clean_text(&prop_text(props, 0x3A1C, code_page));
            record.contact_company = clean_text(&prop_text(props, 0x3A16, code_page));
            record.contact_title = clean_text(&prop_text(props, 0x3A17, code_page));
            record.contact_department = clean_text(&prop_text(props, 0x3A18, code_page));
            record.contact_office = clean_text(&prop_text(props, 0x3A19, code_page));
            record.contact_manager = clean_text(&prop_text(props, 0x3A4E, code_page));
        }
        _ => {}
    }
}

fn clamp_task_percent(percent: f64) -> f64 {
    if percent.is_nan() { 0.0 } else { percent.clamp(0.0, 1.0) * 100.0 }
}

fn search_blob(record: &MessageRecord, raw_sender_name: &str, plain: &str) -> String {
    let people = limit_chars(&record.to.iter().chain(record.cc.iter()).cloned().collect::<Vec<_>>().join(" "), SEARCH_PEOPLE_LIMIT);
    let names = limit_chars(&record.attachments.iter().map(|item| item.name.as_str()).collect::<Vec<_>>().join(" "), SEARCH_ATTACHMENT_LIMIT);
    let joined = [
        record.subject.as_str(),
        record.conversation_topic.as_str(),
        raw_sender_name,
        record.sender_email.as_str(),
        people.as_str(),
        names.as_str(),
        record.contact_name.as_str(),
        record.contact_email.as_str(),
        record.contact_company.as_str(),
        record.contact_title.as_str(),
        record.contact_department.as_str(),
        record.task_status.as_str(),
        record.task_owner.as_str(),
        record.location.as_str(),
        limit_chars(plain, SEARCH_TEXT_LIMIT).as_str(),
    ]
    .join(" ");
    pst_core::casefold(&joined)
}

fn read_body(props: &MessageProperties, code_page: u32) -> (String, String, String) {
    let html = match props.get(0x1013) {
        Some(PropertyValue::Binary(value)) => as_text(value.buffer()),
        Some(_) => prop_text(props, 0x1013, code_page),
        None => String::new(),
    };
    if !html.is_empty() {
        return ("html".into(), html, String::new());
    }
    let text = {
        let primary = prop_text(props, 0x1000, code_page);
        if primary.is_empty() { clean_text(&prop_text(props, 0x3FD9, code_page)) } else { primary }
    };
    if !text.is_empty() {
        return ("text".into(), String::new(), text);
    }
    if let Some(PropertyValue::Binary(value)) = props.get(0x1009) {
        let raw = decompress_rtf(value.buffer());
        if !raw.is_empty() {
            let latin: String = raw.iter().map(|byte| char::from(*byte)).collect();
            return ("rtf".into(), String::new(), pst_core::render::rtf_to_text(&latin));
        }
    }
    ("empty".into(), String::new(), String::new())
}

fn summary_from(index: usize, props: &AttachmentProperties, data: Option<&AttachmentData>, code_page: u32) -> AttachmentSummary {
    summary_from_lookup(index, |id| props.get(id), data, code_page)
}

fn summary_from_lookup<'a>(
    index: usize,
    get: impl Fn(u16) -> Option<&'a PropertyValue>,
    data: Option<&AttachmentData>,
    code_page: u32,
) -> AttachmentSummary {
    let text_of = |id| get(id).and_then(|value| prop_string(value, code_page)).unwrap_or_default();
    let name = [0x3707, 0x3704, 0x3001]
        .into_iter()
        .find_map(|id| {
            let text = clean_text(&text_of(id));
            (!text.is_empty()).then_some(text)
        })
        .unwrap_or_else(|| format!("Attachment {}", index + 1));
    let mut mime = clean_text(&text_of(0x370E));
    if mime.is_empty() {
        mime = "application/octet-stream".to_string();
    }
    let content_id = strip_brackets(&text_of(0x3712));
    let size = get(0x0E20)
        .and_then(prop_integer)
        .or_else(|| match data {
            Some(AttachmentData::Binary(value)) => Some(value.buffer().len() as i64),
            _ => None,
        })
        .unwrap_or(0);
    AttachmentSummary { id: format!("a{index}"), name, size, mime_type: mime, content_id, inline: false }
        .with_inline()
}

trait InlineFlag {
    fn with_inline(self) -> Self;
}

impl InlineFlag for AttachmentSummary {
    fn with_inline(mut self) -> Self {
        self.inline = !self.content_id.is_empty();
        self
    }
}

impl NamedMap {
    fn load(store: &dyn Store) -> Self {
        let Ok(map) = store.named_property_map() else { return Self::empty() };
        let props = map.properties();
        let Ok(entries) = props.stream_entry() else { return Self::empty() };
        let guids = props.stream_guid().unwrap_or_default();
        let mut by_lid = HashMap::new();
        for entry in entries {
            let local = entry.prop_id();
            let guid = match entry.guid() {
                NamedPropertyGuid::None => continue,
                NamedPropertyGuid::Mapi => PS_MAPI.to_string(),
                NamedPropertyGuid::PublicStrings => PS_PUBLIC.to_string(),
                NamedPropertyGuid::GuidIndex(index) => match guids.get(index as usize) {
                    Some(guid) => format_guid(guid),
                    None => continue,
                },
            };
            match entry.id() {
                NamedPropertyId::Number(lid) => {
                    by_lid.insert((guid, lid), local);
                }
                NamedPropertyId::StringOffset(offset) => {
                    by_lid.insert((PS_PUBLIC.to_string(), offset), local);
                }
            }
        }
        Self { by_lid }
    }
}

fn format_guid(guid: &GuidValue) -> String {
    let data = guid.data4();
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid.data1(),
        guid.data2(),
        guid.data3(),
        data[0],
        data[1],
        data[2],
        data[3],
        data[4],
        data[5],
        data[6],
        data[7]
    )
}

fn code_page(props: &MessageProperties) -> u32 {
    prop_int(props, 0x3FFD).or_else(|| prop_int(props, 0x3FDE)).filter(|value| *value > 0).unwrap_or(1252) as u32
}

fn prop_text(props: &MessageProperties, id: u16, code_page: u32) -> String {
    props.get(id).and_then(|value| prop_string(value, code_page)).unwrap_or_default()
}

fn prop_text_any(props: &MessageProperties, ids: &[u16], code_page: u32) -> String {
    ids.iter().find_map(|id| {
        let text = prop_text(props, *id, code_page);
        (!text.is_empty()).then_some(text)
    }).unwrap_or_default()
}

fn prop_int(props: &MessageProperties, id: u16) -> Option<i64> {
    props.get(id).and_then(prop_integer)
}

fn prop_float(props: &MessageProperties, id: u16) -> Option<f64> {
    prop_float_value(props.get(id)?)
}

fn prop_float_value(value: &PropertyValue) -> Option<f64> {
    match value {
        PropertyValue::Floating64(value) => Some(*value),
        PropertyValue::Floating32(value) => Some(*value as f64),
        PropertyValue::Binary(value) => {
            let bytes: [u8; 8] = value.buffer().try_into().ok()?;
            Some(f64::from_le_bytes(bytes))
        }
        _ => None,
    }
}

fn prop_time(props: &MessageProperties, id: u16) -> Option<DateTime<Utc>> {
    match props.get(id)? {
        PropertyValue::Time(value) => filetime_to_datetime(*value),
        PropertyValue::Integer64(value) => filetime_to_datetime(*value),
        _ => None,
    }
}

fn prop_time_any(props: &MessageProperties, ids: &[u16]) -> Option<DateTime<Utc>> {
    ids.iter().find_map(|id| prop_time(props, *id))
}

fn prop_integer(value: &PropertyValue) -> Option<i64> {
    match value {
        PropertyValue::Integer16(value) => Some(i64::from(*value)),
        PropertyValue::Integer32(value) => Some(i64::from(*value)),
        PropertyValue::Integer64(value) => Some(*value),
        PropertyValue::Boolean(value) => Some(if *value { 1 } else { 0 }),
        _ => None,
    }
}

fn prop_string(value: &PropertyValue, code_page: u32) -> Option<String> {
    let text = match value {
        PropertyValue::Unicode(value) => String::from_utf16_lossy(value.buffer()).trim_end_matches('\0').to_string(),
        PropertyValue::String8(value) => decode(value.buffer(), code_page),
        PropertyValue::Binary(value) => as_text(value.buffer()),
        _ => return None,
    };
    Some(text.trim_end_matches('\0').to_string())
}

fn decode(bytes: &[u8], code_page: u32) -> String {
    let trimmed = trim_nuls(bytes);
    if code_page == 0 || code_page == 1252 {
        if let Ok(text) = std::str::from_utf8(trimmed) {
            return text.trim_end_matches('\0').to_string();
        }
    }
    let encoding = Encoding::for_label(charset_label(code_page).as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252);
    encoding.decode(trimmed).0.trim_end_matches('\0').to_string()
}

fn charset_label(code_page: u32) -> String {
    match code_page {
        65001 | 20127 => "utf-8".into(),
        1200 => "utf-16le".into(),
        874 => "windows-874".into(),
        932 => "shift_jis".into(),
        936 => "gbk".into(),
        949 => "euc-kr".into(),
        950 => "big5".into(),
        1250..=1258 => format!("windows-{code_page}"),
        10000 => "macintosh".into(),
        20866 => "koi8-r".into(),
        28591..=28599 => format!("iso-8859-{}", code_page - 28590),
        _ => "windows-1252".into(),
    }
}

fn as_text(value: &[u8]) -> String {
    if value.starts_with(&[0xFF, 0xFE]) {
        return utf16(value, true).trim_start_matches('\u{feff}').trim_end_matches('\0').to_string();
    }
    if value.starts_with(&[0xFE, 0xFF]) {
        return utf16(value, false).trim_start_matches('\u{feff}').trim_end_matches('\0').to_string();
    }
    let trimmed = trim_nuls(value);
    let head = &trimmed[..trimmed.len().min(200)];
    if head.contains(&0) {
        let odd = head.iter().skip(1).step_by(2).filter(|byte| **byte == 0).count();
        let even = head.iter().step_by(2).filter(|byte| **byte == 0).count();
        return utf16(value, odd >= even).trim_end_matches('\0').to_string();
    }
    String::from_utf8(trimmed.to_vec()).unwrap_or_else(|_| decode(trimmed, 1252))
}

#[allow(clippy::chunks_exact_to_as_chunks)]
fn utf16(bytes: &[u8], little: bool) -> String {
    let chunks = bytes.chunks_exact(2);
    let has_odd = !chunks.remainder().is_empty();
    let units = chunks
        .map(|chunk| if little { u16::from_le_bytes([chunk[0], chunk[1]]) } else { u16::from_be_bytes([chunk[0], chunk[1]]) })
        .collect::<Vec<_>>();
    let mut out = String::from_utf16_lossy(&units);
    if has_odd {
        out.push('\u{FFFD}');
    }
    out
}

fn trim_nuls(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().rposition(|byte| *byte != 0).map(|index| index + 1).unwrap_or(0);
    &bytes[..end]
}

pub fn filetime_to_datetime(value: i64) -> Option<DateTime<Utc>> {
    if value < 1_000_000_000_000_000 {
        return None;
    }
    let naive = NaiveDate::from_ymd_opt(1601, 1, 1)?.and_hms_opt(0, 0, 0)?;
    let naive = naive.checked_add_signed(Duration::microseconds(value / 10))?;
    Some(Utc.from_utc_datetime(&naive))
}

fn kind_of(message_class: &str) -> String {
    match message_class {
        "IPM.Note" => "mail",
        "IPM.Schedule.Meeting.Request"
        | "IPM.Schedule.Meeting.Resp.Pos"
        | "IPM.Schedule.Meeting.Resp.Neg"
        | "IPM.Schedule.Meeting.Resp.Tent"
        | "IPM.Schedule.Meeting.Canceled" => "meeting",
        "IPM.Appointment" => "appointment",
        "IPM.Contact" => "contact",
        "IPM.Task" => "task",
        "IPM.StickyNote" => "note",
        _ => {
            for (prefix, kind) in [
                ("IPM.Schedule.Meeting", "meeting"),
                ("IPM.Appointment", "appointment"),
                ("IPM.Contact", "contact"),
                ("IPM.Task", "task"),
                ("IPM.StickyNote", "note"),
                ("IPM.Note", "mail"),
            ] {
                if message_class.starts_with(prefix) {
                    return kind.to_string();
                }
            }
            "other"
        }
    }
    .to_string()
}

fn clean_text(value: &str) -> String {
    let value = value.trim_matches('\0');
    leading_controls().replace(value, "").trim().trim_matches('\0').to_string()
}

fn strip_subject_prefix(text: &str) -> String {
    let mut chars = text.chars();
    if chars.next() != Some('\u{1}') {
        return text.to_string();
    }
    let length = chars.next().map(|ch| ch as usize).unwrap_or(0);
    chars.skip(length.saturating_sub(1)).collect()
}

fn strip_display_prefix(subject: &str) -> String {
    let mut subject = subject.to_string();
    while let Some(found) = display_prefix().find(&subject) {
        if found.start() != 0 {
            break;
        }
        subject = subject[found.end()..].trim().to_string();
    }
    subject
}

fn resolve_sender_email(props: &MessageProperties, headers: &str, code_page: u32) -> String {
    for id in [0x5D01, 0x5D02, 0x39FE, 0x0C1F, 0x4023] {
        let candidate = strip_brackets(&prop_text(props, id, code_page));
        if looks_like_email(&candidate) {
            return candidate;
        }
    }
    resolve_sender_email_from_headers(headers)
}

fn resolve_sender_email_from_headers(headers: &str) -> String {
    let from = header_addresses(headers, "From");
    let from = if from.is_empty() { header_addresses(headers, "Sender") } else { from };
    if let Some(first) = from.first() {
        let candidate = if let Some(caps) = angle_email_pattern().captures(first) {
            strip_brackets(&caps[1])
        } else {
            strip_brackets(first)
        };
        if looks_like_email(&candidate) {
            return candidate;
        }
    }
    String::new()
}

fn recipients(message: &dyn Message, code_page: u32) -> (Vec<String>, Vec<String>) {
    let Some(table) = message.recipient_table() else { return (Vec::new(), Vec::new()) };
    let rows = table_map(table.as_ref(), &[0x0C15, 0x3001, 0x3003, 0x39FE]);
    let (mut to, mut cc) = (Vec::new(), Vec::new());
    for (_, values) in rows {
        let kind = values.get(&0x0C15).and_then(prop_integer).map(|value| value & 0xF);
        if kind == Some(3) {
            continue;
        }
        let address = strip_brackets(&values.get(&0x39FE).and_then(|value| prop_string(value, code_page)).filter(|text| !text.is_empty()).unwrap_or_else(
            || values.get(&0x3003).and_then(|value| prop_string(value, code_page)).unwrap_or_default(),
        ));
        let name = values.get(&0x3001).and_then(|value| prop_string(value, code_page)).unwrap_or_default();
        let label = address_label(&name, &address);
        if label.is_empty() {
            continue;
        }
        let target = if kind == Some(2) { &mut cc } else { &mut to };
        if !target.contains(&label) {
            target.push(label);
        }
    }
    (to, cc)
}

fn address_label(name: &str, email: &str) -> String {
    let name = clean_text(name);
    let email = clean_text(email);
    if !name.is_empty() && !email.is_empty() && !name.eq_ignore_ascii_case(&email) {
        format!("\"{name}\" <{email}>")
    } else if !email.is_empty() {
        email
    } else {
        name
    }
}

fn table_row_map(table: &dyn TableContext, row_id: TableRowId, wanted: &[u16]) -> HashMap<u16, PropertyValue> {
    let context = table.context();
    let Ok(row) = table.find_row(row_id) else {
        return HashMap::new();
    };
    let Ok(values) = row.columns(context) else {
        return HashMap::new();
    };
    let mut found = HashMap::new();
    for (index, column) in context.columns().iter().enumerate() {
        if !wanted.contains(&column.prop_id()) {
            continue;
        }
        if let Some(Some(value)) = values.get(index) {
            if let Ok(value) = table.read_column(value, column.prop_type()) {
                found.insert(column.prop_id(), value);
            }
        }
    }
    found
}

fn table_map(table: &dyn TableContext, wanted: &[u16]) -> Vec<(u32, HashMap<u16, PropertyValue>)> {
    table
        .row_ids_in_index_order()
        .into_iter()
        .filter_map(|row_id| {
            let _ = table.find_row(row_id).ok()?;
            Some((u32::from(row_id), table_row_map(table, row_id, wanted)))
        })
        .collect()
}

fn header_addresses(headers: &str, name: &str) -> Vec<String> {
    let value = header_value(headers, name);
    if value.is_empty() { Vec::new() } else { split_address_list(&value, ",;") }
}

fn header_value(headers: &str, name: &str) -> String {
    // Python's `_header_value` uses a lookahead to stop at the next header.
    // Rust's regex engine has no lookaround, so walk the (already unfolded)
    // header block line by line instead.
    let mut found = false;
    let mut value = String::new();
    for line in headers.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.starts_with([' ', '\t']) {
            if let Some((key, rest)) = line.split_once(':') {
                let key = key.trim_end();
                let is_header = !key.is_empty()
                    && key.starts_with(|ch: char| ch.is_ascii_alphabetic())
                    && key.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-');
                if is_header {
                    if found {
                        break;
                    }
                    if key.eq_ignore_ascii_case(name) {
                        found = true;
                        value.push_str(rest);
                        continue;
                    }
                }
            }
        }
        if found {
            value.push(' ');
            value.push_str(line);
        }
    }
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn message_ids_from_headers(headers: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut seen = HashMap::<String, ()>::new();
    for name in ["References", "In-Reply-To"] {
        let value = header_value(headers, name);
        if value.is_empty() {
            continue;
        }
        let found = message_id_pattern().captures_iter(&value).map(|caps| caps[1].to_string()).collect::<Vec<_>>();
        let found = if found.is_empty() {
            value.split_whitespace().filter(|token| token.contains('@')).map(strip_brackets).collect()
        } else {
            found
        };
        for id in found {
            let id = strip_brackets(&id);
            if !id.is_empty() && seen.insert(id.clone(), ()).is_none() {
                ids.push(id);
            }
        }
    }
    ids
}

fn split_address_list(value: &str, separators: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut angle = 0i32;
    for ch in value.chars() {
        if ch == '"' {
            quoted = !quoted;
            current.push(ch);
            continue;
        }
        if !quoted {
            if ch == '<' {
                angle += 1;
            } else if ch == '>' {
                angle = (angle - 1).max(0);
            } else if separators.contains(ch) && angle == 0 {
                push_address(&mut parts, &current);
                current.clear();
                continue;
            }
        }
        current.push(ch);
    }
    push_address(&mut parts, &current);
    parts
}

fn push_address(parts: &mut Vec<String>, value: &str) {
    let cleaned = value.trim().trim_matches(';').trim().to_string();
    if !cleaned.is_empty() {
        parts.push(cleaned);
    }
}

fn unfold_headers(raw: &str) -> String {
    folded_header().replace_all(raw, " ").into_owned()
}

fn looks_like_email(value: &str) -> bool {
    let value = value.trim();
    value.contains('@') && !value.contains('/') && !value.contains(' ')
}

fn strip_brackets(value: &str) -> String {
    value.trim().trim_matches(|ch| ch == '<' || ch == '>').trim().to_string()
}

fn limit_chars(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

fn decompress_rtf(data: &[u8]) -> Vec<u8> {
    if data.starts_with(b"{\\rtf") {
        return data.to_vec();
    }
    if data.len() < 16 {
        return Vec::new();
    }
    let raw_size = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
    let magic = u32::from_le_bytes(data[8..12].try_into().unwrap());
    if magic == 0x414C_454D {
        return data.get(16..16 + raw_size.min(data.len().saturating_sub(16))).unwrap_or_default().to_vec();
    }
    if magic != 0x7546_5A4C {
        return Vec::new();
    }
    let preamble = rtf_preamble();
    let mut dict = vec![0u8; 4096];
    dict[..preamble.len()].copy_from_slice(preamble);
    let mut write_pos = preamble.len();
    let mut output = Vec::with_capacity(raw_size);
    let mut pos = 16;
    while output.len() < raw_size && pos < data.len() {
        let control = data[pos];
        pos += 1;
        for bit in 0..8 {
            if output.len() >= raw_size || pos >= data.len() {
                break;
            }
            if control & (1 << bit) == 0 {
                let byte = data[pos];
                pos += 1;
                output.push(byte);
                dict[write_pos] = byte;
                write_pos = (write_pos + 1) % 4096;
            } else if pos + 1 < data.len() {
                let token = u16::from_be_bytes([data[pos], data[pos + 1]]);
                pos += 2;
                let mut offset = (token >> 4) as usize;
                let length = ((token & 0xF) + 2) as usize;
                for _ in 0..length {
                    if output.len() >= raw_size {
                        break;
                    }
                    let byte = dict[offset % 4096];
                    output.push(byte);
                    dict[write_pos] = byte;
                    write_pos = (write_pos + 1) % 4096;
                    offset = (offset + 1) % 4096;
                }
            }
        }
    }
    output
}

fn rtf_preamble() -> &'static [u8] {
    // The exact 207-byte LZFU dictionary seed used by Outlook compressed RTF.
    b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx"
}

fn leading_controls() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"^[\x00-\x08\x0b\x0c\x0e-\x1f]+").unwrap())
}

fn display_prefix() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*(?:\[[^\]]{1,40}\]\s*)*(?:re|fw|fwd|aw|sv|accepted|declined|tentative|canceled|cancelled|updated|new time|meeting request|automatic reply|out of office)\s*:",
        )
        .unwrap()
    })
}

fn folded_header() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"\r?\n[ \t]+").unwrap())
}

fn message_id_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"<([^<>]+)>").unwrap())
}

fn angle_email_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"<([^>]+)>").unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use outlook_pst::ltp::prop_context::BinaryValue;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_test_dir(label: &str) -> std::path::PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pst-engine-test-{label}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn splits_quoted_header_addresses() {
        let headers = "To: \"Bandaru, Vinay\" <vinay@example.com>, \"Bhise, Vikram\" <vikram@example.com>,\r\n DL Team <team@example.com>\r\nSubject: Hello\r\n";
        let headers = unfold_headers(headers);
        assert_eq!(
            header_addresses(&headers, "To"),
            vec![
                "\"Bandaru, Vinay\" <vinay@example.com>".to_string(),
                "\"Bhise, Vikram\" <vikram@example.com>".to_string(),
                "DL Team <team@example.com>".to_string(),
            ]
        );
    }

    #[test]
    fn filetime_matches_unix_epoch() {
        let parsed = filetime_to_datetime(116_444_736_000_000_000).unwrap();
        assert_eq!(parsed, Utc.with_ymd_and_hms(1970, 1, 1, 0, 0, 0).unwrap());
    }

    #[test]
    fn rtf_preamble_is_the_lzfu_dictionary() {
        assert_eq!(rtf_preamble().len(), 207);
    }

    #[test]
    fn validate_reports_all_error_codes_and_messages() {
        let dir = temp_test_dir("validate");

        let wrong_ext = dir.join("not_pst.txt");
        std::fs::write(&wrong_ext, b"!BDN").unwrap();
        assert_eq!(validate(&wrong_ext).unwrap_err().code, "invalid_format");

        let bad_magic = dir.join("bad_magic.pst");
        std::fs::write(&bad_magic, b"not a PST").unwrap();
        assert_eq!(validate(&bad_magic).unwrap_err().code, "invalid_format");

        let missing = dir.join("missing.pst");
        let missing_err = validate(&missing).unwrap_err();
        assert_eq!(missing_err.code, "not_found");
        assert_eq!(missing_err.http_status, 404);

        let truncated_short = dir.join("short.pst");
        std::fs::write(&truncated_short, b"!BDN123").unwrap();
        assert_eq!(validate(&truncated_short).unwrap_err().code, "corrupt_archive");

        let truncated_unicode = dir.join("short_uni.pst");
        let mut short_uni = vec![0u8; 100];
        short_uni[..4].copy_from_slice(b"!BDN");
        short_uni[10..12].copy_from_slice(&23u16.to_le_bytes());
        std::fs::write(&truncated_unicode, &short_uni).unwrap();
        assert_eq!(validate(&truncated_unicode).unwrap_err().code, "corrupt_archive");

        let unsupported_ver = dir.join("bad_ver.pst");
        let mut bad_ver = vec![0u8; 564];
        bad_ver[..4].copy_from_slice(b"!BDN");
        bad_ver[10..12].copy_from_slice(&99u16.to_le_bytes());
        std::fs::write(&unsupported_ver, &bad_ver).unwrap();
        assert_eq!(validate(&unsupported_ver).unwrap_err().code, "unsupported_version");

        let unsupported_enc = dir.join("bad_enc.pst");
        let mut bad_enc = vec![0u8; 564];
        bad_enc[..4].copy_from_slice(b"!BDN");
        bad_enc[10..12].copy_from_slice(&23u16.to_le_bytes());
        bad_enc[0x201] = 99;
        std::fs::write(&unsupported_enc, &bad_enc).unwrap();
        let enc_err = validate(&unsupported_enc).unwrap_err();
        assert_eq!(enc_err.code, "unsupported_encryption");
        assert_eq!(
            enc_err.message,
            "This archive uses an unsupported encryption method, or has a damaged header. Export a new PST with Outlook."
        );

        let corrupt_body = dir.join("corrupt_body.pst");
        let mut valid_hdr = vec![0u8; 564];
        valid_hdr[..4].copy_from_slice(b"!BDN");
        valid_hdr[10..12].copy_from_slice(&23u16.to_le_bytes());
        valid_hdr[0x201] = 0;
        std::fs::write(&corrupt_body, &valid_hdr).unwrap();
        assert!(validate(&corrupt_body).is_ok());
        let open_err = Session::open(&corrupt_body).err().expect("corrupt body should fail Session::open");
        assert_eq!(open_err.code, "corrupt_archive");
        assert_eq!(
            open_err.message,
            "The parser could not open this archive. It may be damaged or unsupported. Try a complete copy or repair a copy with Outlook SCANPST; your open archives are unchanged."
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = dir.join("locked.pst");
            std::fs::write(&locked, &valid_hdr).unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            if File::open(&locked).is_err() {
                let perm_err = validate(&locked).unwrap_err();
                assert_eq!(perm_err.code, "permission_denied");
                assert_eq!(perm_err.http_status, 403);
                assert_eq!(perm_err.message, "The archive is not readable. Check its file permissions.");
            }
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unfold_headers_and_header_value_handle_multiline_and_url_continuation() {
        let raw = "From: Alice\r\n <alice@example.com>\r\nList-Unsubscribe: <mailto:unsub@example.com>,\r\n\thttp://example.com/unsub\r\nSubject: First\r\n line\r\n";
        let unfolded = unfold_headers(raw);
        assert_eq!(
            header_value(&unfolded, "List-Unsubscribe"),
            "<mailto:unsub@example.com>, http://example.com/unsub"
        );
        assert_eq!(header_value(&unfolded, "Subject"), "First line");
        // Direct folded input with `\thttp://...` must not treat `http:` as a new header.
        assert_eq!(
            header_value(raw, "List-Unsubscribe"),
            "<mailto:unsub@example.com>, http://example.com/unsub"
        );
    }

    #[test]
    fn strip_subject_prefix_strips_length_minus_one_chars() {
        assert_eq!(strip_subject_prefix("\x01\x05Re: Hello"), "Hello");
        assert_eq!(strip_subject_prefix("\x01\x01Hello"), "Hello");
        assert_eq!(strip_subject_prefix("\x01\x01"), "");
        assert_eq!(strip_subject_prefix("Plain"), "Plain");
    }

    #[test]
    fn resolve_sender_email_handles_trailing_comment() {
        let headers = "From: \"Foo\" <a@b.com> (comment)\r\n";
        assert_eq!(resolve_sender_email_from_headers(headers), "a@b.com");
        let sender_only = "Sender: Bar <bar@example.org> (relay)\r\n";
        assert_eq!(resolve_sender_email_from_headers(sender_only), "bar@example.org");
    }

    #[test]
    fn as_text_and_decode_handle_utf16_odd_byte_and_utf8_before_cp1252() {
        assert_eq!(as_text(b"\xff\xfeH\x00i\x00\x21"), "Hi\u{FFFD}");
        assert_eq!(as_text("café".as_bytes()), "café");
        assert_eq!(as_text(b"caf\xe9"), "café");
        assert_eq!(decode("café".as_bytes(), 1252), "café");
        assert_eq!(decode("café".as_bytes(), 0), "café");
        assert_eq!(decode(b"caf\xe9", 1252), "café");
    }

    #[test]
    fn prop_float_reads_binary_double_and_task_percent_guards_nan() {
        let val = PropertyValue::Binary(BinaryValue::new(0.75f64.to_le_bytes().to_vec()));
        assert_eq!(prop_float_value(&val), Some(0.75));
        let bad = PropertyValue::Binary(BinaryValue::new(vec![1, 2, 3]));
        assert_eq!(prop_float_value(&bad), None);
        assert_eq!(clamp_task_percent(f64::NAN), 0.0);
        assert_eq!(clamp_task_percent(0.42), 42.0);
        assert_eq!(clamp_task_percent(1.5), 100.0);
    }

    #[test]
    fn search_blob_excludes_unknown_sender_and_uses_casefold() {
        let mut record = MessageRecord::blank();
        record.subject = "Straße".to_string();
        record.sender_name = "Unknown sender".to_string();
        let blob = search_blob(&record, "", "Body");
        assert!(!blob.contains("unknown"));
        assert!(!blob.contains("sender"));
        assert!(blob.contains("strasse"));
    }
}
