use cc_core::db_value_parse::{
    parse_db_value_as_datetime, parse_db_value_as_f64, parse_db_value_as_i32,
    parse_db_value_as_text, parse_db_value_as_uuid,
};
use cc_core::{CcError, DbValue, Record, RecordStatus};
use cc_db::{DbBackend, RecordBackend};
use cc_models::TowRecord;

#[derive(Debug, Clone)]
pub struct CrudService<R, Backend>
where
    R: Record,
    Backend: RecordBackend<R>,
{
    backend: Backend,
    current: Option<R>,
    status: RecordStatus,
}

impl<R, Backend> CrudService<R, Backend>
where
    R: Record,
    Backend: RecordBackend<R>,
{
    pub fn new(backend: Backend) -> Self {
        Self {
            backend,
            current: None,
            status: RecordStatus::Indeterminate,
        }
    }

    pub fn load(&mut self, id: &R::Id) -> Result<Option<R>, CcError> {
        let rec = self.backend.load_by_id(id)?;
        self.status = if rec.is_some() {
            RecordStatus::Loaded
        } else {
            RecordStatus::New
        };
        self.current = rec.clone();
        Ok(rec)
    }

    pub fn save_new(&mut self, record: R) -> Result<(), CcError> {
        self.backend.insert(record.clone())?;
        self.current = Some(record);
        self.status = RecordStatus::Loaded;
        Ok(())
    }

    pub fn save_existing(&mut self, record: R) -> Result<(), CcError> {
        self.backend.update(record.clone())?;
        self.current = Some(record);
        self.status = RecordStatus::Loaded;
        Ok(())
    }

    pub fn delete(&mut self, id: &R::Id) -> Result<(), CcError> {
        self.backend.delete_by_id(id)?;
        self.current = None;
        self.status = RecordStatus::New;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<R>, CcError> {
        self.backend.list()
    }

    pub fn current(&self) -> Option<&R> {
        self.current.as_ref()
    }

    pub fn status(&self) -> RecordStatus {
        self.status
    }
}

#[derive(Debug)]
pub struct TowBackendService<B: DbBackend> {
    backend: B,
}

impl<B: DbBackend> TowBackendService<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    pub fn create_tow_table_sqlite_compatible(&self) -> Result<(), CcError> {
        self.backend.execute_sql(
            "CREATE TABLE IF NOT EXISTS Tow (
                TowId TEXT PRIMARY KEY NOT NULL,
                StationId TEXT,
                TowType TEXT,
                TowNumber INTEGER,
                TowStartTime TEXT,
                TowEndTime TEXT,
                HaulBack TEXT,
                TowStartDepth REAL,
                WireOut REAL,
                cruise TEXT,
                ship TEXT,
                orderocc INTEGER,
                cruiseid TEXT
            )",
            &[],
        )?;
        Ok(())
    }

    pub fn insert(&self, record: &TowRecord) -> Result<(), CcError> {
        self.backend.execute_sql(
            "INSERT INTO Tow (
                TowId, StationId, TowType, TowNumber, TowStartTime,
                TowEndTime, HaulBack, TowStartDepth, WireOut,
                cruise, ship, orderocc, cruiseid
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9,
                ?10, ?11, ?12, ?13
            )",
            &tow_record_to_db_values(record),
        )?;
        Ok(())
    }

    pub fn load_by_id(
        &self,
        tow_id: <TowRecord as Record>::Id,
    ) -> Result<Option<TowRecord>, CcError> {
        let rows = self.backend.query_rows(
            "SELECT
                TowId, StationId, TowType, TowNumber, TowStartTime,
                TowEndTime, HaulBack, TowStartDepth, WireOut,
                cruise, ship, orderocc, cruiseid
             FROM Tow
             WHERE TowId = ?1",
            &[DbValue::Uuid(tow_id)],
        )?;

        rows.into_iter()
            .next()
            .map(parse_tow_record_row)
            .transpose()
    }

    pub fn update(&self, record: &TowRecord) -> Result<(), CcError> {
        self.backend.execute_sql(
            "UPDATE Tow SET
                StationId = ?2, TowType = ?3, TowNumber = ?4, TowStartTime = ?5,
                TowEndTime = ?6, HaulBack = ?7, TowStartDepth = ?8, WireOut = ?9,
                cruise = ?10, ship = ?11, orderocc = ?12, cruiseid = ?13
             WHERE TowId = ?1",
            &tow_record_to_db_values(record),
        )?;
        Ok(())
    }

    pub fn delete_by_id(&self, tow_id: <TowRecord as Record>::Id) -> Result<(), CcError> {
        self.backend
            .execute_sql("DELETE FROM Tow WHERE TowId = ?1", &[DbValue::Uuid(tow_id)])?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<TowRecord>, CcError> {
        let rows = self.backend.query_rows(
            "SELECT
                TowId, StationId, TowType, TowNumber, TowStartTime,
                TowEndTime, HaulBack, TowStartDepth, WireOut,
                cruise, ship, orderocc, cruiseid
             FROM Tow",
            &[],
        )?;

        rows.into_iter().map(parse_tow_record_row).collect()
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }
}

