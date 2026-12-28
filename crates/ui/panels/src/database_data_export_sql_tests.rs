//! Export Data of the Database window: the SQL script of `INSERT` statements and the
//! name the save dialog suggests.
//!
//! `cargo test -p panels database_data_export_sql_tests`

use database::{Column, ColumnKind, Dialect, TableRef, Value};

use crate::database_data::{DataExportFormat, export_file_name, render_sql_export};

fn column(name: &str, kind: ColumnKind) -> Column {
    Column {
        name: name.into(),
        type_name: "TEXT".into(),
        kind,
        nullable: true,
        primary_key: false,
    }
}

#[test]
fn sql_inserts_every_row_with_a_comment_and_h2_literals() {
    let table = TableRef::new("my schema", "odd \"table\"");
    let columns = vec![
        column("ID", ColumnKind::Integer),
        column("First Name", ColumnKind::Text),
        column("NOTE \"x\"", ColumnKind::Text),
        column("BORN", ColumnKind::Date),
        column("SCORE", ColumnKind::Decimal),
        column("ACTIVE", ColumnKind::Boolean),
        column("MISSING", ColumnKind::Text),
        column("RAW", ColumnKind::Binary),
    ];
    let rows = vec![
        vec![
            Value::Integer(1),
            Value::Text("O'Brien\nline".into()),
            Value::Null,
            Value::Date("2026-12-18".into()),
            Value::Decimal("12.50".into()),
            Value::Boolean(true),
            Value::Text("back\\slash".into()),
            Value::Binary {
                base64: "AQID".into(),
                bytes: 3,
                truncated: false,
            },
        ],
        vec![
            Value::Integer(2),
            Value::Text(String::new()),
            Value::Text("tab\there".into()),
            Value::Date("2026-12-19".into()),
            Value::Real(1.5),
            Value::Boolean(false),
            Value::Null,
            Value::Null,
        ],
    ];

    assert_eq!(
        render_sql_export(&table, Dialect::H2, &columns, &rows),
        "-- Export my schema.odd \"table\"\n\
         INSERT INTO \"my schema\".\"odd \"\"table\"\"\" (\"ID\", \"First Name\", \"NOTE \"\"x\"\"\", \"BORN\", \"SCORE\", \"ACTIVE\", \"MISSING\", \"RAW\") VALUES (1, 'O''Brien\nline', NULL, DATE '2026-12-18', 12.50, TRUE, 'back\\slash', NULL);\n\
         INSERT INTO \"my schema\".\"odd \"\"table\"\"\" (\"ID\", \"First Name\", \"NOTE \"\"x\"\"\", \"BORN\", \"SCORE\", \"ACTIVE\", \"MISSING\", \"RAW\") VALUES (2, '', 'tab\there', DATE '2026-12-19', 1.5, FALSE, NULL, NULL);\n"
    );
}

#[test]
fn sql_uses_the_quotes_and_escapes_of_the_dialect() {
    let table = TableRef::new("my `db`", "tbl `name`");
    let columns = vec![
        column("a`b", ColumnKind::Text),
        column("FLAG", ColumnKind::Boolean),
    ];
    let rows = vec![vec![Value::Text("a\\b'c".into()), Value::Boolean(true)]];

    assert_eq!(
        render_sql_export(&table, Dialect::MySql, &columns, &rows),
        "-- Export my `db`.tbl `name`\n\
         INSERT INTO `my ``db```.`tbl ``name``` (`a``b`, `FLAG`) VALUES ('a\\\\b''c', 1);\n"
    );
}

#[test]
fn an_empty_table_renders_only_the_comment() {
    let table = TableRef::new("PUBLIC", "OWNERS");
    let columns = vec![
        column("ID", ColumnKind::Integer),
        column("NAME", ColumnKind::Text),
    ];

    assert_eq!(
        render_sql_export(&table, Dialect::H2, &columns, &[]),
        "-- Export PUBLIC.OWNERS\n"
    );
    assert_eq!(render_sql_export(&table, Dialect::H2, &[], &[]), "");
}

#[test]
fn the_sql_script_is_deterministic() {
    let table = TableRef::new("PUBLIC", "OWNERS");
    let columns = vec![
        column("ID", ColumnKind::Integer),
        column("NAME", ColumnKind::Text),
    ];
    let rows = vec![vec![Value::Integer(1), Value::Text("Ann".into())]];

    let first = render_sql_export(&table, Dialect::H2, &columns, &rows);
    let second = render_sql_export(&table, Dialect::H2, &columns, &rows);
    assert_eq!(first, second);
    assert_eq!(
        first,
        "-- Export PUBLIC.OWNERS\n\
         INSERT INTO \"PUBLIC\".\"OWNERS\" (\"ID\", \"NAME\") VALUES (1, 'Ann');\n"
    );
}

#[test]
fn the_default_file_name_of_sql_ends_in_sql() {
    assert_eq!(
        export_file_name("OWNERS", DataExportFormat::Sql),
        "OWNERS.sql"
    );
    assert_eq!(export_file_name("", DataExportFormat::Sql), "data.sql");
}
