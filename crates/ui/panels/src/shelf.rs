//! Shelves: patches of chosen files kept in the state folder of the project, and the
//! dialog that puts chosen files of a shelf back.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ui_kit::metrics::*;
use ui_kit::prelude::*;
use ui_kit::*;
#[cfg(test)]
use vcs::patch_files;
use vcs::patch_without;
use workspace::Workspace;

use crate::change_tree::{self, NodeKind, TreeNode};
use crate::git::Kind;
use crate::project_state::project_key;

static NEXT: AtomicU64 = AtomicU64::new(0);

/// One shelf: the name the user sees, the files the patch touches and the patch itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shelf {
    pub id: String,
    pub name: String,
    pub files: Vec<String>,
    pub patch: Vec<u8>,
    /// The kind of change of each file, as the headers of the patch say it.
    pub kinds: BTreeMap<String, Kind>,
}

impl Shelf {
    /// When the shelf was made, in seconds since 1970. `ShelfStore::create` writes the time in
    /// nanoseconds as the first digits of the id, so the shelf keeps its time without a field
    /// of its own.
    pub fn created_seconds(&self) -> Option<i64> {
        let nanos: u128 = self.id.get(..20)?.parse().ok()?;
        i64::try_from(nanos / 1_000_000_000).ok()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Meta {
    name: String,
    files: Vec<String>,
}

/// The shelves of one project, one folder in the state folder of the application.
#[derive(Clone, Debug)]
pub struct ShelfStore {
    dir: PathBuf,
}

impl ShelfStore {
    pub fn new(state_dir: &Path, root: &Path) -> Self {
        Self {
            dir: state_dir.join("shelf").join(project_key(root)),
        }
    }

    /// Newest first.
    pub fn list(&self) -> Vec<Shelf> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut shelves = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<Meta>(&text) else {
                continue;
            };
            let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let patch = std::fs::read(self.patch_path(id)).unwrap_or_default();
            shelves.push(Shelf {
                id: id.to_string(),
                name: meta.name,
                files: meta.files,
                kinds: patch_kinds(&patch),
                patch,
            });
        }
        shelves.sort_by(|a, b| b.id.cmp(&a.id));
        shelves
    }

    /// A name no shelf of the project has yet: `Changes`, `Changes (2)`, and so on.
    pub fn unique_name(&self, name: &str) -> String {
        let name = name.trim();
        let name = if name.is_empty() { "Changes" } else { name };
        let names: Vec<String> = self.list().into_iter().map(|shelf| shelf.name).collect();
        if !names.iter().any(|known| known == name) {
            return name.to_string();
        }
        for number in 2.. {
            let candidate = format!("{name} ({number})");
            if !names.iter().any(|known| known == &candidate) {
                return candidate;
            }
        }
        name.to_string()
    }

    pub fn create(&self, name: &str, files: Vec<String>, patch: Vec<u8>) -> std::io::Result<Shelf> {
        std::fs::create_dir_all(&self.dir)?;
        let id = self.next_id();
        let meta = Meta {
            name: name.to_string(),
            files,
        };
        // The patch first: a shelf is listed by its meta file, so it never shows without one.
        std::fs::write(self.patch_path(&id), &patch)?;
        std::fs::write(
            self.meta_path(&id),
            serde_json::to_string(&meta).unwrap_or_default(),
        )?;
        Ok(Shelf {
            id,
            name: meta.name,
            files: meta.files,
            kinds: patch_kinds(&patch),
            patch,
        })
    }

