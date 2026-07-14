//! Data model for `errordash`.
//!
//! This module defines two layers:
//!
//! 1. **Raw** deserialization structs that mirror the subset of the compiler's
//!    JSON we care about (rustc diagnostics + the cargo envelope that wraps
//!    them). These use tolerant `serde` (unknown fields ignored, optional values
//!    liberally `Option`) as mandated by <https://doc.rust-lang.org/rustc/json.html>.
//! 2. A **normalized** [`Diagnostic`] (plus [`Span`]) that both envelope shapes
//!    collapse into, so all downstream code is producer-agnostic.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

// ---------------------------------------------------------------------------
// Normalized (public) model
// ---------------------------------------------------------------------------

/// A single normalized compiler diagnostic ("rendered + basics").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Severity as reported by the compiler, kept as a raw string because the
    /// docs warn new level values may appear (`"error"`, `"warning"`,
    /// `"error: internal compiler error"`, ...).
    pub level: String,
    /// The primary human-readable message.
    pub message: String,
    /// The diagnostic code, e.g. `"E0308"`, when present.
    pub code: Option<String>,
    /// The first `is_primary` span, when the diagnostic has one.
    pub primary_span: Option<Span>,
    /// The full human-formatted block the compiler already produced.
    pub rendered: Option<String>,
}

impl Diagnostic {
    /// Is this an error-level diagnostic (including internal compiler errors)?
    pub fn is_error(&self) -> bool {
        self.level == "error" || self.level == "error: internal compiler error"
    }

    /// Is this a warning-level diagnostic?
    pub fn is_warning(&self) -> bool {
        self.level == "warning"
    }

    /// Serialize to the stable normalized JSON shape used by `--format json`.
    pub fn to_json(&self) -> serde_json::Value {
        let (file, line, column) = match &self.primary_span {
            Some(s) => (
                json!(s.file_name),
                json!(s.line_start),
                json!(s.column_start),
            ),
            None => (json!(null), json!(null), json!(null)),
        };
        json!({
            "level": self.level,
            "message": self.message,
            "code": self.code,
            "file": file,
            "line": line,
            "column": column,
            "rendered": self.rendered,
        })
    }
}

/// A diagnostic after deduplication: one representative diagnostic together with
/// all the distinct locations where the same error occurred.
///
/// Dedup collapses a repeating error (e.g. cargo emits it once per target) into
/// a single entry while preserving every occurrence via [`locations`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DedupedDiagnostic {
    /// The representative diagnostic (first occurrence).
    pub diagnostic: Diagnostic,
    /// Every distinct location where this error appeared.
    pub locations: Vec<Span>,
}

impl DedupedDiagnostic {
    /// Render all locations as `file:line:col` strings.
    pub fn location_labels(&self) -> Vec<String> {
        self.locations
            .iter()
            .map(|s| {
                format!(
                    "{}:{}:{}",
                    s.file_name, s.line_start, s.column_start
                )
            })
            .collect()
    }
}

/// Key used to decide whether two diagnostics are "the same" error.
///
/// Based on `(code, message, level, primary file)` — the file anchors the
/// message so two errors with identical text in different files stay distinct.
fn dedup_key(d: &Diagnostic) -> (String, String, String, String) {
    let file = d
        .primary_span
        .as_ref()
        .map(|s| s.file_name.clone())
        .unwrap_or_default();
    (
        d.code.clone().unwrap_or_default(),
        d.message.clone(),
        d.level.clone(),
        file,
    )
}

/// Collapse a list of diagnostics so repeating errors appear once, with all
/// their distinct locations aggregated into [`DedupedDiagnostic::locations`].
pub fn dedup(diagnostics: Vec<Diagnostic>) -> Vec<DedupedDiagnostic> {
    let mut groups: HashMap<(String, String, String, String), DedupedDiagnostic> =
        HashMap::new();

    for d in diagnostics {
        let key = dedup_key(&d);
        let loc = d.primary_span.clone();
        match groups.get_mut(&key) {
            Some(existing) => {
                if let Some(span) = loc {
                    if !existing.locations.contains(&span) {
                        existing.locations.push(span);
                    }
                }
            }
            None => {
                let locations = loc.into_iter().collect();
                groups.insert(
                    key,
                    DedupedDiagnostic {
                        diagnostic: d,
                        locations,
                    },
                );
            }
        }
    }

    groups.into_values().collect()
}

/// The focal source location of a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub file_name: String,
    pub line_start: u32,
    pub line_end: u32,
    pub column_start: u32,
    pub column_end: u32,
}

