use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

use cc_core::value_codec::{
    format_date_for_sqlite_text_storage, format_datetime_for_sqlite_text_storage,
    format_datetimeoffset_for_sqlite_text_storage, format_hierarchyid_as_path_text,
    format_uuid_as_lowercase_hyphenated, parse_date_from_sqlite_text,
    parse_datetime_from_sqlite_text, parse_datetimeoffset_from_sqlite_text,
    parse_hierarchyid_from_path_text, parse_uuid_from_text,
};
use cc_core::{CcError, DbValue, ScalarType};
use cc_db::{BackendKind, DbBackend};

pub type CsvSchemaResolverFn = dyn Fn(&Path, &str) -> Result<Option<CsvRecordSchema>, CcError>;

#[derive(Debug, Clone)]
pub struct CsvSqliteBridge {
    delimiter: u8,
}

#[derive(Debug, Clone, Default)]
pub struct CsvImportOptions {
    pub ignore_extra_columns: bool,
    pub append: bool,
    pub skip_header_separator: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CsvRecordSchema {
    pub table_name: Option<String>,
    pub column_types: HashMap<String, ScalarType>,
}

#[derive(Debug, Clone, Default)]
pub struct CsvSchemaRegistry {
    entries_by_key: HashMap<String, CsvRecordSchema>,
    aliases_by_key: HashMap<String, String>,
}

impl CsvSchemaRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_schema_for_key(
        &mut self,
        key: impl AsRef<str>,
        schema: CsvRecordSchema,
    ) -> Result<(), CcError> {
        let normalized = normalize_schema_key(key.as_ref())?;
        self.entries_by_key.insert(normalized, schema);
        Ok(())
    }

    pub fn register_alias(
        &mut self,
        alias_key: impl AsRef<str>,
        target_key: impl AsRef<str>,
    ) -> Result<(), CcError> {
        let alias = normalize_schema_key(alias_key.as_ref())?;
        let target = normalize_schema_key(target_key.as_ref())?;
        self.aliases_by_key.insert(alias, target);
        Ok(())
    }

    pub fn resolve_for_file(
        &self,
        source_path: &Path,
        default_table_name: &str,
    ) -> Result<Option<CsvRecordSchema>, CcError> {
        let candidates = build_schema_lookup_candidates(source_path, default_table_name)?;

        let mut matched_schemas = Vec::<CsvRecordSchema>::new();
        for key in &candidates {
            if let Some(schema) = self.entries_by_key.get(key) {
                matched_schemas.push(schema.clone());
            }
        }
        for key in &candidates {
            if let Some(target_key) = self.aliases_by_key.get(key)
                && let Some(schema) = self.entries_by_key.get(target_key)
            {
                matched_schemas.push(schema.clone());
            }
        }

        matched_schemas.dedup();
        match matched_schemas.len() {
            0 => Ok(None),
            1 => Ok(matched_schemas.into_iter().next()),
            _ => Err(CcError::new(format!(
                "ambiguous schema resolution for '{}' with candidate keys [{}]",
                source_path.display(),
                candidates.join(", ")
            ))),
        }
    }
}

impl CsvSqliteBridge {
    pub fn new(delimiter: u8) -> Result<Self, CcError> {
        if delimiter == 0 {
            return Err(CcError::new("delimiter cannot be NUL"));
        }
        Ok(Self { delimiter })
    }

    pub fn with_comma_delimiter() -> Self {
        Self { delimiter: b',' }
    }

    pub fn import_directory(
        &self,
        backend: &impl DbBackend,
        source_directory: impl AsRef<Path>,
        options: &CsvImportOptions,
        schema_registry: Option<&CsvSchemaRegistry>,
        schema_resolver: Option<&CsvSchemaResolverFn>,
        preprocess_path: Option<&dyn Fn(&Path) -> Result<PathBuf, CcError>>,
    ) -> Result<(), CcError> {
        ensure_backend_is_sqlite(backend)?;
        let mut source = source_directory.as_ref().to_path_buf();
        if let Some(preprocess) = preprocess_path {
            source = preprocess(&source)?;
        }
        if !source.exists() || !source.is_dir() {
            return Err(CcError::new(format!(
                "source directory '{}' does not exist or is not a directory",
                source.display()
            )));
        }

        let mut files = std::fs::read_dir(&source)
            .map_err(io_error_to_cc_error)?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|p| p.is_file())
            .collect::<Vec<_>>();
        files.sort();

