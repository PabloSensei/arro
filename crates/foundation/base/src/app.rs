//! The folder of the product under the user profile: one name, not copies of the string.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The name of the folder in `%APPDATA%` and `%LOCALAPPDATA%` of the Arro IDE, the default
/// of [`product_folder`].
pub const FOLDER: &str = "Arro";

/// The name the program shows, the default of [`product_title`].
const TITLE: &str = "Arro";

/// The names of the product of this process, set by [`set_product`].
struct Product {
    folder: &'static str,
    title: &'static str,
}

static PRODUCT: OnceLock<Product> = OnceLock::new();

fn product() -> &'static Product {
    PRODUCT.get_or_init(|| Product {
        folder: FOLDER,
        title: TITLE,
    })
}

/// Names the product of this process: its folder under the profile and the title the windows
/// and the passwords show. A program other than the Arro IDE calls it once, at the start,
/// before it reads any path. The first read keeps the default, so a call after it panics:
/// a program must not quietly read the settings or the passwords of another product.
pub fn set_product(folder: &'static str, title: &'static str) {
    if PRODUCT.set(Product { folder, title }).is_err() {
        panic!("the product name is set once, before the first read of it");
    }
}

/// The folder of the product under the profile, `Arro` unless [`set_product`] names another.
pub fn product_folder() -> &'static str {
    product().folder
}

/// The name of the product as the windows and the passwords show it.
pub fn product_title() -> &'static str {
    product().title
}

/// `base/<product folder>`.
pub fn folder_under(base: &Path) -> PathBuf {
    base.join(product_folder())
}

/// `FOLDER` under the profile variable, the temporary folder when the variable is missing.
/// On Unix the two Windows variables map to the folders of the desktop: `APPDATA` to the
/// configuration folder and `LOCALAPPDATA` to the data folder. macOS keeps both under
/// `~/Library/Application Support`, where its applications keep theirs.
pub fn folder(variable: &str) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let base = match variable {
            "APPDATA" | "LOCALAPPDATA" => library("Application Support"),
            other => std::env::var_os(other)
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir),
        };
        folder_under(&base)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = match variable {
            "APPDATA" => xdg("XDG_CONFIG_HOME", ".config"),
            "LOCALAPPDATA" => xdg("XDG_DATA_HOME", ".local/share"),
            other => std::env::var_os(other)
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir),
        };
        folder_under(&base)
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os(variable).map_or_else(std::env::temp_dir, PathBuf::from);
        folder_under(&base)
    }
}

/// `FOLDER` under the cache folder of the user: `%LOCALAPPDATA%` on Windows,
/// `$XDG_CACHE_HOME` or `~/.cache` on Linux, `~/Library/Caches` on macOS. Everything
/// there can be built again, so a missing or lost folder only costs time.
pub fn cache_folder() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        folder_under(&library("Caches"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        folder_under(&xdg("XDG_CACHE_HOME", ".cache"))
    }
    #[cfg(windows)]
    {
        folder_under(
            &std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from),
        )
    }
}

/// `~/Library/<name>`, or the temporary folder when there is no home folder.
#[cfg(target_os = "macos")]
fn library(name: &str) -> PathBuf {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) => home.join("Library").join(name),
        None => std::env::temp_dir(),
    }
}

/// `$XDG_...` when it is absolute, else the folder of the same name under the home folder.
#[cfg(all(unix, not(target_os = "macos")))]
fn xdg(variable: &str, fallback: &str) -> PathBuf {
    if let Some(value) = std::env::var_os(variable).map(PathBuf::from)
        && value.is_absolute()
    {
        return value;
    }
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) => home.join(fallback),
        None => std::env::temp_dir(),
    }
}

