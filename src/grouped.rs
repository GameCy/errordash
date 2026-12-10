//! Grouped-by-file JSON for diagnostics — the `--format json` body and the
//! dash store body.
//!
//! The in-memory [`Diagnostic`] stays flat; this module only defines how a set
//! of diagnostics is serialized (and parsed back). Grouping removes the repeated
//! file path and span keys, and each diagnostic is written on one line so the
//! `diag`/`span` tuples stay readable while the outer object is pretty-printed.
//!
//! ```json
//! {
//!   "version": 2,
//!   "files": [
//!     {
//!       "file": "src/main.rs",
//!       "diagnostics": [
//!         {"diag": ["error", "E0308", "mismatched types"], "span": [3, 5, 3, 9], "rendered": "…"}
//!       ]
//!     }
//!   ],
//!   "unattributed": []
//! }
//! ```

use std::collections::HashMap;

use serde_json::Value;

use crate::model::{DedupedDiagnostic, Diagnostic, Span};

/// One diagnostic in the grouped form.
pub struct Entry {
    pub level: String,
    pub code: Option<String>,
    pub message: String,
    pub span: Option<Span>,
    pub locations: Vec<Span>,
    pub rendered: Option<String>,
}

impl Entry {
    fn from_diagnostic(d: &Diagnostic) -> Self {
        Entry {
            level: d.level.clone(),
            code: d.code.clone(),
            message: d.message.clone(),
            span: d.primary_span.clone(),
            locations: Vec::new(),
            rendered: d.rendered.clone(),
        }
    }

    fn from_deduped(dd: &DedupedDiagnostic) -> Self {
        Entry {
            level: dd.diagnostic.level.clone(),
            code: dd.diagnostic.code.clone(),
            message: dd.diagnostic.message.clone(),
            span: dd.diagnostic.primary_span.clone(),
            locations: dd.locations.clone(),
            rendered: dd.diagnostic.rendered.clone(),
        }
    }

    fn strip_ansi(&mut self) {
        if let Some(r) = &self.rendered {
            self.rendered = Some(strip_ansi_escapes::strip_str(r));
        }
    }
}

/// Diagnostics grouped under their primary file, plus the spanless ones.
pub struct Grouped {
    pub files: Vec<FileGroup>,
    pub unattributed: Vec<Entry>,
}

pub struct FileGroup {
    pub file: String,
    pub diagnostics: Vec<Entry>,
}

impl Grouped {
    /// Group a plain diagnostic pool (used by the store).
    pub fn from_diagnostics(diagnostics: &[Diagnostic], no_ansi: bool) -> Self {
        let entries = diagnostics.iter().map(Entry::from_diagnostic);
        Self::assemble(entries, no_ansi)
    }

    /// Group a (possibly deduped) display slice (used by `--format json`).
    pub fn from_deduped(diagnostics: &[DedupedDiagnostic], no_ansi: bool) -> Self {
        let entries = diagnostics.iter().map(Entry::from_deduped);
        Self::assemble(entries, no_ansi)
    }

    fn assemble(entries: impl Iterator<Item = Entry>, no_ansi: bool) -> Self {
        let mut files: Vec<FileGroup> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut unattributed: Vec<Entry> = Vec::new();

        for mut e in entries {
            if no_ansi {
                e.strip_ansi();
            }
            match &e.span {
                Some(s) => {
                    let file = s.file_name.clone();
                    match index.get(&file) {
                        Some(&i) => files[i].diagnostics.push(e),
                        None => {
                            index.insert(file.clone(), files.len());
                            files.push(FileGroup {
                                file,
                                diagnostics: vec![e],
                            });
                        }
                    }
                }
                None => unattributed.push(e),
            }
        }

        Grouped {
            files,
            unattributed,
        }
    }