        if files.is_empty() {
            return Ok(());
        }

        set_sqlite_foreign_keys_enabled(backend, false)?;
        let import_result = (|| -> Result<(), CcError> {
            for path in files {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| {
                        CcError::new(format!(
                            "cannot determine file stem for '{}'",
                            path.display()
                        ))
                    })?
                    .to_owned();

                let resolved =
                    resolve_table_name_and_schema(&path, &stem, schema_registry, schema_resolver)?;
                self.import_table(
                    backend,
                    &path,
                    &resolved.table_name,
                    options,
                    resolved.schema.as_ref(),
                    None,
                )?;
            }
            Ok(())
        })();

        let fk_result = set_sqlite_foreign_keys_enabled(backend, true);
        import_result.and(fk_result)
    }

    pub fn import_table(
        &self,
        backend: &impl DbBackend,
        csv_path: impl AsRef<Path>,
        table_name: &str,
        options: &CsvImportOptions,
        record_schema: Option<&CsvRecordSchema>,
        preprocess_path: Option<&dyn Fn(&Path) -> Result<PathBuf, CcError>>,
    ) -> Result<(), CcError> {
        ensure_backend_is_sqlite(backend)?;
        ensure_safe_sql_identifier(table_name)?;

        let mut source_file = csv_path.as_ref().to_path_buf();
        if let Some(preprocess) = preprocess_path {
            source_file = preprocess(&source_file)?;
        }
        if !source_file.exists() || !source_file.is_file() {
            return Err(CcError::new(format!(
                "CSV file '{}' does not exist",
                source_file.display()
            )));
        }

        let file = File::open(&source_file).map_err(io_error_to_cc_error)?;
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(self.delimiter)
            .from_reader(BufReader::new(file));

        let headers = reader
            .headers()
            .map_err(csv_error_to_cc_error)?
            .iter()
            .map(|h| h.trim().to_owned())
            .collect::<Vec<_>>();

        if headers.is_empty() {
            return Err(CcError::new("CSV header row is empty"));
        }
        for h in &headers {
            ensure_safe_sql_identifier(h)?;
        }

        let mut declared_types = fetch_sqlite_table_column_types(backend, table_name)?;
        if declared_types.is_empty() {
            create_sqlite_table_for_headers(backend, table_name, &headers, record_schema)?;
            declared_types = fetch_sqlite_table_column_types(backend, table_name)?;
        }

        let declared_lookup = declared_types
            .iter()
            .map(|(col, typ)| (col.to_lowercase(), typ.to_owned()))
            .collect::<HashMap<_, _>>();

        let mut import_columns = Vec::new();
        let mut missing_columns = Vec::new();
        for header in &headers {
            let key = header.to_lowercase();
            if declared_lookup.contains_key(&key) {
                import_columns.push(header.to_owned());
            } else if options.ignore_extra_columns {
                continue;
            } else {
                missing_columns.push(header.to_owned());
            }
        }
        if !missing_columns.is_empty() {
            return Err(CcError::new(format!(
                "CSV has columns not present in table '{}': {}",
                table_name,
                missing_columns.join(", ")
            )));
        }
        if import_columns.is_empty() {
            return Err(CcError::new(format!(
                "no importable columns found for table '{}'",
                table_name
            )));
        }

        if !options.append {
            backend.execute_sql(&format!("DELETE FROM {table_name}"), &[])?;
        }

        let header_lookup = headers
            .iter()
            .enumerate()
            .map(|(i, h)| (h.to_lowercase(), i))
            .collect::<HashMap<_, _>>();

        let placeholders = (1..=import_columns.len())
            .map(|idx| format!("?{idx}"))
            .collect::<Vec<_>>()
            .join(", ");
        let insert_sql = format!(
            "INSERT INTO {table_name} ({}) VALUES ({})",
            import_columns.join(", "),
            placeholders
        );

        let mut is_first_data_row = true;
        for row in reader.records() {
            let record = row.map_err(csv_error_to_cc_error)?;

            if options.skip_header_separator
                && is_first_data_row
                && csv_record_looks_like_header_separator(&record)
            {
                is_first_data_row = false;
                continue;
            }
            is_first_data_row = false;

            let mut params = Vec::with_capacity(import_columns.len());
            for column_name in &import_columns {
                let key = column_name.to_lowercase();
                let record_index = header_lookup.get(&key).ok_or_else(|| {
                    CcError::new(format!("missing header index for '{}'", column_name))
                })?;
                let raw_value = record.get(*record_index).unwrap_or_default();
                let declared_type = declared_lookup.get(&key).map_or("TEXT", String::as_str);
                params.push(parse_csv_cell_for_declared_sqlite_type(
                    raw_value,
                    declared_type,
                )?);
            }
            backend.execute_sql(&insert_sql, &params)?;
        }

        Ok(())
    }

    pub fn export_directory(
        &self,
        backend: &impl DbBackend,
        destination_directory: impl AsRef<Path>,
    ) -> Result<(), CcError> {
        ensure_backend_is_sqlite(backend)?;
        let destination = destination_directory.as_ref();
        std::fs::create_dir_all(destination).map_err(io_error_to_cc_error)?;

        let tables = list_sqlite_user_tables(backend)?;
        for table_name in tables {
            let out_path = destination.join(format!("{}.csv", table_name));
            self.export_table(backend, &table_name, out_path)?;
        }
        Ok(())
    }

    pub fn export_table(
        &self,
        backend: &impl DbBackend,
        table_name: &str,
        output_path: impl AsRef<Path>,
    ) -> Result<(), CcError> {
        ensure_backend_is_sqlite(backend)?;
        ensure_safe_sql_identifier(table_name)?;

        let columns = fetch_sqlite_table_column_types(backend, table_name)?
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        if columns.is_empty() {
            return Err(CcError::new(format!(
                "table '{}' does not exist or has no columns",
                table_name
            )));
        }

        let select_sql = format!("SELECT {} FROM {table_name}", columns.join(", "));
        let rows = backend.query_rows(&select_sql, &[])?;

        let file = File::create(output_path.as_ref()).map_err(io_error_to_cc_error)?;
        let mut writer = csv::WriterBuilder::new()
            .delimiter(self.delimiter)
            .from_writer(BufWriter::new(file));

        writer
            .write_record(&columns)
            .map_err(csv_error_to_cc_error)?;
        for row in rows {
            if row.len() != columns.len() {
                return Err(CcError::new(format!(
                    "row width {} does not match header width {}",
                    row.len(),
                    columns.len()
                )));
            }
            let out = row
                .iter()
                .map(format_db_value_for_csv_cell)
                .collect::<Vec<_>>();
            writer.write_record(&out).map_err(csv_error_to_cc_error)?;
        }
        writer.flush().map_err(|err| {
            CcError::new(format!(
                "cannot flush CSV file '{}': {}",
                output_path.as_ref().display(),
                err
            ))
        })?;

        Ok(())
    }
}

