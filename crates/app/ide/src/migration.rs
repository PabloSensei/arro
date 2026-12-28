//! The data folders of the old product names: settings and plugins from `%APPDATA%`,
//! state and caches from `%LOCALAPPDATA%`. The new name is `base::app::product_folder()`.

/// The profile variable and the old folder names under it, in the order they are tried.
const LEGACY: &[(&str, &[&str])] = &[
    ("APPDATA", &["ide"]),
    ("LOCALAPPDATA", &["java-ide", "ide"]),
];

/// Moves the old folders when the folder of the new name is absent.
pub fn take_over_old_folders() -> Vec<String> {
    let state = base::app::folder("LOCALAPPDATA");
    let had_state = state.exists();
    let mut failed = base::app::take_over_old_folders(LEGACY);
    if !had_state && state.exists() {
        failed.extend(drop_jdtls_caches(&state));
    }
    #[cfg(unix)]
    failed.extend(take_over_cache());
    failed
}

/// The cache of the project model moved from the state folder to the cache folder of the
/// system. A cache builds again, so a failed move is only reported: the next opening of a
/// project writes a new one.
#[cfg(unix)]
fn take_over_cache() -> Vec<String> {
    let old = base::app::folder("LOCALAPPDATA").join("projects");
    let new = base::app::cache_folder().join("projects");
    if new.exists() || !old.exists() {
        return Vec::new();
    }
    if let Some(parent) = new.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::rename(&old, &new) {
        Ok(()) => Vec::new(),
        Err(error) => vec![format!(
            "could not move {} to {}: {error}",
            old.display(),
            new.display()
        )],
    }
}

/// jdtls keeps absolute paths of its own folder in its OSGi and Gradle caches, so after a
/// move they point at the old name: imports fail on a missing `init.gradle` and the first
/// start can hang on a bundle lock. The folder is a cache; jdtls rebuilds it on its next start.
fn drop_jdtls_caches(state: &std::path::Path) -> Option<String> {
    let jdtls = state.join("jdtls");
    if !jdtls.exists() {
        return None;
    }
    std::fs::remove_dir_all(&jdtls)
        .err()
        .map(|error| format!("could not remove {}: {error}", jdtls.display()))
}

/// Removes the state folder of the removed Java language server from Arro's own state
/// folder. Only `jdtls` directly under `state_dir` is touched: a file, a link or any
/// other name stays.
pub fn remove_old_server_state(state_dir: &std::path::Path) -> Option<String> {
    let old = state_dir.join("jdtls");
    let metadata = std::fs::symlink_metadata(&old).ok()?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || is_reparse_point(&metadata) {
        return None;
    }
    std::fs::remove_dir_all(&old)
        .err()
        .map(|error| format!("could not remove {}: {error}", old.display()))
}

/// A junction or another reparse point must never lead the removal outside the state
/// folder.
#[cfg(windows)]
fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_: &std::fs::Metadata) -> bool {
    false
}

/// Runs [`remove_old_server_state`] on its own thread, so the first start does not wait
/// for a large cache folder. A failure is written to the log of the migration.
pub fn remove_old_server_state_in_background(
    state_dir: std::path::PathBuf,
    logs: std::path::PathBuf,
) {
    let old = state_dir.join("jdtls");
    if std::fs::symlink_metadata(&old).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("old-server-state".into())
        .spawn(move || {
            let Some(reason) = remove_old_server_state(&state_dir) else {
                return;
            };
            let _ = std::fs::create_dir_all(&logs);
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(logs.join("migration.log"))
            {
                use std::io::Write;
                let _ = writeln!(file, "{reason}");
            }
        });
}

#[cfg(all(test, windows))]
mod tests {
    use super::take_over_old_folders;
    use std::path::PathBuf;

    /// Puts the profile variables back when the test ends, even on a panic.
    struct Variables(Vec<(&'static str, Option<std::ffi::OsString>)>);

    impl Variables {
        fn set(values: &[(&'static str, PathBuf)]) -> Self {
            let previous = values
                .iter()
                .map(|(name, _)| (*name, std::env::var_os(name)))
                .collect();
            for (name, value) in values {
                unsafe { std::env::set_var(name, value) };
            }
            Self(previous)
        }
    }

    impl Drop for Variables {
        fn drop(&mut self) {
            for (name, value) in &self.0 {
                unsafe {
                    match value {
                        Some(value) => std::env::set_var(name, value),
                        None => std::env::remove_var(name),
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_old_folders_move_once_and_the_new_name_wins() {
        let root = test_support::scratch("app-folders");
        let appdata = root.join("appdata");
        let local = root.join("local");
        std::fs::create_dir_all(appdata.join("ide").join("plugins")).unwrap();
        std::fs::create_dir_all(local.join("java-ide").join("logs")).unwrap();
        let jdtls_config = local
            .join("java-ide")
            .join("jdtls")
            .join("p-1")
            .join("config");
        std::fs::create_dir_all(&jdtls_config).unwrap();
        let _variables = Variables::set(&[
            ("APPDATA", appdata.clone()),
            ("LOCALAPPDATA", local.clone()),
        ]);

        assert!(take_over_old_folders().is_empty());
        assert!(base::app::folder_under(&appdata).join("plugins").is_dir());
        assert!(!appdata.join("ide").exists());
        assert!(base::app::folder_under(&local).join("logs").is_dir());
        assert!(!local.join("java-ide").exists());
        // jdtls caches hold the old absolute paths, so they do not move.
        assert!(!base::app::folder_under(&local).join("jdtls").exists());

        // A second start finds the new folder and leaves the old name alone.
        std::fs::create_dir_all(appdata.join("ide")).unwrap();
        assert!(take_over_old_folders().is_empty());
        assert!(appdata.join("ide").exists());

        // The cache folder is taken over when the state folder of the old name is gone.
        std::fs::remove_dir_all(base::app::folder_under(&local)).unwrap();
        std::fs::create_dir_all(local.join("ide").join("projects")).unwrap();
        assert!(take_over_old_folders().is_empty());
        assert!(base::app::folder_under(&local).join("projects").is_dir());
        assert!(!local.join("ide").exists());
    }

    #[test]
    fn the_old_server_state_is_removed_and_nothing_else() {
        let root = test_support::TempDir::new("app-old-server-state");
        let state = root.path().join("state");
        let old = state.join("jdtls").join("project-1");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("cache.bin"), b"old").unwrap();
        std::fs::create_dir_all(state.join("java").join("project-1")).unwrap();
        std::fs::write(state.join("java").join("project-1").join("keep"), b"new").unwrap();
        std::fs::write(state.join("keep.txt"), b"keep").unwrap();

        assert!(super::remove_old_server_state(&state).is_none());
        assert!(!state.join("jdtls").exists());
        assert!(state.join("java").join("project-1").join("keep").is_file());
        assert!(state.join("keep.txt").is_file());

        // A second call finds nothing and changes nothing.
        assert!(super::remove_old_server_state(&state).is_none());
        assert!(state.join("keep.txt").is_file());
    }

    #[test]
    fn the_old_server_state_is_removed_in_the_background() {
        let root = test_support::TempDir::new("app-old-server-state-bg");
        let state = root.path().join("state");
        let old = state.join("jdtls").join("project-1");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("cache.bin"), b"old").unwrap();
        std::fs::write(state.join("keep.txt"), b"keep").unwrap();

        super::remove_old_server_state_in_background(state.clone(), root.path().join("logs"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while state.join("jdtls").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!state.join("jdtls").exists());
        assert!(state.join("keep.txt").is_file());
        assert!(!root.path().join("logs").join("migration.log").exists());
    }
}
