//! The tree of the Database window, as IntelliJ IDEA's Database Explorer shows it: the sources
//! are its roots, and the schemas, the groups of tables and views, the tables with their
//! columns, keys and indexes hang below them. The rows are built here from plain values, so
//! the window draws the same rows that the tests read.

use std::collections::{HashMap, HashSet};

use database::{Source, SourceId, Table, TableKind};

/// A node the user folds and opens, other than a table: a source, a schema, the group of
/// tables or of views of a schema, or a part of a table.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Fold {
    Source(SourceId),
    Schema {
        source: SourceId,
        schema: String,
    },
    /// `tables` or `views` of a schema.
    Group {
        source: SourceId,
        schema: String,
        group: &'static str,
    },
    /// `columns`, `keys` or `indexes` of a table.
    Part {
        source: SourceId,
        schema: String,
        table: String,
        part: &'static str,
    },
}

impl Fold {
    /// Whether the node is open before the user folds or opens it. A source is closed until
    /// the user expands it, which connects it. The keys and the indexes of a table are closed
    /// at first, as they are in the IDE.
    pub(crate) fn open_at_first(&self) -> bool {
        match self {
            Fold::Source(_) => false,
            Fold::Part { part, .. } => *part == "columns",
            _ => true,
        }
    }

    /// The source the node hangs below.
    pub(crate) fn source(&self) -> &SourceId {
        match self {
            Fold::Source(source)
            | Fold::Schema { source, .. }
            | Fold::Group { source, .. }
            | Fold::Part { source, .. } => source,
        }
    }
}

/// Whether a node is open, given what the user has folded and opened.
pub(crate) fn is_open(fold: &Fold, folded: &HashSet<Fold>, unfolded: &HashSet<Fold>) -> bool {
    if fold.open_at_first() {
        !folded.contains(fold)
    } else {
        unfolded.contains(fold)
    }
}

/// What a click on a row does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    /// Selects the source; a double click opens its console and connects it.
    Source(SourceId),
    /// Folds or opens the node.
    Fold(Fold),
    /// A click opens the table in the tree; a double click opens its rows.
    Table { source: SourceId, table: Table },
    /// A leaf: nothing happens.
    None,
}

impl Action {
    /// The source a row belongs to, when the action names it. A column, a key or an index
    /// names none: it is a leaf of a table.
    pub(crate) fn source(&self) -> Option<&SourceId> {
        match self {
            Action::Source(source) | Action::Table { source, .. } => Some(source),
            Action::Fold(fold) => Some(fold.source()),
            Action::None => None,
        }
    }
}

/// Where the grey hint of a row stands: right after the label, cut first when the row is
/// narrow, or at the right edge of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HintAt {
    AfterLabel,
    Cut,
    End,
}

/// What a row stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Source,
    Schema,
    Group,
    Table,
    Part,
    Column,
    Key,
    Index,
    /// A line of the tree that says what it waits for; it is not a node.
    Notice,
}

/// One row of the tree.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    /// The element id of the row. A table keeps `database-table-<name>`, which the tests use.
    pub id: String,
    pub kind: Kind,
    pub depth: usize,
    pub label: String,
    /// The grey text: a count after the label, the type of a column, or the target of a key.
    pub hint: Option<String>,
    pub hint_at: HintAt,
    pub icon: &'static str,
    /// Whether the row has a chevron: its children are folded or opened by its state.
    pub expandable: bool,
    pub open: bool,
    pub action: Action,
}

/// What the tree is built from: the sources, what each has read, and the state of the user.
pub(crate) struct Input<'a> {
    pub sources: &'a [Source],
    pub tables: &'a HashMap<SourceId, Vec<Table>>,
    pub loading: &'a HashSet<SourceId>,
    pub folded: &'a HashSet<Fold>,
    pub unfolded: &'a HashSet<Fold>,
    pub expanded: &'a HashSet<(SourceId, String, String)>,
    /// Whether the system schemas are listed.
    pub show_system: bool,
    /// The text of the filter: only the tables whose names contain it are listed, with the
    /// schemas and the groups that hold them. Empty when the tree is not filtered.
    pub filter: &'a str,
}

