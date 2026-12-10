//! Persistent "dash" store: capture normalized diagnostics to disk and reload
//! them later for re-filtering by ID.
//!
//! A *dash* is a JSON file under the store directory (default
//! `<workspace-root>/target/.errordash/`) named `store-NNN.json`, identified by
//! a sequential, zero-padded `D-NNN` id. The file holds the full, unfiltered
//! pool of diagnostics so a later query (`errordash --dash-id D-NNN …`) can apply
//! any filter/format the live stream would support.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::model::Diagnostic;

/// The on-disk representation of a captured dash.
#[derive(Debug, Clone)]
pub struct DashStore {
    /// Schema version (currently `2`; version `1` dashes still load).
    pub version: u32,
    /// The dash id, e.g. `"D-017"`.
    pub id: String,
    /// Creation time as a Unix timestamp (seconds). Human-readable ISO is not
    /// required for round-trip correctness; kept dependency-free.
    pub created_at: String,
    /// Workspace root captured at store time (for faithful `--workspace-only`
    /// re-filtering in query mode). `None` if it could not be detected.
    pub root: Option<String>,
    /// Where the diagnostics came from; always `"stdin"` for now.
    pub source: String,
    /// Convenience counts (derived at store time).
    pub stats: DashStats,
    /// The full, unfiltered diagnostics pool.
    pub diagnostics: Vec<Diagnostic>,
}

/// Per-dash diagnostic counts.
#[derive(Debug, Clone)]
pub struct DashStats {
    pub errors: usize,
    pub warnings: usize,
    pub total: usize,
}

impl DashStore {
    /// Build a `DashStore` from the full pool and the (optional) capture root.
    pub fn new(id: String, diagnostics: &[Diagnostic], root: Option<&Path>) -> Self {
        let errors = diagnostics.iter().filter(|d| d.is_error()).count();
        let warnings = diagnostics.iter().filter(|d| d.is_warning()).count();
        DashStore {
            version: 2,
            id,
            created_at: now_unix().to_string(),
            root: root.map(|p| p.to_string_lossy().to_string()),
            source: "stdin".to_string(),
            stats: DashStats {
                errors,
                warnings,
                total: diagnostics.len(),
            },
            diagnostics: diagnostics.to_vec(),
        }
    }

    /// Serialize the dash: a header followed by the grouped-by-file diagnostic
    /// body (the same shape as `--format json`).
    pub fn to_pretty_json(&self) -> String {
        let grouped = crate::grouped::Grouped::from_diagnostics(&self.diagnostics, false);
        let root = match &self.root {
            Some(r) => json!(r),
            None => Value::Null,
        };
        let stats = json!({
            "errors": self.stats.errors,
            "warnings": self.stats.warnings,
            "total": self.stats.total,
        });
        grouped.to_pretty_json(&[
            ("version", json!(self.version)),
            ("id", json!(self.id)),
            ("created_at", json!(self.created_at)),
            ("root", root),
            ("source", json!(self.source)),
            ("stats", stats),
        ])
    }

    /// Parse a dash from disk. Version `1` (flat `diagnostics` array) and
    /// version `2` (grouped `files`/`unattributed`) are both accepted.
    pub fn from_json_str(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let version = value.get("version").and_then(Value::as_u64).unwrap_or(1) as u32;

        let diagnostics = if version >= 2 {
            crate::grouped::from_grouped_value(&value)?
        } else {
            serde_json::from_value::<Vec<Diagnostic>>(value.get("diagnostics")?.clone()).ok()?
        };

        let stats = match value.get("stats") {
            Some(s) => DashStats {
                errors: s.get("errors").and_then(Value::as_u64).unwrap_or(0) as usize,
                warnings: s.get("warnings").and_then(Value::as_u64).unwrap_or(0) as usize,
                total: s
                    .get("total")
                    .and_then(Value::as_u64)
                    .unwrap_or(diagnostics.len() as u64) as usize,
            },
            None => DashStats {
                errors: diagnostics.iter().filter(|d| d.is_error()).count(),
                warnings: diagnostics.iter().filter(|d| d.is_warning()).count(),
                total: diagnostics.len(),
            },
        };

        Some(DashStore {
            version,
            id: value.get("id")?.as_str()?.to_string(),
            created_at: value.get("created_at")?.as_str()?.to_string(),
            root: value
                .get("root")
                .and_then(Value::as_str)
                .map(|s| s.to_string()),
            source: value
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("stdin")
                .to_string(),
            stats,
            diagnostics,
        })
    }
}

