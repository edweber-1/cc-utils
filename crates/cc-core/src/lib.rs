pub mod record {
    pub trait Record: Clone {
        type Id: Clone + Eq;

        fn id(&self) -> &Self::Id;
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum RecordStatus {
        Indeterminate,
        Loaded,
        New,
    }
}

pub mod error {
    use core::fmt;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CcError {
        message: String,
    }

    impl CcError {
        pub fn new(message: impl Into<String>) -> Self {
            Self {
                message: message.into(),
            }
        }

        pub fn message(&self) -> &str {
            &self.message
        }
    }

    impl fmt::Display for CcError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{}", self.message)
        }
    }

    impl std::error::Error for CcError {}
}

pub mod types {
    pub type Date = time::Date;
    pub type DateTime = time::PrimitiveDateTime;
    pub type DateTimeOffset = time::OffsetDateTime;

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct HierarchyId(String);

    impl HierarchyId {
        pub fn parse_path(path: impl Into<String>) -> Result<Self, crate::CcError> {
            let value = path.into();
            if !value.starts_with('/') || !value.ends_with('/') {
                return Err(crate::CcError::new(format!(
                    "invalid hierarchyid path '{}': expected leading and trailing '/'",
                    value
                )));
            }
            Ok(Self(value))
        }

        pub fn as_path(&self) -> &str {
            &self.0
        }
    }
}

pub mod scalar {
    use crate::types::{Date, DateTime, DateTimeOffset, HierarchyId};
    use uuid::Uuid;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum ScalarType {
        Bool,
        I32,
        I64,
        F64,
        Text,
        Uuid,
        Date,
        DateTime,
        DateTimeOffset,
        DecimalText,
        Binary,
        HierarchyId,
    }

    pub const SUPPORTED_SCALAR_TYPES: [ScalarType; 12] = [
        ScalarType::Bool,
        ScalarType::I32,
        ScalarType::I64,
        ScalarType::F64,
        ScalarType::Text,
        ScalarType::Uuid,
        ScalarType::Date,
        ScalarType::DateTime,
        ScalarType::DateTimeOffset,
        ScalarType::DecimalText,
        ScalarType::Binary,
        ScalarType::HierarchyId,
    ];

    #[derive(Debug, Clone, PartialEq)]
    pub enum DbValue {
        Null,
        Bool(bool),
        I32(i32),
        I64(i64),
        F64(f64),
        Text(String),
        Uuid(Uuid),
        Date(Date),
        DateTime(DateTime),
        DateTimeOffset(DateTimeOffset),
        DecimalText(String),
        Binary(Vec<u8>),
        HierarchyId(HierarchyId),
    }
}

pub mod db_value_parse {
    use crate::value_codec::{
        parse_date_from_sqlite_text, parse_datetime_from_sqlite_text,
        parse_datetimeoffset_from_sqlite_text, parse_hierarchyid_from_path_text,
        parse_uuid_from_text,
    };
    use crate::{CcError, Date, DateTime, DateTimeOffset, DbValue, HierarchyId};
    use uuid::Uuid;

    pub fn parse_db_value_as_text(value: &DbValue) -> Result<Option<String>, CcError> {
        match value {
            DbValue::Null => Ok(None),
            DbValue::Text(v) => Ok(Some(v.clone())),
            other => Err(CcError::new(format!(
                "cannot parse {} as TEXT",
                db_value_label(other)
            ))),
        }
    }

    pub fn parse_db_value_as_i32(value: &DbValue) -> Result<Option<i32>, CcError> {
        match value {
            DbValue::Null => Ok(None),
            DbValue::I32(v) => Ok(Some(*v)),
            DbValue::I64(v) => i32::try_from(*v).map(Some).map_err(|err| {
                CcError::new(format!("cannot parse I64 value {} as I32: {}", v, err))
            }),
            other => Err(CcError::new(format!(
                "cannot parse {} as I32",
                db_value_label(other)
            ))),
        }
    }

    pub fn parse_db_value_as_f64(value: &DbValue) -> Result<Option<f64>, CcError> {
        match value {
            DbValue::Null => Ok(None),
            DbValue::F64(v) => Ok(Some(*v)),
            DbValue::I32(v) => Ok(Some(f64::from(*v))),
            DbValue::I64(v) => Ok(Some(*v as f64)),
            other => Err(CcError::new(format!(
                "cannot parse {} as F64",
                db_value_label(other)
            ))),
        }
    }

    pub fn parse_db_value_as_uuid(value: &DbValue) -> Result<Option<Uuid>, CcError> {
        match value {
            DbValue::Null => Ok(None),
            DbValue::Uuid(v) => Ok(Some(*v)),
            DbValue::Text(v) => parse_uuid_from_text(v).map(Some),
            other => Err(CcError::new(format!(
                "cannot parse {} as UUID",
                db_value_label(other)
            ))),
        }
    }

    pub fn parse_db_value_as_date(value: &DbValue) -> Result<Option<Date>, CcError> {
        match value {
            DbValue::Null => Ok(None),
            DbValue::Date(v) => Ok(Some(*v)),
            DbValue::Text(v) => parse_date_from_sqlite_text(v).map(Some),
            other => Err(CcError::new(format!(
                "cannot parse {} as DATE",
                db_value_label(other)
            ))),
        }
    }

    pub fn parse_db_value_as_datetime(value: &DbValue) -> Result<Option<DateTime>, CcError> {
        match value {
            DbValue::Null => Ok(None),
            DbValue::DateTime(v) => Ok(Some(*v)),
            DbValue::Text(v) => parse_datetime_from_sqlite_text(v).map(Some),
            other => Err(CcError::new(format!(
                "cannot parse {} as DATETIME",
                db_value_label(other)
            ))),
        }
    }

