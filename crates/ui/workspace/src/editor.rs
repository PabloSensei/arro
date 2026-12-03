//! The boundary with the editor: `workspace` shows tabs, it does not know what
//! is inside them. The application decides which view opens a file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use ui_kit::*;

/// Line and column of a caret, from zero.
pub type Caret = (usize, usize);

/// Puts the caret somewhere.
pub type CaretSetter = Rc<dyn Fn(Caret, &mut App)>;

/// Changes how a file is written, by a name from [`LINE_ENDS`] or [`ENCODINGS`].
pub type FormatSetter = Rc<dyn Fn(&str, &mut App)>;

/// The indentation the user picks for one open file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentChoice {
    /// Indent with tabs.
    Tabs,
    /// Indent with spaces of the size the file has now.
    Spaces,
    /// A new size of one step for this file.
    Size(usize),
}

/// Indents one open file until it closes.
pub type IndentSetter = Rc<dyn Fn(IndentChoice, &mut App)>;

/// Writes unsaved changes before it returns. `Some` says why the text is still not on disk.
pub type SaveNow = Rc<dyn Fn(&mut App) -> Option<String>>;

/// What a tab with a rendered document shows: the text, the document, or both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewLayout {
    EditorOnly,
    #[default]
    Both,
    PreviewOnly,
}

/// What a tab of a file of a localized set shows: its text or the table of the set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BundleLayout {
    #[default]
    Text,
    Bundle,
}

/// Reads what a tab of a file of a localized set shows.
pub type BundleReader = Rc<dyn Fn(&App) -> BundleLayout>;

/// Changes what a tab of a file of a localized set shows.
pub type BundleSetter = Rc<dyn Fn(BundleLayout, &mut App)>;

/// Reads and changes what a tab of a file of a localized set shows: the tab itself and
/// the mode the layout of the project keeps for the file.
#[derive(Clone)]
pub struct BundleTab {
    pub layout: BundleReader,
    pub set_layout: BundleSetter,
}

/// Reads what a tab with a rendered document shows.
pub type PreviewReader = Rc<dyn Fn(&App) -> PreviewLayout>;

/// Changes what a tab with a rendered document shows.
pub type PreviewSetter = Rc<dyn Fn(PreviewLayout, &mut App)>;
/// Asks whether a tab may close; `false` keeps it open while its view asks the user.
pub type CloseGuard = Rc<dyn Fn(&mut App) -> bool>;

/// Reads and changes what a tab with a rendered document shows: the tab itself and the
/// mode the layout of the project keeps for the file.
#[derive(Clone)]
pub struct PreviewTab {
    pub layout: PreviewReader,
    pub set_layout: PreviewSetter,
}

/// A declaration around the caret. The path of the status bar names them after the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeCrumb {
    /// The name of the declaration.
    pub label: String,
    /// The icon of its kind, as the Structure window draws it.
    pub icon: &'static str,
    /// Where the name of the declaration starts, from zero.
    pub line: usize,
    pub column: usize,
}

/// What the status bar shows about the active tab.
#[derive(Clone, Default)]
pub struct EditorStatus {
    pub caret: String,
    pub eol: String,
    pub encoding: String,
    pub indent: String,
    /// The language of the file, as the application names it, for the indent menu.
    pub language: Option<String>,
    /// The file indents with tabs, for the menu of the status bar.
    pub indent_tabs: bool,
    /// The size of one indentation step.
    pub indent_size: usize,
    /// A `.editorconfig` file named the indentation.
    pub indent_editorconfig: bool,
    pub dirty: bool,
    /// The file is gone from disk while the tab keeps its text.
    pub deleted: bool,
    /// `Overwrite` while the editor replaces the character under the caret; empty otherwise,
    /// and then the status bar shows nothing.
    pub insert: String,
    /// The file has the read-only attribute on disk.
    pub read_only: bool,
    /// The declarations around the caret, outermost first.
    pub crumbs: Vec<CodeCrumb>,
}