    pub fn rename(&self, id: &str, name: &str) -> std::io::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        let path = self.meta_path(id);
        let text = std::fs::read_to_string(&path)?;
        let mut meta: Meta = serde_json::from_str(&text).unwrap_or(Meta {
            name: name.to_string(),
            files: Vec::new(),
        });
        meta.name = name.to_string();
        std::fs::write(path, serde_json::to_string(&meta).unwrap_or_default())
    }

    pub fn delete(&self, id: &str) {
        let _ = std::fs::remove_file(self.meta_path(id));
        let _ = std::fs::remove_file(self.patch_path(id));
    }

    /// Takes the files that an Unshelve put back out of a shelf: the patch and the meta file
    /// keep the other files. Returns `true` when no file is left, and then the shelf is
    /// deleted. The new patch and meta file are written beside the old ones and renamed over
    /// them, so a failed write leaves the shelf as it was.
    pub fn remove_applied(&self, id: &str, applied: &[String]) -> std::io::Result<bool> {
        let meta_path = self.meta_path(id);
        let text = std::fs::read_to_string(&meta_path)?;
        let meta: Meta = serde_json::from_str(&text).map_err(std::io::Error::other)?;
        let patch = std::fs::read(self.patch_path(id))?;
        let rest = patch_without(&patch, applied);
        if rest.is_empty() {
            self.delete(id);
            return Ok(true);
        }
        let files: Vec<String> = meta
            .files
            .into_iter()
            .filter(|file| !applied.contains(file))
            .collect();
        let meta_text = serde_json::to_string(&Meta {
            name: meta.name,
            files,
        })
        .map_err(std::io::Error::other)?;
        replace_file(&self.patch_path(id), &rest)?;
        replace_file(&meta_path, meta_text.as_bytes())?;
        Ok(false)
    }

    fn next_id(&self) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|time| time.as_nanos())
            .unwrap_or_default();
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        format!("{nanos:020}-{serial:04}")
    }

    fn meta_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn patch_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.patch"))
    }
}

/// Writes `bytes` into `path` by way of a file beside it that is renamed over `path`, so a
/// failed write leaves the old file whole.
fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let written =
        std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// The kind of change of each file of a patch, read from the headers of its sections: a new
/// file is added, a removed file is deleted, and the other files are modified.
fn patch_kinds(patch: &[u8]) -> BTreeMap<String, Kind> {
    let text = String::from_utf8_lossy(patch);
    let mut kinds = BTreeMap::new();
    let mut section: Option<String> = None;
    for line in text.lines() {
        if let Some(header) = line.strip_prefix("diff --git ") {
            // The new name comes last in the header: `diff --git a/old b/new`.
            section = header.rsplit_once(" b/").map(|(_, path)| path.to_owned());
            if let Some(path) = &section {
                kinds.insert(path.clone(), Kind::Modified);
            }
        } else if let Some(path) = &section {
            if line.starts_with("new file mode ") {
                kinds.insert(path.clone(), Kind::Added);
            } else if line.starts_with("deleted file mode ") {
                kinds.insert(path.clone(), Kind::Deleted);
            }
        }
    }
    kinds
}

/// The creation time of a shelf as the Shelf tab shows it: `Today 15:40` and `Yesterday
/// 15:40` for the last two days, and the date with the time for an older shelf. `seconds` and
/// `now` count from 1970, and `zone` is the offset of the local zone in minutes.
pub(crate) fn created_label(seconds: i64, zone: i32, now: i64) -> String {
    let local = seconds + i64::from(zone) * 60;
    let rest = local.rem_euclid(86_400);
    let clock = format!("{:02}:{:02}", rest / 3_600, rest % 3_600 / 60);
    let days = (now + i64::from(zone) * 60).div_euclid(86_400) - local.div_euclid(86_400);
    let day = match days {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => ui_kit::time::date_of(local),
    };
    format!("{day} {clock}")
}

/// One row of the tree of the Shelf tab: a shelf, a folder of its files or one of its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShelfRow {
    pub(crate) node: TreeNode,
    /// The index of the shelf in the list the rows were built from.
    pub(crate) shelf: usize,
}

/// The key of the row of a shelf, as the collapsed set holds it. The folders of a shelf carry
/// the id of the shelf as their scope, so no key of a folder starts with this one.
pub(crate) fn shelf_key(id: &str) -> String {
    format!("shelf:{id}")
}

