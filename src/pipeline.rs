//! End-to-end pipeline: filter → (BUG-1 guard) → limit/first → dedup → render.
//!
//! This is the exact combination the CLI uses, lifted into the library so
//! consumers like `arx` get the same behavior without re-implementing the
//! rules (filters AND, values within a type OR; dedup after filter; limit/first
//! after dedup; counts derived from the post-filter results).

use std::io::BufRead;
use std::path::Path;

use crate::collect::{BuildDiagnostics, collect_from_reader};
use crate::filter::FilterConfig;
use crate::fmt::{Format, render};
use crate::model::{DedupedDiagnostic, Diagnostic, dedup};
use crate::store::save;

/// Output of [`run`].
pub struct RenderOutput {
    /// The formatted result (what the CLI writes to stdout).
    pub text: String,
    /// True when `--workspace-only` was active, a root was resolved, and every
    /// diagnostic was filtered out — the silent-failure case the evaluator hit.
    /// Consumers can surface this however they like (the CLI prints a stderr
    /// warning).
    pub workspace_dropped_all: bool,
}

/// Apply `cfg`, then optional dedup/limit/first, then render.
///
/// `diagnostics` is the full, already-collected pool. `result` is the original
/// `BuildDiagnostics` (used only for summary metadata such as the skipped-line
/// count). Everything else (`dedup`, `limit`, `first`, `format`, `no_ansi`) is
/// the same knobs the CLI exposes.
pub fn run(
    diagnostics: Vec<Diagnostic>,
    cfg: &FilterConfig,
    do_dedup: bool,
    limit: Option<usize>,
    first: bool,
    result: &BuildDiagnostics,
    format: Format,
    no_ansi: bool,
) -> RenderOutput {
    let input_count = diagnostics.len();
    let filtered = cfg.apply(diagnostics);

    // BUG-1 guard signal: --workspace-only active, root resolved, nothing kept.
    let workspace_dropped_all =
        cfg.workspace_root.is_some() && input_count > 0 && filtered.is_empty();

    let limited: Vec<Diagnostic> = if first {
        filtered.into_iter().take(1).collect()
    } else if let Some(n) = limit {
        filtered.into_iter().take(n).collect()
    } else {
        filtered
    };

    let deduped: Vec<DedupedDiagnostic> = if do_dedup {
        dedup(limited)
    } else {
        limited
            .into_iter()
            .map(|d| DedupedDiagnostic {
                diagnostic: d,
                locations: vec![],
            })
            .collect()
    };

    let text = render(&deduped, result, format, no_ansi);
    RenderOutput {
        text,
        workspace_dropped_all,
    }
}

/// Collect a JSON diagnostic stream from `reader` and persist the full pool as a
/// dash in one call, returning `(dash_id, pool)`.
///
/// This is the library equivalent of the CLI's capture mode, lifted out of the
/// binary so a consumer (an AI agent, `arx`, CI) gets the dash id as a value
/// instead of scraping it from stderr. The pool combines errors + warnings
/// (exactly as the CLI does). An empty stream yields `None` and writes no dash.
///
/// Query the returned id later with [`crate::store::load`] + [`run`] (or
/// `FilterConfig::apply`), which is the structured re-filter loop consumers use
/// while iterating.
pub fn capture(
    reader: impl BufRead,
    store_dir: &Path,
    root: Option<&Path>,
) -> Option<(String, Vec<Diagnostic>)> {
    let result = collect_from_reader(reader);
    let mut all: Vec<Diagnostic> = Vec::new();
    all.extend(result.errors);
    all.extend(result.warnings);
    if all.is_empty() {
        // Don't persist useless empty dashes.
        return None;
    }
    let id = save(store_dir, &all, root)?;
    Some((id, all))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::load;
    use std::io::Cursor;

    const SINGLE_ERROR: &str = r#"{"reason":"compiler-message","message":{"$message_type":"diagnostic","message":"boom","code":{"code":"E0308"},"level":"error","spans":[{"file_name":"src/a.rs","line_start":1,"line_end":1,"column_start":1,"column_end":2,"is_primary":true}],"children":[],"rendered":"error[E0308]: boom\n"}}"#;
    const FINISHED: &str = r#"{"reason":"build-finished","success":false}"#;

    fn temp_capture_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("errordash-capture-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn capture_stores_and_returns_id_and_pool() {
        let dir = temp_capture_dir("id");
        let stream = format!("{SINGLE_ERROR}\n{FINISHED}\n");
        let (id, pool) = capture(Cursor::new(stream), &dir, None).expect("capture");
        assert!(id.starts_with("D-"));
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].code.as_deref(), Some("E0308"));
        // The dash was actually written and round-trips to the same pool.
        let dash = load(&dir, &id).expect("load");
        assert_eq!(dash.diagnostics, pool);
    }

    #[test]
    fn capture_returns_none_for_empty_stream() {
        let dir = temp_capture_dir("empty");
        assert!(capture(Cursor::new(String::new()), &dir, None).is_none());
        // No dash file written for an empty stream.
        assert!(std::fs::read_dir(&dir).unwrap().count() == 0);
    }
}