/// An open editor as the workspace sees it.
#[derive(Clone)]
pub struct EditorTab {
    pub view: AnyView,
    pub focus: FocusHandle,
    pub status: Rc<dyn Fn(&App) -> EditorStatus>,
    /// Writes unsaved changes off the UI thread, for a closing tab.
    pub save: Rc<dyn Fn(&mut App)>,
    /// Writes unsaved changes before it returns, for a closing window.
    pub save_now: SaveNow,
    /// Line and column of the caret from zero, for the layout saved with the project.
    pub caret: Rc<dyn Fn(&App) -> Caret>,
    /// Puts the caret there; the file may still be loading.
    pub restore_caret: CaretSetter,
    /// Changes how the file is written: a line end (`LF`, `CRLF`, `CR`) or an encoding name.
    pub set_format: FormatSetter,
    /// Changes the indentation of the file until its tab closes.
    pub set_indent: IndentSetter,
    /// Takes the text on disk in place of the edits of the buffer; undo brings them back.
    pub reload_from_disk: Rc<dyn Fn(&mut App)>,
    /// What the tab with a rendered document shows; `None` for a file without a preview.
    pub preview: Option<PreviewTab>,
    /// What the tab of a file of a localized set shows; `None` for other files.
    pub bundle: Option<BundleTab>,
    /// Asks whether the tab may close. `false` keeps it open: a view with unsaved work
    /// shows its question here and closes itself once the user has answered. `None`
    /// closes the tab at once.
    pub can_close: Option<CloseGuard>,
    /// A tab that leaves the screen, such as the one another tab replaces: its view drops
    /// what it showed over the text. `None` for a tab without such a view.
    pub on_hidden: Option<HiddenGuard>,
    /// The labels of the status path of a tab that names no file, such as a data tab: its
    /// source, schema and table. `None` for a file, whose path the status bar shows.
    pub path_labels: Option<Vec<String>>,
}

/// What a tab does when it leaves the screen.
pub type HiddenGuard = Rc<dyn Fn(&mut App)>;

/// Line ends and encodings the status bar offers, by the names `EditorTab::set_format` takes.
pub const LINE_ENDS: [&str; 3] = ["LF", "CRLF", "CR"];
pub const ENCODINGS: [&str; 4] = ["UTF-8", "UTF-8 BOM", "UTF-16LE", "windows-1251"];

/// Opens a file. Must not read it on the calling thread.
pub type EditorFactory = Rc<dyn Fn(PathBuf, &mut Window, &mut App) -> EditorTab>;

/// Icons by file name or extension, given by the application: neutral crates
/// know no languages.
#[derive(Clone, Default)]
pub struct FileIcons {
    pub by_name: Vec<(&'static str, &'static str)>,
    pub fallback: &'static str,
}

/// The icon the application reads from the text of a file of one extension, such as the
/// kind of the type the file declares.
pub type ContentIconOf = fn(&Path, &str) -> &'static str;

/// The icons the application reads from the text of the files of one extension, by path.
/// The background index fills it when a file appears or changes; the window reads it while
/// it draws, so a frame never reads the disk for it. Until a file is read its icon is the
/// one of its name or extension.
#[derive(Clone)]
pub struct ContentIcons {
    extension: &'static str,
    icon_of: ContentIconOf,
    icons: Arc<RwLock<HashMap<PathBuf, &'static str>>>,
}

impl ContentIcons {
    /// The icons of the files of `extension`, without the dot, read by `icon_of`.
    pub fn new(extension: &'static str, icon_of: ContentIconOf) -> Self {
        Self {
            extension,
            icon_of,
            icons: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Whether the icons are read for this file: its extension is the one of the set.
    pub fn is_for(&self, path: &Path) -> bool {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(self.extension))
    }

    /// Reads the icon of one file from `text` and keeps it under the path the index gave
    /// and under its path inside `root`, which the windows that name a file from the
    /// project root show.
    pub fn set(&self, root: &Path, path: &Path, text: &str) {
        if !self.is_for(path) {
            return;
        }
        let icon = (self.icon_of)(path, text);
        let Ok(mut icons) = self.icons.write() else {
            return;
        };
        icons.insert(path.to_path_buf(), icon);
        if let Ok(inside) = path.strip_prefix(root) {
            icons.insert(inside.to_path_buf(), icon);
        }
    }

    /// Forgets the icon of a file that left the project.
    pub fn remove(&self, root: &Path, path: &Path) {
        let Ok(mut icons) = self.icons.write() else {
            return;
        };
        icons.remove(path);
        if let Ok(inside) = path.strip_prefix(root) {
            icons.remove(inside);
        }
    }

    /// The icon read from the text of the file, `None` while the index has not read it.
    pub fn icon(&self, path: &Path) -> Option<&'static str> {
        if !self.is_for(path) {
            return None;
        }
        let icons = self.icons.read().ok()?;
        icons.get(path).copied()
    }
}

