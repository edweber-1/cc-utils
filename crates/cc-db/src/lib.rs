use cc_core::{CcError, DbValue, Record};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Sqlite,
    SqlServer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbContext {
    active_backend: BackendKind,
}

impl DbContext {
    pub fn new(active_backend: BackendKind) -> Self {
        Self { active_backend }
    }

    pub fn active_backend(&self) -> BackendKind {
        self.active_backend
    }

    pub fn set_active_backend(&mut self, backend: BackendKind) {
        self.active_backend = backend;
    }
}

pub trait DbBackend {
    fn backend_kind(&self) -> BackendKind;
    fn execute_sql(&self, sql: &str, params: &[DbValue]) -> Result<usize, CcError>;
    fn query_rows(&self, sql: &str, params: &[DbValue]) -> Result<Vec<Vec<DbValue>>, CcError>;
}

pub trait RecordBackend<R>: DbBackend
where
    R: Record,
{
    fn load_by_id(&self, id: &R::Id) -> Result<Option<R>, CcError>;
    fn insert(&mut self, record: R) -> Result<(), CcError>;
    fn update(&mut self, record: R) -> Result<(), CcError>;
    fn delete_by_id(&mut self, id: &R::Id) -> Result<(), CcError>;
    fn list(&self) -> Result<Vec<R>, CcError>;
}