/// Resolve the workspace root (reused by both store location and
/// `--workspace-only`). Override wins; then `CARGO_MANIFEST_DIR`; then
/// `cargo locate-project --workspace`; else `None`.
pub fn resolve_workspace_root(override_root: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(r) = override_root {
        return Some(r);
    }
    if let Ok(dir) = std::env::var("CARGO_MANIFEST_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    if let Ok(out) = std::process::Command::new("cargo")
        .args(["locate-project", "--workspace", "--message-format", "plain"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if let Some(parent) = Path::new(&p).parent() {
                return Some(parent.to_path_buf());
            }
        }
    }
    None
}

/// The default store directory: `<workspace-root>/target/.errordash`,
/// falling back to `./target/.errordash` (relative to cwd) when no root is
/// detectable.
pub fn store_dir_default() -> PathBuf {
    let base = resolve_workspace_root(None)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("target").join(".errordash")
}

/// Map a dash id to its on-disk filename, e.g. `D-017`/`017`/`17` →
/// `store-017.json`. Beyond 999 the number is left unpadded (`store-1000.json`).
pub fn id_to_filename(id: &str) -> PathBuf {
    let digits: String = id.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        // No digits: sanitize and still produce a usable, unique-ish name.
        let safe: String = id.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
        return PathBuf::from(format!("store-{safe}.json"));
    }
    let n: u32 = digits.parse().unwrap_or(0);
    let padded = if n > 999 { n.to_string() } else { format!("{n:03}") };
    PathBuf::from(format!("store-{padded}.json"))
}

/// The next dash id given the current store dir: `max(existing suffix) + 1`,
/// zero-padded to 3 (or 4 beyond 999). `D-001` when the dir is empty/absent.
pub fn next_id(store_dir: &Path) -> String {
    let mut max: u32 = 0;
    if let Ok(entries) = std::fs::read_dir(store_dir) {
        for entry in entries.flatten() {
            if let Some(n) = parse_store_number(&entry.file_name().to_string_lossy()) {
                if n > max {
                    max = n;
                }
            }
        }
    }
    let n = max + 1;
    if n > 999 {
        format!("D-{n}")
    } else {
        format!("D-{n:03}")
    }
}

/// Persist `diagnostics` as a new dash under `store_dir`.
///
/// Creates the directory if needed. Returns `Some(dash_id)` on success, or
/// `None` if the directory could not be created or the write failed (so callers
/// can degrade gracefully without aborting the run).
pub fn save(store_dir: &Path, diagnostics: &[Diagnostic], root: Option<&Path>) -> Option<String> {
    if std::fs::create_dir_all(store_dir).is_err() {
        return None;
    }
    let id = next_id(store_dir);
    let store = DashStore::new(id.clone(), diagnostics, root);
    let path = store_dir.join(id_to_filename(&id));
    let serialized = store.to_pretty_json();
    if std::fs::write(&path, serialized).is_ok() {
        Some(id)
    } else {
        None
    }
}

/// Persist `diagnostics` as a dash with a **caller-chosen** id under
/// `store_dir`.
///
/// Unlike [`save`], the id is supplied by the caller (e.g. a session name like
/// `"sess-7"` or a package name like `"crates/foo"`) rather than auto-sequenced.
/// The on-disk file is `store-<id>.json` — see [`id_to_filename`], which
/// sanitizes/clamps the id exactly the way [`load`] resolves it back, so a
/// round-trip works for any caller id. Returns `Some(())` on success, or `None`
/// if the directory cannot be created or the write fails.
pub fn save_as(
    store_dir: &Path,
    id: &str,
    diagnostics: &[Diagnostic],
    root: Option<&Path>,
) -> Option<()> {
    if std::fs::create_dir_all(store_dir).is_err() {
        return None;
    }
    let store = DashStore::new(id.to_string(), diagnostics, root);
    let path = store_dir.join(id_to_filename(id));
    let serialized = store.to_pretty_json();
    if std::fs::write(&path, serialized).is_ok() {
        Some(())
    } else {
        None
    }
}

