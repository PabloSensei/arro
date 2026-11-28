//! The project windows of one state folder. Every project window is a program of its own,
//! and each one holds a locked file of its own under `windows/` while it runs, so a window
//! that closes its project can tell whether another project window is still open. A file
//! whose lock nobody holds was left by a program that ended without cleaning up.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

const FOLDER: &str = "windows";

/// The mark of this program among the project windows; it goes when the program ends.
pub struct Registration {
    path: PathBuf,
    _file: File,
}

impl Drop for Registration {
    fn drop(&mut self) {
        fs::remove_file(&self.path).ok();
    }
}

/// Marks this program as an open project window of `state_dir`.
pub fn register(state_dir: &Path) -> io::Result<Registration> {
    register_as(state_dir, &std::process::id().to_string())
}

fn register_as(state_dir: &Path, name: &str) -> io::Result<Registration> {
    let folder = state_dir.join(FOLDER);
    fs::create_dir_all(&folder)?;
    let path = folder.join(name);
    let file = open(&path)?;
    file.try_lock().map_err(|error| match error {
        fs::TryLockError::Error(error) => error,
        fs::TryLockError::WouldBlock => io::Error::other("the mark is held already"),
    })?;
    Ok(Registration { path, _file: file })
}

/// Whether a project window other than this program is open on `state_dir`. Marks left by
/// programs that are gone are removed on the way.
pub fn others_open(state_dir: &Path) -> bool {
    others_open_besides(state_dir, &std::process::id().to_string())
}

fn others_open_besides(state_dir: &Path, own: &str) -> bool {
    let Ok(entries) = fs::read_dir(state_dir.join(FOLDER)) else {
        return false;
    };
    let mut found = false;
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy() == own {
            continue;
        }
        let path = entry.path();
        let Ok(file) = open(&path) else {
            continue;
        };
        match file.try_lock() {
            Ok(()) => {
                drop(file);
                fs::remove_file(&path).ok();
            }
            Err(fs::TryLockError::WouldBlock) => found = true,
            Err(fs::TryLockError::Error(_)) => {}
        }
    }
    found
}

fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_alone_sees_no_other() {
        let state = test_support::TempDir::new("open-windows-alone");
        let _own = register_as(state.path(), "1").unwrap();
        assert!(!others_open_besides(state.path(), "1"));
    }

    #[test]
    fn a_second_open_window_is_seen() {
        let state = test_support::TempDir::new("open-windows-two");
        let _own = register_as(state.path(), "1").unwrap();
        let _other = register_as(state.path(), "2").unwrap();
        assert!(others_open_besides(state.path(), "1"));
    }

    #[test]
    fn the_mark_of_a_gone_window_is_removed() {
        let state = test_support::TempDir::new("open-windows-gone");
        let _own = register_as(state.path(), "1").unwrap();
        let left = state.path().join(FOLDER).join("2");
        fs::write(&left, b"").unwrap();
        assert!(!others_open_besides(state.path(), "1"));
        assert!(!left.exists());
    }

    #[test]
    fn a_closed_window_takes_its_mark_away() {
        let state = test_support::TempDir::new("open-windows-closed");
        let other = register_as(state.path(), "2").unwrap();
        drop(other);
        assert!(!state.path().join(FOLDER).join("2").exists());
        assert!(!others_open_besides(state.path(), "1"));
    }
}
