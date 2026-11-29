//! The rows of the Stash tab: one heading for each stash over the tree of its files. The
//! window adds the icons, the branch and the date, and the diff preview.

use std::collections::HashSet;

use vcs::Stash;

use crate::change_tree::{self, NodeKind, TreeNode};
use crate::git::Kind;

/// One row of the tree of the Stash tab: a stash, a folder of its files or one of its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StashRow {
    pub(crate) node: TreeNode,
    /// The index of the stash in the list the rows were built from.
    pub(crate) stash: usize,
}

/// The key of the row of a stash, as the collapsed set holds it. The folders of a stash
/// carry the number of the stash as their scope, so no key of a folder starts with this one.
pub(crate) fn stash_key(index: usize) -> String {
    format!("stash:{index}")
}

/// The rows of the Stash tab. A stash is a heading over its files, and the folders of the
/// files fold as in the Commit tree. A stash or a folder whose key is in `collapsed` has no
/// rows below it. `files` holds the files of each stash with the kind of their change.
pub(crate) fn stash_rows(
    stashes: &[Stash],
    files: &[Vec<(String, Kind)>],
    collapsed: &HashSet<String>,
) -> Vec<StashRow> {
    let mut rows = Vec::new();
    for (stash_index, stash) in stashes.iter().enumerate() {
        let key = stash_key(stash_index);
        let open = !collapsed.contains(&key);
        let stash_files: &[(String, Kind)] = files.get(stash_index).map_or(&[], Vec::as_slice);
        rows.push(StashRow {
            node: change_tree::heading(
                NodeKind::Group,
                0,
                key,
                stash.message.clone(),
                String::new(),
                (0..stash_files.len()).collect(),
                open,
            ),
            stash: stash_index,
        });
        if !open {
            continue;
        }
        let entries: Vec<(&str, usize)> = stash_files
            .iter()
            .map(|(path, _)| path.as_str())
            .zip(0..)
            .collect();
        rows.extend(
            change_tree::tree_rows(&entries, &format!("stash:{stash_index}"), 1, collapsed)
                .into_iter()
                .map(|node| StashRow {
                    node,
                    stash: stash_index,
                }),
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::{StashRow, stash_rows};
    use crate::git::Kind;
    use std::collections::HashSet;
    use vcs::Stash;

    fn stash(index: usize, message: &str) -> Stash {
        Stash {
            index,
            message: message.to_owned(),
            branch: Some("main".to_owned()),
            date: "today".to_owned(),
        }
    }

    fn labels(rows: &[StashRow]) -> Vec<String> {
        rows.iter().map(|row| row.node.label.clone()).collect()
    }

    #[test]
    fn a_stash_lists_its_files_by_folder_and_closes_its_rows() {
        let stashes = [stash(0, "work"), stash(1, "older")];
        let files = [
            vec![
                ("src/a/A.txt".to_owned(), Kind::Modified),
                ("README.md".to_owned(), Kind::Added),
            ],
            vec![("src/b/B.txt".to_owned(), Kind::Deleted)],
        ];
        let open = HashSet::new();
        assert_eq!(
            labels(&stash_rows(&stashes, &files, &open)),
            // A chain of folders with one child each is one row, as in the Commit tree.
            [
                "work",
                "src/a",
                "A.txt",
                "README.md",
                "older",
                "src/b",
                "B.txt"
            ]
        );
        let closed: HashSet<String> = [super::stash_key(0)].into_iter().collect();
        assert_eq!(
            labels(&stash_rows(&stashes, &files, &closed)),
            ["work", "older", "src/b", "B.txt"]
        );
    }
}