fn tow_record_to_db_values(record: &TowRecord) -> Vec<DbValue> {
    vec![
        DbValue::Uuid(record.tow_id),
        record.station_id.map_or(DbValue::Null, DbValue::Uuid),
        record
            .tow_type
            .as_ref()
            .map_or(DbValue::Null, |v| DbValue::Text(v.clone())),
        record.tow_number.map_or(DbValue::Null, DbValue::I32),
        record
            .tow_start_time
            .map_or(DbValue::Null, DbValue::DateTime),
        record.tow_end_time.map_or(DbValue::Null, DbValue::DateTime),
        record.haul_back.map_or(DbValue::Null, DbValue::DateTime),
        record.tow_start_depth.map_or(DbValue::Null, DbValue::F64),
        record.wire_out.map_or(DbValue::Null, DbValue::F64),
        record
            .cruise
            .as_ref()
            .map_or(DbValue::Null, |v| DbValue::Text(v.clone())),
        record
            .ship
            .as_ref()
            .map_or(DbValue::Null, |v| DbValue::Text(v.clone())),
        record.orderocc.map_or(DbValue::Null, DbValue::I32),
        record.cruiseid.map_or(DbValue::Null, DbValue::Uuid),
    ]
}

fn parse_tow_record_row(row: Vec<DbValue>) -> Result<TowRecord, CcError> {
    if row.len() != 13 {
        return Err(CcError::new(format!(
            "tow row expected 13 columns, received {}",
            row.len()
        )));
    }

    let tow_id =
        parse_db_value_as_uuid(&row[0])?.ok_or_else(|| CcError::new("TowId cannot be NULL"))?;

    Ok(TowRecord {
        tow_id,
        station_id: parse_db_value_as_uuid(&row[1])?,
        tow_type: parse_db_value_as_text(&row[2])?,
        tow_number: parse_db_value_as_i32(&row[3])?,
        tow_start_time: parse_db_value_as_datetime(&row[4])?,
        tow_end_time: parse_db_value_as_datetime(&row[5])?,
        haul_back: parse_db_value_as_datetime(&row[6])?,
        tow_start_depth: parse_db_value_as_f64(&row[7])?,
        wire_out: parse_db_value_as_f64(&row[8])?,
        cruise: parse_db_value_as_text(&row[9])?,
        ship: parse_db_value_as_text(&row[10])?,
        orderocc: parse_db_value_as_i32(&row[11])?,
        cruiseid: parse_db_value_as_uuid(&row[12])?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::value_codec::{parse_datetime_from_sqlite_text, parse_uuid_from_text};
    use cc_db_sqlite::{SqliteBackend, SqliteOpenOptions, SqliteTarget};

    #[test]
    fn tow_backend_service_crud_roundtrip_with_sqlite_in_memory() {
        let backend = SqliteBackend::open(
            SqliteTarget::InMemoryEphemeral,
            SqliteOpenOptions {
                allow_in_memory: true,
                ..SqliteOpenOptions::default()
            },
        )
        .expect("sqlite open");

        let service = TowBackendService::new(backend);
        service
            .create_tow_table_sqlite_compatible()
            .expect("create table");

        let tow_id = parse_uuid_from_text("11111111-1111-1111-1111-111111111111").expect("uuid");
        let cruiseid = parse_uuid_from_text("22222222-2222-2222-2222-222222222222").expect("uuid");
        let start = parse_datetime_from_sqlite_text("2024-03-01 10:15:30.123456").expect("dt");
        let end = parse_datetime_from_sqlite_text("2024-03-01 10:35:30.123456").expect("dt");

        let initial = TowRecord {
            tow_id,
            station_id: None,
            tow_type: Some("BONGO".to_owned()),
            tow_number: Some(5),
            tow_start_time: Some(start),
            tow_end_time: Some(end),
            haul_back: None,
            tow_start_depth: Some(25.5),
            wire_out: Some(75.0),
            cruise: Some("202401".to_owned()),
            ship: Some("BS".to_owned()),
            orderocc: Some(12),
            cruiseid: Some(cruiseid),
        };

        service.insert(&initial).expect("insert");

        let loaded = service.load_by_id(tow_id).expect("load").expect("exists");
        assert_eq!(loaded, initial);

        let mut updated = loaded.clone();
        updated.wire_out = Some(80.25);
        updated.orderocc = Some(13);
        service.update(&updated).expect("update");

        let loaded_after_update = service
            .load_by_id(tow_id)
            .expect("load after update")
            .expect("exists");
        assert_eq!(loaded_after_update.wire_out, Some(80.25));
        assert_eq!(loaded_after_update.orderocc, Some(13));

        let listed = service.list().expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0], loaded_after_update);

        service.delete_by_id(tow_id).expect("delete");
        assert!(
            service
                .load_by_id(tow_id)
                .expect("load after delete")
                .is_none()
        );
    }
}
