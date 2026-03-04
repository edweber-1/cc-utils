use std::collections::HashMap;

use cc_core::{CcError, DbValue, Record};
use cc_db::{BackendKind, DbBackend, RecordBackend};

#[derive(Debug, Clone)]
pub struct SqlServerBackend<R>
where
    R: Record,
    R::Id: std::hash::Hash,
{
    records: HashMap<R::Id, R>,
}

impl<R> SqlServerBackend<R>
where
    R: Record,
    R::Id: std::hash::Hash,
{
    pub fn new() -> Self {
        Self {
            records: HashMap::new(),
        }
    }
}

impl<R> Default for SqlServerBackend<R>
where
    R: Record,
    R::Id: std::hash::Hash,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<R> DbBackend for SqlServerBackend<R>
where
    R: Record,
    R::Id: std::hash::Hash,
{
    fn backend_kind(&self) -> BackendKind {
        BackendKind::SqlServer
    }

    fn execute_sql(&self, _sql: &str, _params: &[DbValue]) -> Result<usize, CcError> {
        Err(CcError::new(
            "SqlServerBackend SQL execution is not implemented yet",
        ))
    }

    fn query_rows(&self, _sql: &str, _params: &[DbValue]) -> Result<Vec<Vec<DbValue>>, CcError> {
        Err(CcError::new(
            "SqlServerBackend SQL querying is not implemented yet",
        ))
    }
}

impl<R> RecordBackend<R> for SqlServerBackend<R>
where
    R: Record,
    R::Id: std::hash::Hash,
{
    fn load_by_id(&self, id: &R::Id) -> Result<Option<R>, CcError> {
        Ok(self.records.get(id).cloned())
    }

    fn insert(&mut self, record: R) -> Result<(), CcError> {
        let id = record.id().clone();
        if self.records.contains_key(&id) {
            return Err(CcError::new("record already exists"));
        }
        self.records.insert(id, record);
        Ok(())
    }

    fn update(&mut self, record: R) -> Result<(), CcError> {
        let id = record.id().clone();
        if !self.records.contains_key(&id) {
            return Err(CcError::new("record does not exist"));
        }
        self.records.insert(id, record);
        Ok(())
    }

    fn delete_by_id(&mut self, id: &R::Id) -> Result<(), CcError> {
        self.records.remove(id);
        Ok(())
    }

    fn list(&self) -> Result<Vec<R>, CcError> {
        Ok(self.records.values().cloned().collect())
    }
}
