//! Output formatting for filtered diagnostics.
//!
//! Four formats (plus `--no-ansi`):
//! - `rendered` — verbatim `rendered` blocks.
//! - `compact`  — one line per diagnostic.
//! - `json`     — stable normalized JSON array.
//! - `summary`  — counts + code histogram + per-file counts.

use std::collections::BTreeMap;

use strip_ansi_escapes::strip_str;
use serde_json::json;

use crate::collect::BuildDiagnostics;
use crate::model::{DedupedDiagnostic, Diagnostic};
use crate::testcollector::{Counts, TestReport};

/// The output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    #[default]
    Rendered,
    Compact,
    Json,
    Summary,
}

/// Render the final output for the filtered (and optionally deduped) result.
pub fn render(
    results: &[DedupedDiagnostic],
    summary: &BuildDiagnostics,
    format: Format,
    no_ansi: bool,
) -> String {
    let body = match format {
        Format::Rendered => render_rendered(results),
        Format::Compact => render_compact(results),
        Format::Json => render_json(results),
        Format::Summary => render_summary(results, summary),
    };

    if no_ansi {
        strip_str(&body)
    } else {
        body
    }
}

/// Strip ANSI only from a single string (helper for `rendered` fallback).
pub fn strip_ansi(s: &str) -> String {
    strip_str(s)
}

/// Render a test report: the stable JSON object by default, or the human
/// `--tests-summary` when `human` is set. `no_ansi` strips escape codes.
pub(crate) fn render_test_report(report: &TestReport, human: bool, no_ansi: bool) -> String {
    let body = if human {
        render_tests_summary(report)
    } else {
        serde_json::to_string_pretty(&report.to_json()).unwrap_or_default()
    };
    if no_ansi {
        strip_str(&body)
    } else {
        body
    }
}

/// The human `--tests-summary`: a row per module and per target with their
/// counts, plus grand totals only when more than one module is listed.
fn render_tests_summary(report: &TestReport) -> String {
    let summary = report.summary();
    let mut out = String::new();
    out.push_str("errordash tests summary\n");

    out.push_str("\nby module:\n");
    if summary.by_module.is_empty() {
        out.push_str("  (none)\n");
    } else {
        for (name, counts) in &summary.by_module {
            out.push_str(&count_row(name, counts));
        }
    }

    out.push_str("\nby target:\n");
    if summary.by_target.is_empty() {
        out.push_str("  (none)\n");
    } else {
        for (name, counts) in &summary.by_target {
            out.push_str(&count_row(name, counts));
        }
    }

    // Grand totals only when there is more than one module.
    if summary.by_module.len() > 1 {
        out.push_str(&format!(
            "\ntotals: passed {}, failed {}, ignored {}, measured {}\n",
            summary.totals.passed,
            summary.totals.failed,
            summary.totals.ignored,
            summary.totals.measured,
        ));
    }

    if !report.incomplete_targets.is_empty() {
        out.push_str(&format!(
            "\nincomplete targets: {}\n",
            report.incomplete_targets.join(", ")
        ));
    }

    out
}

/// One aligned `name  passed P, failed F, ignored I, measured M` summary row.
fn count_row(name: &str, c: &Counts) -> String {
    format!(
        "  {:<24} passed {}, failed {}, ignored {}, measured {}\n",
        name, c.passed, c.failed, c.ignored, c.measured
    )
}

fn compact_one(d: &Diagnostic) -> String {
    let loc = d
        .primary_span
        .as_ref()
        .map(|s| format!("{}:{}:{}", s.file_name, s.line_start, s.column_start))
        .unwrap_or_else(|| "-".to_string());
    let code = d.code.as_deref().unwrap_or("-");
    format!("{} {} {} {}", loc, d.level.to_uppercase(), code, d.message)
}

fn render_compact(results: &[DedupedDiagnostic]) -> String {
    let mut out = String::new();
    for r in results {
        let d = &r.diagnostic;
        if r.locations.len() > 1 {
            out.push_str(&format!(
                "{}  ({} locations)\n",
                compact_one(d),
                r.locations.len()
            ));
            for label in r.location_labels() {
                out.push_str(&format!("    at {}\n", label));
            }
        } else {
            out.push_str(&compact_one(d));
            out.push('\n');
        }
    }
    out
}

fn render_rendered(results: &[DedupedDiagnostic]) -> String {
    let mut out = String::new();
    for r in results {
        let d = &r.diagnostic;
        if let Some(rendered) = &d.rendered {
            out.push_str(rendered);
            if !rendered.ends_with('\n') {
                out.push('\n');
            }
        } else {
            out.push_str(&compact_one(d));
            out.push('\n');
        }
        if r.locations.len() > 1 {
            out.push_str(&format!("  (occurs at {} locations)\n", r.locations.len()));
            for label in r.location_labels() {
                out.push_str(&format!("    at {}\n", label));
            }
        }
    }
    out
}

