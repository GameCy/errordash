//! Collection: drive a stream of NDJSON lines and gather the diagnostics.

use std::io::BufRead;

use crate::model::Diagnostic;
use crate::testcollector::{TestCollector, TestReport};

/// The collected result of one build stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildDiagnostics {
    /// Error-level diagnostics (including internal compiler errors).
    pub errors: Vec<Diagnostic>,
    /// Warning-level diagnostics.
    pub warnings: Vec<Diagnostic>,
    /// Non-diagnostic / unparseable / unrecognized lines.
    pub skipped_lines: usize,
    /// Total non-empty-ish lines read from the stream.
    pub total_lines: usize,
    /// Lines that were a recognized compiler/cargo envelope (diagnostic or not).
    /// Used to detect the "forgot `--message-format=json`" case.
    pub recognized_lines: usize,
}

impl BuildDiagnostics {
    pub fn error_count(&self) -> usize {
        self.errors.len()
    }

    pub fn warning_count(&self) -> usize {
        self.warnings.len()
    }

    /// True when input arrived but not a single recognized envelope was found —
    /// a strong signal the JSON message format flag was omitted.
    pub fn looks_like_non_json_input(&self) -> bool {
        self.total_lines > 0 && self.recognized_lines == 0
    }

    /// True when the stream yielded no lines at all (empty pipe).
    pub fn is_empty_input(&self) -> bool {
        self.total_lines == 0
    }

    /// Totals for a report header (errors/warnings + skipped), without retaining
    /// the diagnostics.
    pub fn totals(&self) -> DiagnosticTotals {
        DiagnosticTotals {
            errors: self.errors.len(),
            warnings: self.warnings.len(),
            skipped_lines: self.skipped_lines,
        }
    }

    /// Absorb a diagnostic: count it recognized; bucket error/warning by level.
    pub(crate) fn note_diagnostic(&mut self, d: Diagnostic) {
        self.recognized_lines += 1;
        if d.is_error() {
            self.errors.push(d);
        } else if d.is_warning() {
            self.warnings.push(d);
        }
        // A recognized diagnostic we don't keep (e.g. a top-level note) is
        // neither an error nor "skipped noise".
    }

    /// Absorb a recognized compiler/cargo envelope that carries no diagnostic.
    pub(crate) fn note_known_non_diagnostic(&mut self) {
        self.recognized_lines += 1;
        self.skipped_lines += 1;
    }

    /// Absorb a line nobody recognized (blank-adjacent text, unknown JSON, ...).
    pub(crate) fn note_skipped(&mut self) {
        self.skipped_lines += 1;
    }
}

/// Diagnostics counts for a report header, computed without retaining the
/// diagnostics (shared by the status line and any header).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiagnosticTotals {
    pub errors: usize,
    pub warnings: usize,
    pub skipped_lines: usize,
}

impl DiagnosticTotals {
    /// Count an already-collected pool (e.g. a loaded dash).
    pub fn from_pool(pool: &[Diagnostic]) -> Self {
        let mut t = DiagnosticTotals::default();
        for d in pool {
            if d.is_error() {
                t.errors += 1;
            } else if d.is_warning() {
                t.warnings += 1;
            }
        }
        t
    }
}

/// Drive an entire stream (e.g. stdin) and collect errors + warnings.
///
/// This is the diagnostics-only mode of the shared [`crate::stream::drive`]
/// router: the test bucket is absent, so every non-diagnostic line is skipped
/// exactly as before. Blank / unparseable / non-diagnostic lines are skipped and
/// counted; a bad line never aborts the run.
pub fn collect_from_reader<R: BufRead>(reader: R) -> BuildDiagnostics {
    let mut out = BuildDiagnostics::default();
    crate::stream::drive(reader, &mut out, None);
    out
}

/// One pass over a stream: the shared result of collecting diagnostics and test
/// records together.
pub struct RunReport {
    pub diagnostics: BuildDiagnostics,
    pub tests: TestReport,
}

/// Drive a stream once, collecting build diagnostics **and** test-harness
/// records. This is the capture-mode entry: it always parses test text, while
/// the diagnostic result is identical to the diagnostics-only path (test lines
/// are consumed, not skipped).
pub fn collect_run_from_reader<R: BufRead>(reader: R) -> RunReport {
    let mut diagnostics = BuildDiagnostics::default();
    let mut tests = TestCollector::new();
    crate::stream::drive(reader, &mut diagnostics, Some(&mut tests));
    let tests = TestReport::from_records(
        tests.records().to_vec(),
        tests.incomplete_targets().to_vec(),
    );
    RunReport { diagnostics, tests }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const CARGO_ERROR: &str = r#"{"reason":"compiler-message","message":{"$message_type":"diagnostic","message":"mismatched types","code":{"code":"E0308"},"level":"error","spans":[{"file_name":"src/lib.rs","line_start":2,"line_end":2,"column_start":5,"column_end":6,"is_primary":true}],"children":[],"rendered":"error[E0308]: mismatched types\n"}}"#;
    const CARGO_WARNING: &str = r#"{"reason":"compiler-message","message":{"$message_type":"diagnostic","message":"unused","code":{"code":"dead_code"},"level":"warning","spans":[],"children":[],"rendered":"warning: unused\n"}}"#;
    const ARTIFACT: &str = r#"{"reason":"compiler-artifact","package_id":"foo 0.1.0"}"#;
    const FINISHED: &str = r#"{"reason":"build-finished","success":false}"#;

    #[test]
    fn collects_mixed_stream() {
        let stream = format!(
            "{ARTIFACT}\n{CARGO_ERROR}\n{CARGO_WARNING}\nCompiling foo v0.1.0\n{FINISHED}\n\n"
        );
        let got = collect_from_reader(Cursor::new(stream));

        assert_eq!(got.error_count(), 1);
        assert_eq!(got.warning_count(), 1);
        // artifact + finished (known non-diagnostic) + "Compiling" (unrecognized)
        assert_eq!(got.skipped_lines, 3);
        // 5 non-empty lines (trailing blank ignored)
        assert_eq!(got.total_lines, 5);
        assert!(!got.looks_like_non_json_input());
        assert!(!got.is_empty_input());
    }

    #[test]
    fn empty_input() {
        let got = collect_from_reader(Cursor::new(String::new()));
        assert!(got.is_empty_input());
        assert!(!got.looks_like_non_json_input());
        assert_eq!(got.error_count(), 0);
    }

    #[test]
    fn all_non_json_input() {
        let stream = "Compiling foo v0.1.0\n   Finished dev profile\nerror: aborting\n";
        let got = collect_from_reader(Cursor::new(stream));
        assert!(got.looks_like_non_json_input());
        assert_eq!(got.recognized_lines, 0);
        assert_eq!(got.skipped_lines, 3);
        assert_eq!(got.error_count(), 0);
    }
}
