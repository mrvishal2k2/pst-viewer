//! Open archive, index it on a background thread, and answer body/attachment reads.

use crate::cache;
use crate::engine::{FlatFolder, OpenFail, Session};
pub use crate::engine::RawBody;
use crate::query::{self, ListQuery};
use pst_core::thread::assign_thread_keys;
use pst_core::MessageRecord;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

enum Command {
    Body { node: u32, reply: Sender<Result<RawBody, String>> },
    Bytes { node: u32, index: usize, reply: Sender<Result<Vec<u8>, String>> },
    Shutdown,
}

struct Shared {
    cancel: bool,
    indexing: bool,
    indexed: usize,
    total: usize,
    warnings: Vec<String>,
    error: Option<String>,
    cached: bool,
    password_protected: Option<bool>,
    encryption: String,
    records: Vec<MessageRecord>,
    by_id: HashMap<String, usize>,
    folders: HashMap<String, FlatFolder>,
    roots: Vec<String>,
}

pub struct ArchiveState {
    pub id: Option<String>,
    pub path: PathBuf,
    shared: Arc<Mutex<Shared>>,
    tx: Mutex<Sender<Command>>,
    worker: Option<JoinHandle<()>>,
}

impl ArchiveState {
    pub fn open(path: &Path) -> Result<Self, OpenFail> {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let shared = Arc::new(Mutex::new(Shared {
            cancel: false,
            indexing: true,
            indexed: 0,
            total: 0,
            warnings: Vec::new(),
            error: None,
            cached: false,
            password_protected: None,
            encryption: "unknown".into(),
            records: Vec::new(),
            by_id: HashMap::new(),
            folders: HashMap::new(),
            roots: Vec::new(),
        }));
        let (tx, rx) = mpsc::channel();
        let (opened_tx, opened_rx) = mpsc::channel();
        let worker_shared = Arc::clone(&shared);
        let worker_path = path.clone();
        let worker = thread::Builder::new()
            .name("pst-index".into())
            .spawn(move || run_worker(worker_path, worker_shared, rx, opened_tx))
            .map_err(|err| OpenFail { code: "unreadable_file", message: err.to_string(), http_status: 422 })?;
        match opened_rx.recv() {
            Ok(Ok(())) => Ok(Self { id: None, path, shared, tx: Mutex::new(tx), worker: Some(worker) }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => Err(OpenFail { code: "corrupt_archive", message: "The archive reader stopped before it could open the file.".into(), http_status: 422 }),
        }
    }

    pub fn status(&self) -> Value {
        let shared = self.shared.lock().expect("index state");
        let progress = progress_value(shared.indexed, shared.total, shared.indexing);
        json!({
            "open": true,
            "archive_id": self.id,
            "password_protected": shared.password_protected,
            "encryption": shared.encryption,
            "path": self.path,
            "name": self.path.file_name().map(|name| name.to_string_lossy().to_string()),
            "indexing": shared.indexing,
            "indexed": shared.indexed,
            "total": shared.total,
            "progress": progress,
            "warnings": shared.warnings.len(),
            "warning_samples": shared.warnings.iter().take(10).cloned().collect::<Vec<_>>(),
            "error": shared.error,
            "cached": shared.cached,
            "counts": counts(&shared.records),
        })
    }

    pub fn folder_tree(&self) -> Vec<Value> {
        let shared = self.shared.lock().expect("index state");
        shared.roots.iter().filter_map(|id| shared.folders.get(id).map(|folder| folder_json(&shared.folders, folder))).collect()
    }

    pub fn record(&self, id: &str) -> Option<MessageRecord> {
        let shared = self.shared.lock().expect("index state");
        shared.by_id.get(id).map(|index| shared.records[*index].clone())
    }

    pub fn messages_page(&self, folder_id: Option<&str>, query: &ListQuery) -> Value {
        let shared = self.shared.lock().expect("index state");
        let mut query = query.clone();
        query.folder_ids = folder_scope(&shared.folders, folder_id);
        query::messages_page(&shared.records, &query)
    }

    pub fn threads_page(&self, folder_id: Option<&str>, query: &ListQuery) -> Value {
        let shared = self.shared.lock().expect("index state");
        let mut query = query.clone();
        query.folder_ids = folder_scope(&shared.folders, folder_id);
        query::threads_page(&shared.records, &query)
    }

    pub fn export_records(&self, folder_id: Option<&str>, query: &ListQuery) -> Vec<MessageRecord> {
        let shared = self.shared.lock().expect("index state");
        let mut query = query.clone();
        query.folder_ids = folder_scope(&shared.folders, folder_id);
        query::select(&shared.records, &query, false).into_iter().cloned().collect()
    }

    pub fn thread_records(&self, key: &str) -> Vec<MessageRecord> {
        let shared = self.shared.lock().expect("index state");
        query::thread_messages(&shared.records, key).into_iter().cloned().collect()
    }

    pub fn body(&self, node: u32) -> Result<RawBody, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        let tx = self.tx.lock().map_err(|_| "The archive is closed.".to_string())?.clone();
        tx.send(Command::Body { node, reply: reply_tx }).map_err(|_| "The archive is closed.".to_string())?;
        reply_rx.recv_timeout(Duration::from_secs(180)).map_err(|_| "Reading the message timed out.".to_string())?
    }

