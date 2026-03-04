use std::path::{Path, PathBuf};
use std::time::Duration;

use cc_core::value_codec::{
    format_date_for_sqlite_text_storage, format_datetime_for_sqlite_text_storage,
    format_datetimeoffset_for_sqlite_text_storage, format_hierarchyid_as_path_text,
    format_uuid_as_lowercase_hyphenated, parse_date_from_sqlite_text,
    parse_datetime_from_sqlite_text, parse_datetimeoffset_from_sqlite_text,
    parse_hierarchyid_from_path_text, parse_uuid_from_text,
};
use cc_core::{CcError, DbValue};
use cc_db::{BackendKind, DbBackend};
use rusqlite::types::{Type, Value, ValueRef};
use rusqlite::{Connection, ToSql};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqliteTarget {
    File(PathBuf),
    InMemoryEphemeral,
    InMemoryShared { name: String },
}

#[derive(Debug, Clone)]
pub struct SqliteOpenOptions {
    pub allow_in_memory: bool,
    pub enable_write_ahead_logging: bool,
    pub busy_timeout: Duration,
}

impl Default for SqliteOpenOptions {
    fn default() -> Self {
        Self {
            allow_in_memory: false,
            enable_write_ahead_logging: true,
            busy_timeout: Duration::from_secs(5),
        }
    }
}

#[derive(Debug)]
pub struct SqliteBackend {
    conn: Connection,
}

impl SqliteBackend {
    pub fn open(target: SqliteTarget, options: SqliteOpenOptions) -> Result<Self, CcError> {
        validate_sqlite_target_allows_in_memory_usage(&target, options.allow_in_memory)?;
        let conn = open_sqlite_connection(&target)?;
        configure_sqlite_connection(&conn, &target, &options)?;
        Ok(Self { conn })
    }

    pub fn open_for_tests_with_in_memory_shared_db(name: &str) -> Result<Self, CcError> {
        let target = SqliteTarget::InMemoryShared {
            name: name.to_owned(),
        };
        let options = SqliteOpenOptions {
            allow_in_memory: true,
            ..SqliteOpenOptions::default()
        };
        Self::open(target, options)
    }
}

impl DbBackend for SqliteBackend {
    fn backend_kind(&self) -> BackendKind {
        BackendKind::Sqlite
    }

    fn execute_sql(&self, sql: &str, params: &[DbValue]) -> Result<usize, CcError> {
        let values: Vec<Value> = params.iter().map(db_value_to_sqlite_value).collect();
        let param_refs: Vec<&dyn ToSql> = values.iter().map(|v| v as &dyn ToSql).collect();
        self.conn
            .execute(sql, param_refs.as_slice())
            .map_err(sqlite_error_to_cc_error)
    }

    fn query_rows(&self, sql: &str, params: &[DbValue]) -> Result<Vec<Vec<DbValue>>, CcError> {
        let values: Vec<Value> = params.iter().map(db_value_to_sqlite_value).collect();
        let param_refs: Vec<&dyn ToSql> = values.iter().map(|v| v as &dyn ToSql).collect();

        let mut stmt = self.conn.prepare(sql).map_err(sqlite_error_to_cc_error)?;
        let column_count = stmt.column_count();
        let mut rows = stmt
            .query(param_refs.as_slice())
            .map_err(sqlite_error_to_cc_error)?;

        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(sqlite_error_to_cc_error)? {
            let mut converted = Vec::with_capacity(column_count);
            for i in 0..column_count {
                let value_ref = row.get_ref(i).map_err(sqlite_error_to_cc_error)?;
                converted.push(sqlite_value_ref_to_db_value(value_ref)?);
            }
            out.push(converted);
        }
        Ok(out)
    }
}

