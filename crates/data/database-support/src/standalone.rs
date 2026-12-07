//! The support of a product that has no project: the drivers that an earlier download
//! left in the data folder and the helper that runs on any JDK of the machine.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use base::Cancel;
use database::{
    DownloadProgress, Driver, DriverKind, DriverPackage, Launch, Suggestion, Support,
    VendorTemplate,
};
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

use crate::drivers;
use crate::vendors;

/// The jar of the helper in the `helpers` folder of the program.
const HELPER_JAR: &str = "ide-db-helper.jar";
/// The class the helper starts with.
const HELPER_CLASS: &str = "ide.db.Helper";
/// The variable that moves the `helpers` folder away from the program.
const HELPERS_DIR: &str = "IDE_HELPERS_DIR";
/// The folder of the long-classpath jars inside the data folder.
const CLASSPATH_FOLDER: &str = "classpath";
/// The program of a JDK on this system.
const JAVA: &str = if cfg!(windows) { "java.exe" } else { "java" };
/// The separator of classpath entries on this system.
const ENTRY_SEPARATOR: char = if cfg!(windows) { ';' } else { ':' };
/// How many characters one argument may carry. Windows ends near 32k; the Unix limit is
/// larger, so the jar is only ever written there for an enormous classpath.
const COMMAND_LINE_LIMIT: usize = if cfg!(windows) { 30_000 } else { 100_000 };
/// The limit of a manifest line in bytes, a continuation line counts its leading space.
const LINE_LIMIT: usize = 72;
/// The folders of the usual JDK families under the program folder of Windows.
const WINDOWS_FAMILIES: &[&str] = &[
    "Java",
    "Eclipse Adoptium",
    "Eclipse Foundation",
    "Microsoft",
    "BellSoft",
    "Zulu",
    "Amazon Corretto",
    "IBM",
];

/// The title of the notice that no JDK was found.
pub const JDK_MISSING_TITLE: &str = "JDK not found";
/// The text of that notice: what the database window needs a JDK for.
pub const JDK_MISSING_DETAIL: &str =
    "Database connections run on a JDK. Install JDK 25, then press Check Again.";
/// The button that opens the download page of a JDK.
pub const JDK_DOWNLOAD_LABEL: &str = "Download JDK 25";
/// The title of the notice that a JDK was found after a second search.
pub const JDK_FOUND_TITLE: &str = "JDK found";

/// The drivers of the data folder, without a project that could carry its own.
#[derive(Clone, Debug)]
pub struct StandaloneSupport {
    /// The data folder of the product, where the downloaded drivers are kept.
    data_dir: PathBuf,
}

impl StandaloneSupport {
    /// The support of a product whose drivers live under `data_dir`, in
    /// `drivers/<group>/<artifact>/<version>/`.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
        }
    }

    fn helper_jar(&self) -> Result<PathBuf, String> {
        let helpers = helpers_dir()?;
        let helper = helpers.join(HELPER_JAR);
        if !helper.is_file() {
            return Err(format!(
                "{} is missing; build the helpers of the IDE first",
                helper.display()
            ));
        }
        Ok(helper)
    }
}

impl Support for StandaloneSupport {
    fn vendors(&self) -> Vec<VendorTemplate> {
        vendors::vendors()
    }

    fn drivers(&self) -> Vec<Driver> {
        drivers::installed(&self.data_dir)
            .into_iter()
            .map(|(kind, jar)| {
                let label = jar
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                Driver {
                    kind,
                    label,
                    jars: vec![jar],
                    module: None,
                }
            })
            .collect()
    }

    fn suggestions(&self) -> Vec<Suggestion> {
        Vec::new()
    }

    fn helper(&self, jars: &[PathBuf]) -> Result<Launch, String> {
        let java = find_java().ok_or_else(|| {
            "No JDK was found to start the database helper; set JAVA_HOME or put java into PATH."
                .to_owned()
        })?;
        let helper = self.helper_jar()?;
        let mut paths = Vec::with_capacity(jars.len() + 1);
        paths.push(helper);
        paths.extend(jars.iter().cloned());
        let classpath = classpath_argument(&paths, &self.data_dir)?;
        Ok(Launch::new(java)
            .arg("-cp")
            .arg(classpath)
            .arg(HELPER_CLASS))
    }

    fn packages(&self) -> Vec<DriverPackage> {
        drivers::packages()
    }

    fn versions(&self, kind: DriverKind) -> Result<Vec<String>, String> {
        drivers::versions(kind)
    }