    pub fn bytes(&self, node: u32, index: usize) -> Result<Vec<u8>, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        let tx = self.tx.lock().map_err(|_| "The archive is closed.".to_string())?.clone();
        tx.send(Command::Bytes { node, index, reply: reply_tx }).map_err(|_| "The archive is closed.".to_string())?;
        reply_rx.recv_timeout(Duration::from_secs(180)).map_err(|_| "Reading the attachment timed out.".to_string())?
    }

    #[allow(dead_code)]
    pub fn is_closed(&self) -> bool {
        self.shared.lock().map(|state| state.cancel).unwrap_or(true)
            || self.worker.as_ref().is_none_or(|worker| worker.is_finished())
    }
}

impl Drop for ArchiveState {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.cancel = true;
        }
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(Command::Shutdown);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn progress_value(indexed: usize, total: usize, indexing: bool) -> Value {
    if total == 0 {
        json!(if indexing { 0 } else { 1 })
    } else {
        json!(indexed as f64 / total as f64)
    }
}

fn catch_worker_panic(shared: &Arc<Mutex<Shared>>, f: impl FnOnce()) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    if let Err(payload) = result {
        let detail = if let Some(msg) = payload.downcast_ref::<&str>() {
            (*msg).to_string()
        } else if let Some(msg) = payload.downcast_ref::<String>() {
            msg.clone()
        } else {
            "unexpected panic".to_string()
        };
        let mut state = match shared.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                shared.clear_poison();
                poisoned.into_inner()
            }
        };
        state.error = Some(format!("Indexing stopped: {detail}"));
        state.indexing = false;
    }
}

fn run_worker(path: PathBuf, shared: Arc<Mutex<Shared>>, rx: Receiver<Command>, opened: Sender<Result<(), OpenFail>>) {
    let panic_shared = Arc::clone(&shared);
    catch_worker_panic(&panic_shared, move || {
        worker(path, shared, rx, opened);
    });
}