    /// Pretty-print the grouped body with an optional header map prepended.
    pub fn to_pretty_json(&self, header: &[(&str, Value)]) -> String {
        let mut out = String::new();
        out.push_str("{\n");
        for (key, value) in header {
            out.push_str("  ");
            out.push_str(&encode(key));
            out.push_str(": ");
            out.push_str(&encode(value));
            out.push_str(",\n");
        }

        out.push_str("  \"files\": [");
        if self.files.is_empty() {
            out.push_str("],\n");
        } else {
            out.push('\n');
            for (i, group) in self.files.iter().enumerate() {
                out.push_str("    {\n      \"file\": ");
                out.push_str(&encode(&group.file));
                out.push_str(",\n      \"diagnostics\": [");
                if group.diagnostics.is_empty() {
                    out.push_str("]\n");
                } else {
                    out.push('\n');
                    for (j, entry) in group.diagnostics.iter().enumerate() {
                        out.push_str("        ");
                        out.push_str(&entry_inline(entry));
                        if j + 1 < group.diagnostics.len() {
                            out.push(',');
                        }
                        out.push('\n');
                    }
                    out.push_str("      ]\n");
                }
                out.push_str("    }");
                if i + 1 < self.files.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str("  ],\n");
        }

        out.push_str("  \"unattributed\": [");
        if self.unattributed.is_empty() {
            out.push_str("]\n");
        } else {
            out.push('\n');
            for (i, entry) in self.unattributed.iter().enumerate() {
                out.push_str("    ");
                out.push_str(&entry_inline(entry));
                if i + 1 < self.unattributed.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str("  ]\n");
        }

        out.push_str("}\n");
        out
    }
}

/// One diagnostic as a single-line JSON object, with readable inline tuples
/// (`"diag": ["error", "E0308", "…"], "span": [3, 5, 3, 9]`).
fn entry_inline(e: &Entry) -> String {
    let code = match &e.code {
        Some(c) => encode(c),
        None => "null".to_string(),
    };
    let diag = format!("[{}, {}, {}]", encode(&e.level), code, encode(&e.message));
    let span = match &e.span {
        Some(s) => span_inline(s),
        None => "null".to_string(),
    };

    let mut parts = vec![
        format!("\"diag\": {diag}"),
        format!("\"span\": {span}"),
    ];
    if e.locations.len() > 1 {
        let locs: Vec<String> = e.locations.iter().map(span_inline).collect();
        parts.push(format!("\"locations\": [{}]", locs.join(", ")));
    }
    parts.push(format!("\"rendered\": {}", encode(&e.rendered)));
    format!("{{{}}}", parts.join(", "))
}

fn span_inline(s: &Span) -> String {
    format!(
        "[{}, {}, {}, {}]",
        s.line_start, s.column_start, s.line_end, s.column_end
    )
}

fn encode<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}

/// Parse a grouped document back into a flat diagnostic pool (store load).
pub fn from_grouped_value(value: &Value) -> Option<Vec<Diagnostic>> {
    let mut out = Vec::new();

    let files = value.get("files")?.as_array()?;
    for group in files {
        let file = group.get("file")?.as_str()?.to_string();
        for entry in group.get("diagnostics")?.as_array()? {
            out.push(entry_to_diagnostic(Some(&file), entry)?);
        }
    }

    if let Some(unattributed) = value.get("unattributed").and_then(Value::as_array) {
        for entry in unattributed {
            out.push(entry_to_diagnostic(None, entry)?);
        }
    }

    Some(out)
}

fn entry_to_diagnostic(file: Option<&str>, value: &Value) -> Option<Diagnostic> {
    let diag = value.get("diag")?.as_array()?;
    if diag.len() != 3 {
        return None;
    }
    let level = diag[0].as_str()?.to_string();
    let code = match &diag[1] {
        Value::Null => None,
        other => Some(other.as_str()?.to_string()),
    };
    let message = diag[2].as_str()?.to_string();
    let rendered = match value.get("rendered") {
        None | Some(Value::Null) => None,
        Some(other) => Some(other.as_str()?.to_string()),
    };

    let primary_span = match value.get("span") {
        None | Some(Value::Null) => None,
        Some(span) => {
            let parts = span.as_array()?;
            if parts.len() != 4 {
                return None;
            }
            Some(Span {
                file_name: file?.to_string(),
                line_start: parts[0].as_u64()? as u32,
                column_start: parts[1].as_u64()? as u32,
                line_end: parts[2].as_u64()? as u32,
                column_end: parts[3].as_u64()? as u32,
            })
        }
    };

    Some(Diagnostic {
        level,
        message,
        code,
        primary_span,
        rendered,
    })
}