/// The rows of the Shelf tab. A shelf is a heading over its files. Its files are listed flat,
/// each with the folder it lies in, or by folder when `grouped` is set, and folders of one
/// file chain are folded as in the Commit tree. A shelf or a folder whose key is in
/// `collapsed` has no rows below it.
pub(crate) fn shelf_rows(
    shelves: &[Shelf],
    collapsed: &HashSet<String>,
    grouped: bool,
) -> Vec<ShelfRow> {
    let mut rows = Vec::new();
    for (shelf_index, shelf) in shelves.iter().enumerate() {
        let key = shelf_key(&shelf.id);
        let open = !collapsed.contains(&key);
        rows.push(ShelfRow {
            node: change_tree::heading(
                NodeKind::Group,
                0,
                key,
                shelf.name.clone(),
                String::new(),
                (0..shelf.files.len()).collect(),
                open,
            ),
            shelf: shelf_index,
        });
        if !open {
            continue;
        }
        if grouped {
            let entries: Vec<(&str, usize)> =
                shelf.files.iter().map(String::as_str).zip(0..).collect();
            rows.extend(
                change_tree::tree_rows(&entries, &shelf.id, 1, collapsed)
                    .into_iter()
                    .map(|node| ShelfRow {
                        node,
                        shelf: shelf_index,
                    }),
            );
        } else {
            rows.extend(
                shelf
                    .files
                    .iter()
                    .enumerate()
                    .map(|(index, path)| ShelfRow {
                        node: TreeNode {
                            kind: NodeKind::File,
                            depth: 1,
                            key: format!("shelf-file:{}:{index}", shelf.id),
                            label: path.rsplit('/').next().unwrap_or(path).to_owned(),
                            path: path.clone(),
                            file: Some(index),
                            files: vec![index],
                            open: false,
                        },
                        shelf: shelf_index,
                    }),
            );
        }
    }
    rows
}

/// The named parts of a patch, in the order of the patch.
#[cfg(test)]
pub fn patch_sections(patch: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(patch);
    let mut sections: Vec<(String, String)> = Vec::new();
    for line in text.split_inclusive('\n') {
        if line.starts_with("diff --git ") && !sections.is_empty() {
            let names = patch_files(sections.last().unwrap().1.as_bytes());
            if let Some(section) = sections.last_mut()
                && let Some(name) = names.first()
            {
                section.0 = name.clone();
            }
        }
        if line.starts_with("diff --git ") || sections.is_empty() {
            sections.push((String::new(), String::new()));
        }
        if let Some(section) = sections.last_mut() {
            section.1.push_str(line);
        }
    }
    for (name, text) in sections.iter_mut() {
        if name.is_empty() {
            *name = patch_files(text.as_bytes())
                .first()
                .cloned()
                .unwrap_or_default();
        }
    }
    sections
}

type Apply = Rc<dyn Fn(Vec<String>, bool, &mut App)>;

/// The dialog of Unshelve: the files of one shelf with ticks, and whether the shelf goes
/// away after it is applied.
pub struct UnshelveDialog {
    shelf: String,
    files: Vec<(String, bool)>,
    selected: usize,
    delete_after: bool,
    focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
    apply: Apply,
    scroll: ScrollHandle,
}

impl UnshelveDialog {
    pub fn show(
        shelf: &Shelf,
        apply: impl Fn(Vec<String>, bool, &mut App) + 'static,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let weak = cx.weak_entity();
        let shelf_name = shelf.name.clone();
        let mut files: Vec<(String, bool)> = shelf
            .files
            .iter()
            .map(|file| (file.clone(), true))
            .collect();
        files.sort();
        let view = cx.new(|cx| Self {
            shelf: shelf_name,
            files,
            selected: 0,
            delete_after: false,
            focus: cx.focus_handle(),
            workspace: weak,
            apply: Rc::new(apply),
            scroll: ScrollHandle::new(),
        });
        let focus = view.read(cx).focus.clone();
        workspace.show_overlay(view.into(), focus, window, cx);
    }

