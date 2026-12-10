//! Output formatting for filtered diagnostics.
//!
//! Formats (plus `--no-ansi`):
//! - `rendered` — verbatim `rendered` blocks.
//! - `compact`  — one line per diagnostic.
//! - `json`     — grouped-by-file JSON object (library/`--json-out`).
//!
//! `summary` was removed; the default output reports a diagnostics totals line
//! when there is nothing rendered, and the tests totals block separately.

use strip_ansi_escapes::strip_str;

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
}

/// Render the final output for the filtered (and optionally deduped) result.
pub fn render(results: &[DedupedDiagnostic], format: Format, no_ansi: bool) -> String {
    let body = match format {
        Format::Rendered => render_rendered(results),
        Format::Compact => render_compact(results),
        Format::Json => render_json(results, no_ansi),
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

/// Render the human tests summary. By default it is a single totals line; with
/// `by_module` it expands to per-module and per-target counts. `no_ansi` strips
/// escape codes.
pub fn render_tests_summary(report: &TestReport, by_module: bool, no_ansi: bool) -> String {
    let body = if by_module {
        render_tests_by_module(report)
    } else {
        render_tests_totals(report)
    };
    if no_ansi {
        strip_str(&body)
    } else {
        body
    }
}

/// Default human tests block: one totals line (plus incomplete targets).
fn render_tests_totals(report: &TestReport) -> String {
    let t = report.summary().totals;
    let mut out = format!(
        "errordash tests: {} passed, {} failed, {} ignored, {} measured\n",
        t.passed, t.failed, t.ignored, t.measured
    );
    if !report.incomplete_targets.is_empty() {
        out.push_str(&format!(
            "incomplete targets: {}\n",
            report.incomplete_targets.join(", ")
        ));
    }
    out
}

/// Expanded human tests block: a row per module and per target with their
/// counts, plus grand totals only when more than one module is listed.
fn render_tests_by_module(report: &TestReport) -> String {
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

/// One-line totals status for human output when there is nothing to render
/// (e.g. a clean run with warnings hidden). Counts come from the total pool.
pub fn render_status_line(summary: &BuildDiagnostics, warnings_shown: bool) -> String {
    let hidden = if !warnings_shown && !summary.warnings.is_empty() {
        format!(
            " - {} warning(s) hidden; pass --warnings",
            summary.warnings.len()
        )
    } else {
        String::new()
    };
    format!(
        "errordash: {} error(s), {} warning(s) ({} lines skipped){}\n",
        summary.errors.len(),
        summary.warnings.len(),
        summary.skipped_lines,
        hidden,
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

fn render_json(results: &[DedupedDiagnostic], no_ansi: bool) -> String {
    let grouped = crate::grouped::Grouped::from_deduped(results, no_ansi);
    grouped.to_pretty_json(&[("version", serde_json::json!(2))])
}

/// Render the `--json-out` envelope for all output:
/// `{ "diagnostics": {grouped}, "tests": {report}? }`. The diagnostics JSON is
/// embedded verbatim (keeping its inline tuples); the tests report is pretty.
pub fn render_json_output(
    diagnostics_json: &str,
    tests: Option<&TestReport>,
    by_module: bool,
    no_ansi: bool,
) -> String {
    let mut out = String::from("{\n  \"diagnostics\": ");
    out.push_str(&indent_block(diagnostics_json.trim_end(), 2));

    if let Some(report) = tests {
        let tests_json = serde_json::to_string_pretty(&report.to_json_with(by_module))
            .unwrap_or_else(|_| "null".to_string());
        out.push_str(",\n  \"tests\": ");
        out.push_str(&indent_block(&tests_json, 2));
    }

    out.push_str("\n}\n");
    if no_ansi {
        strip_str(&out)
    } else {
        out
    }
}

/// Indent every line but the first by `spaces`, for embedding a JSON block after
/// a key (`"key": <block>`).
fn indent_block(s: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    let mut lines = s.lines();
    let mut out = String::new();
    if let Some(first) = lines.next() {
        out.push_str(first);
    }
    for line in lines {
        out.push('\n');
        out.push_str(&pad);
        out.push_str(line);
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
        let out = render_json(&r, false);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        let entries = v["files"][0]["diagnostics"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].get("locations").is_some());
        assert!(entries[0].get("rendered").is_some());
    }

    #[test]
    fn json_groups_by_file_with_inline_tuples() {
        let ds = vec![mk("E0308", "src/a.rs", "x"), mk("E0277", "src/a.rs", "y"), mk("E0599", "src/b.rs", "z")];
        let dd: Vec<DedupedDiagnostic> = ds
            .into_iter()
            .map(|d| DedupedDiagnostic {
                diagnostic: d,
                locations: vec![],
            })
            .collect();
        let out = render_json(&dd, false);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(v["version"], 2);
        let files = v["files"].as_array().unwrap();
        assert_eq!(files.len(), 2, "one group per file:\n{out}");
        assert_eq!(files[0]["file"], "src/a.rs");
        assert_eq!(files[0]["diagnostics"].as_array().unwrap().len(), 2);
        assert_eq!(files[1]["file"], "src/b.rs");
        // Tuple shape: [level, code, message] and [l1,c1,l2,c2].
        let first = &files[0]["diagnostics"][0];
        assert_eq!(first["diag"][0], "error");
        assert_eq!(first["diag"][1], "E0308");
        assert_eq!(first["span"], serde_json::json!([3, 5, 3, 6]));
        // Inline: tuples on one line (pretty outer).
        assert!(out.contains("\"diag\": [\"error\", \"E0308\", \"x\"]"));
        assert!(!out.contains("\n          \"error\""));
    }

    #[test]
    fn json_puts_spanless_diagnostics_in_unattributed() {
        let d = Diagnostic {
            level: "error".into(),
            message: "internal compiler error".into(),
            code: None,
            primary_span: None,
            rendered: Some("ice\n".into()),
        };
        let dd = vec![DedupedDiagnostic { diagnostic: d, locations: vec![] }];
        let out = render_json(&dd, false);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert!(v["files"].as_array().unwrap().is_empty());
        let un = v["unattributed"].as_array().unwrap();
        assert_eq!(un.len(), 1);
        assert_eq!(un[0]["span"], serde_json::Value::Null);
        assert_eq!(un[0]["diag"][1], serde_json::Value::Null);
    }

    #[test]
    fn status_line_reports_totals_from_pool() {
        // Totals come from the collected pool, not the filtered/displayed slice.
        let summary = BuildDiagnostics {
            errors: vec![mk("E0308", "src/a.rs", "x"), mk("E0277", "src/b.rs", "z")],
            warnings: vec![mk("W", "src/c.rs", "w")],
            skipped_lines: 4,
            total_lines: 6,
            recognized_lines: 3,
        };
        let out = render_status_line(&summary, false);
        assert!(out.contains("2 error(s)"), "got:\n{out}");
        assert!(out.contains("1 warning(s)"), "got:\n{out}");
        assert!(out.contains("4 lines skipped"), "got:\n{out}");
        assert!(out.contains("hidden"), "expected hidden-warnings hint:\n{out}");
    }

    #[test]
    fn status_line_hides_warnings_hint_when_shown() {
        let summary = BuildDiagnostics {
            errors: vec![],
            warnings: vec![mk("W", "src/c.rs", "w")],
            skipped_lines: 0,
            total_lines: 1,
            recognized_lines: 1,
        };
        let out = render_status_line(&summary, true);
        assert!(!out.contains("hidden"), "no hint when warnings shown:\n{out}");
    }

    #[test]
    fn json_output_envelope_wraps_diagnostics_and_tests() {
        let dd = vec![DedupedDiagnostic {
            diagnostic: mk("E0308", "src/a.rs", "boom"),
            locations: vec![],
        }];
        let diag_json = render_json(&dd, false);
        let report = test_report_two_modules();

        // Without --by-module: tests summary carries totals only.
        let out = render_json_output(&diag_json, Some(&report), false, false);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert!(v["diagnostics"]["files"].is_array());
        assert_eq!(v["tests"]["summary"]["totals"]["failed"], 1);
        assert!(v["tests"]["summary"].get("by_module").is_none());

        // With --by-module: per-module analytics included.
        let out = render_json_output(&diag_json, Some(&report), true, false);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert!(v["tests"]["summary"]["by_module"].is_array());
        assert!(v["tests"]["summary"]["by_target"].is_array());
    }

    #[test]
    fn json_output_omits_tests_when_none() {
        let dd = vec![DedupedDiagnostic {
            diagnostic: mk("E0308", "src/a.rs", "boom"),
            locations: vec![],
        }];
        let out = render_json_output(&render_json(&dd, false), None, false, false);
        let v: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert!(v.get("tests").is_none());
        assert!(v["diagnostics"]["files"].is_array());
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
        let out = render(&dd, Format::Rendered, true);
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
    fn tests_default_block_is_totals_only() {
        let report = test_report_two_modules();
        let out = render_tests_summary(&report, false, false);
        assert!(out.contains("errordash tests: 2 passed, 1 failed, 0 ignored, 0 measured"));
        assert!(!out.contains("by module:"), "default block must not expand modules");
    }

    #[test]
    fn tests_by_module_block_names_modules_and_totals() {
        let report = test_report_two_modules();
        let out = render_tests_summary(&report, true, false);
        assert!(out.contains("by module:"));
        assert!(out.contains("tests"));
        assert!(out.contains("tests/it_foo.rs"));
        assert!(out.contains("totals: passed 2, failed 1, ignored 0, measured 0"));
    }

    #[test]
    fn tests_by_module_single_module_omits_totals() {
        let mut report = test_report_two_modules();
        report.tests.retain(|r| r.target == "src/lib.rs");
        let out = render_tests_summary(&report, true, false);
        assert!(out.contains("tests"));
        assert!(!out.contains("\ntotals:"));
    }

    #[test]
    fn test_report_json_shape() {
        let report = test_report_two_modules();
        let v = report.to_json();
        assert_eq!(v["tests"].as_array().unwrap().len(), 3);
        assert_eq!(v["summary"]["totals"]["failed"], 1);
        assert!(v["incomplete_targets"].as_array().unwrap().is_empty());
        assert_eq!(v["success"], false);
    }
}
