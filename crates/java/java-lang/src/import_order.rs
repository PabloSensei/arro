//! The order of the rows of Alt+Enter that import a class. The language server gives them in
//! no order of its own, so the rows that import one name are ordered here: the packages of
//! the platform first, then the packages of the project, then the rest. Every row keeps its
//! slot, so the rows that import nothing stay where the server put them.

use std::path::PathBuf;

use lang_api::ActionEntry;

/// The prefixes of the packages the platform ships with.
const PLATFORM_PREFIXES: [&str; 3] = ["java.", "javax.", "jakarta."];

/// The name of the class and the package it is imported from, read from the title the server
/// gives the row: `Import 'Name' (package)`.
fn import_of(title: &str) -> Option<(&str, &str)> {
    let rest = title.strip_prefix("Import '")?;
    let (name, rest) = rest.split_once("' (")?;
    let package = rest.strip_suffix(')')?;
    Some((name, package))
}

/// Where the package of an import sorts among the imports of its name: 0 for the platform,
/// 1 for the project, 2 for the rest.
fn rank(package: &str, is_project: &impl Fn(&str) -> bool) -> u8 {
    if PLATFORM_PREFIXES
        .iter()
        .any(|prefix| package.starts_with(prefix))
    {
        0
    } else if is_project(package) {
        1
    } else {
        2
    }
}

/// Orders the import rows of every name in place. The rows of one name take the slots that
/// name already has, sorted by rank and in the server's order inside one rank, so the rows
/// between them do not move.
pub(crate) fn order_imports(entries: &mut Vec<ActionEntry>, is_project: impl Fn(&str) -> bool) {
    let mut groups: Vec<(&str, Vec<(usize, &str)>)> = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        let Some((name, package)) = import_of(&entry.title) else {
            continue;
        };
        match groups.iter_mut().find(|(known, _)| *known == name) {
            Some((_, rows)) => rows.push((at, package)),
            None => groups.push((name, vec![(at, package)])),
        }
    }
    // `from[slot]` is the old index of the row that moves to `slot`. A name with one import
    // has nothing to order, and its package is not looked up.
    let mut from: Vec<usize> = (0..entries.len()).collect();
    for (_, rows) in groups.iter().filter(|(_, rows)| rows.len() > 1) {
        let mut ranked: Vec<(u8, usize)> = rows
            .iter()
            .map(|&(at, package)| (rank(package, &is_project), at))
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);
        for ((slot, _), (_, row)) in rows.iter().zip(ranked) {
            from[*slot] = row;
        }
    }
    let mut taken: Vec<Option<ActionEntry>> = entries.drain(..).map(Some).collect();
    entries.extend(from.into_iter().filter_map(|old| taken[old].take()));
}

/// Whether a package is one of the project's own: a folder of the package, or the file of a
/// class of that name, lies under one of the source folders of the project.
pub(crate) fn in_sources(sources: &[PathBuf], package: &str) -> bool {
    let relative = package.replace('.', "/");
    sources.iter().any(|source| {
        let folder = source.join(&relative);
        folder.is_dir() || folder.with_extension("java").is_file()
    })
}

#[cfg(test)]
mod tests {
    use lang_api::ActionEntry;

    use super::{in_sources, order_imports};

    fn row(title: &str) -> ActionEntry {
        ActionEntry {
            title: title.to_owned(),
            kind: None,
            code: None,
            preferred: false,
            edits: Vec::new(),
            renames: Vec::new(),
            handle: None,
            resolve: None,
            rename: None,
        }
    }

    fn titles(entries: &[ActionEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.title.as_str()).collect()
    }

    #[test]
    fn the_platform_package_comes_first_and_the_rest_keep_the_server_order() {
        let mut entries = vec![
            row("Import 'Collection' (com.mysql.cj.x.protobuf.MysqlxCrud)"),
            row("Create field 'list'"),
            row("Import 'Collection' (com.mysql.cj.xdevapi)"),
            row("Import 'Collection' (java.util)"),
            row("Import 'Collection' (org.hibernate.mapping)"),
        ];
        order_imports(&mut entries, |_| false);
        assert_eq!(
            titles(&entries),
            [
                "Import 'Collection' (java.util)",
                "Create field 'list'",
                "Import 'Collection' (com.mysql.cj.x.protobuf.MysqlxCrud)",
                "Import 'Collection' (com.mysql.cj.xdevapi)",
                "Import 'Collection' (org.hibernate.mapping)",
            ]
        );
    }

    #[test]
    fn the_project_packages_come_after_the_platform_and_before_the_rest() {
        let mut entries = vec![
            row("Import 'Owner' (org.lib.model)"),
            row("Import 'Owner' (org.example.petclinic.owner)"),
            row("Import 'Owner' (javax.persistence)"),
        ];
        order_imports(&mut entries, |package| {
            package == "org.example.petclinic.owner"
        });
        assert_eq!(
            titles(&entries),
            [
                "Import 'Owner' (javax.persistence)",
                "Import 'Owner' (org.example.petclinic.owner)",
                "Import 'Owner' (org.lib.model)",
            ]
        );
    }

    #[test]
    fn each_name_orders_its_own_slots_and_the_others_do_not_move() {
        let mut entries = vec![
            row("Import 'List' (com.acme.util)"),
            row("Import 'Map' (com.acme.util)"),
            row("Import 'List' (java.util)"),
            row("Import 'Map' (java.util)"),
        ];
        order_imports(&mut entries, |_| false);
        assert_eq!(
            titles(&entries),
            [
                "Import 'List' (java.util)",
                "Import 'Map' (java.util)",
                "Import 'List' (com.acme.util)",
                "Import 'Map' (com.acme.util)",
            ]
        );
    }

    #[test]
    fn a_package_is_in_the_sources_when_its_folder_or_its_class_file_is() {
        let dir = test_support::TempDir::new("import-order-sources");
        let source = dir.path().join("src").join("main").join("java");
        std::fs::create_dir_all(source.join("com/example/owner")).unwrap();
        std::fs::write(source.join("com/example/Clinic.java"), "class Clinic {}").unwrap();
        let sources = vec![source];
        assert!(
            in_sources(&sources, "com.example.owner"),
            "a folder of the project"
        );
        assert!(
            in_sources(&sources, "com.example.Clinic"),
            "a class file of the project"
        );
        assert!(
            !in_sources(&sources, "com.mysql.cj.xdevapi"),
            "another package"
        );
        assert!(!in_sources(&[], "com.example.owner"), "no source folder");
    }
}