/// The rows of the tree, from the top: every source with its schemas, groups, tables and
/// the parts of the open tables.
pub(crate) fn entries(input: &Input) -> Vec<Entry> {
    let filter = input.filter.to_lowercase();
    let mut rows = Vec::new();
    for source in input.sources {
        let tables = input.tables.get(&source.id).map_or(&[][..], Vec::as_slice);
        let schemas = schemas_of(tables);
        let listed: Vec<&String> = schemas
            .iter()
            .filter(|schema| input.show_system || !database::is_system_schema(schema))
            .collect();
        let hint = match (schemas.len(), listed.len()) {
            (0, _) => None,
            (total, shown) if shown < total => Some(format!("{shown} of {total}")),
            (total, _) => Some(total.to_string()),
        };
        let shown: Vec<&String> = listed
            .into_iter()
            .filter(|schema| {
                filter.is_empty()
                    || tables.iter().any(|table| {
                        table.schema == **schema && table.name.to_lowercase().contains(&filter)
                    })
            })
            .collect();
        let fold = Fold::Source(source.id.clone());
        let open = is_open(&fold, input.folded, input.unfolded);
        rows.push(Entry {
            id: format!("database-source-{}", source.id),
            kind: Kind::Source,
            depth: 0,
            label: source.name.clone(),
            hint,
            hint_at: HintAt::End,
            icon: crate::database_sources::kind_icon(source.kind),
            expandable: true,
            open,
            action: Action::Source(source.id.clone()),
        });
        // A source that is folded shows nothing below it.
        if !open {
            continue;
        }
        if input.loading.contains(&source.id) {
            rows.push(Entry {
                id: format!("database-reading-{}", source.id),
                kind: Kind::Notice,
                depth: 1,
                label: "Reading the schema…".to_owned(),
                hint: None,
                hint_at: HintAt::AfterLabel,
                icon: "",
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
        for schema in shown {
            push_schema(&mut rows, input, source, tables, schema, &filter);
        }
    }
    rows
}

/// The path of every row: the ids of the row and of the rows it hangs below, from its source
/// down. An id alone does not name a row, because two sources can list one table; the keys of
/// the tree compare paths, and a row keeps its path while the rows around it change.
pub(crate) fn paths(rows: &[Entry]) -> Vec<Vec<String>> {
    let mut ancestors: Vec<String> = Vec::new();
    rows.iter()
        .map(|row| {
            // The rows come in the order of the tree, so the last row of each smaller depth is
            // the parent of this one.
            ancestors.truncate(row.depth);
            ancestors.push(row.id.clone());
            ancestors.clone()
        })
        .collect()
}

/// The schemas of a source in the order of the tree: the schemas of the user by name, and the
/// system schemas after them.
fn schemas_of(tables: &[Table]) -> Vec<String> {
    let mut schemas: Vec<String> = Vec::new();
    for table in tables {
        if !schemas.contains(&table.schema) {
            schemas.push(table.schema.clone());
        }
    }
    schemas.sort_by_cached_key(|schema| {
        (
            database::is_system_schema(schema),
            schema.to_ascii_lowercase(),
            schema.clone(),
        )
    });
    schemas
}

fn push_schema(
    rows: &mut Vec<Entry>,
    input: &Input,
    source: &Source,
    tables: &[Table],
    schema: &str,
    filter: &str,
) {
    let fold = Fold::Schema {
        source: source.id.clone(),
        schema: schema.to_owned(),
    };
    let open = is_open(&fold, input.folded, input.unfolded);
    rows.push(Entry {
        id: format!("database-schema-{schema}"),
        kind: Kind::Schema,
        depth: 1,
        label: if schema.is_empty() {
            "(no schema)".to_owned()
        } else {
            schema.to_owned()
        },
        hint: None,
        hint_at: HintAt::AfterLabel,
        icon: "databases/schema",
        expandable: true,
        open,
        action: Action::Fold(fold),
    });
    if !open {
        return;
    }
    for (group, views) in [("tables", false), ("views", true)] {
        let mut members: Vec<&Table> = tables
            .iter()
            .filter(|table| table.schema == schema && (table.kind == TableKind::View) == views)
            .filter(|table| table.name.to_lowercase().contains(filter))
            .collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by_cached_key(|table| (table.name.to_ascii_lowercase(), table.name.clone()));
        let fold = Fold::Group {
            source: source.id.clone(),
            schema: schema.to_owned(),
            group,
        };
        let open = is_open(&fold, input.folded, input.unfolded);
        rows.push(Entry {
            id: format!("database-group-{schema}-{group}"),
            kind: Kind::Group,
            depth: 2,
            label: group.to_owned(),
            hint: Some(members.len().to_string()),
            hint_at: HintAt::AfterLabel,
            icon: "nodes/folder",
            expandable: true,
            open,
            action: Action::Fold(fold),
        });
        if !open {
            continue;
        }
        for table in members {
            push_table(rows, input, &source.id, table);
        }
    }
}

/// A table and, when it is open, its parts. Each part is followed by its own rows, so the
/// columns stand right under `columns`, the keys under `keys` and the indexes under `indexes`.
fn push_table(rows: &mut Vec<Entry>, input: &Input, source: &SourceId, table: &Table) {
    let open = input
        .expanded
        .contains(&(source.clone(), table.schema.clone(), table.name.clone()));
    rows.push(Entry {
        id: format!("database-table-{}", table.name),
        kind: Kind::Table,
        depth: 3,
        label: table.name.clone(),
        hint: None,
        hint_at: HintAt::AfterLabel,
        icon: if table.kind == TableKind::View {
            "databases/view"
        } else {
            "databases/table"
        },
        expandable: true,
        open,
        action: Action::Table {
            source: source.clone(),
            table: table.clone(),
        },
    });
    if !open {
        return;
    }
    let primary: Vec<&str> = table
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| column.name.as_str())
        .collect();
    let keys = usize::from(!primary.is_empty()) + table.foreign_keys.len();
    push_part(rows, input, source, table, "columns", table.columns.len());
    if part_open(input, source, table, "columns") {
        for column in &table.columns {
            rows.push(Entry {
                id: format!("database-column-{}-{}", table.name, column.name),
                kind: Kind::Column,
                depth: 5,
                label: column.name.clone(),
                hint: Some(column.type_name.clone()),
                hint_at: HintAt::Cut,
                icon: if column.primary_key {
                    "databases/primaryKey"
                } else {
                    "databases/column"
                },
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
    }
    if keys > 0 {
        push_part(rows, input, source, table, "keys", keys);
    }
    if keys > 0 && part_open(input, source, table, "keys") {
        if !primary.is_empty() {
            rows.push(Entry {
                id: format!("database-key-{}-primary", table.name),
                kind: Kind::Key,
                depth: 5,
                label: format!("PRIMARY KEY ({})", primary.join(", ")),
                hint: None,
                hint_at: HintAt::AfterLabel,
                icon: "databases/primaryKey",
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
        for key in &table.foreign_keys {
            rows.push(Entry {
                id: format!("database-key-{}-{}", table.name, key.name),
                kind: Kind::Key,
                depth: 5,
                label: format!("{} ({})", key.name, key.columns.join(", ")),
                hint: Some(format!("→ {}", key.referenced_table)),
                hint_at: HintAt::End,
                icon: "databases/foreignKey",
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
    }
    if !table.indexes.is_empty() {
        push_part(rows, input, source, table, "indexes", table.indexes.len());
    }
    if !table.indexes.is_empty() && part_open(input, source, table, "indexes") {
        for index in &table.indexes {
            rows.push(Entry {
                id: format!("database-index-{}-{}", table.name, index.name),
                kind: Kind::Index,
                depth: 5,
                label: index.name.clone(),
                hint: Some(format!(
                    "{}{}",
                    index.columns.join(", "),
                    if index.unique { ", unique" } else { "" }
                )),
                hint_at: HintAt::End,
                icon: "databases/index",
                expandable: false,
                open: false,
                action: Action::None,
            });
        }
    }
}

/// Whether a part of a table is open: `columns`, `keys` or `indexes`.
fn part_open(input: &Input, source: &SourceId, table: &Table, part: &'static str) -> bool {
    let fold = Fold::Part {
        source: source.clone(),
        schema: table.schema.clone(),
        table: table.name.clone(),
        part,
    };
    is_open(&fold, input.folded, input.unfolded)
}

fn push_part(
    rows: &mut Vec<Entry>,
    input: &Input,
    source: &SourceId,
    table: &Table,
    part: &'static str,
    count: usize,
) {
    let fold = Fold::Part {
        source: source.clone(),
        schema: table.schema.clone(),
        table: table.name.clone(),
        part,
    };
    let open = is_open(&fold, input.folded, input.unfolded);
    rows.push(Entry {
        id: format!("database-part-{}-{part}", table.name),
        kind: Kind::Part,
        depth: 4,
        label: part.to_owned(),
        hint: Some(count.to_string()),
        hint_at: HintAt::AfterLabel,
        icon: "nodes/folder",
        expandable: true,
        open,
        action: Action::Fold(fold),
    });
}