    fn download(
        &self,
        kind: DriverKind,
        version: Option<&str>,
        progress: &DownloadProgress,
        cancel: &Cancel,
    ) -> Result<PathBuf, String> {
        drivers::download(kind, version, &self.data_dir, progress, cancel)
    }
}

/// The values of the machine the search for a JDK reads, kept apart so a test supplies
/// its own.
struct Machine {
    java_home: Option<OsString>,
    path: Option<OsString>,
    /// The folders a JDK of this system is usually installed in.
    usual: Vec<PathBuf>,
}

impl Machine {
    fn from_env() -> Self {
        let mut program_files = Vec::new();
        if cfg!(windows) {
            for name in ["ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(folder) = std::env::var_os(name) {
                    program_files.push(PathBuf::from(folder));
                }
            }
        }
        let usual = usual_folders(&program_files);
        Self {
            java_home: std::env::var_os("JAVA_HOME"),
            path: std::env::var_os("PATH"),
            usual,
        }
    }
}

/// The JDK folders of the system: the families under the program folder of Windows, the
/// two folders Unix distributions and macOS keep them in elsewhere.
fn usual_folders(program_files: &[PathBuf]) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if cfg!(windows) {
        for base in program_files {
            folders.extend(WINDOWS_FAMILIES.iter().map(|family| base.join(family)));
        }
    } else {
        folders.push(PathBuf::from("/usr/lib/jvm"));
        folders.push(PathBuf::from("/Library/Java/JavaVirtualMachines"));
    }
    folders
}

/// The program of the JDK the helper runs on, when the machine has one.
pub fn find_jdk() -> Option<PathBuf> {
    find_java()
}

fn find_java() -> Option<PathBuf> {
    find_java_in(&Machine::from_env())
}

/// The page that offers a JDK for this system: Adoptium Temurin 25, the release the
/// database helper is built for. A system this build does not name gets the release
/// page and filters the rest by hand.
pub fn jdk_download_url() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => {
            "https://adoptium.net/temurin/releases/?version=25&os=windows&arch=x64&package=jdk"
        }
        ("windows", "aarch64") => {
            "https://adoptium.net/temurin/releases/?version=25&os=windows&arch=aarch64&package=jdk"
        }
        ("macos", "x86_64") => {
            "https://adoptium.net/temurin/releases/?version=25&os=mac&arch=x64&package=jdk"
        }
        ("macos", "aarch64") => {
            "https://adoptium.net/temurin/releases/?version=25&os=mac&arch=aarch64&package=jdk"
        }
        ("linux", "x86_64") => {
            "https://adoptium.net/temurin/releases/?version=25&os=linux&arch=x64&package=jdk"
        }
        ("linux", "aarch64") => {
            "https://adoptium.net/temurin/releases/?version=25&os=linux&arch=aarch64&package=jdk"
        }
        _ => "https://adoptium.net/temurin/releases/?version=25&package=jdk",
    }
}

fn find_java_in(machine: &Machine) -> Option<PathBuf> {
    machine
        .java_home
        .as_ref()
        .map(PathBuf::from)
        .and_then(|home| java_in(&home))
        .or_else(|| machine.path.as_deref().and_then(java_in_path))
        .or_else(|| java_in_folders(&machine.usual))
}

/// The program of the JDK whose home folder is `home`: `bin/java`, or the `Contents/Home`
/// of a bundle on macOS.
fn java_in(home: &Path) -> Option<PathBuf> {
    let candidate = home.join("bin").join(JAVA);
    if candidate.is_file() {
        return Some(candidate);
    }
    let bundled = home.join("Contents").join("Home").join("bin").join(JAVA);
    bundled.is_file().then_some(bundled)
}

fn java_in_path(path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path).find_map(|folder| {
        let named = folder.join(JAVA);
        if named.is_file() {
            return Some(named);
        }
        // A Windows entry may name the program without its extension.
        let plain = folder.join("java");
        plain.is_file().then_some(plain)
    })
}

fn java_in_folders(folders: &[PathBuf]) -> Option<PathBuf> {
    for folder in folders {
        if let Some(java) = java_in(folder) {
            return Some(java);
        }
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        let mut homes: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        homes.sort();
        if let Some(java) = homes.iter().find_map(|home| java_in(home)) {
            return Some(java);
        }
    }
    None
}

/// The `helpers` folder of this program: `IDE_HELPERS_DIR`, then the folder next to the
/// program, then the resources of a bundle on macOS.
fn helpers_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os(HELPERS_DIR) {
        return Ok(PathBuf::from(dir));
    }
    let exe = std::env::current_exe()
        .map_err(|error| format!("The folder of the program is unknown: {error}"))?;
    Ok(helpers_for(&exe))
}