// ---------------------------------------------------------------------------
// Raw (deserialized) model
// ---------------------------------------------------------------------------

/// The cargo envelope: `{ "reason": "...", "message": { <rustc diagnostic> } }`.
///
/// `reason` and the nested `message` are modeled; `manifest_path` is retained
/// (T001-E) so a member crate's relative `file_name` can be anchored to that
/// crate's directory at parse time. Everything else (`package_id`, `target`,
/// ...) is ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct CargoEnvelope {
    pub reason: String,
    /// The building member crate's `Cargo.toml` path (absolute in practice).
    /// Retained by T001-E to resolve relative `file_name`s; `None` for
    /// non-`compiler-message` envelopes.
    #[serde(default)]
    pub manifest_path: Option<String>,
    /// Present on `reason == "compiler-message"` lines; absent otherwise.
    #[serde(default)]
    pub message: Option<RawDiagnostic>,
}

/// A raw rustc diagnostic, as it appears either at the top level
/// (`"$message_type": "diagnostic"`) or nested under a cargo `message`.
#[derive(Debug, Clone, Deserialize)]
pub struct RawDiagnostic {
    /// Present on raw rustc output (`"diagnostic"`); absent inside the cargo
    /// wrapper. Used only for top-level detection.
    #[serde(rename = "$message_type", default)]
    pub message_type: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub code: Option<RawCode>,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub spans: Vec<RawSpan>,
    #[serde(default)]
    pub rendered: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawCode {
    #[serde(default)]
    pub code: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawSpan {
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub line_start: u32,
    #[serde(default)]
    pub line_end: u32,
    #[serde(default)]
    pub column_start: u32,
    #[serde(default)]
    pub column_end: u32,
    #[serde(default)]
    pub is_primary: bool,
}

impl RawDiagnostic {
    /// Collapse a raw rustc diagnostic into the normalized [`Diagnostic`].
    pub fn normalize(self) -> Diagnostic {
        let primary_span = self
            .spans
            .into_iter()
            .find(|s| s.is_primary)
            .map(|s| Span {
                file_name: s.file_name,
                line_start: s.line_start,
                line_end: s.line_end,
                column_start: s.column_start,
                column_end: s.column_end,
            });

        let code = self
            .code
            .map(|c| c.code)
            .filter(|c| !c.is_empty());

        Diagnostic {
            level: self.level,
            message: self.message,
            code,
            primary_span,
            rendered: self.rendered,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(level: &str, code: Option<&str>, file: &str, line: u32, msg: &str) -> Diagnostic {
        Diagnostic {
            level: level.into(),
            message: msg.into(),
            code: code.map(|c| c.into()),
            primary_span: Some(Span {
                file_name: file.into(),
                line_start: line,
                line_end: line,
                column_start: 1,
                column_end: 2,
            }),
            rendered: None,
        }
    }

    #[test]
    fn is_error_and_is_warning() {
        let e = d("error", None, "a.rs", 1, "x");
        assert!(e.is_error());
        assert!(!e.is_warning());

        let w = d("warning", None, "a.rs", 1, "x");
        assert!(w.is_warning());
        assert!(!w.is_error());

        let ice = d("error: internal compiler error", None, "a.rs", 1, "x");
        assert!(ice.is_error());
    }

    #[test]
    fn to_json_shape() {
        let diag = d("error", Some("E0308"), "a.rs", 2, "m");
        let v = diag.to_json();
        assert_eq!(v["level"], "error");
        assert_eq!(v["code"], "E0308");
        assert_eq!(v["file"], "a.rs");
        assert_eq!(v["line"], 2);
        assert_eq!(v["column"], 1);
    }

    #[test]
    fn dedup_merges_locations() {
        // Same code+message+file+level, different lines => one error, locations
        // merged. An exact duplicate line is not double-counted.
        let input = vec![
            d("error", Some("E0308"), "src/agg.rs", 10, "boom"),
            d("error", Some("E0308"), "src/agg.rs", 20, "boom"),
            d("error", Some("E0308"), "src/agg.rs", 20, "boom"),
        ];
        let got = dedup(input);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].locations.len(), 2);
        assert!(got[0].location_labels().iter().any(|l| l == "src/agg.rs:20:1"));
    }

    #[test]
    fn dedup_keeps_distinct_errors_separate() {
        let input = vec![
            d("error", Some("E0308"), "a.rs", 1, "boom"),
            d("error", Some("E0277"), "a.rs", 1, "boom"),
            d("error", Some("E0308"), "b.rs", 1, "boom"), // different file
        ];
        assert_eq!(dedup(input).len(), 3);
    }
}