fn worker(path: PathBuf, shared: Arc<Mutex<Shared>>, rx: Receiver<Command>, opened: Sender<Result<(), OpenFail>>) {
    let (session, catalog) = match Session::open(&path) {
        Ok(value) => value,
        Err(err) => {
            let _ = opened.send(Err(err));
            return;
        }
    };
    {
        let mut state = shared.lock().expect("index state");
        state.encryption = session.encryption.clone();
        state.password_protected = session.password_protected;
        state.total = catalog.total;
        state.warnings = catalog.warnings.clone();
        state.folders = catalog.folders.clone();
        state.roots = catalog.roots.clone();
    }
    if catalog.warnings.is_empty() {
        if let Some(records) = cache::load(&path).filter(|records| !records.is_empty()) {
            publish(&shared, &records, true);
            let _ = opened.send(Ok(()));
            command_loop(&session, rx);
            return;
        }
    }
    {
        let mut state = shared.lock().expect("index state");
        state.indexing = true;
        state.cached = false;
    }
    let _ = opened.send(Ok(()));
    let mut records = Vec::new();
    let folders: Vec<FlatFolder> = {
        let state = shared.lock().expect("index state");
        state.roots.iter().flat_map(|id| descendants(&state.folders, id)).filter_map(|id| state.folders.get(&id).cloned()).collect()
    };
    // descendants from roots misses nothing if every folder hangs off a root. Also include folders
    // that were inserted as children. `descendants` walks the tree. Good.
    let mut seen = HashSet::new();
    for folder in folders {
        if !seen.insert(folder.id.clone()) {
            continue;
        }
        if shared.lock().expect("index state").cancel || drain(&session, &rx) {
            return;
        }
        let ids = match session.message_ids(folder.node) {
            Ok(ids) => ids,
            Err(err) => {
                shared.lock().expect("index state").warnings.push(format!("{} could not be indexed ({err})", folder.record.path));
                continue;
            }
        };
        let mut folder_message_count = 0usize;
        let mut folder_unread_count = 0usize;
        let mut folder_kind_counts: BTreeMap<String, usize> = BTreeMap::new();
        for (index, node) in ids.into_iter().enumerate() {
            if shared.lock().expect("index state").cancel || drain(&session, &rx) {
                return;
            }
            match session.read_message(&folder, index, node) {
                Ok(record) => {
                    folder_message_count += 1;
                    if !record.is_read {
                        folder_unread_count += 1;
                    }
                    *folder_kind_counts.entry(record.kind.clone()).or_insert(0) += 1;
                    let mut state = shared.lock().expect("index state");
                    let index = state.records.len();
                    state.by_id.insert(record.id.clone(), index);
                    state.records.push(record.clone());
                    state.indexed += 1;
                    records.push(record);
                }
                Err(err) => {
                    let mut state = shared.lock().expect("index state");
                    state.warnings.push(format!("Message {} could not be indexed ({err})", index + 1));
                }
            }
        }
        let mut state = shared.lock().expect("index state");
        if let Some(target) = state.folders.get_mut(&folder.id) {
            target.record.message_count = folder_message_count;
            target.record.unread_count = folder_unread_count;
            target.record.kind_counts = folder_kind_counts;
        }
    }
    assign_thread_keys(&mut records);
    publish(&shared, &records, false);
    if shared.lock().expect("index state").warnings.is_empty() {
        cache::save(&path, &records);
    }
    command_loop(&session, rx);
}

fn publish(shared: &Arc<Mutex<Shared>>, records: &[MessageRecord], cached: bool) {
    let mut state = shared.lock().expect("index state");
    recompute(&mut state.folders, records);
    state.records = records.to_vec();
    state.by_id = state.records.iter().enumerate().map(|(index, record)| (record.id.clone(), index)).collect();
    state.cached = cached;
    state.indexing = false;
    state.indexed = state.total.max(state.records.len());
    if state.total < state.records.len() {
        state.total = state.records.len();
    }
}

fn command_loop(session: &Session, rx: Receiver<Command>) {
    while let Ok(command) = rx.recv() {
        if handle(session, command) {
            break;
        }
    }
}

fn drain(session: &Session, rx: &Receiver<Command>) -> bool {
    while let Ok(command) = rx.try_recv() {
        if handle(session, command) {
            return true;
        }
    }
    false
}

fn handle(session: &Session, command: Command) -> bool {
    match command {
        Command::Shutdown => true,
        Command::Body { node, reply } => {
            let _ = reply.send(session.read_body(node));
            false
        }
        Command::Bytes { node, index, reply } => {
            let _ = reply.send(session.read_bytes(node, index));
            false
        }
    }
}

fn recompute(folders: &mut HashMap<String, FlatFolder>, records: &[MessageRecord]) {
    for folder in folders.values_mut() {
        folder.record.message_count = 0;
        folder.record.unread_count = 0;
        folder.record.kind_counts.clear();
    }
    for record in records {
        if let Some(folder) = folders.get_mut(&record.folder_id) {
            folder.record.message_count += 1;
            if !record.is_read {
                folder.record.unread_count += 1;
            }
            *folder.record.kind_counts.entry(record.kind.clone()).or_insert(0) += 1;
        }
    }
}

fn descendants(folders: &HashMap<String, FlatFolder>, id: &str) -> Vec<String> {
    let mut output = vec![id.to_string()];
    if let Some(folder) = folders.get(id) {
        for child in &folder.child_ids {
            output.extend(descendants(folders, child));
        }
    }
    output
}