fn db_value_to_sqlite_value(value: &DbValue) -> Value {
    match value {
        DbValue::Null => Value::Null,
        DbValue::Bool(v) => Value::Integer(if *v { 1 } else { 0 }),
        DbValue::I32(v) => Value::Integer(i64::from(*v)),
        DbValue::I64(v) => Value::Integer(*v),
        DbValue::F64(v) => Value::Real(*v),
        DbValue::Text(v) => Value::Text(v.clone()),
        DbValue::Uuid(v) => Value::Text(format_uuid_as_lowercase_hyphenated(*v)),
        DbValue::Date(v) => Value::Text(format_date_for_sqlite_text_storage(*v)),
        DbValue::DateTime(v) => Value::Text(format_datetime_for_sqlite_text_storage(*v)),
        DbValue::DateTimeOffset(v) => {
            Value::Text(format_datetimeoffset_for_sqlite_text_storage(*v))
        }
        DbValue::DecimalText(v) => Value::Text(v.clone()),
        DbValue::Binary(v) => Value::Blob(v.clone()),
        DbValue::HierarchyId(v) => Value::Text(format_hierarchyid_as_path_text(v)),
    }
}

fn sqlite_value_ref_to_db_value(value: ValueRef<'_>) -> Result<DbValue, CcError> {
    match value {
        ValueRef::Null => Ok(DbValue::Null),
        ValueRef::Integer(v) => Ok(DbValue::I64(v)),
        ValueRef::Real(v) => Ok(DbValue::F64(v)),
        ValueRef::Text(v) => {
            let text = String::from_utf8(v.to_vec()).map_err(|err| {
                CcError::new(format!("invalid UTF-8 text from sqlite value: {}", err))
            })?;
            Ok(DbValue::Text(text))
        }
        ValueRef::Blob(v) => Ok(DbValue::Binary(v.to_vec())),
    }
}

pub fn parse_db_value_as_uuid(value: &DbValue) -> Result<Option<uuid::Uuid>, CcError> {
    match value {
        DbValue::Null => Ok(None),
        DbValue::Uuid(v) => Ok(Some(*v)),
        DbValue::Text(v) => parse_uuid_from_text(v).map(Some),
        other => Err(CcError::new(format!(
            "cannot parse sqlite value {:?} as UUID",
            sqlite_value_type_label(other)
        ))),
    }
}

pub fn parse_db_value_as_date(value: &DbValue) -> Result<Option<cc_core::Date>, CcError> {
    match value {
        DbValue::Null => Ok(None),
        DbValue::Date(v) => Ok(Some(*v)),
        DbValue::Text(v) => parse_date_from_sqlite_text(v).map(Some),
        other => Err(CcError::new(format!(
            "cannot parse sqlite value {:?} as DATE",
            sqlite_value_type_label(other)
        ))),
    }
}

pub fn parse_db_value_as_datetime(value: &DbValue) -> Result<Option<cc_core::DateTime>, CcError> {
    match value {
        DbValue::Null => Ok(None),
        DbValue::DateTime(v) => Ok(Some(*v)),
        DbValue::Text(v) => parse_datetime_from_sqlite_text(v).map(Some),
        other => Err(CcError::new(format!(
            "cannot parse sqlite value {:?} as DATETIME",
            sqlite_value_type_label(other)
        ))),
    }
}

pub fn parse_db_value_as_datetimeoffset(
    value: &DbValue,
) -> Result<Option<cc_core::DateTimeOffset>, CcError> {
    match value {
        DbValue::Null => Ok(None),
        DbValue::DateTimeOffset(v) => Ok(Some(*v)),
        DbValue::Text(v) => parse_datetimeoffset_from_sqlite_text(v).map(Some),
        other => Err(CcError::new(format!(
            "cannot parse sqlite value {:?} as DATETIMEOFFSET",
            sqlite_value_type_label(other)
        ))),
    }
}

pub fn parse_db_value_as_hierarchyid(
    value: &DbValue,
) -> Result<Option<cc_core::HierarchyId>, CcError> {
    match value {
        DbValue::Null => Ok(None),
        DbValue::HierarchyId(v) => Ok(Some(v.clone())),
        DbValue::Text(v) => parse_hierarchyid_from_path_text(v).map(Some),
        other => Err(CcError::new(format!(
            "cannot parse sqlite value {:?} as HIERARCHYID",
            sqlite_value_type_label(other)
        ))),
    }
}