#[derive(Debug)]
struct ResolvedSchema {
    table_name: String,
    schema: Option<CsvRecordSchema>,
}

fn resolve_table_name_and_schema(
    source_path: &Path,
    default_name: &str,
    schema_registry: Option<&CsvSchemaRegistry>,
    schema_resolver: Option<&CsvSchemaResolverFn>,
) -> Result<ResolvedSchema, CcError> {
    let registry_match = if let Some(registry) = schema_registry {
        registry.resolve_for_file(source_path, default_name)?
    } else {
        None
    };

    let schema = if let Some(found) = registry_match {
        Some(found)
    } else if let Some(resolve_fn) = schema_resolver {
        resolve_fn(source_path, default_name)?
    } else {
        None
    };

    let table_name = schema
        .as_ref()
        .and_then(|s| s.table_name.clone())
        .unwrap_or_else(|| default_name.to_owned());

    Ok(ResolvedSchema { table_name, schema })
}

fn normalize_schema_key(value: &str) -> Result<String, CcError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CcError::new("schema lookup key cannot be empty"));
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn build_schema_lookup_candidates(
    source_path: &Path,
    default_table_name: &str,
) -> Result<Vec<String>, CcError> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();

    let mut push = |value: &str| -> Result<(), CcError> {
        let norm = normalize_schema_key(value)?;
        if seen.insert(norm.clone()) {
            candidates.push(norm);
        }
        Ok(())
    };

    if let Some(name) = source_path.file_name().and_then(|s| s.to_str()) {
        push(name)?;
    }
    if let Some(stem) = source_path.file_stem().and_then(|s| s.to_str()) {
        push(stem)?;
    }
    push(default_table_name)?;

    Ok(candidates)
}