    fn chosen(&self) -> Vec<String> {
        self.files
            .iter()
            .filter(|(_, chosen)| *chosen)
            .map(|(file, _)| file.clone())
            .collect()
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some((_, chosen)) = self.files.get_mut(index) {
            *chosen = !*chosen;
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" => {
                self.selected = self.selected.saturating_sub(1);
                cx.stop_propagation();
                cx.notify();
            }
            "down" => {
                self.selected = (self.selected + 1).min(self.files.len().saturating_sub(1));
                cx.stop_propagation();
                cx.notify();
            }
            "space" | " " => {
                self.toggle(self.selected, cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.unpack(window, cx);
                cx.stop_propagation();
            }
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn unpack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.chosen();
        if files.is_empty() {
            return;
        }
        let delete_after = self.delete_after;
        (self.apply)(files, delete_after, cx);
        self.close(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.dismiss(window, cx))
            .ok();
    }
}

impl Render for UnshelveDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let width = px(460.);
        let left = (window.viewport_size().width - width) / 2.;
        let top = window.viewport_size().height * 0.22;
        let rows: Vec<AnyElement> = self
            .files
            .iter()
            .enumerate()
            .map(|(index, (file, chosen))| {
                let checked = *chosen;
                let file = file.clone();
                div()
                    .id(("unshelve-file", index))
                    .debug_selector(move || format!("unshelve-file-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .h(px(ROW_HEIGHT))
                    .px(px(ROW_PADDING_X))
                    .rounded(px(ROW_RADIUS))
                    .when(self.selected == index, |this| {
                        this.bg(theme.selection_inactive)
                    })
                    .hover({
                        let hover = theme.selection_hover;
                        move |style| style.bg(hover)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = index;
                        this.toggle(index, cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .size(px(14.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if checked {
                                theme.accent
                            } else {
                                ui_kit::checkbox_border(&theme)
                            })
                            .when(checked, |this| this.bg(theme.accent))
                            .child(
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(checked, |this| {
                                        this.child(
                                            div()
                                                .size(px(6.))
                                                .rounded(px(1.))
                                                .bg(theme.over_accent),
                                        )
                                    }),
                            ),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(file))
                    .into_any_element()
            })
            .collect();
        let delete = self.delete_after;
        let title: SharedString = format!("Unshelve {}", self.shelf).into();
        let shell = surface(&theme)
            .id("unshelve-dialog")
            .debug_selector(|| "unshelve-dialog".to_owned())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.key(event, window, cx)));
        let contents = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(DIALOG_PADDING))
            .gap(px(DIALOG_GAP))
            .child(
                scrollable(
                    "unshelve-files",
                    &self.scroll,
                    div()
                        .id("unshelve-files")
                        .flex()
                        .flex_col()
                        .max_h(px(300.))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(rows),
                    &theme,
                    window,
                    cx,
                )
                .flex_none(),
            )
            .child(
                div()
                    .id("unshelve-delete")
                    .debug_selector(|| "unshelve-delete".to_owned())
                    .flex()
                    .items_center()
                    .gap(px(SPACE_M))
                    .h(px(ROW_HEIGHT))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.delete_after = !this.delete_after;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(14.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if delete {
                                theme.accent
                            } else {
                                ui_kit::checkbox_border(&theme)
                            })
                            .when(delete, |this| this.bg(theme.accent)),
                    )
                    .child("Delete shelf after apply"),
            )
            .child(
                DialogButtons::new()
                    .primary(
                        dialog_button(
                            "unshelve-apply",
                            "unshelve-apply".to_owned(),
                            "Unshelve",
                            true,
                            true,
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.unpack(window, cx))),
                    )
                    .other(
                        dialog_button(
                            "unshelve-cancel",
                            "unshelve-cancel".to_owned(),
                            "Cancel",
                            false,
                            true,
                            &theme,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .into_row(),
            );
        let close = cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx));
        dialog_window(
            DialogSpec {
                key: "unshelve",
                title,
                extra: None,
                place: DialogPlace {
                    left: f32::from(left),
                    top: f32::from(top),
                    width: f32::from(width),
                    height: None,
                },
                min: (360., 240.),
            },
            shell,
            window,
            cx,
            close,
            contents,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use super::{
        Shelf, ShelfRow, ShelfStore, created_label, patch_kinds, patch_sections, shelf_rows,
    };
    use crate::git::Kind;

    #[test]
    fn safety_a_shelf_keeps_the_files_an_unshelve_did_not_take() {
        let state = test_support::scratch("shelf-keeps-rest");
        let root = state.join("project");
        let store = ShelfStore::new(&state, &root);
        let patch = [
            "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+ONE\n",
            "diff --git a/b.txt b/b.txt\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-two\n+TWO\n",
            "diff --git a/c.txt b/c.txt\n--- a/c.txt\n+++ b/c.txt\n@@ -1 +1 @@\n-three\n+THREE\n",
        ]
        .concat()
        .into_bytes();
        let files = ["a.txt", "b.txt", "c.txt"].map(str::to_owned).to_vec();
        let shelf = store.create("Changes", files, patch).unwrap();

        let gone = store
            .remove_applied(&shelf.id, &["a.txt".to_owned(), "b.txt".to_owned()])
            .unwrap();

        assert!(!gone, "c.txt stays in the shelf");
        let kept = store.list();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].files, ["c.txt"]);
        assert_eq!(vcs::patch_files(&kept[0].patch), ["c.txt"]);