fn sqlite_value_type_label(value: &DbValue) -> &'static str {
    match value {
        DbValue::Null => "NULL",
        DbValue::Bool(_) => "BOOL",
        DbValue::I32(_) => "I32",
        DbValue::I64(_) => "I64",
        DbValue::F64(_) => "F64",
        DbValue::Text(_) => "TEXT",
        DbValue::Uuid(_) => "UUID",
        DbValue::Date(_) => "DATE",
        DbValue::DateTime(_) => "DATETIME",
        DbValue::DateTimeOffset(_) => "DATETIMEOFFSET",
        DbValue::DecimalText(_) => "DECIMAL_TEXT",
        DbValue::Binary(_) => "BLOB",
        DbValue::HierarchyId(_) => "HIERARCHYID",
    }
}

fn validate_sqlite_target_allows_in_memory_usage(
    target: &SqliteTarget,
    allow_in_memory: bool,
) -> Result<(), CcError> {
    let is_in_memory = matches!(
        target,
        SqliteTarget::InMemoryEphemeral | SqliteTarget::InMemoryShared { .. }
    );
    if is_in_memory && !allow_in_memory {
        return Err(CcError::new(
            "in-memory sqlite target is disabled; set allow_in_memory=true to enable it explicitly",
        ));
    }
    Ok(())
}

fn open_sqlite_connection(target: &SqliteTarget) -> Result<Connection, CcError> {
    match target {
        SqliteTarget::File(path) => Connection::open(path).map_err(sqlite_error_to_cc_error),
        SqliteTarget::InMemoryEphemeral => {
            Connection::open_in_memory().map_err(sqlite_error_to_cc_error)
        }
        SqliteTarget::InMemoryShared { name } => {
            let uri = format!("file:{}?mode=memory&cache=shared", name);
            Connection::open_with_flags(
                &uri,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                    | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                    | rusqlite::OpenFlags::SQLITE_OPEN_URI,
            )
            .map_err(sqlite_error_to_cc_error)
        }
    }
}

fn configure_sqlite_connection(
    conn: &Connection,
    target: &SqliteTarget,
    options: &SqliteOpenOptions,
) -> Result<(), CcError> {
    conn.pragma_update(None, "foreign_keys", "ON")
        .map_err(sqlite_error_to_cc_error)?;
    conn.busy_timeout(options.busy_timeout)
        .map_err(sqlite_error_to_cc_error)?;

    if options.enable_write_ahead_logging && matches!(target, SqliteTarget::File(_)) {
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(sqlite_error_to_cc_error)?;
    }
    Ok(())
}

fn sqlite_error_to_cc_error(err: rusqlite::Error) -> CcError {
    CcError::new(format!("sqlite error: {}", err))
}

pub fn sqlite_target_file(path: impl AsRef<Path>) -> SqliteTarget {
    SqliteTarget::File(path.as_ref().to_path_buf())
}

pub fn sqlite_type_for_db_value(value: &DbValue) -> Type {
    match value {
        DbValue::Null => Type::Null,
        DbValue::Bool(_) | DbValue::I32(_) | DbValue::I64(_) => Type::Integer,
        DbValue::F64(_) => Type::Real,
        DbValue::Text(_)
        | DbValue::Uuid(_)
        | DbValue::Date(_)
        | DbValue::DateTime(_)
        | DbValue::DateTimeOffset(_)
        | DbValue::DecimalText(_)
        | DbValue::HierarchyId(_) => Type::Text,
        DbValue::Binary(_) => Type::Blob,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_open_requires_explicit_opt_in() {
        let result = SqliteBackend::open(
            SqliteTarget::InMemoryEphemeral,
            SqliteOpenOptions::default(),
        );
        assert!(result.is_err());
    }
}
