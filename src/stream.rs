//! The stream router: the single owner of the input read loop.
//!
//! It reads the pipe once, classifies each line as compiler JSON or human text,
//! and routes it to the buckets it was given:
//!
//! - a [`BuildDiagnostics`] bucket always (it owns the line accounting:
//!   `total_lines` / `recognized_lines` / `skipped_lines` and the error/warning
//!   split), and
//! - an optional [`TestCollector`] bucket (test-reporting mode).
//!
//! Passing `None` for the test bucket is diagnostics-only mode: no text line is
//! ever offered to a test collector, so the skipped-line accounting is
//! byte-for-byte identical to the pre-router behavior. When a test bucket is
//! present, a text line it recognizes is consumed (not skipped); anything else
//! is skipped.
//!
//! `drive` owns the stream lifecycle: at end-of-stream it calls `finish()` on
//! every consumer that has pending state (the test collector), so callers
//! cannot forget the flush.

use std::io::BufRead;

use crate::collect::BuildDiagnostics;
use crate::parse::{LineClass, classify_line};
use crate::testcollector::{Consumed, TestCollector};

/// Drive `reader` once, routing lines into `diagnostics` and (when present)
/// `tests`. Calls `finish()` on every consumer at end-of-stream.
pub(crate) fn drive<R: BufRead>(
    reader: R,
    diagnostics: &mut BuildDiagnostics,
    mut tests: Option<&mut TestCollector>,
) {
    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        // A truly empty line carries no signal; don't count it toward totals.
        if line.trim().is_empty() {
            continue;
        }
        diagnostics.total_lines += 1;

        match classify_line(&line) {
            LineClass::Diagnostic(d) => diagnostics.note_diagnostic(d),
            LineClass::KnownNonDiagnostic => {
                diagnostics.note_known_non_diagnostic();
                // A `compiler-artifact` for a test target informs attribution
                // even without the stderr `Running …` banner.
                if let Some(t) = tests.as_mut() {
                    let _ = t.observe_artifact(&line);
                }
            }
            LineClass::Unrecognized => {
                let consumed = match tests.as_mut() {
                    Some(t) => t.observe(&line) == Consumed::Yes,
                    None => false,
                };
                if !consumed {
                    diagnostics.note_skipped();
                }
            }
        }
    }

    // Finish every consumer that has pending end-of-stream state.
    if let Some(t) = tests {
        t.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const ERROR: &str = r#"{"reason":"compiler-message","message":{"$message_type":"diagnostic","message":"boom","code":{"code":"E0308"},"level":"error","spans":[{"file_name":"src/a.rs","line_start":1,"line_end":1,"column_start":1,"column_end":2,"is_primary":true}],"children":[],"rendered":"e\n"}}"#;
    const WARN: &str = r#"{"reason":"compiler-message","message":{"$message_type":"diagnostic","message":"unused","code":{"code":"dead_code"},"level":"warning","spans":[],"children":[],"rendered":"w\n"}}"#;
    const ARTIFACT: &str = r#"{"reason":"compiler-artifact","package_id":"foo 0.1.0"}"#;

    #[test]
    fn diagnostics_only_counts_text_as_skipped() {
        let stream = format!(
            "{ARTIFACT}\n{ERROR}\n{WARN}\nCompiling foo\n     Running unittests src/lib.rs (bin)\ntest a ... ok\n"
        );
        let mut d = BuildDiagnostics::default();
        drive(Cursor::new(stream), &mut d, None);
        assert_eq!(d.errors.len(), 1);
        assert_eq!(d.warnings.len(), 1);
        // artifact(known-nondiag) + "Compiling" + banner + result line = 4 skipped.
        assert_eq!(d.skipped_lines, 4);
        assert_eq!(d.total_lines, 6);
    }

    #[test]
    fn test_mode_consumes_harness_lines_not_diagnostics() {
        let stream = format!(
            "{ERROR}\nRunning unittests src/lib.rs (bin)\nrunning 1 test\ntest a ... ok\ntest result: ok. 1 passed;\n"
        );
        let mut d = BuildDiagnostics::default();
        let mut t = TestCollector::new();
        drive(Cursor::new(stream), &mut d, Some(&mut t));
        // Diagnostic still collected identically.
        assert_eq!(d.errors.len(), 1);
        // Harness lines consumed; only the JSON error line is "recognized".
        assert_eq!(t.records().len(), 1);
        assert_eq!(t.records()[0].name, "a");
        // Nothing skipped: banner/running/result/test are consumed.
        assert_eq!(d.skipped_lines, 0);
    }

    #[test]
    fn drive_finishes_the_collector_at_eof() {
        // A target with no terminal result line must be flagged incomplete even
        // though the caller never called finish().
        let stream = "Running tests/it_bar.rs (bin)\nrunning 1 test\ntest x ... ok\n";
        let mut d = BuildDiagnostics::default();
        let mut t = TestCollector::new();
        drive(Cursor::new(stream), &mut d, Some(&mut t));
        assert_eq!(t.incomplete_targets(), ["tests/it_bar.rs"]);
    }

    #[test]
    fn a_diagnostic_between_records_is_both_collected_and_not_misrouted() {
        let stream = format!(
            "Running unittests src/lib.rs (bin)\nrunning 2 tests\ntest a ... ok\n{ERROR}\ntest b ... ok\ntest result: ok. 2 passed;\n"
        );
        let mut d = BuildDiagnostics::default();
        let mut t = TestCollector::new();
        drive(Cursor::new(stream), &mut d, Some(&mut t));
        // The JSON line is a diagnostic, never a test event.
        assert_eq!(d.errors.len(), 1);
        // Both harness result lines are still captured, in order.
        let names: Vec<&str> = t.records().iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b"]);
        assert!(t.incomplete_targets().is_empty());
    }

    #[test]
    fn artifacts_attribute_targets_without_stderr_banner() {
        // No `Running …` banner (it would be stderr): the compiler-artifact JSON
        // alone must attribute the run block to src/lib.rs.
        let artifact = r#"{"reason":"compiler-artifact","manifest_path":"/ws/foo/Cargo.toml","profile":{"test":true,"opt_level":"0"},"target":{"kind":["lib"],"src_path":"/ws/foo/src/lib.rs","doctest":false}}"#;
        let stream = format!(
            "{artifact}\nrunning 1 test\ntest a ... ok\ntest result: ok. 1 passed;\n"
        );
        let mut d = BuildDiagnostics::default();
        let mut t = TestCollector::new();
        drive(Cursor::new(stream), &mut d, Some(&mut t));
        assert_eq!(t.records().len(), 1);
        assert_eq!(t.records()[0].target.as_str(), "src/lib.rs");
        assert_eq!(t.records()[0].module, "(root)");
        assert!(t.incomplete_targets().is_empty());
    }

    #[test]
    fn banner_still_wins_when_present() {
        // With a banner, the banner label is used and the artifact is ignored.
        let artifact = r#"{"reason":"compiler-artifact","manifest_path":"/ws/foo/Cargo.toml","profile":{"test":true},"target":{"kind":["lib"],"src_path":"/ws/foo/src/lib.rs"}}"#;
        let stream = format!(
            "{artifact}\nRunning unittests src/lib.rs (bin)\nrunning 1 test\ntest a ... ok\ntest result: ok. 1 passed;\n"
        );
        let mut d = BuildDiagnostics::default();
        let mut t = TestCollector::new();
        drive(Cursor::new(stream), &mut d, Some(&mut t));
        assert_eq!(t.records()[0].target.as_str(), "src/lib.rs");
        assert_eq!(t.incomplete_targets().len(), 0);
    }

    #[test]
    fn empty_stream_yields_an_empty_report() {
        let mut d = BuildDiagnostics::default();
        let mut t = TestCollector::new();
        drive(Cursor::new(String::new()), &mut d, Some(&mut t));
        assert!(d.is_empty_input());
        assert!(t.records().is_empty());
        assert!(t.incomplete_targets().is_empty());
    }
}