/// Moves the folder of an old name to `FOLDER` when the new folder is absent. `legacy` lists
/// the profile variable and the old folder names under it, in the order they are tried.
/// Returns the reasons of the moves that failed, one line each: a failed move leaves the new
/// folder empty, which the caller logs before it starts using it.
pub fn take_over_old_folders(legacy: &[(&str, &[&str])]) -> Vec<String> {
    let mut failed = Vec::new();
    for (variable, names) in legacy {
        let Some(base) = std::env::var_os(variable).map(PathBuf::from) else {
            continue;
        };
        let new = folder_under(&base);
        if new.exists() {
            continue;
        }
        for name in *names {
            let old = base.join(name);
            if !old.exists() {
                continue;
            }
            if let Err(error) = std::fs::rename(&old, &new) {
                failed.push(format!(
                    "could not move {} to {}: {error}",
                    old.display(),
                    new.display()
                ));
            }
            break;
        }
    }
    failed
}

#[cfg(test)]
mod product_tests {
    use super::*;

    /// The unit tests of this crate never call `set_product`: the name of a process is
    /// set once, so a test that names another product lives in `tests/` with a process
    /// of its own.
    #[test]
    fn the_product_is_arro_until_it_is_named() {
        assert_eq!(product_folder(), "Arro");
        assert_eq!(product_title(), "Arro");
        assert_eq!(
            folder_under(Path::new("profile")),
            Path::new("profile").join("Arro")
        );
    }
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::Mutex;

    /// The tests of the folders write the variables of the whole process: one at a time.
    static VARIABLES: Mutex<()> = Mutex::new(());

    /// Puts the variables of the profile back when the test ends, even on a panic.
    struct Environment(Vec<(&'static str, Option<OsString>)>);

    impl Environment {
        fn set(values: &[(&'static str, &str)]) -> Self {
            let previous = values
                .iter()
                .map(|(name, _)| (*name, std::env::var_os(name)))
                .collect();
            for (name, value) in values {
                // SAFETY: the tests of this module hold `VARIABLES` while the variables
                // are changed, and no other test of the crate reads them.
                unsafe { std::env::set_var(name, value) };
            }
            Self(previous)
        }
    }

    impl Drop for Environment {
        fn drop(&mut self) {
            for (name, value) in &self.0 {
                // SAFETY: see `Environment::set`.
                unsafe {
                    match value {
                        Some(value) => std::env::set_var(name, value),
                        None => std::env::remove_var(name),
                    }
                }
            }
        }
    }

    #[test]
    fn the_config_folder_follows_the_xdg_variable() {
        let _guard = VARIABLES.lock().unwrap_or_else(|error| error.into_inner());
        let _environment = Environment::set(&[
            ("XDG_CONFIG_HOME", "/home/user/settings"),
            ("XDG_DATA_HOME", "/home/user/data"),
            ("XDG_CACHE_HOME", "/home/user/cache"),
            ("HOME", "/home/user"),
        ]);

        assert_eq!(
            folder("APPDATA"),
            PathBuf::from("/home/user/settings").join(FOLDER)
        );
        assert_eq!(
            folder("LOCALAPPDATA"),
            PathBuf::from("/home/user/data").join(FOLDER)
        );
        assert_eq!(
            cache_folder(),
            PathBuf::from("/home/user/cache").join(FOLDER)
        );
    }

    #[test]
    fn a_relative_xdg_variable_falls_back_to_the_home_folder() {
        let _guard = VARIABLES.lock().unwrap_or_else(|error| error.into_inner());
        let _environment = Environment::set(&[
            ("XDG_CONFIG_HOME", "relative/settings"),
            ("XDG_DATA_HOME", ""),
            ("XDG_CACHE_HOME", "cache"),
            ("HOME", "/home/user"),
        ]);

        assert_eq!(
            folder("APPDATA"),
            PathBuf::from("/home/user/.config").join(FOLDER)
        );
        assert_eq!(
            folder("LOCALAPPDATA"),
            PathBuf::from("/home/user/.local/share").join(FOLDER)
        );
        assert_eq!(
            cache_folder(),
            PathBuf::from("/home/user/.cache").join(FOLDER)
        );
    }
}
