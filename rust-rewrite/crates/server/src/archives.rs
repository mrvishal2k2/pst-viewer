use crate::paths;
use crate::reader::ArchiveState;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use uuid::Uuid;

struct Session {
    id: String,
    archive: Arc<ArchiveState>,
    users: Arc<AtomicUsize>,
}

pub struct ArchiveLease {
    archive: Arc<ArchiveState>,
    users: Arc<AtomicUsize>,
}

impl ArchiveLease {
    pub fn active_users(&self) -> usize {
        self.users.load(Ordering::SeqCst)
    }

    pub fn strong_count(&self) -> usize {
        Arc::strong_count(&self.archive)
    }
}

impl Deref for ArchiveLease {
    type Target = ArchiveState;

    fn deref(&self) -> &Self::Target {
        &self.archive
    }
}

impl Drop for ArchiveLease {
    fn drop(&mut self) {
        self.users.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct ArchiveManager {
    archives: Vec<Session>,
    active: Option<usize>,
    recent: Vec<String>,
    pub startup_error: Option<Value>,
    pub max_open: usize,
}

#[derive(Debug)]
pub struct ArchiveError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

fn archive_closed_error(message: &str) -> ArchiveError {
    ArchiveError {
        status: StatusCode::NOT_FOUND,
        code: "archive_closed".into(),
        message: message.into(),
    }
}

impl Default for ArchiveManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ArchiveManager {
    pub fn new() -> Self {
        let mut recent = Vec::new();
        // best-effort load
        if let Ok(text) = std::fs::read_to_string(paths::data_dir().join("recent_archives.json")) {
            if let Ok(saved) = serde_json::from_str::<Vec<String>>(&text) {
                let mut seen = std::collections::HashSet::new();
                for p in saved {
                    if seen.insert(p.clone()) {
                        recent.push(p);
                    }
                    if recent.len() >= 10 {
                        break;
                    }
                }
            }
        }
        Self {
            archives: Vec::new(),
            active: None,
            recent,
            startup_error: None,
            max_open: 5,
        }
    }

    pub fn open(&mut self, path: &Path) -> Result<Value, ArchiveError> {
        let resolved = expanduser_resolve(path)?;
        // already open?
        if let Some(i) = self.archives.iter().position(|s| s.archive.path == resolved) {
            let id = self.archives[i].id.clone();
            return self.activate(&id);
        }
        if self.archives.len() >= self.max_open {
            return Err(ArchiveError {
                status: StatusCode::CONFLICT,
                code: "archive_limit".into(),
                message: format!(
                    "Up to {} archives can be open. Close one before opening another.",
                    self.max_open
                ),
            });
        }
        let mut archive = ArchiveState::open(&resolved).map_err(|err| ArchiveError {
            status: StatusCode::from_u16(err.http_status).unwrap_or(StatusCode::UNPROCESSABLE_ENTITY),
            code: err.code.to_string(),
            message: err.message,
        })?;
        let id = Uuid::new_v4().simple().to_string();
        archive.id = Some(id.clone());
        self.archives.push(Session {
            id,
            archive: Arc::new(archive),
            users: Arc::new(AtomicUsize::new(0)),
        });
        // set active to last
        let idx = self.archives.len() - 1;
        self.active = Some(idx);
        self.startup_error = None;
        self.remember(&resolved);
        // return status of last
        Ok(self.archives[idx].archive.status())
    }

    pub fn activate(&mut self, id: &str) -> Result<Value, ArchiveError> {
        let idx = self
            .archives
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| archive_closed_error("This archive has been closed. Open it again to continue."))?;
        self.active = Some(idx);
        let path = self.archives[idx].archive.path.clone();
        if !path.as_os_str().is_empty() {
            self.remember(&path);
        }
        Ok(self.archives[idx].archive.status())
    }

    pub fn acquire(&self, id: Option<&str>) -> Result<Option<ArchiveLease>, ArchiveError> {
        let session = match id {
            Some(key) => {
                if key.is_empty() {
                    return Err(archive_closed_error(
                        "This archive has been closed. Open it again to continue.",
                    ));
                }
                self.archives.iter().find(|s| s.id == key).ok_or_else(|| {
                    archive_closed_error("This archive has been closed. Open it again to continue.")
                })?
            }
            None => match self.active.and_then(|idx| self.archives.get(idx)) {
                Some(session) => session,
                None => return Ok(None),
            },
        };
        session.users.fetch_add(1, Ordering::SeqCst);
        Ok(Some(ArchiveLease {
            archive: Arc::clone(&session.archive),
            users: Arc::clone(&session.users),
        }))
    }

    pub fn close(&mut self, id: &str) -> Result<(), ArchiveError> {
        self.close_active_or(Some(id)).map(|_| ())
    }

    pub fn close_active_or(&mut self, id: Option<&str>) -> Result<Option<Arc<ArchiveState>>, ArchiveError> {
        let idx = match id {
            Some(key) => self
                .archives
                .iter()
                .position(|s| s.id == key)
                .ok_or_else(|| archive_closed_error("This archive is already closed."))?,
            None => match self.active {
                Some(idx) if idx < self.archives.len() => idx,
                _ => return Ok(None),
            },
        };
        let session = self.archives.remove(idx);
        // adjust active
        if let Some(a) = self.active {
            if a == idx {
                self.active = if self.archives.is_empty() {
                    None
                } else {
                    Some(self.archives.len().saturating_sub(1))
                };
            } else if a > idx {
                self.active = Some(a - 1);
            }
        }
        if let Some(active_idx) = self.active {
            let path = self.archives[active_idx].archive.path.clone();
            if !path.as_os_str().is_empty() {
                self.remember(&path);
            }
        } else {
            let _ = std::fs::remove_file(paths::data_dir().join("last_path"));
        }
        Ok(Some(session.archive))
    }

    pub fn close_all(&mut self) -> Vec<Arc<ArchiveState>> {
        self.active = None;
        self.archives.drain(..).map(|session| session.archive).collect()
    }

    pub fn snapshot(&self) -> Value {
        let active_id = self.active.and_then(|i| self.archives.get(i).map(|s| s.id.clone()));
        let archives: Vec<Value> = self.archives.iter().map(|s| s.archive.status()).collect();
        let recent: Vec<Value> = self
            .recent
            .iter()
            .map(|p| {
                json!({
                    "path": p,
                    "name": Path::new(p).file_name().unwrap_or_default().to_string_lossy(),
                })
            })
            .collect();
        json!({
            "active_id": active_id,
            "archives": archives,
            "recent": recent,
            "startup_error": self.startup_error,
            "max_open": self.max_open,
        })
    }

    pub fn active(&self) -> Option<&ArchiveState> {
        self.active.and_then(|i| self.archives.get(i).map(|s| s.archive.as_ref()))
    }

    pub fn get(&self, id: &str) -> Option<&ArchiveState> {
        self.archives.iter().find(|s| s.id == id).map(|s| s.archive.as_ref())
    }

    fn remember(&mut self, path: &Path) {
        let value = path.to_string_lossy().to_string();
        self.recent = std::iter::once(value.clone())
            .chain(self.recent.iter().filter(|p| **p != value).cloned())
            .take(10)
            .collect();
        // persist best-effort
        let dir = paths::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        paths::protect_dir(&dir);
        let target = dir.join("recent_archives.json");
        let tmp = dir.join(format!(".{}.tmp", Uuid::new_v4().simple()));
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            use std::io::Write;
            paths::protect_file(&tmp);
            let ok = serde_json::to_writer(&mut f, &self.recent).is_ok() && f.flush().is_ok();
            drop(f);
            if ok && std::fs::rename(&tmp, &target).is_ok() {
                paths::protect_file(&target);
            } else {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        let marker = dir.join("last_path");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&marker)
        {
            use std::io::Write;
            paths::protect_file(&marker);
            let _ = f.write_all(value.as_bytes());
            let _ = f.flush();
            paths::protect_file(&marker);
        }
    }
}

fn expand_tilde_with(path: &Path, home: Option<&Path>) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path.to_path_buf();
    };
    let Some(home) = home else {
        return path.to_path_buf();
    };
    if s == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
        return if rest.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rest)
        };
    }
    path.to_path_buf()
}