fn helpers_for(exe: &Path) -> PathBuf {
    let beside = exe.with_file_name("helpers");
    if beside.is_dir() {
        return beside;
    }
    let resources = platform::resources_dir(exe).join("helpers");
    if resources.is_dir() {
        return resources;
    }
    beside
}

/// The value of `-cp`: the entries joined by the separator of the system, or a jar that
/// lists them when the command line would be too long for the system.
fn classpath_argument(paths: &[PathBuf], data_dir: &Path) -> Result<OsString, String> {
    let separator = ENTRY_SEPARATOR.to_string();
    let joined: String = paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(&separator);
    if joined.len() <= COMMAND_LINE_LIMIT {
        return Ok(joined.into());
    }
    Ok(classpath_jar(data_dir, paths)?.into_os_string())
}

/// A jar with nothing but a manifest that lists the classpath, stored under its content:
/// a running program keeps its jar locked, so a changed classpath never touches it.
fn classpath_jar(data_dir: &Path, paths: &[PathBuf]) -> Result<PathBuf, String> {
    let manifest = manifest(paths);
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in manifest.bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let folder = data_dir.join(CLASSPATH_FOLDER);
    let file = folder.join(format!("classpath-{hash:016x}.jar"));
    if !file.is_file() {
        fs::create_dir_all(&folder)
            .map_err(|error| format!("The classpath folder cannot be created: {error}"))?;
        write_jar(&file, &manifest)
            .map_err(|error| format!("The classpath file cannot be written: {error}"))?;
    }
    Ok(file)
}

fn write_jar(file: &Path, manifest: &str) -> Result<(), String> {
    let temporary = file.with_extension("tmp");
    let mut jar = ZipWriter::new(
        File::create(&temporary).map_err(|error| format!("{}: {error}", temporary.display()))?,
    );
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    jar.start_file("META-INF/MANIFEST.MF", options)
        .map_err(|error| error.to_string())?;
    jar.write_all(manifest.as_bytes())
        .map_err(|error| error.to_string())?;
    jar.finish().map_err(|error| error.to_string())?;
    fs::rename(&temporary, file).map_err(|error| format!("{}: {error}", file.display()))
}

fn manifest(paths: &[PathBuf]) -> String {
    let urls: Vec<String> = paths.iter().map(|path| url_of(path)).collect();
    let attribute = format!("Class-Path: {}", urls.join(" "));
    let mut text = "Manifest-Version: 1.0\r\n".to_owned();
    // All ASCII after percent-encoding, so a line can break between any two bytes.
    let mut rest = attribute.as_str();
    let mut limit = LINE_LIMIT;
    while rest.len() > limit {
        let (line, tail) = rest.split_at(limit);
        text.push_str(line);
        text.push_str("\r\n ");
        rest = tail;
        limit = LINE_LIMIT - 1;
    }
    text.push_str(rest);
    text.push_str("\r\n\r\n");
    text
}

