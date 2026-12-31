//! Assembles the zip distribution: the release binary, helper jars, the launch script and
//! the notices. Release and dist stay out of `ci`, which has no JVM and no need for them.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::{Result, cargo, conpty, helpers, java_server, notice};

const EXE: &str = "arro.exe";
/// The helper that sends Ctrl+C to a program Arro runs, see `proc_sup::Process::interrupt`.
const CTRL_HELPER: &str = "ide-ctrl.exe";
const PDB: &str = "arro.pdb";
const PLATFORM: &str = "x86_64-pc-windows-msvc";
const README_TEMPLATE: &str = include_str!("../../../dist/README.txt");
/// The license of Arro itself, the GPL-3.0 text of `LICENSE`: every build carries it as
/// `LICENSE.txt`, as the GPL asks of whoever distributes the program.
pub(crate) const PROJECT_LICENSE: &str = include_str!("../../../LICENSE");

/// JaCoCo for Run with Coverage: the agent that runs and test runs start with, and the
/// parts the report helper links to. Maven Central serves each file at
/// `<MAVEN_CENTRAL>/<path>/<file>`; the hashes pin them as they pin the servers.
const JACOCO_VERSION: &str = "0.8.15";
const ASM_VERSION: &str = "9.10.1";
const JACOCO_SOURCE: &str = "https://github.com/jacoco/jacoco";
const MAVEN_CENTRAL: &str = "https://repo1.maven.org/maven2";
/// The ASM license, as the about page of the JaCoCo agent carries it.
const ASM_LICENSE: &str = include_str!("../../../dist/licenses/ASM-BSD-3-Clause.txt");
/// `(folder under download-jacoco, file, Maven path, SHA-256)`; the agent comes first.
const JACOCO_FILES: [(&str, &str, &str, &str); 5] = [
    (
        "agent",
        "org.jacoco.agent-0.8.15-runtime.jar",
        "org/jacoco/org.jacoco.agent/0.8.15",
        "fb5b0036a0899ea97edfa0fc2c7985b55f3f7c5695028163e5e60d4f3cf6075d",
    ),
    (
        "lib",
        "org.jacoco.core-0.8.15.jar",
        "org/jacoco/org.jacoco.core/0.8.15",
        "ade1e0fdb4cd80d8537b57c6edb70a1360c47fdc518c20c65314517479bc4d0d",
    ),
    (
        "lib",
        "asm-9.10.1.jar",
        "org/ow2/asm/asm/9.10.1",
        "ed825d10ab1399c8c0cb669e688cf0c8c82629b4c8399b58352b68e92ca10fcb",
    ),
    (
        "lib",
        "asm-commons-9.10.1.jar",
        "org/ow2/asm/asm-commons/9.10.1",
        "6d0abefb7cbf972ea16edb37ec14835372505063a45f976ab7ea889ed9497895",
    ),
    (
        "lib",
        "asm-tree-9.10.1.jar",
        "org/ow2/asm/asm-tree/9.10.1",
        "3dfb0d5b6a106cd40b5b250e39935fbf2f927f4477546a5369a3ac609cf0506b",
    ),
];

/// What the arro-jls archive leaves in the output folder.
pub(crate) struct JavaTools {
    pub(crate) license: PathBuf,
}