        let gone = store
            .remove_applied(&shelf.id, &["c.txt".to_owned()])
            .unwrap();

        assert!(gone, "the last file takes the shelf away");
        assert!(store.list().is_empty());
    }

    #[test]
    fn the_patch_is_split_by_file() {
        let patch = b"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n+one\n\
diff --git a/dir/b.txt b/dir/b.txt\n--- a/dir/b.txt\n+++ b/dir/b.txt\n+two\n";

        let sections = patch_sections(patch);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].0, "a.txt");
        assert_eq!(sections[1].0, "dir/b.txt");
        assert!(sections[1].1.contains("+two"));
    }

    #[test]
    fn the_kind_of_each_file_comes_from_the_headers_of_its_patch() {
        let patch = "diff --git a/src/A.rs b/src/A.rs\nindex 111..222 100644\n--- a/src/A.rs\n+++ b/src/A.rs\n@@ -1 +1 @@\n-x\n+y\ndiff --git a/src/B.rs b/src/B.rs\nnew file mode 100644\nindex 0000000..333\n--- /dev/null\n+++ b/src/B.rs\n@@ -0,0 +1 @@\n+z\ndiff --git a/old.txt b/old.txt\ndeleted file mode 100644\nindex 444..0000000\n--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-w\n";
        let kinds = patch_kinds(patch.as_bytes());
        assert_eq!(kinds.get("src/A.rs"), Some(&Kind::Modified));
        assert_eq!(kinds.get("src/B.rs"), Some(&Kind::Added));
        assert_eq!(kinds.get("old.txt"), Some(&Kind::Deleted));
    }

    #[test]
    fn the_creation_label_names_today_and_yesterday_and_dates_an_older_shelf() {
        // 2023-11-14 22:13:20 UTC.
        let now: i64 = 1_700_000_000;
        assert_eq!(created_label(now - 600, 0, now), "Today 22:03");
        assert_eq!(created_label(now - 600, 180, now), "Today 01:03");
        assert_eq!(created_label(now - 86_400, 0, now), "Yesterday 22:13");
        assert_eq!(created_label(now - 3 * 86_400, 0, now), "2023-11-11 22:13");
    }

    #[test]
    fn the_rows_of_a_shelf_list_its_files_flat_or_by_folder_and_fold_when_closed() {
        let shelves = vec![Shelf {
            id: "a".to_owned(),
            name: "Changes".to_owned(),
            files: vec![
                "src/a/A.rs".to_owned(),
                "src/a/B.rs".to_owned(),
                "README.md".to_owned(),
            ],
            patch: Vec::new(),
            kinds: BTreeMap::new(),
        }];
        let labels = |rows: &[ShelfRow]| {
            rows.iter()
                .map(|row| row.node.label.clone())
                .collect::<Vec<String>>()
        };
        let open = HashSet::new();
        assert_eq!(
            labels(&shelf_rows(&shelves, &open, false)),
            ["Changes", "A.rs", "B.rs", "README.md"]
        );
        assert_eq!(
            labels(&shelf_rows(&shelves, &open, true)),
            ["Changes", "src/a", "A.rs", "B.rs", "README.md"]
        );
        let closed_shelf: HashSet<String> = ["shelf:a".to_owned()].into_iter().collect();
        assert_eq!(
            labels(&shelf_rows(&shelves, &closed_shelf, true)),
            ["Changes"]
        );
        let closed_folder: HashSet<String> = ["dir:a:src/a".to_owned()].into_iter().collect();
        assert_eq!(
            labels(&shelf_rows(&shelves, &closed_folder, true)),
            ["Changes", "src/a", "README.md"]
        );
    }
}
