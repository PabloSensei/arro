//! The products the Database dialog offers and the address each driver spells.
//!
//! The same list serves the project window of the language layer and the product without
//! a project: one artifact is one entry, whichever window asks.

use database::{DriverKind, VendorTemplate};

/// The products of the dialog and the address template of each.
pub fn vendors() -> Vec<VendorTemplate> {
    vec![
        VendorTemplate {
            kind: DriverKind::H2,
            title: "H2".into(),
            url_template: "jdbc:h2:{file}".into(),
            host: String::new(),
            port: None,
        },
        VendorTemplate {
            kind: DriverKind::PostgreSql,
            title: "PostgreSQL".into(),
            url_template: "jdbc:postgresql://{host}:{port}/{database}".into(),
            host: "localhost".into(),
            port: Some(5432),
        },
        VendorTemplate {
            kind: DriverKind::MySql,
            title: "MySQL".into(),
            url_template: "jdbc:mysql://{host}:{port}/{database}".into(),
            host: "localhost".into(),
            port: Some(3306),
        },
        VendorTemplate {
            kind: DriverKind::MariaDb,
            title: "MariaDB".into(),
            url_template: "jdbc:mariadb://{host}:{port}/{database}".into(),
            host: "localhost".into(),
            port: Some(3306),
        },
        VendorTemplate {
            kind: DriverKind::Sqlite,
            title: "SQLite".into(),
            url_template: "jdbc:sqlite:{file}".into(),
            host: String::new(),
            port: None,
        },
        VendorTemplate {
            kind: DriverKind::Oracle,
            title: "Oracle".into(),
            url_template: "jdbc:oracle:thin:@//{host}:{port}/{database}".into(),
            host: "localhost".into(),
            port: Some(1521),
        },
        VendorTemplate {
            kind: DriverKind::SqlServer,
            title: "SQL Server".into(),
            url_template: "jdbc:sqlserver://{host}:{port};databaseName={database}".into(),
            host: "localhost".into(),
            port: Some(1433),
        },
    ]
}
