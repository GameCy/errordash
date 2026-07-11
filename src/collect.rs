//! Collection: drive a stream of NDJSON lines and gather the diagnostics.

use std::io::BufRead;

use crate::model::Diagnostic;
use crate::parse::{LineClass, classify_line};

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
}

/// Drive an entire stream (e.g. stdin) and collect errors + warnings.
///
/// Blank / unparseable / non-diagnostic lines are skipped and counted; a bad
/// line never aborts the run. Errors reading the underlying stream are also
/// treated as end-of-stream (best-effort ingestion).
pub fn collect_from_reader<R: BufRead>(reader: R) -> BuildDiagnostics {
    let mut out = BuildDiagnostics::default();

    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };

        // A truly empty line carries no signal; don't count it toward totals.
        if line.trim().is_empty() {
            continue;
        }
        out.total_lines += 1;

        match classify_line(&line) {
            LineClass::Diagnostic(d) => {
                out.recognized_lines += 1;
                if d.is_error() {
                    out.errors.push(d);
                } else if d.is_warning() {
                    out.warnings.push(d);
                } else {
                    // A recognized diagnostic we don't keep (e.g. a top-level
                    // note); not an error, but also not "skipped noise".
                }
            }
            LineClass::KnownNonDiagnostic => {
                out.recognized_lines += 1;
                out.skipped_lines += 1;
            }
            LineClass::Unrecognized => {
                out.skipped_lines += 1;
            }
        }
    }

    out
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