fn ensure_backend_is_sqlite(backend: &impl DbBackend) -> Result<(), CcError> {
    if backend.backend_kind() != BackendKind::Sqlite {
        return Err(CcError::new("CsvSqliteBridge requires a SQLite backend"));
    }
    Ok(())
}

fn ensure_safe_sql_identifier(value: &str) -> Result<(), CcError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CcError::new("identifier cannot be empty"));
    }
    let is_safe = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !is_safe {
        return Err(CcError::new(format!(
            "identifier '{}' contains unsupported characters",
            value
        )));
    }
    Ok(())
}

fn csv_record_looks_like_header_separator(record: &csv::StringRecord) -> bool {
    if record.is_empty() {
        return false;
    }
    record.iter().all(|cell| {
        let trimmed = cell.trim();
        !trimmed.is_empty() && trimmed.chars().all(|c| c == '-' || c == '=')
    })
}

fn fetch_sqlite_table_column_types(
    backend: &impl DbBackend,
    table_name: &str,
) -> Result<Vec<(String, String)>, CcError> {
    let pragma_sql = format!("PRAGMA table_info({table_name})");
    let rows = backend.query_rows(&pragma_sql, &[])?;
    let mut out = Vec::new();
    for row in rows {
        if row.len() < 3 {
            return Err(CcError::new("unexpected PRAGMA table_info row shape"));
        }
        let col_name = db_value_to_text(&row[1])?;
        let declared_type = db_value_to_text(&row[2])?;
        if !col_name.is_empty() {
            out.push((col_name, declared_type));
        }
    }
    Ok(out)
}

fn create_sqlite_table_for_headers(
    backend: &impl DbBackend,
    table_name: &str,
    headers: &[String],
    schema: Option<&CsvRecordSchema>,
) -> Result<(), CcError> {
    let type_map = schema
        .map(|s| {
            s.column_types
                .iter()
                .map(|(k, v)| (k.to_lowercase(), *v))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();

    let mut seen = HashSet::new();
    let mut cols = Vec::new();
    for h in headers {
        if !seen.insert(h.to_lowercase()) {
            return Err(CcError::new(format!(
                "duplicate column '{}' in CSV header",
                h
            )));
        }
        let declared = type_map
            .get(&h.to_lowercase())
            .copied()
            .map(sqlite_declared_type_for_scalar_type)
            .unwrap_or("TEXT");
        cols.push(format!("{h} {declared}"));
    }

    let sql = format!(
        "CREATE TABLE IF NOT EXISTS {table_name} ({})",
        cols.join(", ")
    );
    backend.execute_sql(&sql, &[])?;
    Ok(())
}

fn sqlite_declared_type_for_scalar_type(t: ScalarType) -> &'static str {
    match t {
        ScalarType::Bool | ScalarType::I32 | ScalarType::I64 => "INTEGER",
        ScalarType::F64 => "REAL",
        ScalarType::Text => "TEXT",
        ScalarType::Uuid => "UNIQUEIDENTIFIER",
        ScalarType::Date => "DATE",
        ScalarType::DateTime => "DATETIME",
        ScalarType::DateTimeOffset => "DATETIMEOFFSET",
        ScalarType::DecimalText => "DECIMAL",
        ScalarType::Binary => "BLOB",
        ScalarType::HierarchyId => "HIERARCHYID",
    }
}

fn parse_csv_cell_for_declared_sqlite_type(
    raw_value: &str,
    declared_type: &str,
) -> Result<DbValue, CcError> {
    let trimmed = raw_value.trim();
    if trimmed.is_empty() {
        return Ok(DbValue::Null);
    }

    let upper = declared_type.trim().to_ascii_uppercase();
    if upper.contains("INT") {
        let parsed = trimmed.parse::<i64>().map_err(|err| {
            CcError::new(format!(
                "cannot parse '{}' as integer for declared type '{}': {}",
                raw_value, declared_type, err
            ))
        })?;
        return Ok(DbValue::I64(parsed));
    }
    if upper.contains("REAL") || upper.contains("FLOA") || upper.contains("DOUB") {
        let parsed = trimmed.parse::<f64>().map_err(|err| {
            CcError::new(format!(
                "cannot parse '{}' as real for declared type '{}': {}",
                raw_value, declared_type, err
            ))
        })?;
        return Ok(DbValue::F64(parsed));
    }
    if upper.contains("BOOL") || upper.contains("BIT") {
        return parse_bool_text(trimmed).map(DbValue::Bool);
    }
    if upper.contains("UNIQUEIDENTIFIER") || upper.contains("UUID") {
        return parse_uuid_from_text(trimmed).map(DbValue::Uuid);
    }
    if upper.contains("DATETIMEOFFSET") || upper.contains("OFFSET") {
        return parse_datetimeoffset_from_sqlite_text(trimmed).map(DbValue::DateTimeOffset);
    }
    if upper.contains("DATETIME") || upper.contains("TIMESTAMP") {
        return parse_datetime_from_sqlite_text(trimmed).map(DbValue::DateTime);
    }
    if upper == "DATE" || upper.contains(" DATE") {
        return parse_date_from_sqlite_text(trimmed).map(DbValue::Date);
    }
    if upper.contains("DECIMAL")
        || upper.contains("NUMERIC")
        || upper.contains("MONEY")
        || upper.contains("SMALLMONEY")
    {
        return Ok(DbValue::DecimalText(trimmed.to_owned()));
    }
    if upper.contains("HIERARCHYID") {
        return parse_hierarchyid_from_path_text(trimmed).map(DbValue::HierarchyId);
    }

    Ok(DbValue::Text(trimmed.to_owned()))
}

fn parse_bool_text(value: &str) -> Result<bool, CcError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "t" | "yes" | "y" => Ok(true),
        "0" | "false" | "f" | "no" | "n" => Ok(false),
        other => Err(CcError::new(format!("invalid boolean text '{}'", other))),
    }
}

