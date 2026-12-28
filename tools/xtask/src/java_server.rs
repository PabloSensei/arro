//! The pinned arro-jls release archive of each platform.
//!
//! The version and the SHA-256 of every archive are here and nowhere else. A new
//! release starts with placeholders, which dist and the archive check refuse.

use crate::Result;

/// The arro-jls release this distribution ships.
pub(crate) const VERSION: &str = "0.2.0";
pub(crate) const SOURCE: &str = "https://github.com/PabloSensei/arro-jls";
const DOWNLOAD_BASE: &str = "https://github.com/PabloSensei/arro-jls/releases/download";

// The SHA-256 of each archive, from the `.sha256` files of the release.
const WINDOWS_X86_64_SHA256: &str =
    "6bb5bffc92a7fa442aece199bb744df174372b8481b90770fcdf1fffaf5aa8eb";
const LINUX_X86_64_SHA256: &str =
    "6d5e4b593e25b838b6791557b9e2fbfd020f8525ae652ca2ef89705b101b7079";
const MACOS_AARCH64_SHA256: &str =
    "8dd4eeb47c45315c3c00524a5cf8f9bfd1662df845f2d9bc96472512fe71c281";
const MACOS_X86_64_SHA256: &str =
    "6fa9ab4178d0c9846499a36dd16aa1f9dafcf9a8a8aa67eef4eb498f6228a3d0";

/// One archive of arro-jls for a platform.
#[derive(Clone, Debug)]
pub(crate) struct Asset {
    /// The archive file name.
    pub(crate) archive: String,
    /// The pinned SHA-256, or a placeholder that [`validate`] refuses.
    pub(crate) sha256: &'static str,
    /// The address the release serves the archive from.
    pub(crate) download: String,
    /// The binary inside the archive.
    pub(crate) binary: &'static str,
}

/// The platform of the machine a distribution is built on.
pub(crate) fn current_platform() -> &'static str {
    if cfg!(windows) {
        "windows-x86_64"
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "macos-aarch64"
        } else {
            "macos-x86_64"
        }
    } else {
        "linux-x86_64"
    }
}

/// The pinned archive of `platform`.
pub(crate) fn asset(platform: &str) -> Result<Asset> {
    let (extension, sha256, binary) = match platform {
        "windows-x86_64" => ("zip", WINDOWS_X86_64_SHA256, "arro-jls.exe"),
        "linux-x86_64" => ("tar.gz", LINUX_X86_64_SHA256, "arro-jls"),
        "macos-aarch64" => ("tar.gz", MACOS_AARCH64_SHA256, "arro-jls"),
        "macos-x86_64" => ("tar.gz", MACOS_X86_64_SHA256, "arro-jls"),
        other => {
            return Err(
                format!("no arro-jls release archive is pinned for the platform {other}").into(),
            );
        }
    };
    let archive = format!("arro-jls-{VERSION}-{platform}.{extension}");
    let download = format!("{DOWNLOAD_BASE}/v{VERSION}/{archive}");
    let asset = Asset {
        archive,
        sha256,
        download,
        binary,
    };
    let asset = with_test_override(asset);
    validate(&asset)?;
    Ok(asset)
}

/// A local end-to-end dist test may name the hash of its own archive with
/// `IDE_TEST_ARRO_JLS_SHA256`. The override exists only in debug builds; a release build and
/// every run without the variable still refuse the placeholder.
fn with_test_override(asset: Asset) -> Asset {
    #[cfg(debug_assertions)]
    {
        let mut asset = asset;
        if let Some(hash) = std::env::var_os("IDE_TEST_ARRO_JLS_SHA256")
            && let Some(hash) = hash.to_str()
        {
            asset.sha256 = Box::leak(hash.to_owned().into_boxed_str());
        }
        asset
    }
    #[cfg(not(debug_assertions))]
    {
        asset
    }
}

/// Refuses a placeholder or a value that is not a SHA-256 of 64 lower-case hex digits.
pub(crate) fn validate(asset: &Asset) -> Result {
    if asset.sha256.starts_with("PLACEHOLDER")
        || asset.sha256.len() != 64
        || !asset.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(format!(
            "the pinned SHA-256 of {} is still a placeholder; fill it in \
             tools/xtask/src/java_server.rs with the hash of the release archive",
            asset.archive
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_platform_is_pinned_and_a_placeholder_is_refused() {
        for platform in [
            "windows-x86_64",
            "linux-x86_64",
            "macos-aarch64",
            "macos-x86_64",
        ] {
            let pinned = asset(platform).unwrap();
            let refused = Asset {
                sha256: "PLACEHOLDER",
                ..pinned
            };
            let error = validate(&refused).unwrap_err().to_string();
            assert!(error.contains("placeholder"), "{platform}: {error}");
            assert!(error.contains("java_server.rs"), "{platform}: {error}");
        }
    }

    #[test]
    fn the_names_match_the_release_archives() {
        let platform = "windows-x86_64";
        let asset = Asset {
            archive: format!("arro-jls-{VERSION}-{platform}.zip"),
            sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            download: format!("{DOWNLOAD_BASE}/v{VERSION}/arro-jls-{VERSION}-{platform}.zip"),
            binary: "arro-jls.exe",
        };
        validate(&asset).unwrap();
        assert_eq!(asset.archive, "arro-jls-0.2.0-windows-x86_64.zip");
        assert!(
            asset
                .download
                .starts_with("https://github.com/PabloSensei/arro-jls/releases/download/")
        );
    }
}