pub fn run(
    root: &Path,
    out: &Path,
    symbols: Option<&Path>,
    tools: Option<&Path>,
    zip: bool,
) -> Result {
    let out = absolute(out)?;
    let root = absolute(root)?;
    if out == root {
        return Err("refusing to write the distribution into the workspace root".into());
    }
    if out == root.join("dist") {
        return Err("dist is the template folder, choose another output directory".into());
    }
    let tools = tools_directory(tools)?;
    let symbols = match symbols {
        Some(dir) => absolute(dir)?,
        None => default_symbols_dir(&out),
    };
    fs::create_dir_all(&out)?;
    fs::create_dir_all(&symbols)?;
    if fs::canonicalize(&symbols)?.starts_with(fs::canonicalize(&out)?) {
        return Err(format!(
            "the symbols folder {} must be outside the distribution {}",
            symbols.display(),
            out.display()
        )
        .into());
    }
    remove_old(&out)?;

    build_release(&root)?;
    let target = target_directory(&root)?;
    let exe = target.join("release").join(EXE);
    if !exe.is_file() {
        return Err(format!("{} was not built", exe.display()).into());
    }
    let copied = out.join(EXE);
    fs::copy(&exe, &copied)?;
    println!("{}", copied.display());
    let shim = mcp_binary(&root)?;
    let copied = out.join(mcp_file_name());
    fs::copy(&shim, &copied)?;
    println!("{}", copied.display());
    // Stop asks a program to end through this helper first, so the shutdown hooks of a
    // server run; without it next to arro.exe every Stop kills the process.
    let ctrl = target.join("release").join(CTRL_HELPER);
    if !ctrl.is_file() {
        return Err(format!("{} was not built", ctrl.display()).into());
    }
    let copied = out.join(CTRL_HELPER);
    fs::copy(&ctrl, &copied)?;
    println!("{}", copied.display());

    let conpty = conpty::install(&root, &out)?;

    let helpers_dir = out.join("helpers");
    let jacoco = jacoco_lib(&tools)?;
    helpers::run_with(&root, &helpers_dir, None, Some(&jacoco))?;

    let java_tools = install_java_tools(&out, &tools)?;
    install_coverage_agent(&out, &tools)?;

    let commit = git(&root, &["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let date = git(&root, &["log", "-1", "--format=%cs"]).unwrap_or_else(|| "unknown".into());
    let saved = copy_symbols(&target.join("release"), &symbols, &commit)?;
    println!("symbols: {}", saved.display());
    let readme = README_TEMPLATE
        .replace("{{COMMIT}}", &commit)
        .replace("{{DATE}}", &date);
    write_text(&out.join("README.txt"), &readme)?;
    write_text(&out.join("THIRD-PARTY.txt"), &third_party(&root)?)?;
    let mut notice = notice::render(conpty);
    notice.push_str(&java_notice(&java_tools));
    write_text(&out.join("NOTICE.txt"), &notice)?;
    write_text(&out.join("LICENSE.txt"), PROJECT_LICENSE)?;

    println!("dist: {} (commit {commit}, {date})", out.display());
    if zip {
        let archive = zip_folder(&out)?;
        println!("{}", archive.display());
    }
    Ok(())
}

/// The folder next to the distribution: `<out>-symbols`.
pub(crate) fn default_symbols_dir(out: &Path) -> PathBuf {
    match out.file_name() {
        Some(name) => {
            let mut name = name.to_os_string();
            name.push("-symbols");
            out.with_file_name(name)
        }
        None => {
            let mut path = out.as_os_str().to_owned();
            path.push("-symbols");
            PathBuf::from(path)
        }
    }
}

/// `pdb` is far too big for the archive, and a user does not need it. It is kept by
/// commit next to a copy of the same executable, so `symbolize` reads a log of any
/// release with its own symbols.
fn copy_symbols(release: &Path, root: &Path, commit: &str) -> Result<PathBuf> {
    let pdb = release.join(PDB);
    if !pdb.is_file() {
        return Err(format!("{} was not built", pdb.display()).into());
    }
    let dir = root.join(commit);
    fs::create_dir_all(&dir)?;
    fs::copy(release.join(EXE), dir.join(EXE))?;
    fs::copy(&pdb, dir.join(PDB))?;
    Ok(dir)
}

pub(crate) fn absolute(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_owned())
    } else {
        Ok(env::current_dir()?.join(path))
    }
}

