//! An empty home for one test: `~/.claude`, `~/.codex` and the settings of the user stay out of
//! reach, so a harness started here sees no login at all.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use serde_json::json;
use terminal::allowlisted;

use crate::mock_api::{FAKE_TOKEN, MOCK_MODEL, MockApi};

const CLAUDE_VERSION: &str = "2.1.312";

/// The folder of all sandboxes. It stays short because Codex binds an AF_UNIX socket under
/// its home, limited to 108 chars.
const SHORT_ROOT: &str = "ide-t";
/// A sandbox older than this belongs to a run that died before its cleanup.
const STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
/// Windows refuses a removal while a process that just ended still holds a file: try again
/// for a few seconds, then leave the folder and say so.
const ATTEMPTS: usize = 20;
const RETRY_DELAY: Duration = Duration::from_millis(300);

static SWEEP: Once = Once::new();

const NO_BACKGROUND_TRAFFIC: &[(&str, &str)] = &[
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("DISABLE_AUTOUPDATER", "1"),
    ("DISABLE_TELEMETRY", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
];

/// Removed on every way out, panics included. A home holds a copy of the Codex daemon, and the
/// processes that lock it die with the job of their session, so removal retries for a moment.
pub struct Sandbox {
    pub home: PathBuf,
    pub project: PathBuf,
}

impl Sandbox {
    /// Stays short: Codex binds an AF_UNIX socket under `CODEX_HOME`, limited to 108 chars.
    pub fn new(name: &str) -> io::Result<Self> {
        let home = fresh_home(name)?;
        let project = home.join("project");
        fs::create_dir_all(&project)?;
        Ok(Self { home, project })
    }

    /// A home for a project that lives elsewhere and stays when the home goes.
    pub fn for_project(name: &str, project: &Path) -> io::Result<Self> {
        let home = fresh_home(name)?;
        fs::create_dir_all(&home)?;
        Ok(Self {
            home,
            project: project.to_path_buf(),
        })
    }

    /// The child environment with every home variable pointing here.
    pub fn env(&self) -> io::Result<Vec<(String, String)>> {
        let appdata = self.home.join("AppData/Roaming");
        let local = self.home.join("AppData/Local");
        let claude = self.home.join(".claude");
        let codex = self.home.join(".codex");
        for directory in [&appdata, &local, &claude, &codex] {
            fs::create_dir_all(directory)?;
        }
        let mut env: Vec<(String, String)> = allowlisted();
        let overrides = [
            ("USERPROFILE", native(&self.home)),
            ("HOME", native(&self.home)),
            ("HOMEPATH", native(&self.home)),
            ("APPDATA", native(&appdata)),
            ("LOCALAPPDATA", native(&local)),
            ("CLAUDE_CONFIG_DIR", native(&claude)),
            ("CODEX_HOME", native(&codex)),
        ];
        for (key, value) in overrides {
            env.retain(|(known, _)| !known.eq_ignore_ascii_case(key));
            env.push((key.to_string(), value));
        }
        Ok(env)
    }
}

/// The path of a child of this system: Windows tools want backslashes, and a Unix home is
/// a plain path that must keep its separators.
fn native(value: &Path) -> String {
    let text = value.to_string_lossy();
    if cfg!(windows) {
        text.replace('/', "\\")
    } else {
        text.into_owned()
    }
}

fn fresh_home(name: &str) -> io::Result<PathBuf> {
    let root = short_root();
    SWEEP.call_once(|| sweep_stale_in(&root, SystemTime::now(), STALE_AFTER));
    let id = std::process::id();
    let home = root.join(format!("{name}-{id}"));
    if home.exists() {
        remove(&home)?;
    }
    Ok(home)
}

/// The short root of all sandboxes, `<system temp>/ide-t`.
fn short_root() -> PathBuf {
    std::env::temp_dir().join(SHORT_ROOT)
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if let Err(error) = remove(&self.home) {
            eprintln!(
                "agent-testkit: the sandbox {} stays: {error}",
                self.home.display()
            );
        }
    }
}

/// Removes a folder, retrying while a closed process still holds a file inside it.
fn remove(path: &Path) -> io::Result<()> {
    let mut denied = None;
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            sleep(RETRY_DELAY);
        }
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => denied = Some(error),
            Err(error) => return Err(error),
        }
    }
    denied.map_or(Ok(()), Err)
}