fn expanduser_resolve(path: &Path) -> Result<PathBuf, ArchiveError> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let expanded = expand_tilde_with(path, home.as_deref());
    match expanded.canonicalize() {
        Ok(resolved) => Ok(resolved),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(expanded),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => Err(ArchiveError {
            status: StatusCode::FORBIDDEN,
            code: "permission_denied".into(),
            message: "The archive is not readable. Check its file permissions.".into(),
        }),
        Err(_) => Err(ArchiveError {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "unreadable_file".into(),
            message: "The archive path cannot be resolved.".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    fn unique_temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pst-archives-test-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_pst() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../samples/workplace-full.pst")
    }

    #[test]
    fn expand_tilde_supports_home_variants() {
        let home = PathBuf::from("/tmp/fake-home");
        assert_eq!(expand_tilde_with(Path::new("~"), Some(&home)), home);
        assert_eq!(
            expand_tilde_with(Path::new("~/mail/test.pst"), Some(&home)),
            home.join("mail/test.pst")
        );
        assert_eq!(
            expand_tilde_with(Path::new("~\\mail\\test.pst"), Some(&home)),
            home.join("mail\\test.pst")
        );
        assert_eq!(
            expand_tilde_with(Path::new("~other/mail.pst"), Some(&home)),
            PathBuf::from("~other/mail.pst")
        );
    }

    #[test]
    fn recent_archives_and_last_path_are_private() {
        let dir = unique_temp_dir("recent-perms");
        paths::with_test_data_dir(&dir, || {
            let mut manager = ArchiveManager::new();
            let status = manager.open(&sample_pst()).unwrap();
            let recent_file = dir.join("recent_archives.json");
            let last_file = dir.join("last_path");
            assert!(recent_file.exists());
            assert!(last_file.exists());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    std::fs::metadata(&recent_file).unwrap().permissions().mode() & 0o777,
                    0o600
                );
                assert_eq!(
                    std::fs::metadata(&last_file).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
            let reloaded = ArchiveManager::new();
            assert_eq!(
                reloaded.snapshot()["recent"][0]["path"].as_str(),
                status["path"].as_str()
            );
            drop(manager.close_all());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_open_reuses_id_and_max_open_preserves_existing() {
        let dir = unique_temp_dir("dup-and-limit");
        let copy = dir.join("second.pst");
        std::fs::copy(sample_pst(), &copy).unwrap();
        paths::with_test_data_dir(&dir, || {
            let mut manager = ArchiveManager::new();
            manager.max_open = 1;
            let first = manager.open(&sample_pst()).unwrap();
            let second = manager.open(&sample_pst()).unwrap();
            assert_eq!(first["archive_id"], second["archive_id"]);
            assert_eq!(manager.snapshot()["archives"].as_array().unwrap().len(), 1);

            let err = manager.open(&copy).unwrap_err();
            assert_eq!(err.status, StatusCode::CONFLICT);
            assert_eq!(err.code, "archive_limit");
            assert_eq!(manager.snapshot()["archives"].as_array().unwrap().len(), 1);
            assert_eq!(manager.snapshot()["active_id"], first["archive_id"]);
            drop(manager.close_all());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn acquire_handles_empty_unknown_and_none() {
        let dir = unique_temp_dir("acquire-cases");
        paths::with_test_data_dir(&dir, || {
            let mut manager = ArchiveManager::new();
            assert!(manager.acquire(None).unwrap().is_none());
            assert!(manager.close_active_or(None).unwrap().is_none());

            let empty_err = match manager.acquire(Some("")) {
                Err(err) => err,
                Ok(_) => panic!("expected error for empty archive id"),
            };
            assert_eq!(empty_err.status, StatusCode::NOT_FOUND);
            assert_eq!(empty_err.code, "archive_closed");

            let unknown_err = match manager.acquire(Some("missing-id")) {
                Err(err) => err,
                Ok(_) => panic!("expected error for unknown archive id"),
            };
            assert_eq!(unknown_err.status, StatusCode::NOT_FOUND);
            assert_eq!(unknown_err.code, "archive_closed");

            let opened = manager.open(&sample_pst()).unwrap();
            let id = opened["archive_id"].as_str().unwrap().to_string();
            let lease = manager.acquire(None).unwrap().unwrap();
            assert_eq!(lease.id.as_deref(), Some(id.as_str()));
            assert_eq!(lease.active_users(), 1);
            drop(lease);
            drop(manager.close_all());
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn close_defers_disposal_while_lease_held_and_close_all_drains() {
        let dir = unique_temp_dir("deferred-close");
        let copy = dir.join("second.pst");
        std::fs::copy(sample_pst(), &copy).unwrap();
        paths::with_test_data_dir(&dir, || {
            let mut manager = ArchiveManager::new();
            let first = manager.open(&sample_pst()).unwrap();
            let id1 = first["archive_id"].as_str().unwrap().to_string();

            let lease = manager.acquire(Some(&id1)).unwrap().unwrap();
            assert_eq!(lease.active_users(), 1);
            assert_eq!(lease.strong_count(), 2);

            let closed = manager.close_active_or(Some(&id1)).unwrap().unwrap();
            assert!(manager.snapshot()["active_id"].is_null());
            assert!(manager.snapshot()["archives"].as_array().unwrap().is_empty());
            assert!(!dir.join("last_path").exists());

            // Subsequent acquire fails with 404 archive_closed immediately.
            let err = match manager.acquire(Some(&id1)) {
                Err(err) => err,
                Ok(_) => panic!("expected archive_closed after close"),
            };
            assert_eq!(err.status, StatusCode::NOT_FOUND);
            assert_eq!(err.code, "archive_closed");

            // Dropping the manager's returned Arc leaves ArchiveState alive via lease.
            drop(closed);
            assert_eq!(lease.strong_count(), 1);
            assert!(lease.status()["open"].as_bool().unwrap());
            drop(lease);

            // Reopen two archives and verify close_all drains them cleanly.
            manager.open(&sample_pst()).unwrap();
            manager.open(&copy).unwrap();
            let drained = manager.close_all();
            assert_eq!(drained.len(), 2);
            assert!(manager.snapshot()["active_id"].is_null());
            assert!(manager.snapshot()["archives"].as_array().unwrap().is_empty());
            drop(drained);
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