/// Only the files this command writes are replaced. Anything else in the folder stays.
fn remove_old(out: &Path) -> Result {
    for name in [
        EXE,
        "arro-mcp.exe",
        CTRL_HELPER,
        "README.txt",
        "THIRD-PARTY.txt",
        "NOTICE.txt",
        "LICENSE.txt",
        "conpty.dll",
        "OpenConsole.exe",
        PDB,
    ] {
        let file = out.join(name);
        if file.exists() {
            fs::remove_file(file)?;
        }
    }
    for folder in ["helpers", "tools"] {
        let folder = out.join(folder);
        if folder.exists() {
            fs::remove_dir_all(folder)?;
        }
    }
    Ok(())
}

/// The folder with `download-arro-jls` and `download-jacoco`: `--tools DIR` or
/// `$IDE_CORPUS/tools`.
pub(crate) fn tools_directory(tools: Option<&Path>) -> Result<PathBuf> {
    match tools {
        Some(dir) => absolute(dir),
        None => {
            let corpus = env::var_os("IDE_CORPUS").ok_or(
                "set IDE_CORPUS to the folder with tools/download-arro-jls and \
                 tools/download-jacoco, or pass --tools DIR",
            )?;
            Ok(PathBuf::from(corpus).join("tools"))
        }
    }
}

/// Installs the pinned arro-jls archive of this machine into `<out>/tools`.
pub(crate) fn install_java_tools(out: &Path, tools: &Path) -> Result<JavaTools> {
    install_java_tools_for(out, tools, java_server::current_platform())
}

/// Installs the pinned arro-jls archive of `platform`; the platform is fixed by the
/// target of the dist build.
pub(crate) fn install_java_tools_for(
    out: &Path,
    tools: &Path,
    platform: &str,
) -> Result<JavaTools> {
    let asset = java_server::asset(platform)?;
    install_server_archive(out, tools, &asset)
}

/// Installs one pinned archive: checks its SHA-256, unpacks it and copies the binary
/// and its license into `<out>/tools`.
pub(crate) fn install_server_archive(
    out: &Path,
    tools: &Path,
    asset: &java_server::Asset,
) -> Result<JavaTools> {
    let archive = tools.join("download-arro-jls").join(&asset.archive);
    verify_archive(&archive, asset.sha256, &asset.download, "arro-jls")?;
    let unpacked = out.join(format!(".unpack-arro-jls-{}", std::process::id()));
    let _ = fs::remove_dir_all(&unpacked);
    let result = (|| -> Result<JavaTools> {
        unpack(&archive, &unpacked)?;
        let binary = find_file(&unpacked, asset.binary).ok_or_else(|| {
            format!(
                "the arro-jls archive {} has no {}",
                asset.archive, asset.binary
            )
        })?;
        let license = find_file(&unpacked, "LICENSE")
            .ok_or_else(|| format!("the arro-jls archive {} has no LICENSE", asset.archive))?;
        let base = out.join("tools");
        fs::create_dir_all(&base)?;
        let server = base.join(asset.binary);
        fs::copy(&binary, &server)?;
        make_executable(&server)?;
        let target_license = base.join("arro-jls-LICENSE.txt");
        fs::copy(&license, &target_license)?;
        println!("dist: {}", server.display());
        Ok(JavaTools {
            license: target_license,
        })
    })();
    let _ = fs::remove_dir_all(&unpacked);
    result
}

/// A file named `name` anywhere under `folder`, case-insensitively.
fn find_file(folder: &Path, name: &str) -> Option<PathBuf> {
    let mut pending = vec![folder.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(entries) = fs::read_dir(next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .file_name()
                .is_some_and(|file| file.to_string_lossy().eq_ignore_ascii_case(name))
            {
                return Some(path);
            }
        }
    }
    None
}

/// Checks the pinned JaCoCo files in `tools/download-jacoco` and returns the folder of
/// the jars the coverage report helper is built against. A missing or different file
/// stops the release, as a missing server does.
pub(crate) fn jacoco_lib(tools: &Path) -> Result<PathBuf> {
    let base = tools.join("download-jacoco");
    for (folder, file, path, sha256) in JACOCO_FILES {
        verify_archive(
            &base.join(folder).join(file),
            sha256,
            &format!("{MAVEN_CENTRAL}/{path}/{file}"),
            "JaCoCo",
        )?;
    }
    Ok(base.join("lib"))
}

