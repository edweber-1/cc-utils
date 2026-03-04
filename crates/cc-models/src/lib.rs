use cc_core::{DateTime, Record};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq)]
pub struct TowRecord {
    pub tow_id: Uuid,
    pub station_id: Option<Uuid>,
    pub tow_type: Option<String>,
    pub tow_number: Option<i32>,
    pub tow_start_time: Option<DateTime>,
    pub tow_end_time: Option<DateTime>,
    pub haul_back: Option<DateTime>,
    pub tow_start_depth: Option<f64>,
    pub wire_out: Option<f64>,
    pub cruise: Option<String>,
    pub ship: Option<String>,
    pub orderocc: Option<i32>,
    pub cruiseid: Option<Uuid>,
}

impl TowRecord {
    pub const TABLE: &str = "Tow";
    pub const PRIMARY_KEYS: &[&str] = &["TowId"];
    pub const NATURAL_KEYS: &[&str] = &["cruise", "ship", "orderocc"];
    pub const FOREIGN_KEYS: &[&str] = &["StationId", "TowType"];
}

impl Record for TowRecord {
    type Id = Uuid;

    fn id(&self) -> &Self::Id {
        &self.tow_id
    }
}