fn format_db_value_for_csv_cell(value: &DbValue) -> String {
    match value {
        DbValue::Null => String::new(),
        DbValue::Bool(v) => {
            if *v {
                "1".to_owned()
            } else {
                "0".to_owned()
            }
        }
        DbValue::I32(v) => v.to_string(),
        DbValue::I64(v) => v.to_string(),
        DbValue::F64(v) => v.to_string(),
        DbValue::Text(v) => v.clone(),
        DbValue::Uuid(v) => format_uuid_as_lowercase_hyphenated(*v),
        DbValue::Date(v) => format_date_for_sqlite_text_storage(*v),
        DbValue::DateTime(v) => format_datetime_for_sqlite_text_storage(*v),
        DbValue::DateTimeOffset(v) => format_datetimeoffset_for_sqlite_text_storage(*v),
        DbValue::DecimalText(v) => v.clone(),
        DbValue::Binary(v) => format_bytes_as_lowercase_hex(v),
        DbValue::HierarchyId(v) => format_hierarchyid_as_path_text(v),
    }
}

fn format_bytes_as_lowercase_hex(value: &[u8]) -> String {
    let mut out = String::with_capacity(value.len() * 2);
    for byte in value {
        out.push_str(&format!("{:02x}", byte));
    }
    out
}

fn db_value_to_text(value: &DbValue) -> Result<String, CcError> {
    match value {
        DbValue::Text(v) => Ok(v.clone()),
        DbValue::I32(v) => Ok(v.to_string()),
        DbValue::I64(v) => Ok(v.to_string()),
        DbValue::Null => Ok(String::new()),
        other => Err(CcError::new(format!(
            "cannot convert db value '{}' to text",
            db_value_variant_label(other)
        ))),
    }
}

fn db_value_variant_label(value: &DbValue) -> &'static str {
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
        DbValue::Binary(_) => "BINARY",
        DbValue::HierarchyId(_) => "HIERARCHYID",
    }
}

fn list_sqlite_user_tables(backend: &impl DbBackend) -> Result<Vec<String>, CcError> {
    let rows = backend.query_rows(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        &[],
    )?;
    rows.into_iter()
        .map(|row| {
            let first = row
                .first()
                .ok_or_else(|| CcError::new("unexpected sqlite_master row"))?;
            db_value_to_text(first)
        })
        .collect()
}