/// Puts the JaCoCo agent into `<out>/tools/coverage`, where Run with Coverage looks for
/// it next to the program (inside `Contents/Resources` of the macOS bundle).
pub(crate) fn install_coverage_agent(out: &Path, tools: &Path) -> Result<PathBuf> {
    let (folder, file, _, _) = JACOCO_FILES[0];
    let target = out.join("tools").join("coverage");
    fs::create_dir_all(&target)?;
    fs::copy(
        tools.join("download-jacoco").join(folder).join(file),
        target.join(file),
    )?;
    println!("dist: {}", target.display());
    Ok(target)
}

/// A missing or different archive stops `dist`: the release must name the file the
/// user has to fetch, not ship a different server.
pub(crate) fn verify_archive(path: &Path, expected: &str, download: &str, what: &str) -> Result {
    if expected.starts_with("PLACEHOLDER")
        || expected.len() != 64
        || !expected.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(format!(
            "the pinned SHA-256 of {what} is still a placeholder; fill it in \
             tools/xtask/src/java_server.rs"
        )
        .into());
    }
    if !path.is_file() {
        return Err(format!(
            "{} is missing. Download {what} and put the archive there: {download}",
            path.display()
        )
        .into());
    }
    let actual = conpty::sha256_file(path)?;
    if actual != expected.to_ascii_lowercase() {
        return Err(format!(
            "{}: SHA-256 {actual} does not match the pinned {expected}",
            path.display()
        )
        .into());
    }
    Ok(())
}

/// Unpacks `archive`. The Windows `tar.exe` reads both `.tar.gz` and the zip inside a
/// `.vsix`; GNU tar on Linux reads no zip, so a zip goes to `unzip` outside Windows.
pub(crate) fn unpack(archive: &Path, directory: &Path) -> Result {
    fs::create_dir_all(directory)?;
    let mut command = if is_zip(archive) && !cfg!(windows) {
        let mut command = Command::new("unzip");
        command
            .args(["-q", "-o"])
            .arg(archive)
            .arg("-d")
            .arg(directory);
        command
    } else {
        let mut command = Command::new(tar());
        command
            .args(["-x", "-f"])
            .arg(archive)
            .arg("-C")
            .arg(directory);
        command
    };
    check(&mut command)
}

/// A `.zip`, `.vsix` or `.jar`: an archive in the zip format.
fn is_zip(archive: &Path) -> bool {
    archive
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["zip", "vsix", "jar"]
                .iter()
                .any(|zip| extension.eq_ignore_ascii_case(zip))
        })
}

pub(crate) fn build_release(root: &Path) -> Result {
    let mut command = Command::new(cargo());
    // The stdio shim goes with the program, as `arro-mcp`: it is the way an agent
    // outside the window reaches the tools of the project.
    command
        .args([
            "build",
            "--release",
            "--package",
            "ide",
            "--package",
            "ide-mcp",
            "--package",
            "ide-ctrl",
        ])
        .current_dir(root);
    check(&mut command)
}

/// The name of the shim in a release: the crate builds `ide-mcp`, a release calls it
/// `arro-mcp`.
pub(crate) fn mcp_file_name() -> &'static str {
    if cfg!(windows) {
        "arro-mcp.exe"
    } else {
        "arro-mcp"
    }
}

/// The built shim that a release copies under [`mcp_file_name`].
pub(crate) fn mcp_binary(root: &Path) -> Result<PathBuf> {
    let name = if cfg!(windows) {
        "ide-mcp.exe"
    } else {
        "ide-mcp"
    };
    let path = target_directory(root)?.join("release").join(name);
    if !path.is_file() {
        return Err(format!("{} was not built", path.display()).into());
    }
    Ok(path)
}