fn folder_scope(folders: &HashMap<String, FlatFolder>, folder_id: Option<&str>) -> Option<Vec<String>> {
    // Python's `descendant_ids` uses an explicit stack: children are pushed in
    // tree order and popped last-first.
    let folder_id = folder_id.filter(|value| !value.is_empty())?;
    let mut output = Vec::new();
    let mut stack = vec![folder_id.to_string()];
    while let Some(current) = stack.pop() {
        output.push(current.clone());
        if let Some(folder) = folders.get(&current) {
            stack.extend(folder.child_ids.iter().cloned());
        }
    }
    Some(output)
}

fn folder_json(folders: &HashMap<String, FlatFolder>, folder: &FlatFolder) -> Value {
    let mut record = folder.record.clone();
    record.children = folder.child_ids.iter().filter_map(|id| folders.get(id).map(|child| child.record.clone())).collect();
    // to_dict uses record.children recursively, but those clones have empty children.
    // Build the tree explicitly.
    fn node(folders: &HashMap<String, FlatFolder>, folder: &FlatFolder) -> Value {
        let children: Vec<Value> = folder.child_ids.iter().filter_map(|id| folders.get(id).map(|child| node(folders, child))).collect();
        json!({
            "id": folder.record.id,
            "name": folder.record.name,
            "path": folder.record.path,
            "parent_id": folder.record.parent_id,
            "message_count": folder.record.message_count,
            "unread_count": folder.record.unread_count,
            "kind_counts": folder.record.kind_counts,
            "children": children,
        })
    }
    let _ = record;
    node(folders, folder)
}

fn counts(records: &[MessageRecord]) -> Value {
    let mut mail = 0;
    let mut meeting = 0;
    let mut appointment = 0;
    let mut contact = 0;
    let mut task = 0;
    let mut note = 0;
    let mut other = 0;
    let mut threads = HashSet::new();
    for record in records {
        match record.kind.as_str() {
            "mail" => mail += 1,
            "meeting" => meeting += 1,
            "appointment" => appointment += 1,
            "contact" => contact += 1,
            "task" => task += 1,
            "note" => note += 1,
            _ => other += 1,
        }
        if record.kind == "mail" || record.kind == "meeting" {
            threads.insert(record.conversation_key.clone());
        }
    }
    let unread = records.iter().filter(|record| !record.is_read).count();
    json!({
        "mail": mail,
        "meeting": meeting,
        "appointment": appointment,
        "contact": contact,
        "task": task,
        "note": note,
        "other": other,
        "all": records.len(),
        "unread": unread,
        "threads": threads.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_state_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ArchiveState>();
    }

    #[test]
    fn progress_uses_integer_when_total_is_zero() {
        assert_eq!(progress_value(0, 0, true), json!(0));
        assert_eq!(progress_value(0, 0, false), json!(1));
        assert_eq!(progress_value(1, 2, true), json!(0.5));
    }

    #[test]
    fn run_worker_catches_panics_and_sets_error() {
        let shared = Arc::new(Mutex::new(Shared {
            cancel: false,
            indexing: true,
            indexed: 0,
            total: 0,
            warnings: Vec::new(),
            error: None,
            cached: false,
            password_protected: None,
            encryption: "unknown".into(),
            records: Vec::new(),
            by_id: HashMap::new(),
            folders: HashMap::new(),
            roots: Vec::new(),
        }));
        let (_tx, rx) = mpsc::channel::<Command>();
        let (opened_tx, opened_rx) = mpsc::channel::<Result<(), OpenFail>>();
        let panic_shared = Arc::clone(&shared);
        let lock_shared = Arc::clone(&shared);
        let handle = thread::spawn(move || {
            catch_worker_panic(&panic_shared, move || {
                let _hold = (&rx, &opened_tx);
                let _guard = lock_shared.lock().unwrap();
                panic!("boom");
            });
        });
        let _ = handle.join();
        assert!(opened_rx.recv().is_err());
        let state = shared.lock().unwrap();
        assert!(!state.indexing);
        assert_eq!(state.error.as_deref(), Some("Indexing stopped: boom"));
    }
}