/// The icons the application reads from the text of the files of the running process.
static CONTENT_ICONS: RwLock<Option<ContentIcons>> = RwLock::new(None);

/// Gives the process the icons the application reads from the text of files. A process
/// shows one set of file icons, as it shows one theme, so the last call is in force.
pub fn set_content_icons(icons: ContentIcons) {
    if let Ok(mut current) = CONTENT_ICONS.write() {
        *current = Some(icons);
    }
}

/// The icons the application reads from the text of files, when it has given any.
pub fn content_icons() -> Option<ContentIcons> {
    CONTENT_ICONS.read().ok().and_then(|icons| icons.clone())
}

impl FileIcons {
    /// The icon of a file. A whole file name wins over the extension, so a build script
    /// written in the Kotlin DSL is not taken for a Kotlin file. A file whose kind the
    /// application reads from its text takes the icon of that kind; until the file is
    /// read, or for a file it says nothing about, the extension decides.
    pub fn icon_for(&self, path: &Path) -> &'static str {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if let Some((_, icon)) = self
            .by_name
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(&name))
        {
            return icon;
        }
        if let Some(icon) = content_icons().and_then(|icons| icons.icon(path)) {
            return icon;
        }
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        self.by_name
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(&extension))
            .map_or(self.fallback, |entry| entry.1)
    }

    /// The icons of the languages the editor knows, by extension and by file name.
    /// The application adds its own files first, so a language it names itself wins.
    pub fn with_languages(mut self) -> Self {
        self.by_name.extend(LANGUAGE_ICONS);
        self
    }
}

/// The icons of the languages the editor knows, by extension and by file name. The
/// neutral crate only names file types; a language it knows through another crate stays
/// the business of the application.
const LANGUAGE_ICONS: &[(&str, &str)] = &[
    ("Dockerfile", "fileTypes/dockerfile"),
    ("Makefile", "fileTypes/makefile"),
    ("mk", "fileTypes/makefile"),
    ("ini", "fileTypes/ini"),
    ("Gemfile", "fileTypes/ruby"),
    ("Rakefile", "fileTypes/ruby"),
    (".bashrc", "fileTypes/shell"),
    (".zshrc", "fileTypes/shell"),
    (".profile", "fileTypes/shell"),
    ("py", "fileTypes/python"),
    ("pyw", "fileTypes/python"),
    ("c", "fileTypes/c"),
    ("h", "fileTypes/c"),
    ("cpp", "fileTypes/cpp"),
    ("cc", "fileTypes/cpp"),
    ("cxx", "fileTypes/cpp"),
    ("hpp", "fileTypes/cpp"),
    ("hh", "fileTypes/cpp"),
    ("hxx", "fileTypes/cpp"),
    ("cs", "fileTypes/csharp"),
    ("go", "fileTypes/go"),
    ("rs", "fileTypes/rust"),
    ("scala", "fileTypes/scala"),
    ("sc", "fileTypes/scala"),
    ("php", "fileTypes/php"),
    ("rb", "fileTypes/ruby"),
    ("gemspec", "fileTypes/ruby"),
    ("swift", "fileTypes/swift"),
    ("lua", "fileTypes/lua"),
    ("ps1", "fileTypes/powershell"),
    ("psm1", "fileTypes/powershell"),
    ("psd1", "fileTypes/powershell"),
    ("proto", "fileTypes/protobuf"),
    ("kt", "fileTypes/kotlin"),
    ("kts", "fileTypes/kotlin"),
    ("groovy", "fileTypes/groovy"),
    ("gvy", "fileTypes/groovy"),
    ("js", "fileTypes/javascript"),
    ("jsx", "fileTypes/javascript"),
    ("mjs", "fileTypes/javascript"),
    ("cjs", "fileTypes/javascript"),
    ("ts", "fileTypes/typescript"),
    ("tsx", "fileTypes/typescript"),
    ("mts", "fileTypes/typescript"),
    ("cts", "fileTypes/typescript"),
    ("json", "fileTypes/json"),
    ("yaml", "fileTypes/yaml"),
    ("yml", "fileTypes/yaml"),
    ("toml", "fileTypes/toml"),
    ("sql", "fileTypes/sql"),
    ("html", "fileTypes/html"),
    ("htm", "fileTypes/html"),
    ("css", "fileTypes/css"),
    ("md", "fileTypes/markdown"),
    ("markdown", "fileTypes/markdown"),
    ("sh", "fileTypes/shell"),
    ("bash", "fileTypes/shell"),
    ("zsh", "fileTypes/shell"),
    ("fish", "fileTypes/shell"),
    ("dockerfile", "fileTypes/dockerfile"),
    ("properties", "fileTypes/properties"),
    ("jar", "fileTypes/archive"),
    ("zip", "fileTypes/archive"),
    ("war", "fileTypes/archive"),
    ("ear", "fileTypes/archive"),
    ("tar", "fileTypes/archive"),
    ("gz", "fileTypes/archive"),
    ("tgz", "fileTypes/archive"),
    ("7z", "fileTypes/archive"),
    ("png", "fileTypes/image"),
    ("jpg", "fileTypes/image"),
    ("jpeg", "fileTypes/image"),
    ("gif", "fileTypes/image"),
    ("svg", "fileTypes/image"),
    ("ico", "fileTypes/image"),
    ("webp", "fileTypes/image"),
    ("bmp", "fileTypes/image"),
    ("csv", "fileTypes/csv"),
    ("tsv", "fileTypes/csv"),
    (".editorconfig", "fileTypes/editorConfig"),
    ("MANIFEST.MF", "fileTypes/manifest"),
    ("patch", "fileTypes/patch"),
    ("diff", "fileTypes/patch"),
    ("cmd", "fileTypes/microsoftWindows"),
    ("bat", "fileTypes/microsoftWindows"),
    ("xsd", "fileTypes/xsd"),
    ("graphql", "fileTypes/graphql"),
    ("gql", "fileTypes/graphql"),
    ("tf", "fileTypes/terraform"),
    ("hprof", "fileTypes/hprof"),
    ("jfr", "fileTypes/jfr"),
];