/// Load a dash by id from `store_dir`. Returns `None` if the file is missing or
/// unparseable.
pub fn load(store_dir: &Path, id: &str) -> Option<DashStore> {
    let path = store_dir.join(id_to_filename(id));
    let content = std::fs::read_to_string(path).ok()?;
    DashStore::from_json_str(&content)
}

/// Extract the numeric suffix from a `store-NNN.json` filename.
fn parse_store_number(name: &str) -> Option<u32> {
    let stem = name.strip_prefix("store-")?.strip_suffix(".json")?;
    stem.parse::<u32>().ok()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Diagnostic, Span};

    fn diag(level: &str, code: Option<&str>, file: &str) -> Diagnostic {
        Diagnostic {
            level: level.to_string(),
            message: "m".to_string(),
            code: code.map(|c| c.to_string()),
            primary_span: Some(Span {
                file_name: file.to_string(),
                line_start: 1,
                line_end: 1,
                column_start: 1,
                column_end: 2,
            }),
            rendered: Some("boom".to_string()),
        }
    }

    #[test]
    fn id_to_filename_is_flexible() {
        assert_eq!(id_to_filename("D-017"), PathBuf::from("store-017.json"));
        assert_eq!(id_to_filename("017"), PathBuf::from("store-017.json"));
        assert_eq!(id_to_filename("17"), PathBuf::from("store-017.json"));
        assert_eq!(id_to_filename("D-1000"), PathBuf::from("store-1000.json"));
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = std::env::temp_dir().join("errordash-store-test-roundtrip");
        let _ = std::fs::create_dir_all(&dir);
        let diags = vec![diag("error", Some("E0308"), "src/a.rs"), diag("warning", None, "src/b.rs")];
        let id = save(&dir, &diags, Some(Path::new("/ws"))).expect("save");
        assert!(id.starts_with("D-"));
        let dash = load(&dir, &id).expect("load");
        assert_eq!(dash.diagnostics.len(), 2);
        assert_eq!(dash.root.as_deref(), Some("/ws"));
        assert_eq!(dash.stats.errors, 1);
        assert_eq!(dash.stats.warnings, 1);
        assert_eq!(dash.stats.total, 2);
        // Full field equality after round-trip.
        assert_eq!(dash.diagnostics[0].code.as_deref(), Some("E0308"));
        assert_eq!(dash.diagnostics[0].primary_span.as_ref().unwrap().file_name, "src/a.rs");
        assert_eq!(dash.diagnostics[0].rendered.as_deref(), Some("boom"));
    }

    #[test]
    fn save_as_then_load_round_trips() {
        let dir = std::env::temp_dir().join("errordash-store-test-saveas");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let diags = vec![
            diag("error", Some("E0308"), "src/a.rs"),
            diag("warning", None, "src/b.rs"),
        ];
        // Caller-chosen id (digits + text), reused by `load`.
        save_as(&dir, "sess-7", &diags, Some(Path::new("/ws"))).expect("save_as");
        let dash = load(&dir, "sess-7").expect("load");
        assert_eq!(dash.id, "sess-7");
        assert_eq!(dash.diagnostics.len(), 2);
        assert_eq!(dash.root.as_deref(), Some("/ws"));
        assert_eq!(dash.stats.errors, 1);
        assert_eq!(dash.stats.warnings, 1);
        assert_eq!(dash.stats.total, 2);
        // Full field equality after round-trip.
        assert_eq!(dash.diagnostics[0].code.as_deref(), Some("E0308"));
        assert_eq!(
            dash.diagnostics[0].primary_span.as_ref().unwrap().file_name,
            "src/a.rs"
        );
        assert_eq!(dash.diagnostics[0].rendered.as_deref(), Some("boom"));
    }

    #[test]
    fn save_as_sanitizes_non_numeric_id() {
        // An id with no digits (e.g. a package name) still produces a usable,
        // loadable file under the same sanitized name.
        let dir = std::env::temp_dir().join("errordash-store-test-saveas-sanitize");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let diags = vec![diag("error", Some("E0308"), "src/a.rs")];
        save_as(&dir, "crates/foo", &diags, None).expect("save_as");
        let dash = load(&dir, "crates/foo").expect("load");
        assert_eq!(dash.id, "crates/foo");
        assert_eq!(dash.diagnostics.len(), 1);
    }

    #[test]
    fn next_id_continues_from_existing() {
        let dir = std::env::temp_dir().join("errordash-store-test-nextid");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        // Seed a couple of files directly.
        for n in [1u32, 5, 12] {
            let p = dir.join(format!("store-{n:03}.json"));
            let _ = std::fs::write(&p, "{}");
        }
        assert_eq!(next_id(&dir), "D-013");
        // And an empty dir starts at D-001.
        let empty = std::env::temp_dir().join("errordash-store-test-empty");
        let _ = std::fs::remove_dir_all(&empty);
        let _ = std::fs::create_dir_all(&empty);
        assert_eq!(next_id(&empty), "D-001");
    }

    #[test]
    fn store_dir_default_resolves_target() {
        // We can't assert an exact path, but it must end in target/.errordash.
        let d = store_dir_default();
        assert!(d.ends_with("target/.errordash"));
    }

    #[test]
    fn dash_file_is_grouped_v2() {
        let dir = std::env::temp_dir().join("errordash-store-test-grouped");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let diags = vec![
            diag("error", Some("E0308"), "src/a.rs"),
            diag("warning", None, "src/a.rs"),
            diag("error", Some("E0432"), "src/b.rs"),
        ];
        let id = save(&dir, &diags, Some(Path::new("/ws"))).expect("save");
        let text = std::fs::read_to_string(dir.join(id_to_filename(&id))).expect("read");
        let v: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(v["version"], 2);
        assert!(v.get("files").is_some());
        assert!(v.get("diagnostics").is_none(), "v1 flat array must be gone");
        let files = v["files"].as_array().expect("files");
        let a = files
            .iter()
            .find(|f| f["file"] == "src/a.rs")
            .expect("group for src/a.rs");
        assert_eq!(a["diagnostics"].as_array().unwrap().len(), 2);
        let first = &a["diagnostics"][0];
        assert_eq!(first["diag"][0], "error");
        assert_eq!(first["diag"][1], "E0308");
        assert_eq!(first["span"], serde_json::json!([1, 1, 1, 2]));
        assert_eq!(first["rendered"], "boom");
    }

    #[test]
    fn loads_v1_flat_dash() {
        let dir = std::env::temp_dir().join("errordash-store-test-v1");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let v1 = r#"{
  "version": 1,
  "id": "D-001",
  "created_at": "0",
  "root": null,
  "source": "stdin",
  "stats": { "errors": 1, "warnings": 0, "total": 1 },
  "diagnostics": [
    {
      "level": "error",
      "message": "m",
      "code": "E0308",
      "primary_span": { "file_name": "src/a.rs", "line_start": 1, "line_end": 1, "column_start": 1, "column_end": 2 },
      "rendered": "boom"
    }
  ]
}"#;
        std::fs::write(dir.join("store-001.json"), v1).expect("write");
        let dash = load(&dir, "D-001").expect("load v1");
        assert_eq!(dash.version, 1);
        assert_eq!(dash.diagnostics.len(), 1);
        assert_eq!(dash.diagnostics[0].code.as_deref(), Some("E0308"));
        assert_eq!(dash.stats.errors, 1);
    }

    #[test]
    fn spanless_diagnostic_round_trips_via_unattributed() {
        let dir = std::env::temp_dir().join("errordash-store-test-unattributed");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let d = Diagnostic {
            level: "error".to_string(),
            message: "internal compiler error".to_string(),
            code: None,
            primary_span: None,
            rendered: Some("ice\n".to_string()),
        };
        let id = save(&dir, &[d], None).expect("save");
        let text = std::fs::read_to_string(dir.join(id_to_filename(&id))).expect("read");
        let v: Value = serde_json::from_str(&text).expect("json");
        assert!(v["files"].as_array().unwrap().is_empty());
        assert_eq!(v["unattributed"].as_array().unwrap().len(), 1);
        let dash = load(&dir, &id).expect("load");
        assert_eq!(dash.diagnostics.len(), 1);
        assert!(dash.diagnostics[0].primary_span.is_none());
        assert_eq!(dash.diagnostics[0].message, "internal compiler error");
    }
}