fn set_sqlite_foreign_keys_enabled(backend: &impl DbBackend, enabled: bool) -> Result<(), CcError> {
    let flag = if enabled { 1 } else { 0 };
    backend.execute_sql(&format!("PRAGMA foreign_keys = {flag}"), &[])?;
    Ok(())
}

fn csv_error_to_cc_error(err: csv::Error) -> CcError {
    CcError::new(format!("csv error: {}", err))
}

fn io_error_to_cc_error(err: std::io::Error) -> CcError {
    CcError::new(format!("io error: {}", err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_db_sqlite::{SqliteBackend, SqliteOpenOptions, SqliteTarget};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "{}_{}",
            prefix,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ))
    }

    #[test]
    fn import_and_export_single_table_roundtrip() {
        let backend = SqliteBackend::open(
            SqliteTarget::InMemoryEphemeral,
            SqliteOpenOptions {
                allow_in_memory: true,
                ..SqliteOpenOptions::default()
            },
        )
        .expect("sqlite backend");

        backend
            .execute_sql(
                "CREATE TABLE TowCsv (
                    TowId TEXT NOT NULL,
                    TowNumber INTEGER,
                    TowStartDepth REAL,
                    TowType TEXT
                )",
                &[],
            )
            .expect("create table");

        let bridge = CsvSqliteBridge::with_comma_delimiter();
        let temp_root = unique_temp_dir("cc_csv_sqlite_test");
        fs::create_dir_all(&temp_root).expect("create temp dir");
        let input_path = temp_root.join("tow_input.csv");
        let output_path = temp_root.join("tow_output.csv");

        fs::write(
            &input_path,
            "TowId,TowNumber,TowStartDepth,TowType\n11111111-1111-1111-1111-111111111111,7,25.5,BONGO\n22222222-2222-2222-2222-222222222222,8,30.25,MOCNESS\n",
        )
        .expect("write input csv");

        bridge
            .import_table(
                &backend,
                &input_path,
                "TowCsv",
                &CsvImportOptions::default(),
                None,
                None,
            )
            .expect("import");
        bridge
            .export_table(&backend, "TowCsv", &output_path)
            .expect("export");

        let rows = backend
            .query_rows(
                "SELECT TowId, TowNumber, TowStartDepth, TowType FROM TowCsv",
                &[],
            )
            .expect("query rows");
        assert_eq!(rows.len(), 2);

        let output = fs::read_to_string(&output_path).expect("read output");
        assert!(output.starts_with("TowId,TowNumber,TowStartDepth,TowType"));
        assert!(output.contains("11111111-1111-1111-1111-111111111111,7,25.5,BONGO"));
        assert!(output.contains("22222222-2222-2222-2222-222222222222,8,30.25,MOCNESS"));

        let _ = fs::remove_file(input_path);
        let _ = fs::remove_file(output_path);
        let _ = fs::remove_dir(temp_root);
    }

    #[test]
    fn import_directory_and_export_directory_work() {
        let backend = SqliteBackend::open(
            SqliteTarget::InMemoryEphemeral,
            SqliteOpenOptions {
                allow_in_memory: true,
                ..SqliteOpenOptions::default()
            },
        )
        .expect("sqlite backend");
        let bridge = CsvSqliteBridge::with_comma_delimiter();

        let source_dir = unique_temp_dir("cc_csv_sqlite_in");
        let destination_dir = unique_temp_dir("cc_csv_sqlite_out");
        fs::create_dir_all(&source_dir).expect("create src dir");
        fs::create_dir_all(&destination_dir).expect("create dst dir");

        fs::write(
            source_dir.join("Tow.csv"),
            "TowId,TowType\n11111111-1111-1111-1111-111111111111,BONGO\n",
        )
        .expect("write tow");
        fs::write(source_dir.join("Station.csv"), "StationId,Station\n1,90\n")
            .expect("write station");

        bridge
            .import_directory(
                &backend,
                &source_dir,
                &CsvImportOptions::default(),
                None,
                None,
                None,
            )
            .expect("import directory");
        bridge
            .export_directory(&backend, &destination_dir)
            .expect("export directory");

        assert!(destination_dir.join("Tow.csv").exists());
        assert!(destination_dir.join("Station.csv").exists());

        let _ = fs::remove_dir_all(source_dir);
        let _ = fs::remove_dir_all(destination_dir);
    }

    #[test]
    fn skip_header_separator_works() {
        let backend = SqliteBackend::open(
            SqliteTarget::InMemoryEphemeral,
            SqliteOpenOptions {
                allow_in_memory: true,
                ..SqliteOpenOptions::default()
            },
        )
        .expect("sqlite backend");
        backend
            .execute_sql("CREATE TABLE Example (A INTEGER, B TEXT)", &[])
            .expect("create table");

        let bridge = CsvSqliteBridge::with_comma_delimiter();
        let temp_root = unique_temp_dir("cc_csv_sqlite_sep");
        fs::create_dir_all(&temp_root).expect("create temp dir");
        let input_path = temp_root.join("input.csv");
        fs::write(&input_path, "A,B\n---,---\n1,hello\n").expect("write csv");

        let options = CsvImportOptions {
            skip_header_separator: true,
            ..CsvImportOptions::default()
        };
        bridge
            .import_table(&backend, &input_path, "Example", &options, None, None)
            .expect("import");

        let rows = backend
            .query_rows("SELECT A, B FROM Example", &[])
            .expect("query");
        assert_eq!(rows.len(), 1);

        let _ = fs::remove_file(input_path);
        let _ = fs::remove_dir(temp_root);
    }

    #[test]
    fn schema_registry_alias_resolution_is_deterministic() {
        let backend = SqliteBackend::open(
            SqliteTarget::InMemoryEphemeral,
            SqliteOpenOptions {
                allow_in_memory: true,
                ..SqliteOpenOptions::default()
            },
        )
        .expect("sqlite backend");

        let bridge = CsvSqliteBridge::with_comma_delimiter();
        let source_dir = unique_temp_dir("cc_csv_sqlite_registry");
        fs::create_dir_all(&source_dir).expect("create src dir");
        let csv_path = source_dir.join("Tow.csv");
        fs::write(
            &csv_path,
            "TowId,TowType\n11111111-1111-1111-1111-111111111111,BONGO\n",
        )
        .expect("write csv");

        let mut registry = CsvSchemaRegistry::new();
        let schema = CsvRecordSchema {
            table_name: Some("TowCanonical".to_owned()),
            column_types: HashMap::new(),
        };
        registry
            .register_schema_for_key("tow", schema.clone())
            .expect("register");
        registry
            .register_alias("tow.csv", "tow")
            .expect("register alias");

        bridge
            .import_directory(
                &backend,
                &source_dir,
                &CsvImportOptions::default(),
                Some(&registry),
                None,
                None,
            )
            .expect("import directory");

        let rows = backend
            .query_rows("SELECT TowType FROM TowCanonical", &[])
            .expect("query");
        assert_eq!(rows.len(), 1);

        let _ = fs::remove_dir_all(source_dir);
    }

    #[test]
    fn schema_registry_ambiguity_is_reported() {
        let source = PathBuf::from("Tow.csv");
        let mut registry = CsvSchemaRegistry::new();
        registry
            .register_schema_for_key(
                "tow",
                CsvRecordSchema {
                    table_name: Some("TowA".to_owned()),
                    column_types: HashMap::new(),
                },
            )
            .expect("register");
        registry
            .register_schema_for_key(
                "tow.csv",
                CsvRecordSchema {
                    table_name: Some("TowB".to_owned()),
                    column_types: HashMap::new(),
                },
            )
            .expect("register");

        let err = registry
            .resolve_for_file(&source, "Tow")
            .expect_err("expected ambiguity");
        assert!(err.message().contains("ambiguous schema resolution"));
    }

    #[test]
    fn registry_has_priority_over_callback() {
        let source = PathBuf::from("Tow.csv");
        let mut registry = CsvSchemaRegistry::new();
        registry
            .register_schema_for_key(
                "tow",
                CsvRecordSchema {
                    table_name: Some("TowFromRegistry".to_owned()),
                    column_types: HashMap::new(),
                },
            )
            .expect("register");

        let callback = |_path: &Path, _default: &str| -> Result<Option<CsvRecordSchema>, CcError> {
            Ok(Some(CsvRecordSchema {
                table_name: Some("TowFromCallback".to_owned()),
                column_types: HashMap::new(),
            }))
        };

        let resolved =
            resolve_table_name_and_schema(&source, "Tow", Some(&registry), Some(&callback))
                .expect("resolve");
        assert_eq!(resolved.table_name, "TowFromRegistry");
    }
}
