//! Test-collection mode: turn the human test-harness text that shares the
//! compiler's NDJSON stream into an ordered list of test records and a report.
//!
//! The module is split by the data each part operates on:
//!
//! - [`model`] — the value types (a record, its status, the target kind, the
//!   summary and report) and the behavior that belongs to them.
//! - [`classify`] — reading text (a `&str` line, or a panic block) into values.
//! - [`collector`] — the [`TestCollector`] state machine over text lines.
//!
//! The stream itself is not read here; `stream::drive` owns the single read
//! loop and routes lines to this collector or to the diagnostic collector.
//!
//! This root re-exports only what other modules actually consume; the rest is
//! reachable through the submodule paths.

pub(crate) mod classify;
pub(crate) mod collector;
pub(crate) mod model;

pub(crate) use collector::{Consumed, TestCollector};
pub(crate) use model::{Counts, TestTargetKind, TestRecord, TestReport};
