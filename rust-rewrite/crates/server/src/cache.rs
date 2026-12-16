//! Gzip JSON index cache. Versioned and stored apart from the Python cache so the two apps
//! can share a data directory without overwriting each other.

use crate::paths::{self, protect_dir, protect_file};
use pst_core::MessageRecord;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const CACHE_VERSION: u32 = 9;

#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    path: String,
    size: u64,
    mtime_ns: u128,
    records: Vec<MessageRecord>,
}

pub fn load(archive: &Path) -> Option<Vec<MessageRecord>> {
    let archive = archive.canonicalize().unwrap_or_else(|_| archive.to_path_buf());
    let meta = std::fs::metadata(&archive).ok()?;
    let file = cache_file(&archive);
    let reader = std::io::BufReader::new(std::fs::File::open(file).ok()?);
    let decoder = std::io::BufReader::new(flate2::read::GzDecoder::new(reader));
    let payload: CacheFile = serde_json::from_reader(decoder).ok()?;
    if payload.version != CACHE_VERSION || payload.path != archive.to_string_lossy() || payload.size != meta.len() {
        return None;
    }
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    if payload.mtime_ns != mtime {
        return None;
    }
    Some(payload.records)
}

pub fn save(archive: &Path, records: &[MessageRecord]) {
    let Ok(archive) = archive.canonicalize() else { return };
    let Ok(meta) = std::fs::metadata(&archive) else { return };
    let Ok(mtime) = meta.modified().and_then(|time| time.duration_since(UNIX_EPOCH).map_err(std::io::Error::other)) else { return };
    let payload = CacheFile {
        version: CACHE_VERSION,
        path: archive.to_string_lossy().into_owned(),
        size: meta.len(),
        mtime_ns: mtime.as_nanos(),
        records: records.to_vec(),
    };
    let directory = paths::data_dir().join("cache-rs");
    if std::fs::create_dir_all(&directory).is_err() {
        return;
    }
    protect_dir(&directory);
    let target = cache_file(&archive);
    let temporary = directory.join(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
    let Ok(file) = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary) else {
        return;
    };
    protect_file(&temporary);
    let write_result = (|| -> std::io::Result<()> {
        let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        serde_json::to_writer(&mut encoder, &payload).map_err(std::io::Error::other)?;
        let file = encoder.finish()?;
        drop(file);
        Ok(())
    })();
    if write_result.is_err() || std::fs::rename(&temporary, &target).is_err() {
        let _ = std::fs::remove_file(&temporary);
    } else {
        protect_file(&target);
    }
}

fn cache_file(archive: &Path) -> PathBuf {
    let digest = Sha1::digest(archive.to_string_lossy().as_bytes());
    let key: String = digest.iter().take(10).map(|byte| format!("{byte:02x}")).collect();
    paths::data_dir().join("cache-rs").join(format!("{key}.json.gz"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    fn unique_temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pst-cache-test-{name}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_record() -> MessageRecord {
        let mut record = MessageRecord::blank();
        record.id = "m1".to_string();
        record.subject = "Quarterly review".to_string();
        record.sender_email = "alice@example.com".to_string();
        record
    }

    fn write_gzip_bytes(target: &Path, bytes: &[u8]) {
        let file = std::fs::File::create(target).unwrap();
        let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap();
    }

    #[test]
    fn save_and_load_roundtrip() {
        let root = unique_temp_dir("roundtrip");
        let data = root.join("data");
        let archive = root.join("sample.pst");
        std::fs::write(&archive, b"placeholder").unwrap();

        paths::with_test_data_dir(&data, || {
            let record = sample_record();
            save(&archive, std::slice::from_ref(&record));
            let target = cache_file(&archive.canonicalize().unwrap());
            assert!(target.is_file());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }

            let loaded = load(&archive).expect("expected cached records");
            assert_eq!(loaded.len(), 1);
            assert_eq!(loaded[0].id, "m1");
            assert_eq!(loaded[0].subject, "Quarterly review");
            assert_eq!(loaded[0].sender_email, "alice@example.com");
        });

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn truncated_and_wrong_shape_cache_are_ignored() {
        let root = unique_temp_dir("corrupt");
        let data = root.join("data");
        let archive = root.join("cache.pst");
        std::fs::write(&archive, b"placeholder").unwrap();

        paths::with_test_data_dir(&data, || {
            save(&archive, &[sample_record()]);
            let target = cache_file(&archive.canonicalize().unwrap());
            let raw = std::fs::read(&target).unwrap();
            std::fs::write(&target, &raw[..15.min(raw.len())]).unwrap();
            assert!(load(&archive).is_none());

            write_gzip_bytes(&target, b"[]");
            assert!(load(&archive).is_none());
        });

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wrong_version_and_stat_mismatch_are_ignored() {
        let root = unique_temp_dir("stale");
        let data = root.join("data");
        let archive = root.join("stale.pst");
        std::fs::write(&archive, b"placeholder").unwrap();

        paths::with_test_data_dir(&data, || {
            let canonical = archive.canonicalize().unwrap();
            let target = cache_file(&canonical);

            save(&archive, &[sample_record()]);
            assert!(load(&archive).is_some());

            // Wrong CACHE_VERSION is ignored.
            let reader = std::fs::File::open(&target).unwrap();
            let mut payload: CacheFile =
                serde_json::from_reader(flate2::read::GzDecoder::new(reader)).unwrap();
            payload.version = CACHE_VERSION + 1;
            write_gzip_bytes(&target, &serde_json::to_vec(&payload).unwrap());
            assert!(load(&archive).is_none());

            // Mtime mismatch is ignored.
            save(&archive, &[sample_record()]);
            assert!(load(&archive).is_some());
            let modified = std::fs::metadata(&archive).unwrap().modified().unwrap() + Duration::from_secs(5);
            let file = std::fs::OpenOptions::new().write(true).open(&archive).unwrap();
            file.set_modified(modified).unwrap();
            drop(file);
            assert!(load(&archive).is_none());

            // Size mismatch is ignored.
            save(&archive, &[sample_record()]);
            assert!(load(&archive).is_some());
            let mut file = std::fs::OpenOptions::new().append(true).open(&archive).unwrap();
            file.write_all(b"!").unwrap();
            drop(file);
            assert!(load(&archive).is_none());
        });

        let _ = std::fs::remove_dir_all(&root);
    }
}