/// A directory needs the trailing slash, otherwise the JVM takes it for a jar. Output
/// directories may not exist yet, so anything that is not a file counts as a directory.
fn url_of(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text
        .strip_prefix(r"\\?\")
        .unwrap_or(&text)
        .replace('\\', "/");
    // A Unix path already starts with its slash; one more would make `file://home/...`,
    // where `home` is read as a host and the jar is never found.
    let mut url = if let Some(share) = text.strip_prefix("//") {
        format!("file://{}", encode(share))
    } else if text.starts_with('/') {
        format!("file:{}", encode(&text))
    } else {
        format!("file:/{}", encode(&text))
    };
    if !path.is_file() && !url.ends_with('/') {
        url.push('/');
    }
    url
}

fn encode(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for (index, byte) in path.bytes().enumerate() {
        let is_drive_colon = index == 1 && byte == b':';
        if is_drive_colon || byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Read;
    use std::path::{Path, PathBuf};

    use test_support::TempDir;

    use database::{DriverKind, Support};

    use super::{
        ENTRY_SEPARATOR, JAVA, Machine, StandaloneSupport, classpath_argument, find_java_in,
        helpers_for, jdk_download_url,
    };

    fn machine(java_home: Option<&Path>) -> Machine {
        Machine {
            java_home: java_home.map(|home| home.as_os_str().to_owned()),
            path: None,
            usual: Vec::new(),
        }
    }

    /// A home folder of a JDK: `bin/java` and nothing else.
    fn jdk(name: &str) -> TempDir {
        let folder = TempDir::new(name);
        let bin = folder.path().join("bin");
        fs::create_dir_all(&bin).expect("the bin folder of the JDK");
        fs::write(bin.join(JAVA), b"a stand-in of the program").expect("the program of the JDK");
        folder
    }

    #[test]
    fn the_java_home_of_the_machine_is_the_program_of_the_helper() {
        let home = jdk("database-jdk-home");

        let found = find_java_in(&machine(Some(home.path())));

        assert_eq!(found, Some(home.path().join("bin").join(JAVA)));
    }

    #[test]
    fn a_java_home_without_a_program_falls_through() {
        let empty = TempDir::new("database-jdk-empty");
        let home = jdk("database-jdk-path");
        let mut lookup = machine(Some(empty.path()));
        lookup.path = Some(
            std::env::join_paths([home.path().join("bin")])
                .expect("a path of the temporary program"),
        );

        let found = find_java_in(&lookup);

        assert_eq!(found, Some(home.path().join("bin").join(JAVA)));
    }

    #[test]
    fn a_machine_without_a_jdk_has_no_program() {
        assert_eq!(find_java_in(&machine(None)), None);
    }

    #[test]
    fn the_download_page_offers_the_jdk_of_the_system() {
        let url = jdk_download_url();

        assert!(url.starts_with("https://adoptium.net/"), "{url}");
        assert!(url.contains("version=25"), "{url}");
        assert!(url.contains("package=jdk"), "{url}");
    }

    #[test]
    fn the_drivers_of_the_data_folder_are_offered_and_no_source_is_suggested() {
        let folder = TempDir::new("database-standalone-drivers");
        let version = folder.path().join("drivers/com.h2database/h2/2.2.224");
        fs::create_dir_all(&version).expect("the folder of the driver");
        let jar = version.join("h2-2.2.224.jar");
        fs::write(&jar, b"a driver").expect("the jar of the driver");

        let support = StandaloneSupport::new(folder.path());
        let drivers = support.drivers();

        assert_eq!(drivers.len(), 1, "{drivers:?}");
        assert_eq!(drivers[0].kind, DriverKind::H2);
        assert_eq!(drivers[0].jars, vec![jar]);
        assert_eq!(drivers[0].module, None);
        assert!(support.suggestions().is_empty());
    }

    #[test]
    fn the_helpers_of_a_program_are_next_to_it() {
        let folder = TempDir::new("database-helpers");
        let exe = folder.path().join("arro-data.exe");
        let beside = folder.path().join("helpers");
        fs::create_dir_all(&beside).expect("the folder next to the program");

        assert_eq!(helpers_for(&exe), beside);
    }

    #[test]
    fn a_short_classpath_is_one_argument_with_the_separator_of_the_system() {
        let folder = TempDir::new("database-classpath-short");
        let helper = folder.path().join("helpers/ide-db-helper.jar");
        let driver = folder.path().join("postgresql-42.7.4.jar");
        fs::create_dir_all(helper.parent().expect("the helpers folder"))
            .expect("the helpers folder");
        fs::write(&helper, b"a helper").expect("the helper");
        fs::write(&driver, b"a driver").expect("the driver");

        let argument = classpath_argument(&[helper.clone(), driver.clone()], folder.path())
            .expect("a short classpath needs no file");

        assert_eq!(
            argument.to_string_lossy(),
            format!("{}{ENTRY_SEPARATOR}{}", helper.display(), driver.display())
        );
    }

    #[test]
    fn a_long_classpath_becomes_a_jar_with_the_same_entries() {
        let folder = TempDir::new("database-classpath-long");
        let paths: Vec<PathBuf> = (0..5000)
            .map(|index| folder.path().join(format!("drivers/driver-{index:05}.jar")))
            .collect();

        let argument = classpath_argument(&paths, folder.path())
            .expect("a long classpath is written to a jar");
        let jar = PathBuf::from(argument);

        assert_eq!(
            jar.extension().map(|extension| extension.to_str()),
            Some(Some("jar"))
        );
        assert!(jar.is_file(), "{}", jar.display());
        let mut archive = zip::ZipArchive::new(fs::File::open(&jar).expect("the jar"))
            .expect("a jar with a manifest");
        let mut manifest = String::new();
        archive
            .by_name("META-INF/MANIFEST.MF")
            .expect("the manifest of the jar")
            .read_to_string(&mut manifest)
            .expect("the text of the manifest");
        let joined = manifest.replace("\r\n ", "");
        let line = joined
            .lines()
            .find(|line| line.starts_with("Class-Path: "))
            .expect("the classpath of the manifest");
        let entries = &line["Class-Path: ".len()..];
        assert_eq!(entries.split(' ').count(), paths.len());
    }
}
