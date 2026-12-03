//! What the console shows: the tree of a source and the answer to one statement.

use crate::data::Dialect;
use crate::protocol::Value;

/// One catalog of a source, with the schemas under it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Schema {
    pub catalog: Option<String>,
    pub schema: String,
    pub tables: Vec<Table>,
}

/// Whether a table is a table or a view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableKind {
    #[default]
    Table,
    View,
}

/// One table or view with what the driver knows about it. A driver that cannot answer
/// some of it sends the rest and says that the part is missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub kind: TableKind,
    pub columns: Vec<Column>,
    pub indexes: Vec<Index>,
    pub foreign_keys: Vec<ForeignKey>,
    /// Keys or indexes the driver refused to describe.
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// The type name of the driver, such as `VARCHAR` or `NUMERIC(10,2)`.
    pub type_name: String,
    pub kind: ColumnKind,
    pub nullable: bool,
    pub primary_key: bool,
}

/// How the console reads a value, not the exact type of the driver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnKind {
    Integer,
    Decimal,
    Number,
    Boolean,
    Text,
    Date,
    Time,
    Timestamp,
    Binary,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    pub unique: bool,
    pub columns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForeignKey {
    pub name: String,
    pub columns: Vec<String>,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
}

/// The answer to a statement: a grid, an update count, or both when a driver gives both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResultSet {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
    pub update_count: Option<u64>,
    /// The result was longer than [`crate::MAX_RESULT_ROWS`] or
    /// [`crate::MAX_RESULT_BYTES`], so the rest was not read.
    pub truncated: bool,
}

/// Whether a schema belongs to the product rather than to the user: its catalog and its
/// statistics. The tree lists these after the schemas of the user.
pub fn is_system_schema(name: &str) -> bool {
    const SYSTEM: [&str; 7] = [
        "INFORMATION_SCHEMA",
        "information_schema",
        "pg_catalog",
        "pg_toast",
        "performance_schema",
        "sys",
        "mysql",
    ];
    SYSTEM
        .iter()
        .any(|system| system.eq_ignore_ascii_case(name))
}

/// The schema a source opens to when the user has not chosen one. The driver names it: `current`
/// is what `Connection.getSchema()` returned, and it wins even when the tree does not list the
/// schema yet, as an empty database has no table of its own. Without it, the schema the product
/// opens to among `schemas` in tree order, and otherwise the first schema of the user. The
/// product schemas are `PUBLIC` in H2 unless the address names one with `SCHEMA=`, `public` in
/// PostgreSQL, the database of the address in MySQL and MariaDB, `main` in SQLite and `dbo` in
/// SQL Server. A product schema is never the default: without a schema of the user the answer
/// is `None`.
pub fn default_schema(
    dialect: Dialect,
    url: &str,
    schemas: &[String],
    current: Option<&str>,
) -> Option<String> {
    if let Some(current) = current.filter(|name| !name.is_empty() && !is_system_schema(name)) {
        return Some(current.to_owned());
    }
    let preferred = match dialect {
        Dialect::H2 => Some(h2_schema_of_url(url).unwrap_or_else(|| "PUBLIC".to_owned())),
        Dialect::PostgreSql => Some("public".to_owned()),
        Dialect::MySql | Dialect::MariaDb => database_of_url(url),
        Dialect::Sqlite => Some("main".to_owned()),
        Dialect::SqlServer => Some("dbo".to_owned()),
        Dialect::Oracle => None,
    };
    if let Some(preferred) = preferred
        && let Some(found) = schemas
            .iter()
            .find(|name| !is_system_schema(name) && name.eq_ignore_ascii_case(&preferred))
    {
        return Some(found.clone());
    }
    schemas.iter().find(|name| !is_system_schema(name)).cloned()
}

/// The `SCHEMA=` setting of an H2 address, which names the schema the connection starts in.
fn h2_schema_of_url(url: &str) -> Option<String> {
    url.split(';')
        .filter_map(|part| part.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case("SCHEMA"))
        .map(|(_, value)| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// The database a MySQL or MariaDB address names after its host, as in `jdbc:mysql://h/db`.
fn database_of_url(url: &str) -> Option<String> {
    let path = url.split_once("//")?.1.split_once('/')?.1;
    let name = path.split(['?', ';', '/']).next()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_product_schemas_are_recognised_whatever_their_case() {
        assert!(is_system_schema("INFORMATION_SCHEMA"));
        assert!(is_system_schema("pg_catalog"));
        assert!(is_system_schema("Performance_Schema"));
        assert!(!is_system_schema("PUBLIC"));
        assert!(!is_system_schema("petclinic"));
    }

    #[test]
    fn h2_opens_to_public_and_not_to_the_system_schema_before_it() {
        let schemas = names(&["INFORMATION_SCHEMA", "PUBLIC"]);
        assert_eq!(
            default_schema(Dialect::H2, "jdbc:h2:mem:petclinic", &schemas, None).as_deref(),
            Some("PUBLIC")
        );
    }

    #[test]
    fn h2_opens_to_the_schema_its_address_names() {
        let schemas = names(&["INFORMATION_SCHEMA", "PUBLIC", "APP"]);
        assert_eq!(
            default_schema(Dialect::H2, "jdbc:h2:mem:db;SCHEMA=app", &schemas, None).as_deref(),
            Some("APP")
        );
    }

    #[test]
    fn the_schema_the_driver_names_is_the_default_even_when_the_tree_lacks_it() {
        // A new H2 database has no table of its own: the tree lists the product schema only.
        let schemas = names(&["INFORMATION_SCHEMA"]);
        assert_eq!(
            default_schema(Dialect::H2, "jdbc:h2:file:walk", &schemas, Some("PUBLIC")).as_deref(),
            Some("PUBLIC")
        );
    }

    #[test]
    fn a_product_schema_is_never_the_default() {
        let schemas = names(&["INFORMATION_SCHEMA", "pg_catalog"]);
        assert_eq!(
            default_schema(Dialect::H2, "jdbc:h2:mem:x", &schemas, None),
            None
        );
        assert_eq!(
            default_schema(
                Dialect::H2,
                "jdbc:h2:mem:x",
                &schemas,
                Some("INFORMATION_SCHEMA")
            ),
            None
        );
    }

    #[test]
    fn mysql_opens_to_the_database_of_its_address() {
        let schemas = names(&["information_schema", "mysql", "petclinic"]);
        assert_eq!(
            default_schema(
                Dialect::MySql,
                "jdbc:mysql://localhost:3306/petclinic?x=1",
                &schemas,
                None
            )
            .as_deref(),
            Some("petclinic")
        );
    }

    #[test]
    fn sqlite_opens_to_main_and_a_missing_name_falls_back_to_the_first_user_schema() {
        assert_eq!(
            default_schema(Dialect::Sqlite, "jdbc:sqlite:x.db", &names(&["main"]), None).as_deref(),
            Some("main")
        );
        let schemas = names(&["sys", "reports"]);
        assert_eq!(
            default_schema(Dialect::Oracle, "jdbc:oracle:thin:@h", &schemas, None).as_deref(),
            Some("reports")
        );
        assert_eq!(
            default_schema(Dialect::H2, "jdbc:h2:mem:x", &[], None),
            None
        );
    }
}
