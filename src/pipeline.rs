//! End-to-end pipeline: filter → (BUG-1 guard) → limit/first → dedup → render.
//!
//! This is the exact combination the CLI uses, lifted into the library so
//! consumers like `arx` get the same behavior without re-implementing the
//! rules (filters AND, values within a type OR; dedup after filter; limit/first
//! after dedup; counts derived from the post-filter results).

use crate::collect::BuildDiagnostics;
use crate::filter::FilterConfig;
use crate::fmt::{Format, render};
use crate::model::{DedupedDiagnostic, Diagnostic, dedup};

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
