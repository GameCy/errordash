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
use crate::fmt::{Format, render, render_test_report};
use crate::model::{DedupedDiagnostic, Diagnostic, dedup};
use crate::store::save;
use crate::testcollector::{TestCollector, TestRecord, TestReport};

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

/// Test-mode pipeline: filter records → truncate → assemble report → render.
///
/// This is the exact combination the CLI uses in `--tests`/`--tests-summary`
/// mode, lifted into the library so consumers get identical report output. The
/// summary is derived from the (filtered, truncated) records; `incomplete_targets`
/// comes from the full collection (a target's completion is independent of which
/// records survive filtering).
pub(crate) fn run_tests(
    records: Vec<TestRecord>,
    incomplete_targets: Vec<String>,
    cfg: &FilterConfig,
    limit: Option<usize>,
    first: bool,
    human: bool,
    no_ansi: bool,
) -> String {
    let filtered = cfg.apply_tests(records);

    let limited: Vec<TestRecord> = if first {
        filtered.into_iter().take(1).collect()
    } else if let Some(n) = limit {
        filtered.into_iter().take(n).collect()
    } else {
        filtered
    };

    let report = TestReport::from_records(limited, incomplete_targets);
    render_test_report(&report, human, no_ansi)
}

/// Test-reporting entry point shared by the library and the binary.
///
/// Drives the input stream once through [`crate::stream::drive`], so the build
/// diagnostics are collected alongside the test records (neither is lost), then
/// applies the test-mode filter/truncate and renders the report. `human` selects
/// the `--tests-summary` text instead of the JSON report. Returns the text the
/// caller writes to stdout.
pub fn run_test_mode<R: BufRead>(
    reader: R,
    cfg: &FilterConfig,
    limit: Option<usize>,
    first: bool,
    human: bool,
    no_ansi: bool,
) -> String {
    let mut diagnostics = BuildDiagnostics::default();
    let mut tests = TestCollector::new();
    // `drive` finishes the test collector at end-of-stream.
    crate::stream::drive(reader, &mut diagnostics, Some(&mut tests));

    run_tests(
        tests.records().to_vec(),
        tests.incomplete_targets().to_vec(),
        cfg,
        limit,
        first,
        human,
        no_ansi,
    )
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

    const TEST_STREAM: &str = "Running unittests src/lib.rs (bin)\nrunning 2 tests\ntest tests::a ... ok\ntest tests::b ... FAILED\n\nfailures:\n\n---- tests::b stdout ----\nthread 'tests::b' (1) panicked at src/lib.rs:10:5:\nassertion failed\n\nfailures:\n    tests::b\n\ntest result: FAILED. 1 passed; 1 failed;\n";

    /// Drive a test stream the way the router does, returning the collected
    /// records and incomplete targets.
    fn collect(stream: &str) -> (Vec<TestRecord>, Vec<String>) {
        let mut diagnostics = BuildDiagnostics::default();
        let mut tests = TestCollector::new();
        crate::stream::drive(Cursor::new(stream), &mut diagnostics, Some(&mut tests));
        (tests.records().to_vec(), tests.incomplete_targets().to_vec())
    }

    #[test]
    fn run_tests_json_report_is_stable() {
        let (records, incomplete) = collect(TEST_STREAM);
        let out = run_tests(
            records,
            incomplete,
            &FilterConfig::default(),
            None,
            false,
            false,
            false,
        );
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(v["success"], false);
        assert_eq!(v["tests"].as_array().unwrap().len(), 2);
        assert_eq!(v["tests"][1]["status"], "failed");
        assert_eq!(v["summary"]["totals"]["failed"], 1);
    }

    #[test]
    fn run_tests_file_filter_and_first() {
        let (records, _) = collect(TEST_STREAM);
        let mut cfg = FilterConfig::default();
        cfg.files = vec!["src/lib.rs".into()];
        let out = run_tests(
            records.clone(),
            vec![],
            &cfg,
            None,
            false,
            false,
            false,
        );
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        // Only the failure carries a file; the passing record is dropped.
        assert_eq!(v["tests"].as_array().unwrap().len(), 1);

        let first = run_tests(records, vec![], &FilterConfig::default(), None, true, false, false);
        let v: serde_json::Value = serde_json::from_str(&first).expect("valid json");
        assert_eq!(v["tests"].as_array().unwrap().len(), 1);
        assert_eq!(v["tests"][0]["name"], "tests::a");
    }

    #[test]
    fn run_test_mode_matches_run_tests() {
        // The binary entry point and the explicit pipeline produce identical
        // output for the same input.
        let (records, incomplete) = collect(TEST_STREAM);
        let direct = run_tests(
            records,
            incomplete,
            &FilterConfig::default(),
            None,
            false,
            false,
            false,
        );
        let via_entry = run_test_mode(
            Cursor::new(TEST_STREAM),
            &FilterConfig::default(),
            None,
            false,
            false,
            false,
        );
        assert_eq!(direct, via_entry);
    }

    #[test]
    fn run_tests_limit_truncates_after_filtering() {
        let (records, _) = collect(TEST_STREAM);
        let out = run_tests(
            records,
            vec![],
            &FilterConfig::default(),
            Some(1),
            false,
            false,
            false,
        );
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(v["tests"].as_array().unwrap().len(), 1);
        assert_eq!(v["tests"][0]["name"], "tests::a");
    }

    #[test]
    fn run_test_mode_human_summary_lists_modules() {
        let out = run_test_mode(
            Cursor::new(TEST_STREAM),
            &FilterConfig::default(),
            None,
            false,
            true,
            false,
        );
        assert!(out.contains("errordash tests summary"));
        assert!(out.contains("by module:"));
        assert!(out.contains("tests"));
    }
}