fn render_json(results: &[DedupedDiagnostic]) -> String {
    let arr: Vec<serde_json::Value> = results
        .iter()
        .map(|r| {
            let mut v = r.diagnostic.to_json();
            if r.locations.len() > 1 {
                let locs: Vec<serde_json::Value> = r
                    .locations
                    .iter()
                    .map(|s| {
                        json!({
                            "file": s.file_name,
                            "line": s.line_start,
                            "column": s.column_start,
                        })
                    })
                    .collect();
                v.as_object_mut()
                    .unwrap()
                    .insert("locations".to_string(), serde_json::Value::Array(locs));
            }
            v
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::Value::Array(arr)).unwrap_or_default()
}

fn render_summary(results: &[DedupedDiagnostic], summary: &BuildDiagnostics) -> String {
    let mut out = String::new();

    // Counts are derived from the *same* (filtered, deduped) `results` slice that
    // feeds the histograms below, so the header always matches what is shown.
    let mut errors = 0;
    let mut warnings = 0;
    for r in results {
        if r.diagnostic.is_error() {
            errors += 1;
        } else if r.diagnostic.is_warning() {
            warnings += 1;
        }
    }

    out.push_str(&format!(
        "errordash summary: {} error(s), {} warning(s) ({} lines skipped)\n",
        errors,
        warnings,
        summary.skipped_lines,
    ));

    // Code histogram (across the filtered, deduped results).
    let mut by_code: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_file: BTreeMap<String, usize> = BTreeMap::new();
    for r in results {
        let code = r
            .diagnostic
            .code
            .clone()
            .unwrap_or_else(|| "<none>".to_string());
        *by_code.entry(code).or_insert(0) += 1;
        if let Some(s) = &r.diagnostic.primary_span {
            *by_file.entry(s.file_name.clone()).or_insert(0) += 1;
        }
    }

    out.push_str("\nby code:\n");
    for (code, n) in by_code.iter() {
        out.push_str(&format!("  {:>4}  {}\n", n, code));
    }

    out.push_str("\nby file:\n");
    for (file, n) in by_file.iter() {
        out.push_str(&format!("  {:>4}  {}\n", n, file));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Diagnostic, Span};

    fn mk(code: &str, file: &str, msg: &str) -> Diagnostic {
        Diagnostic {
            level: "error".into(),
            message: msg.into(),
            code: Some(code.into()),
            primary_span: Some(Span {
                file_name: file.into(),
                line_start: 3,
                line_end: 3,
                column_start: 5,
                column_end: 6,
            }),
            rendered: Some(format!("error[{}]: {}\n", code, msg)),
        }
    }

    fn deduped_two() -> Vec<DedupedDiagnostic> {
        // One representative diagnostic with two distinct locations.
        let locations = vec![
            Span {
                file_name: "src/a.rs".into(),
                line_start: 3,
                line_end: 3,
                column_start: 5,
                column_end: 6,
            },
            Span {
                file_name: "src/b.rs".into(),
                line_start: 3,
                line_end: 3,
                column_start: 5,
                column_end: 6,
            },
        ];
        vec![DedupedDiagnostic {
            diagnostic: mk("E0308", "src/a.rs", "boom"),
            locations,
        }]
    }

    #[test]
    fn compact_shows_locations() {
        let r = deduped_two();
        let out = render_compact(&r);
        assert!(out.contains("src/a.rs:3:5"));
        assert!(out.contains("2 locations") || out.contains("(2 locations)") || out.contains("at src/b.rs"));
    }

    #[test]
    fn json_has_locations_array() {
        let r = deduped_two();
        let out = render_json(&r);
        assert!(out.contains("locations"));
        assert!(out.contains("src/b.rs"));
    }

    #[test]
    fn summary_counts() {
        let ds = vec![mk("E0308", "src/a.rs", "x"), mk("E0308", "src/a.rs", "y")];
        let dd: Vec<DedupedDiagnostic> = ds
            .into_iter()
            .map(|d| DedupedDiagnostic {
                diagnostic: d,
                locations: vec![],
            })
            .collect();
        let summary = BuildDiagnostics {
            errors: vec![mk("E0308", "src/a.rs", "x"), mk("E0308", "src/a.rs", "y")],
            warnings: vec![],
            skipped_lines: 0,
            total_lines: 2,
            recognized_lines: 2,
        };
        let out = render_summary(&dd, &summary);
        assert!(out.contains("2 error(s)"));
        assert!(out.contains("by code:"));
        assert!(out.contains("E0308"));
        assert!(out.contains("src/a.rs"));
    }

    #[test]
    fn summary_counts_match_histogram_after_filter() {
        // BUG-2: the header counts must equal the histograms built from the same
        // (post-filter) results slice — no "3 errors" next to an empty histogram.
        let ds = vec![
            mk("E0308", "src/a.rs", "x"),
            mk("E0308", "src/a.rs", "y"),
            mk("E0277", "src/b.rs", "z"),
            mk("E0599", "src/c.rs", "w"),
        ];
        let dd: Vec<DedupedDiagnostic> = ds
            .into_iter()
            .map(|d| DedupedDiagnostic {
                diagnostic: d,
                locations: vec![],
            })
            .collect();
        // Pre-filter totals (4 errors) deliberately differ from the filtered run
        // (1 error kept) to prove the summary header tracks the results, not the
        // raw collection totals.
        let summary = BuildDiagnostics {
            errors: vec![
                mk("E0308", "src/a.rs", "x"),
                mk("E0308", "src/a.rs", "y"),
                mk("E0277", "src/b.rs", "z"),
                mk("E0599", "src/c.rs", "w"),
            ],
            warnings: vec![],
            skipped_lines: 0,
            total_lines: 4,
            recognized_lines: 4,
        };
        // Keep only E0308 -> 2 results.
        let kept: Vec<DedupedDiagnostic> = dd
            .into_iter()
            .filter(|r| r.diagnostic.code.as_deref() == Some("E0308"))
            .collect();
        let out = render_summary(&kept, &summary);
        assert!(out.contains("2 error(s)"), "header must reflect filtered count, got:\n{out}");
        // Histogram must also show E0308 with a count of 2 (matching the header).
        assert!(
            out.contains("     2  E0308"),
            "code histogram must match header, got:\n{out}"
        );
        assert!(out.contains("src/a.rs"));
    }

    #[test]
    fn summary_empty_when_filter_drops_all() {
        // A filter that drops everything must yield a consistent empty summary.
        let dd: Vec<DedupedDiagnostic> = vec![];
        let summary = BuildDiagnostics {
            errors: vec![mk("E0308", "src/a.rs", "x")],
            warnings: vec![],
            skipped_lines: 0,
            total_lines: 1,
            recognized_lines: 1,
        };
        let out = render_summary(&dd, &summary);
        assert!(out.contains("0 error(s)"));
        assert!(out.contains("0 warning(s)"));
        // No histogram rows (other than the headers).
        assert!(!out.contains("src/a.rs"));
        assert!(!out.contains("E0308"));
    }

    #[test]
    fn no_ansi_strips() {
        let d = Diagnostic {
            level: "error".into(),
            message: "red".into(),
            code: None,
            primary_span: None,
            rendered: Some("\u{1b}[31mred\u{1b}[0m".into()),
        };
        let dd = vec![DedupedDiagnostic {
            diagnostic: d,
            locations: vec![],
        }];
        let out = render(&dd, &BuildDiagnostics::default(), Format::Rendered, true);
        assert!(!out.contains('\u{1b}'));
        assert!(out.contains("red"));
    }

    fn test_report_two_modules() -> TestReport {
        use crate::testcollector::model::{TestTargetKind, TestRecord, TestStatus};
        let mut failed = TestRecord::new("tests::b", "src/lib.rs", TestTargetKind::Unit, TestStatus::failed());
        failed.file = Some("src/lib.rs".into());
        let records = vec![
            TestRecord::new("tests::a", "src/lib.rs", TestTargetKind::Unit, TestStatus::passed()),
            failed,
            TestRecord::new("it_works", "tests/it_foo.rs", TestTargetKind::Integration, TestStatus::passed()),
        ];
        TestReport::from_records(records, vec![])
    }

    #[test]
    fn tests_summary_names_modules_and_totals() {
        let report = test_report_two_modules();
        let out = render_test_report(&report, true, false);
        // Both modules are named with their counts.
        assert!(out.contains("by module:"));
        assert!(out.contains("tests"));
        assert!(out.contains("tests/it_foo.rs"));
        // More than one module -> grand totals printed.
        assert!(out.contains("totals: passed 2, failed 1, ignored 0, measured 0"));
    }

    #[test]
    fn tests_summary_single_module_omits_totals() {
        let mut report = test_report_two_modules();
        // Keep only unit records -> a single module. The summary is derived, so
        // it recomputes from the retained records automatically.
        report.tests.retain(|r| r.target == "src/lib.rs");
        let out = render_test_report(&report, true, false);
        assert!(out.contains("tests"));
        assert!(!out.contains("\ntotals:"));
    }

    #[test]
    fn test_report_json_shape() {
        let report = test_report_two_modules();
        let out = render_test_report(&report, false, false);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(v["tests"].as_array().unwrap().len(), 3);
        assert_eq!(v["summary"]["totals"]["failed"], 1);
        assert!(v["incomplete_targets"].as_array().unwrap().is_empty());
        assert_eq!(v["success"], false);
    }
}
