//! Data model for `errordash`.
//!
//! This module defines two layers:
//!
//! 1. **Raw** deserialization structs that mirror the subset of the compiler's
//!    JSON we care about (rustc diagnostics + the cargo envelope that wraps
//!    them). These use tolerant `serde` (unknown fields ignored, optional values
//!    liberally `Option`) as mandated by <https://doc.rust-lang.org/rustc/json.html>.
//! 2. A **normalized** [`Diagnostic`] (plus the shared [`Span`] location) that
//!    both envelope shapes collapse into, so all downstream code is
//!    producer-agnostic.
//!
//! `Span`, [`SourcePath`], and the [`Located`] / [`Searchable`] / [`FilterTarget`]
//! capability traits are the **common model**: diagnostics, test records,
//! filtering, grouping, and storage all use the same location/path concepts
//! instead of each re-deriving them.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;

// ---------------------------------------------------------------------------
// Common model: paths, locations, and capability traits
// ---------------------------------------------------------------------------

/// A source file path. Shared by diagnostic spans, test targets, group keys, and
/// path filters, so path handling lives in one place.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourcePath(String);

impl SourcePath {
    pub fn new(path: impl Into<String>) -> Self {
        SourcePath(path.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Glob (`* ? [`) or case-sensitive substring match (the `--file` rule).
    pub fn matches(&self, pattern: &str) -> bool {
        crate::filter::file_matches(pattern, &self.0)
    }

    /// Is this path inside `root` (normalized on both sides)?
    pub fn in_root(&self, root: &Path) -> bool {
        crate::filter::path_in_root(&self.0, root)
    }
}

impl std::fmt::Display for SourcePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for SourcePath {
    fn from(s: &str) -> Self {
        SourcePath(s.to_string())
    }
}

impl From<String> for SourcePath {
    fn from(s: String) -> Self {
        SourcePath(s)
    }
}

/// A source location: a file plus a start line/column (and an end for compiler
/// spans). Test failures only know the start, so `end == start` there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub file_name: SourcePath,
    pub line_start: u32,
    pub line_end: u32,
    pub column_start: u32,
    pub column_end: u32,
}

impl Span {
    /// A full span (file + start + end).
    pub fn new(
        file: impl Into<SourcePath>,
        line_start: u32,
        column_start: u32,
        line_end: u32,
        column_end: u32,
    ) -> Self {
        Span {
            file_name: file.into(),
            line_start,
            line_end,
            column_start,
            column_end,
        }
    }

    /// A point span (start only); the end mirrors the start.
    pub fn point(file: impl Into<SourcePath>, line: u32, column: u32) -> Self {
        Span::new(file, line, column, line, column)
    }

    /// `file:line:column`.
    pub fn label(&self) -> String {
        format!(
            "{}:{}:{}",
            self.file_name.as_str(),
            self.line_start,
            self.column_start
        )
    }
}

/// Anything with a source location (diagnostics, test records).
pub trait Located {
    fn location(&self) -> Option<&Span>;
}

/// Anything with text a `--match` / `--match-re` filter searches.
pub trait Searchable {
    fn search_text(&self) -> String;
}

/// Anything a [`FilterConfig`](crate::filter::FilterConfig) can select. Builds on
/// [`Located`] + [`Searchable`]; `code`/`level` default to `None` so tests (which
/// have neither) are exempt from the code and level selection rules.
pub trait FilterTarget: Located + Searchable {
    fn code(&self) -> Option<&str> {
        None
    }
    fn level(&self) -> Option<&str> {
        None
    }
    /// Build diagnostics are subject to code/level/workspace filters; test
    /// records are not (those filters have no meaning for a record).
    fn is_diagnostic(&self) -> bool {
        false
    }
}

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

    /// Serialize to the flat per-diagnostic JSON shape (convenience; not the wire
    /// schema).
    pub fn to_json(&self) -> serde_json::Value {
        let (file, line, column) = match &self.primary_span {
            Some(s) => (
                json!(s.file_name.as_str()),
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

impl Located for Diagnostic {
    fn location(&self) -> Option<&Span> {
        self.primary_span.as_ref()
    }
}

impl Searchable for Diagnostic {
    fn search_text(&self) -> String {
        let mut text = self.message.clone();
        if let Some(rendered) = &self.rendered {
            text.push('\n');
            text.push_str(rendered);
        }
        text
    }
}

impl FilterTarget for Diagnostic {
    fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }
    fn level(&self) -> Option<&str> {
        Some(&self.level)
    }
    fn is_diagnostic(&self) -> bool {
        true
    }
}

/// A diagnostic after deduplication: one representative diagnostic together with
/// all the distinct locations where the same error occurred.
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
        self.locations.iter().map(Span::label).collect()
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
        .map(|s| s.file_name.as_str().to_string())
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

// ---------------------------------------------------------------------------
// Raw (deserialized) model
// ---------------------------------------------------------------------------

/// The cargo envelope: `{ "reason": "...", "message": { <rustc diagnostic> } }`.
#[derive(Debug, Clone, Deserialize)]
pub struct CargoEnvelope {
    pub reason: String,
    #[serde(default)]
    pub manifest_path: Option<String>,
    #[serde(default)]
    pub message: Option<RawDiagnostic>,
}

/// A raw rustc diagnostic, as it appears either at the top level
/// (`"$message_type": "diagnostic"`) or nested under a cargo `message`.
#[derive(Debug, Clone, Deserialize)]
pub struct RawDiagnostic {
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
            .map(|s| Span::new(s.file_name, s.line_start, s.column_start, s.line_end, s.column_end));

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
            primary_span: Some(Span::point(file, line, 1)),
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
            d("error", Some("E0308"), "b.rs", 1, "boom"),
        ];
        assert_eq!(dedup(input).len(), 3);
    }
}