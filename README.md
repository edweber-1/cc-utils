# cc-utils (Rust)

Rust workspace for the `cc_utils` migration.

## Workspace layout

- `crates/cc-utils`: umbrella/public crate (planned publish target)
- `crates/cc-core`: shared domain contracts and errors
- `crates/cc-models`: concrete CalCOFI model records and their metadata
- `crates/cc-db`: backend-agnostic database traits/context
- `crates/cc-db-sqlite`: SQLite adapter crate
- `crates/cc-csv-sqlite`: CSV import/export bridge for SQLite backends
- `crates/cc-db-sqlserver`: SQL Server adapter crate
- `crates/cc-app`: application services over repository traits

## Notes

Internal crates are currently marked `publish = false`.
The umbrella crate exposes optional backend features:

- `sqlite`
- `sqlserver`
- `full`

## Scalar Type Matrix

`cc-core` now defines a backend-agnostic scalar contract:

- `Bool`
- `I32`
- `I64`
- `F64`
- `Text`
- `Uuid`
- `Date`
- `DateTime`
- `DateTimeOffset`
- `DecimalText`
- `Binary`
- `HierarchyId`

These are represented by `cc_core::DbValue` and `cc_core::ScalarType`.
Backend crates are responsible for mapping storage-specific values into this
shared type set.