#[cfg(test)]
mod tests {
    use super::{ContentIcons, FileIcons};
    use std::path::Path;

    #[test]
    fn looks_up_by_name_then_extension() {
        let icons = FileIcons {
            by_name: vec![(".gitignore", "git"), ("xml", "xml")],
            fallback: "text",
        };
        assert_eq!(icons.icon_for(Path::new("a/.gitignore")), "git");
        assert_eq!(icons.icon_for(Path::new("a/pom.xml")), "xml");
        assert_eq!(icons.icon_for(Path::new("a/readme")), "text");
    }

    #[test]
    fn a_whole_file_name_wins_over_its_extension() {
        let icons = FileIcons {
            by_name: vec![("kts", "kotlin"), ("build.spec.kts", "script")],
            fallback: "text",
        };
        assert_eq!(icons.icon_for(Path::new("a/build.spec.kts")), "script");
        assert_eq!(icons.icon_for(Path::new("a/other.kts")), "kotlin");
        assert_eq!(icons.icon_for(Path::new("a/.editorconfig")), "text");
    }

    /// The icon read from the text answers under the path of the index and under the path
    /// inside the project root that the windows of the tree and of Git name.
    #[test]
    fn content_icons_answer_by_path_and_by_path_inside_the_root() {
        let content = ContentIcons::new("src", |_, text| {
            if text.contains("enum") {
                "nodes/enum"
            } else {
                "nodes/class"
            }
        });
        let root = Path::new("proj");
        let file = Path::new("proj/a/B.src");
        assert!(content.is_for(file));
        assert!(!content.is_for(Path::new("proj/a/B.txt")));
        assert_eq!(content.icon(file), None, "an unread file has no icon yet");

        content.set(root, file, "enum Kind");
        assert_eq!(content.icon(file), Some("nodes/enum"));
        assert_eq!(
            content.icon(Path::new("a/B.src")),
            Some("nodes/enum"),
            "the path inside the root answers too"
        );
        assert_eq!(
            content.icon(Path::new("other/B.src")),
            None,
            "another file of the same name keeps no icon"
        );

        content.set(root, file, "class Other");
        assert_eq!(content.icon(file), Some("nodes/class"));

        content.remove(root, file);
        assert_eq!(content.icon(file), None);
        assert_eq!(content.icon(Path::new("a/B.src")), None);
    }
}
