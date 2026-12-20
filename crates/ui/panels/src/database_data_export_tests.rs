//! Export Data of the Database window: the text of CSV, TSV and JSON and the name the
//! save dialog suggests.
//!
//! `cargo test -p panels database_data_export_tests`

use database::{Column, ColumnKind, Value};

use crate::database_data::{DataExportFormat, export_file_name, render_data_export};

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
fn csv_escapes_quotes_commas_and_line_breaks_and_keeps_null_and_unicode() {
    let columns = vec![
        column("ID", ColumnKind::Integer),
        column("NAME, \"x\"", ColumnKind::Text),
        column("NOTE", ColumnKind::Text),
        column("Заметка", ColumnKind::Text),
    ];
    let rows = vec![
        vec![
            Value::Integer(1),
            Value::Text("Ann, \"A\"".into()),
            Value::Null,
            Value::Text("Привет 🌍".into()),
        ],
        vec![
            Value::Integer(2),
            Value::Text("Bob\nline".into()),
            Value::Text(String::new()),
            Value::Text("tab\there".into()),
        ],
    ];

    assert_eq!(
        render_data_export(DataExportFormat::Csv, &columns, &rows),
        "ID,\"NAME, \"\"x\"\"\",NOTE,Заметка\n\
         1,\"Ann, \"\"A\"\"\",NULL,Привет 🌍\n\
         2,\"Bob\nline\",,tab\there\n"
    );
}

#[test]
fn tsv_escapes_tabs_line_breaks_and_backslashes_and_keeps_null() {
    let columns = vec![
        column("ID", ColumnKind::Integer),
        column("Имя\tколонки", ColumnKind::Text),
        column("NOTE", ColumnKind::Text),
    ];
    let rows = vec![
        vec![Value::Integer(1), Value::Text("Ann\tA".into()), Value::Null],
        vec![
            Value::Integer(2),
            Value::Text("Bob\nline\\end\r".into()),
            Value::Text("Привет".into()),
        ],
    ];

    assert_eq!(
        render_data_export(DataExportFormat::Tsv, &columns, &rows),
        "ID\tИмя\\tколонки\tNOTE\n\
         1\tAnn\\tA\tNULL\n\
         2\tBob\\nline\\\\end\\r\tПривет\n"
    );
}

#[test]
fn json_keeps_numbers_booleans_null_and_unicode_and_escapes_text() {
    let columns = vec![
        column("ID", ColumnKind::Integer),
        column("NAME", ColumnKind::Text),
        column("ACTIVE", ColumnKind::Boolean),
        column("SCORE", ColumnKind::Number),
        column("BORN", ColumnKind::Date),
        column("NOTE \"x\"", ColumnKind::Text),
        column("RATE", ColumnKind::Number),
    ];
    let rows = vec![
        vec![
            Value::Integer(1),
            Value::Text("Ann \"A\"\nПривет".into()),
            Value::Boolean(true),
            Value::Decimal("12.50".into()),
            Value::Date("2026-12-18".into()),
            Value::Null,
            Value::Real(1.5),
        ],
        vec![
            Value::Integer(2),
            Value::Text(String::new()),
            Value::Boolean(false),
            Value::Decimal("not a number".into()),
            Value::Time("12:30:00".into()),
            Value::Text("tab\there".into()),
            Value::Real(f64::NAN),
        ],
    ];

    let text = render_data_export(DataExportFormat::Json, &columns, &rows);
    assert!(
        text.starts_with("[\n{\"ID\": 1, \"NAME\": "),
        "the objects keep the order of the columns: {text:?}"
    );
    assert!(text.contains("Привет"), "Unicode stays readable: {text:?}");
    let value: serde_json::Value = serde_json::from_str(&text).expect("the export is JSON");
    assert_eq!(
        value,
        serde_json::json!([
            {
                "ID": 1,
                "NAME": "Ann \"A\"\nПривет",
                "ACTIVE": true,
                "SCORE": 12.5,
                "BORN": "2026-12-18",
                "NOTE \"x\"": null,
                "RATE": 1.5
            },
            {
                "ID": 2,
                "NAME": "",
                "ACTIVE": false,
                "SCORE": "not a number",
                "BORN": "12:30:00",
                "NOTE \"x\"": "tab\there",
                "RATE": "NaN"
            }
        ])
    );
}

#[test]
fn an_empty_table_renders_no_rows() {
    let columns = vec![
        column("ID", ColumnKind::Integer),
        column("NAME", ColumnKind::Text),
    ];

    assert_eq!(
        render_data_export(DataExportFormat::Csv, &columns, &[]),
        "ID,NAME\n"
    );
    assert_eq!(
        render_data_export(DataExportFormat::Tsv, &columns, &[]),
        "ID\tNAME\n"
    );
    assert_eq!(
        render_data_export(DataExportFormat::Json, &columns, &[]),
        "[]\n"
    );
    assert_eq!(render_data_export(DataExportFormat::Csv, &[], &[]), "");
    assert_eq!(render_data_export(DataExportFormat::Tsv, &[], &[]), "");
    assert_eq!(render_data_export(DataExportFormat::Json, &[], &[]), "[]\n");
}

#[test]
fn the_default_file_name_is_the_table_with_the_suffix_of_the_format() {
    assert_eq!(
        export_file_name("OWNERS", DataExportFormat::Csv),
        "OWNERS.csv"
    );
    assert_eq!(
        export_file_name("OWNERS", DataExportFormat::Tsv),
        "OWNERS.tsv"
    );
    assert_eq!(
        export_file_name("OWNERS", DataExportFormat::Json),
        "OWNERS.json"
    );
    assert_eq!(export_file_name("", DataExportFormat::Csv), "data.csv");
}