pub(crate) fn target_directory(root: &Path) -> Result<PathBuf> {
    let metadata = metadata(root, &["--no-deps"])?;
    let target = metadata["target_directory"]
        .as_str()
        .ok_or("cargo metadata has no target directory")?;
    Ok(PathBuf::from(target))
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

pub(crate) fn write_text(path: &Path, text: &str) -> Result {
    let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    fs::write(path, text)?;
    Ok(())
}

/// Writes a text with LF endings, as a Linux release carries it.
pub(crate) fn write_unix_text(path: &Path, text: &str) -> Result {
    fs::write(path, text.replace("\r\n", "\n"))?;
    Ok(())
}

/// Sets the executable bits of a file of a Linux or macOS release. Windows has no
/// such bits, and a package built there keeps the file as it is.
pub(crate) fn make_executable(path: &Path) -> Result {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions)?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The archive sits next to the folder and holds the folder itself, as Windows `tar`
/// writes it. The command is a Windows tool, so no new dependency is needed.
fn zip_folder(out: &Path) -> Result<PathBuf> {
    let parent = out.parent().ok_or("the output folder has no parent")?;
    let name = out.file_name().ok_or("the output folder has no name")?;
    let mut archive_name = name.to_os_string();
    archive_name.push(".zip");
    let archive = parent.join(archive_name);
    if archive.exists() {
        fs::remove_file(&archive)?;
    }
    let mut command = Command::new(tar());
    command
        .args(["-a", "-c", "-f"])
        .arg(&archive)
        .arg("-C")
        .arg(parent)
        .arg(name);
    check(&mut command)?;
    Ok(archive)
}

/// The Windows `tar.exe` understands `-a` and writes a zip. A `tar` from a PATH full of
/// Unix tools may not, so the one under `SystemRoot` comes first.
pub(crate) fn tar() -> PathBuf {
    if let Some(root) = env::var_os("SystemRoot") {
        let tool = PathBuf::from(root).join("System32").join("tar.exe");
        if tool.is_file() {
            return tool;
        }
    }
    PathBuf::from("tar")
}

pub(crate) fn check(command: &mut Command) -> Result {
    let status = command.status()?;
    if status.success() {
        return Ok(());
    }
    Err(format!("{:?} failed: {status}", command.get_program()).into())
}

fn metadata(root: &Path, extra: &[&str]) -> Result<Value> {
    let output = Command::new(cargo())
        .args(["metadata", "--format-version", "1"])
        .args(extra)
        .current_dir(root)
        .output()?;
    if !output.status.success() {
        return Err("cargo metadata failed".into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// Every third-party crate in the graph of `ide`, grouped by the license expression that
/// `cargo metadata` reports. Workspace members are our own code and stay out.
pub(crate) fn third_party(root: &Path) -> Result<String> {
    third_party_for(root, PLATFORM)
}

/// The same list for the graph of another system, which carries other crates.
pub(crate) fn third_party_for(root: &Path, platform: &str) -> Result<String> {
    let metadata = metadata(root, &["--filter-platform", platform])?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?;
    let ide = packages
        .iter()
        .find(|package| package["name"] == "ide")
        .ok_or("cargo metadata has no ide package")?;
    let ide = ide["id"].as_str().ok_or("ide has no id")?.to_owned();
    let members: BTreeSet<&str> = metadata["workspace_members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let nodes: BTreeMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|node| Some((node["id"].as_str()?, node)))
        .collect();

    let mut seen = BTreeSet::new();
    let mut stack = vec![ide];
    while let Some(id) = stack.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(node) = nodes.get(id.as_str()) else {
            continue;
        };
        if let Some(deps) = node["deps"].as_array() {
            for dep in deps {
                let linked = dep["dep_kinds"].as_array().is_none_or(|kinds| {
                    kinds
                        .iter()
                        .any(|kind| kind["kind"].as_str() != Some("dev"))
                });
                if linked && let Some(package) = dep["pkg"].as_str() {
                    stack.push(package.to_owned());
                }
            }
        } else {
            for package in node["dependencies"].as_array().into_iter().flatten() {
                if let Some(package) = package.as_str() {
                    stack.push(package.to_owned());
                }
            }
        }
    }

    let by_id: BTreeMap<&str, &Value> = packages
        .iter()
        .filter_map(|package| Some((package["id"].as_str()?, package)))
        .collect();
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in &seen {
        if members.contains(id.as_str()) {
            continue;
        }
        let Some(package) = by_id.get(id.as_str()) else {
            continue;
        };
        let name = package["name"].as_str().unwrap_or("unknown");
        let version = package["version"].as_str().unwrap_or("unknown");
        let license = package["license"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                package["license_file"]
                    .as_str()
                    .map(|file| format!("see {file}"))
            })
            .ok_or_else(|| format!("{name} {version} reports no license"))?;
        groups
            .entry(license)
            .or_default()
            .push(format!("{name} {version}"));
    }
    Ok(render_third_party(&groups))
}

fn render_third_party(groups: &BTreeMap<String, Vec<String>>) -> String {
    let mut text = String::new();
    text.push_str("THIRD-PARTY SOFTWARE\n");
    text.push_str("====================\n\n");
    text.push_str(
        "The arro.exe binary contains the Rust crates below. They are grouped by the license\n",
    );
    text.push_str("expression reported by cargo metadata for ");
    text.push_str(PLATFORM);
    text.push_str(".\n\n");
    for (license, crates) in groups {
        let mut crates = crates.clone();
        crates.sort();
        text.push_str(license);
        text.push_str(&format!(
            " ({} {})\n",
            crates.len(),
            if crates.len() == 1 { "crate" } else { "crates" }
        ));
        text.push_str(&"-".repeat(license.len().max(10)));
        text.push('\n');
        for krate in crates {
            text.push_str("  ");
            text.push_str(&krate);
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str("BUNDLED JAVA TOOLS\n");
    text.push_str("==================\n\n");
    text.push_str(&format!(
        "arro-jls {version}, the pure-Rust Java language server of Arro, is bundled in\n\
         tools\\arro-jls.exe. It is licensed under the GNU General Public License, version 3\n\
         or later (GPL-3.0-or-later); the license text is in tools\\arro-jls-LICENSE.txt.\n\
         Sources: {source}\n\n",
        version = java_server::VERSION,
        source = java_server::SOURCE,
    ));
    text.push_str("BUNDLED ASSETS\n");
    text.push_str("==============\n\n");
    text.push_str(
        "The binary also embeds assets that are not Rust crates:\n\n\
         \x20 Inter 4.1, SIL Open Font License 1.1;\n\
         \x20 JetBrains Mono 2.304, SIL Open Font License 1.1;\n\
         \x20 icons built from Lucide 1.70.0 and 1.43.0, ISC (in part MIT, from Feather);\n\
         \x20 icons of the IntelliJ New UI set from JetBrains intellij-community (commit d5b79b00), Apache-2.0;\n\
         \x20 the default keymap from JetBrains intellij-community, Apache-2.0;\n\
         \x20 the scripts of Apache Maven Wrapper 3.3.4 (maven-wrapper-3.3.4), Apache-2.0,\n\
         \x20 written into every new Maven project; source https://github.com/apache/maven-wrapper.\n\n\
         conpty.dll and OpenConsole.exe, when they are shipped next to arro.exe, come from\n\
         Microsoft Windows Terminal and are MIT-licensed; NOTICE.txt holds that text.\n\n\
         NOTICE.txt holds the attribution, the font licenses and the Apache License 2.0.\n\
         IntelliJ IDEA and JetBrains are trademarks of JetBrains s.r.o.; this project is\n\
         not affiliated with JetBrains and contains no product logos.\n",
    );
    text
}

/// The part of `NOTICE.txt` about the bundled language server and JaCoCo.
pub(crate) fn java_notice(tools: &JavaTools) -> String {
    let mut text = String::new();
    text.push_str("\nJava language server\n-------------------\n\n");
    text.push_str(&format!(
        "arro-jls {version}, the pure-Rust Java language server of Arro, is bundled in\n\
         tools\\arro-jls.exe. It is licensed under the GNU General Public License, version 3\n\
         or later (GPL-3.0-or-later). Sources: {source}\n\n\
         The license text from its archive follows.\n\n",
        version = java_server::VERSION,
        source = java_server::SOURCE,
    ));
    match fs::read_to_string(&tools.license) {
        Ok(license) => {
            text.push_str(&license);
            text.push('\n');
        }
        Err(_) => {
            text.push_str(
                "The license text is in tools\\arro-jls-LICENSE.txt and at \
                 https://www.gnu.org/licenses/gpl-3.0.html.\n\n",
            );
        }
    }
    text.push_str(&format!(
        "\nJaCoCo {JACOCO_VERSION} runs Run with Coverage: its agent is bundled in\n\
         tools\\coverage, and org.jacoco.core with ASM {ASM_VERSION} (asm, asm-commons,\n\
         asm-tree) in helpers\\coverage. JaCoCo is licensed under the Eclipse Public\n\
         License 2.0 (EPL-2.0), https://www.eclipse.org/legal/epl-2.0/. Sources:\n\
         {JACOCO_SOURCE}\n\n\
         ASM is licensed under the BSD 3-Clause License; its text follows.\n\n"
    ));
    text.push_str(ASM_LICENSE);
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use test_support::TempDir;

    const TEST_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn fake_asset(_platform: &str) -> java_server::Asset {
        let platform = if cfg!(windows) {
            "windows-x86_64"
        } else {
            "linux-x86_64"
        };
        let (extension, binary) = if cfg!(windows) {
            ("zip", "arro-jls.exe")
        } else {
            ("tar.gz", "arro-jls")
        };
        let archive = format!("arro-jls-{}-{platform}.{extension}", java_server::VERSION);
        java_server::Asset {
            archive: archive.clone(),
            sha256: TEST_HASH,
            download: format!("https://example.invalid/{archive}"),
            binary,
        }
    }

    fn archive(tree: &Path, archive_file: &Path) {
        let mut command = Command::new(tar());
        if is_zip(archive_file) {
            command.args(["-a", "-c", "-f"]);
        } else {
            command.args(["-c", "-z", "-f"]);
        }
        command.arg(archive_file).arg("-C").arg(tree).arg(".");
        assert!(
            command.status().unwrap().success(),
            "{}",
            archive_file.display()
        );
    }

    fn fake_archive(root: &Path, asset: &java_server::Asset) -> PathBuf {
        let platform = asset.archive.split('-').nth(3).unwrap_or("windows-x86_64");
        let folder = root.join(format!("arro-jls-{}-{platform}", java_server::VERSION));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(asset.binary), b"server").unwrap();
        fs::write(folder.join("LICENSE"), b"the license").unwrap();
        fs::write(folder.join("README.md"), b"the readme").unwrap();
        let archive_file = root.join(&asset.archive);
        archive(&folder, &archive_file);
        archive_file
    }

    #[test]
    fn the_archive_is_unpacked_into_the_layout_the_search_expects() {
        let temp = TempDir::new("java-server-tools");
        let mut asset = fake_asset("windows-x86_64");
        let source = fake_archive(temp.path(), &asset);
        asset.sha256 = Box::leak(conpty::sha256_file(&source).unwrap().into_boxed_str());
        let tools = temp.path().join("tools");
        fs::create_dir_all(tools.join("download-arro-jls")).unwrap();
        fs::copy(
            &source,
            tools.join("download-arro-jls").join(&asset.archive),
        )
        .unwrap();
        let out = temp.path().join("out");

        let installed = install_server_archive(&out, &tools, &asset).unwrap();

        let server = out.join("tools").join(asset.binary);
        assert!(server.is_file());
        assert_eq!(fs::read(&server).unwrap(), b"server");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_ne!(
                fs::metadata(&server).unwrap().permissions().mode() & 0o111,
                0,
                "the language server is executable"
            );
        }
        assert_eq!(fs::read(&installed.license).unwrap(), b"the license");
        assert!(
            !out.join(format!(".unpack-arro-jls-{}", std::process::id()))
                .exists()
        );
    }

    #[test]
    fn a_wrong_hash_names_the_archive() {
        let temp = TempDir::new("java-server-hash");
        let asset = fake_asset("windows-x86_64");
        let source = fake_archive(temp.path(), &asset);
        let tools = temp.path().join("tools");
        fs::create_dir_all(tools.join("download-arro-jls")).unwrap();
        fs::copy(
            &source,
            tools.join("download-arro-jls").join(&asset.archive),
        )
        .unwrap();

        let error = install_server_archive(&temp.path().join("out"), &tools, &asset)
            .err()
            .expect("a different archive is an error")
            .to_string();
        assert!(error.contains(&asset.archive), "{error}");
        assert!(error.contains("SHA-256"), "{error}");
    }

    #[test]
    fn a_missing_archive_names_the_file_and_its_page() {
        let temp = TempDir::new("java-server-missing");
        let asset = fake_asset("windows-x86_64");
        let tools = temp.path().join("tools");
        let error = install_server_archive(&temp.path().join("out"), &tools, &asset)
            .err()
            .expect("a missing archive is an error")
            .to_string();
        assert!(error.contains(&asset.archive), "{error}");
        assert!(error.contains(&asset.download), "{error}");
    }

    #[test]
    fn third_party_groups_by_license_and_mentions_the_language_server() {
        let mut groups = BTreeMap::new();
        groups.insert("MIT".to_owned(), vec!["b 2".to_owned(), "a 1".to_owned()]);
        let text = render_third_party(&groups);
        assert!(text.contains("MIT (2 crates)"));
        let first = text.find("  a 1").unwrap();
        let second = text.find("  b 2").unwrap();
        assert!(first < second);
        assert!(text.contains(&format!("arro-jls {}", crate::java_server::VERSION)));
        assert!(text.contains("GPL-3.0-or-later"));
        assert!(text.contains("arro-jls-LICENSE.txt"));
    }

    #[test]
    fn notice_carries_the_server_license_and_the_coverage_licenses() {
        let temp = TempDir::new("java-server-notice");
        let license = temp.path().join("LICENSE");
        fs::write(&license, "GNU GENERAL PUBLIC LICENSE\nVersion 3\n").unwrap();
        let tools = JavaTools { license };
        let text = java_notice(&tools);
        assert!(
            text.contains(&format!("arro-jls {}", crate::java_server::VERSION)),
            "{text}"
        );
        assert!(text.contains("GPL-3.0-or-later"), "{text}");
        assert!(text.contains("GNU GENERAL PUBLIC LICENSE"), "{text}");
        assert!(text.contains("tools\\coverage"), "{text}");
        assert!(
            text.contains("Copyright (c) 2000-2011 INRIA, France Telecom"),
            "{text}"
        );
    }

    #[test]
    fn symbols_go_by_commit_next_to_the_distribution_not_into_it() {
        let temp = TempDir::new("symbols");
        let release = temp.path().join("target").join("release");
        fs::create_dir_all(&release).unwrap();
        fs::write(release.join(EXE), b"exe").unwrap();
        fs::write(release.join(PDB), b"pdb").unwrap();
        let out = temp.path().join("Arro");
        fs::create_dir_all(&out).unwrap();
        let symbols = default_symbols_dir(&out);
        assert_eq!(symbols, temp.path().join("Arro-symbols"));
        let saved = copy_symbols(&release, &symbols, "abc1234").unwrap();
        assert_eq!(saved, symbols.join("abc1234"));
        assert!(saved.join(EXE).is_file());
        assert!(saved.join(PDB).is_file());
        assert!(!out.join(PDB).exists());
    }
}
