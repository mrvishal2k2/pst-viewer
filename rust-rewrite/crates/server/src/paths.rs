//! Application data directory, matching the Python viewer's locations.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

static OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(test)]
thread_local! {
    static TEST_DATA_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_test_data_dir<T>(dir: &Path, f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_DATA_DIR.with(|slot| *slot.borrow_mut() = None);
        }
    }
    TEST_DATA_DIR.with(|slot| *slot.borrow_mut() = Some(dir.to_path_buf()));
    let _reset = Reset;
    let _ = std::fs::create_dir_all(dir);
    protect_dir(dir);
    f()
}

#[allow(dead_code)]
pub fn set_data_dir_override(path: Option<PathBuf>) {
    *OVERRIDE.lock().expect("data dir override") = path;
}

#[cfg(test)]
pub(crate) fn test_override_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

pub fn data_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = TEST_DATA_DIR.with(|slot| slot.borrow().clone()) {
        let _ = std::fs::create_dir_all(&path);
        protect_dir(&path);
        return path;
    }
    let override_dir = OVERRIDE.lock().expect("data dir override").clone();
    let env_data_dir = std::env::var("PST_DATA_DIR").ok();
    data_dir_with(override_dir, env_data_dir.as_deref(), frozen(), &home())
}

fn data_dir_with(
    override_dir: Option<PathBuf>,
    env_data_dir: Option<&str>,
    is_frozen: bool,
    home_dir: &Path,
) -> PathBuf {
    let path = if let Some(path) = override_dir {
        path
    } else if let Some(value) = env_data_dir.map(str::trim).filter(|value| !value.is_empty()) {
        expand_tilde_with(value, home_dir)
    } else if is_frozen {
        platform_dir_with(home_dir)
    } else {
        dev_data_dir()
    };
    let _ = std::fs::create_dir_all(&path);
    protect_dir(&path);
    path
}

fn dev_data_dir() -> PathBuf {
    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if manifest_root.exists() {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
    } else {
        PathBuf::from("data")
    }
}

pub fn remembered_path() -> Option<PathBuf> {
    let env_path = std::env::var("PST_PATH").ok();
    remembered_path_with(env_path.as_deref(), data_dir, &home())
}

fn remembered_path_with(
    env_pst_path: Option<&str>,
    data_dir_fn: impl FnOnce() -> PathBuf,
    home_dir: &Path,
) -> Option<PathBuf> {
    if let Some(value) = env_pst_path.map(str::trim).filter(|value| !value.is_empty()) {
        return Some(expand_tilde_with(value, home_dir));
    }
    let marker = data_dir_fn().join("last_path");
    let text = std::fs::read_to_string(marker).ok()?;
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(expand_tilde_with(text, home_dir))
    }
}

fn expand_tilde_with(raw: &str, home_dir: &Path) -> PathBuf {
    if raw == "~" {
        return home_dir.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        if rest.is_empty() {
            return home_dir.to_path_buf();
        }
        return home_dir.join(rest);
    }
    PathBuf::from(raw)
}

pub fn protect_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    let _ = path;
}

pub fn protect_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    let _ = path;
}

fn frozen() -> bool {
    std::env::var("PST_FROZEN").ok().as_deref() == Some("1")
        || std::env::current_exe().ok().is_some_and(|path| path.to_string_lossy().contains(".app/"))
}

fn platform_dir_with(home_dir: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home_dir.join("Library/Application Support/PST Viewer")
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home_dir.to_path_buf()).join("PST Viewer")
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home_dir.join(".local/share")).join("pst-viewer")
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique_temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pst-paths-test-{name}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pst_data_dir_handles_empty_tilde_and_explicit_paths() {
        let root = unique_temp_dir("data-dir");
        let fake_home = root.join("home");
        std::fs::create_dir_all(&fake_home).unwrap();

        // Empty or whitespace-only PST_DATA_DIR is ignored and falls back to dev/frozen path.
        let empty_frozen = data_dir_with(None, Some(""), true, &fake_home);
        assert_eq!(empty_frozen, platform_dir_with(&fake_home));
        let blank_frozen = data_dir_with(None, Some("   "), true, &fake_home);
        assert_eq!(blank_frozen, platform_dir_with(&fake_home));

        // Non-frozen dev path anchors relative to CARGO_MANIFEST_DIR/../..
        let dev_path = data_dir_with(None, Some(""), false, &fake_home);
        assert_eq!(dev_path, PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data"));

        // Tilde variants expand against home().
        let tilde_only = data_dir_with(None, Some("~"), false, &fake_home);
        assert_eq!(tilde_only, fake_home);
        let tilde_slash = data_dir_with(None, Some("~/custom-data"), false, &fake_home);
        assert_eq!(tilde_slash, fake_home.join("custom-data"));
        let tilde_backslash = data_dir_with(None, Some("~\\win-data"), false, &fake_home);
        assert_eq!(tilde_backslash, fake_home.join("win-data"));

        // Explicit path is created and protected.
        let explicit = root.join("explicit");
        let resolved = data_dir_with(None, Some(explicit.to_str().unwrap()), false, &fake_home);
        assert_eq!(resolved, explicit);
        assert!(explicit.is_dir());

        // Override takes precedence and still protects the directory.
        let override_dir = root.join("override");
        let overridden = data_dir_with(Some(override_dir.clone()), Some(explicit.to_str().unwrap()), false, &fake_home);
        assert_eq!(overridden, override_dir);
        assert!(override_dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&override_dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remembered_path_expands_tilde_in_env_and_last_path() {
        let root = unique_temp_dir("remembered");
        let fake_home = root.join("home");
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();

        assert_eq!(
            remembered_path_with(Some("~/mail.pst"), || data.clone(), &fake_home),
            Some(fake_home.join("mail.pst"))
        );

        // Blank PST_PATH falls through to last_path.
        assert_eq!(remembered_path_with(Some("   "), || data.clone(), &fake_home), None);

        std::fs::write(data.join("last_path"), "  ~/archives/inbox.pst \n").unwrap();
        assert_eq!(
            remembered_path_with(None, || data.clone(), &fake_home),
            Some(fake_home.join("archives/inbox.pst"))
        );

        std::fs::write(data.join("last_path"), "   \n").unwrap();
        assert_eq!(remembered_path_with(None, || data.clone(), &fake_home), None);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn protect_file_and_protect_dir_restrict_permissions() {
        let root = unique_temp_dir("protect");
        let dir = root.join("private_dir");
        let file = dir.join("secret.txt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, b"secret").unwrap();

        protect_dir(&dir);
        protect_file(&file);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            let file_mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
