//! `errordash` — read the Rust compiler's piped JSON diagnostics, parse them,
//! and collect the build's errors and warnings into a structured result.
//!
//! This is the ingestion foundation (ticket T001-A). It accepts **both**
//! compiler envelope shapes:
//!
//! - cargo (`cargo check/build --message-format=json`), which wraps each
//!   diagnostic in a `"reason": "compiler-message"` envelope on **stdout**, and
//! - raw rustc (`rustc --error-format=json`), which emits
//!   `"$message_type": "diagnostic"` objects on **stderr**.
//!
//! Both normalize into a single [`Diagnostic`] so downstream code is
//! producer-agnostic. See the crate ReadMe for usage.
//!
//! In test-reporting mode ([`run_test_mode`]) the same stream is also scanned
//! for the human test-harness text emitted alongside the compiler JSON; both
//! are collected in one pass by [`stream::drive`].

pub mod collect;
pub mod filter;
pub mod fmt;
pub mod model;
pub mod parse;
pub mod store;
pub mod pipeline;
pub(crate) mod stream;
pub(crate) mod testcollector;
pub use collect::{BuildDiagnostics, collect_from_reader};
pub use filter::FilterConfig;
pub use fmt::{Format, render};
pub use model::{DedupedDiagnostic, Diagnostic, Span, dedup};
pub use parse::{LineClass, classify_line, parse_line};
pub use store::{DashStore, DashStats, resolve_workspace_root, store_dir_default, save, save_as, load, id_to_filename, next_id};
pub use pipeline::{RenderOutput, run, run_test_mode, capture};
