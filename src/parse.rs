//! Line-by-line parsing of the compiler's NDJSON stream.
//!
//! The compiler emits **one JSON object per line** (NDJSON). We classify each
//! line into one of three buckets so the collector can both gather diagnostics
//! and detect the "you forgot `--message-format=json`" cases:
//!
//! - [`LineClass::Diagnostic`] — a real diagnostic (from either envelope shape).
//! - [`LineClass::KnownNonDiagnostic`] — a recognized envelope that is not a
//!   diagnostic (`compiler-artifact`, `build-finished`, `artifact`, ...).
//! - [`LineClass::Unrecognized`] — blank, non-JSON, or JSON without a known tag.

use serde_json::Value;

use crate::model::{CargoEnvelope, Diagnostic, RawDiagnostic};

/// The classification of a single input line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineClass {
    /// A diagnostic we successfully parsed and normalized.
    Diagnostic(Diagnostic),
    /// A recognized compiler/cargo envelope that carries no diagnostic.
    KnownNonDiagnostic,
    /// Blank, non-JSON, or JSON we don't recognize.
    Unrecognized,
}

/// Classify a single NDJSON line.
///
/// This never fails: anything we cannot make sense of becomes
/// [`LineClass::Unrecognized`].
pub fn classify_line(line: &str) -> LineClass {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return LineClass::Unrecognized;
    }

    let value: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => return LineClass::Unrecognized,
    };

    let obj = match value.as_object() {
        Some(o) => o,
        None => return LineClass::Unrecognized,
    };

    // cargo envelope: distinguished by a top-level "reason" string.
    if let Some(reason) = obj.get("reason").and_then(Value::as_str) {
        if reason == "compiler-message" {
            match serde_json::from_value::<CargoEnvelope>(value) {
                Ok(env) => {
                    // Retain `manifest_path` so we can anchor the member crate's
                    // relative `file_name` to that crate's directory (T001-E).
                    let manifest_path = env.manifest_path;
                    match env.message {
                        Some(raw) => {
                            let mut d = raw.normalize();
                            // Resolve a cargo diagnostic's `file_name` against the
                            // directory of its own `manifest_path`. An already-absolute
                            // `file_name` is returned unchanged by `Path::join`; a
                            // relative one is anchored to the member crate directory
                            // (e.g. `src/lib.rs` -> `<root>/crates/foo/src/lib.rs`).
                            if let (Some(mp), Some(span)) =
                                (manifest_path.as_deref(), d.primary_span.as_mut())
                            {
                                let base = std::path::Path::new(mp)
                                    .parent()
                                    .unwrap_or_else(|| std::path::Path::new(mp));
                                let resolved = base.join(span.file_name.as_str());
                                span.file_name =
                                    crate::model::SourcePath::new(resolved.to_string_lossy().to_string());
                            }
                            return LineClass::Diagnostic(d);
                        }
                        None => return LineClass::KnownNonDiagnostic,
                    }
                }
                Err(_) => return LineClass::Unrecognized,
            }
        }
        // compiler-artifact, build-script-executed, build-finished, ...
        return LineClass::KnownNonDiagnostic;
    }

    // raw rustc: distinguished by a top-level "$message_type" string.
    if let Some(mt) = obj.get("$message_type").and_then(Value::as_str) {
        if mt == "diagnostic" {
            match serde_json::from_value::<RawDiagnostic>(value) {
                Ok(raw) => return LineClass::Diagnostic(raw.normalize()),
                Err(_) => return LineClass::Unrecognized,
            }
        }
        // artifact, future_incompat, section_timing, ...
        return LineClass::KnownNonDiagnostic;
    }

    LineClass::Unrecognized
}