    pub fn parse_db_value_as_datetimeoffset(
        value: &DbValue,
    ) -> Result<Option<DateTimeOffset>, CcError> {
        match value {
            DbValue::Null => Ok(None),
            DbValue::DateTimeOffset(v) => Ok(Some(*v)),
            DbValue::Text(v) => parse_datetimeoffset_from_sqlite_text(v).map(Some),
            other => Err(CcError::new(format!(
                "cannot parse {} as DATETIMEOFFSET",
                db_value_label(other)
            ))),
        }
    }

    pub fn parse_db_value_as_hierarchyid(value: &DbValue) -> Result<Option<HierarchyId>, CcError> {
        match value {
            DbValue::Null => Ok(None),
            DbValue::HierarchyId(v) => Ok(Some(v.clone())),
            DbValue::Text(v) => parse_hierarchyid_from_path_text(v).map(Some),
            other => Err(CcError::new(format!(
                "cannot parse {} as HIERARCHYID",
                db_value_label(other)
            ))),
        }
    }

    fn db_value_label(value: &DbValue) -> &'static str {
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
}

pub mod value_codec {
    use time::UtcOffset;
    use time::format_description::well_known::Iso8601;
    use uuid::Uuid;

    use crate::CcError;
    use crate::types::{Date, DateTime, DateTimeOffset};

    pub fn format_uuid_as_lowercase_hyphenated(value: Uuid) -> String {
        value.to_string().to_lowercase()
    }

    pub fn parse_uuid_from_text(value: &str) -> Result<Uuid, CcError> {
        Uuid::parse_str(value.trim())
            .map_err(|err| CcError::new(format!("invalid uuid '{}': {}", value, err)))
    }

    pub fn format_datetime_for_sqlite_text_storage(value: DateTime) -> String {
        // SQL Server-compatible text shape for sqlite storage: "YYYY-MM-DD HH:MM:SS.ffffff"
        let date = value.date();
        let time = value.time();
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:06}",
            date.year(),
            u8::from(date.month()),
            date.day(),
            time.hour(),
            time.minute(),
            time.second(),
            time.microsecond(),
        )
    }

    pub fn parse_datetime_from_sqlite_text(value: &str) -> Result<DateTime, CcError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(CcError::new("datetime text cannot be empty"));
        }

        let iso_candidate = trimmed.replace(' ', "T");
        DateTime::parse(&iso_candidate, &Iso8601::DEFAULT)
            .map_err(|err| CcError::new(format!("invalid datetime '{}': {}", value, err)))
    }

    pub fn format_datetimeoffset_for_sqlite_text_storage(value: DateTimeOffset) -> String {
        // SQL Server-style offset text shape: "YYYY-MM-DD HH:MM:SS.ffffff +HH:MM"
        let date = value.date();
        let time = value.time();
        let offset = value.offset();
        let sign = if offset.is_negative() { '-' } else { '+' };
        let total_seconds = offset.whole_seconds().abs();
        let hours = total_seconds / 3600;
        let minutes = (total_seconds % 3600) / 60;

        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:06} {}{:02}:{:02}",
            date.year(),
            u8::from(date.month()),
            date.day(),
            time.hour(),
            time.minute(),
            time.second(),
            time.microsecond(),
            sign,
            hours,
            minutes,
        )
    }

    pub fn parse_datetimeoffset_from_sqlite_text(value: &str) -> Result<DateTimeOffset, CcError> {
        let collapsed = remove_space_before_utc_offset_suffix(value);
        DateTimeOffset::parse(&collapsed, &Iso8601::DEFAULT)
            .map_err(|err| CcError::new(format!("invalid datetimeoffset '{}': {}", value, err)))
    }

    fn remove_space_before_utc_offset_suffix(value: &str) -> String {
        let trimmed = value.trim();
        if trimmed.len() >= 6 {
            let split = trimmed.len() - 6;
            let suffix = &trimmed[split..];
            let before_suffix = &trimmed[..split];
            let has_space_before_offset = before_suffix.ends_with(' ')
                && (suffix.starts_with('+') || suffix.starts_with('-'));
            if has_space_before_offset {
                let mut collapsed = before_suffix.trim_end().to_owned();
                collapsed.push_str(suffix);
                return collapsed;
            }
        }
        trimmed.to_owned()
    }

    pub fn offset_from_hours_and_minutes(hours: i8, minutes: i8) -> Result<UtcOffset, CcError> {
        UtcOffset::from_hms(hours, minutes, 0)
            .map_err(|err| CcError::new(format!("invalid UTC offset components: {}", err)))
    }

    pub fn format_date_for_sqlite_text_storage(value: Date) -> String {
        value.to_string()
    }

    pub fn parse_date_from_sqlite_text(value: &str) -> Result<Date, CcError> {
        Date::parse(
            value.trim(),
            &time::macros::format_description!("[year]-[month]-[day]"),
        )
        .map_err(|err| CcError::new(format!("invalid date '{}': {}", value, err)))
    }

    pub fn parse_hierarchyid_from_path_text(
        value: &str,
    ) -> Result<crate::types::HierarchyId, CcError> {
        crate::types::HierarchyId::parse_path(value.to_owned())
    }

    pub fn format_hierarchyid_as_path_text(value: &crate::types::HierarchyId) -> String {
        value.as_path().to_owned()
    }
}

pub use error::CcError;
pub use record::{Record, RecordStatus};
pub use scalar::{DbValue, SUPPORTED_SCALAR_TYPES, ScalarType};
pub use types::{Date, DateTime, DateTimeOffset, HierarchyId};