/// Removes the folders and files of runs that died before their cleanup.
fn sweep_stale_in(root: &Path, now: SystemTime, stale_after: Duration) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if !is_stale(modified, now, stale_after) {
            continue;
        }
        let path = entry.path();
        if metadata.is_dir() {
            let _ = remove(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

fn is_stale(modified: SystemTime, now: SystemTime, stale_after: Duration) -> bool {
    now.duration_since(modified)
        .is_ok_and(|age| age >= stale_after)
}

/// A sandbox for `claude` with onboarding marked done, the project trusted, and the mock as API.
pub fn claude_env(sandbox: &Sandbox, mock: &MockApi) -> io::Result<Vec<(String, String)>> {
    let mut env = sandbox.env()?;
    let vars = NO_BACKGROUND_TRAFFIC
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()));
    env.extend(vars);
    let project = sandbox.project.to_string_lossy().replace('\\', "/");
    let state = json!({
        "hasCompletedOnboarding": true,
        "lastOnboardingVersion": CLAUDE_VERSION,
        "theme": "dark",
        "bypassPermissionsModeAccepted": true,
        "projects": {
            project: { "hasTrustDialogAccepted": true, "hasCompletedProjectOnboarding": true }
        },
    });
    fs::write(sandbox.home.join(".claude/.claude.json"), state.to_string())?;
    env.push(("ANTHROPIC_BASE_URL".to_string(), mock.anthropic_url()));
    env.push(("ANTHROPIC_AUTH_TOKEN".to_string(), FAKE_TOKEN.to_string()));
    // Deferred tools would need a scripted search turn, the tool channel is what is under test.
    env.push(("ENABLE_TOOL_SEARCH".to_string(), "false".to_string()));
    Ok(env)
}

/// A sandbox for `codex` with a provider that points at the mock and asks for no auth.
pub fn codex_env(sandbox: &Sandbox, mock: &MockApi) -> io::Result<Vec<(String, String)>> {
    let env = sandbox.env()?;
    let project = sandbox.project.to_string_lossy().replace('\\', "/");
    let url = mock.openai_url();
    // Without an explicit sandbox mode Codex offers an elevated sandbox setup on first start.
    let config = format!(
        r#"model = "{MOCK_MODEL}"
model_provider = "mock"
check_for_update_on_startup = false
sandbox_mode = "danger-full-access"
approval_policy = "never"

[model_providers.mock]
name = "mock"
base_url = "{url}"
wire_api = "responses"
requires_openai_auth = false
supports_websockets = false

[projects."{project}"]
trust_level = "trusted"

[analytics]
enabled = false

[otel]
log_user_prompt = false
"#
    );
    fs::write(sandbox.home.join(".codex/config.toml"), config)?;
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandbox_goes_when_it_is_dropped() {
        let sandbox = Sandbox::new("sandbox-drop").expect("a sandbox");
        let home = sandbox.home.clone();
        fs::write(home.join("a-file"), "text").expect("a file in the sandbox");
        assert!(home.is_dir());
        drop(sandbox);
        assert!(!home.exists());
    }

    #[test]
    fn a_sandbox_of_a_project_elsewhere_goes_when_it_is_dropped() {
        let project = test_support::TempDir::new("sandbox-project");
        let sandbox =
            Sandbox::for_project("sandbox-for-project", project.path()).expect("a sandbox");
        let home = sandbox.home.clone();
        assert!(home.is_dir());
        drop(sandbox);
        assert!(!home.exists());
    }

    #[test]
    fn a_folder_just_made_is_not_stale() {
        let now = SystemTime::now();
        assert!(!is_stale(now, now, STALE_AFTER));
        let old = now - STALE_AFTER - Duration::from_secs(1);
        assert!(is_stale(old, now, STALE_AFTER));
    }

    #[test]
    fn files_of_dead_runs_go_and_fresh_ones_stay() {
        let root = test_support::TempDir::new("sandbox-sweep");
        let dead = root.path().join("dead-1");
        let fresh = root.path().join("fresh-1");
        fs::write(&dead, "text").expect("a file of a dead run");
        fs::write(&fresh, "text").expect("a fresh file");
        fs::OpenOptions::new()
            .write(true)
            .open(&dead)
            .expect("the file of a dead run")
            .set_modified(SystemTime::now() - STALE_AFTER - Duration::from_secs(1))
            .expect("an old time");
        sweep_stale_in(root.path(), SystemTime::now(), STALE_AFTER);
        assert!(!dead.exists());
        assert!(fresh.exists());
    }
}