/// Parse a single NDJSON line into a normalized [`Diagnostic`], or `None` if the
/// line is not a diagnostic.
///
/// This is the convenience entry point from the ticket's public API sketch;
/// [`classify_line`] retains the extra information the collector needs.
pub fn parse_line(line: &str) -> Option<Diagnostic> {
    match classify_line(line) {
        LineClass::Diagnostic(d) => Some(d),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A cargo `compiler-message` wrapping an error diagnostic.
    const CARGO_ERROR: &str = r#"{"reason":"compiler-message","package_id":"foo 0.1.0","target":{"name":"foo"},"message":{"$message_type":"diagnostic","message":"mismatched types","code":{"code":"E0308","explanation":null},"level":"error","spans":[{"file_name":"src/lib.rs","byte_start":10,"byte_end":11,"line_start":2,"line_end":2,"column_start":5,"column_end":6,"is_primary":true}],"children":[],"rendered":"error[E0308]: mismatched types\n"}}"#;

    // A raw rustc diagnostic (top-level $message_type) at warning level.
    const RUSTC_WARNING: &str = r#"{"$message_type":"diagnostic","message":"unused variable: `x`","code":{"code":"unused_variables","explanation":null},"level":"warning","spans":[{"file_name":"lib.rs","byte_start":21,"byte_end":22,"line_start":2,"line_end":2,"column_start":9,"column_end":10,"is_primary":true}],"children":[],"rendered":"warning: unused variable: `x`\n"}"#;

    #[test]
    fn parses_cargo_compiler_message_error() {
        let d = parse_line(CARGO_ERROR).expect("should parse a diagnostic");
        assert!(d.is_error());
        assert_eq!(d.level, "error");
        assert_eq!(d.message, "mismatched types");
        assert_eq!(d.code.as_deref(), Some("E0308"));
        let span = d.primary_span.expect("primary span");
        assert_eq!(span.file_name.as_str(), "src/lib.rs");
        assert_eq!(span.line_start, 2);
        assert_eq!(span.column_start, 5);
        assert!(d.rendered.is_some());
    }

    #[test]
    fn raw_rustc_relative_file_unchanged() {
        let d = parse_line(RUSTC_WARNING).expect("should parse a diagnostic");
        assert!(d.is_warning());
        assert_eq!(d.level, "warning");
        assert_eq!(d.code.as_deref(), Some("unused_variables"));
        assert_eq!(d.primary_span.unwrap().file_name.as_str(), "lib.rs");
    }

    // A cargo `compiler-message` from a workspace member crate, carrying a
    // *relative* `file_name` and the member's `manifest_path` (T001-E).
    const CARGO_MULTI_RELATIVE: &str = r#"{"reason":"compiler-message","package_id":"foo 0.1.0","manifest_path":"/ws/crates/foo/Cargo.toml","target":{"name":"foo"},"message":{"$message_type":"diagnostic","message":"mismatched types","code":{"code":"E0308","explanation":null},"level":"error","spans":[{"file_name":"src/lib.rs","byte_start":10,"byte_end":11,"line_start":2,"line_end":2,"column_start":5,"column_end":6,"is_primary":true}],"children":[],"rendered":"error[E0308]: mismatched\n"}}"#;

    // Same envelope but with an already-absolute `file_name` (idempotence).
    const CARGO_MULTI_ABSOLUTE: &str = r#"{"reason":"compiler-message","package_id":"foo 0.1.0","manifest_path":"/ws/crates/foo/Cargo.toml","target":{"name":"foo"},"message":{"$message_type":"diagnostic","message":"mismatched types","code":{"code":"E0308","explanation":null},"level":"error","spans":[{"file_name":"/abs/src/lib.rs","byte_start":10,"byte_end":11,"line_start":2,"line_end":2,"column_start":5,"column_end":6,"is_primary":true}],"children":[],"rendered":"error[E0308]: mismatched\n"}}"#;

    #[test]
    fn cargo_message_resolves_relative_file_via_manifest_path() {
        let d = parse_line(CARGO_MULTI_RELATIVE).expect("should parse a diagnostic");
        assert_eq!(
            d.primary_span.unwrap().file_name.as_str(),
            "/ws/crates/foo/src/lib.rs"
        );
    }

    #[test]
    fn cargo_message_keeps_absolute_file() {
        let d = parse_line(CARGO_MULTI_ABSOLUTE).expect("should parse a diagnostic");
        // Path::join leaves an already-absolute file_name unchanged.
        assert_eq!(d.primary_span.unwrap().file_name.as_str(), "/abs/src/lib.rs");
    }

    #[test]
    fn raw_rustc_relative_file_not_manifest_resolved() {
        // No `manifest_path` on raw rustc input -> relative path is untouched
        // (BUG-1 root-anchoring behavior preserved downstream in filter.rs).
        let d = parse_line(RUSTC_WARNING).expect("should parse a diagnostic");
        assert_eq!(d.primary_span.unwrap().file_name.as_str(), "lib.rs");
    }

    #[test]
    fn skips_non_diagnostic_cargo_envelope() {
        let line = r#"{"reason":"compiler-artifact","package_id":"foo 0.1.0"}"#;
        assert_eq!(classify_line(line), LineClass::KnownNonDiagnostic);
        assert!(parse_line(line).is_none());
    }

    #[test]
    fn skips_build_finished() {
        let line = r#"{"reason":"build-finished","success":true}"#;
        assert_eq!(classify_line(line), LineClass::KnownNonDiagnostic);
    }

    #[test]
    fn skips_non_diagnostic_rustc_message() {
        let line = r#"{"$message_type":"artifact","artifact":"libfoo.rlib","emit":"link"}"#;
        assert_eq!(classify_line(line), LineClass::KnownNonDiagnostic);
    }

    #[test]
    fn unrecognized_lines() {
        assert_eq!(classify_line(""), LineClass::Unrecognized);
        assert_eq!(classify_line("   "), LineClass::Unrecognized);
        assert_eq!(classify_line("Compiling foo v0.1.0"), LineClass::Unrecognized);
        assert_eq!(classify_line("{not json"), LineClass::Unrecognized);
        assert_eq!(classify_line("[1,2,3]"), LineClass::Unrecognized);
        assert_eq!(
            classify_line(r#"{"something":"else"}"#),
            LineClass::Unrecognized
        );
    }

    #[test]
    fn primary_span_none_when_absent() {
        let line = r#"{"$message_type":"diagnostic","message":"global","level":"error","spans":[],"children":[],"rendered":null}"#;
        let d = parse_line(line).unwrap();
        assert!(d.primary_span.is_none());
        assert!(d.code.is_none());
    }

    #[test]
    fn tolerates_unknown_and_new_level() {
        // Unknown top-level fields + a novel level value must not break parsing.
        let line = r#"{"$message_type":"diagnostic","brand_new_field":123,"message":"ice","level":"error: internal compiler error","spans":[],"children":[],"rendered":null}"#;
        let d = parse_line(line).unwrap();
        assert_eq!(d.level, "error: internal compiler error");
        assert!(d.is_error());
    }
}
