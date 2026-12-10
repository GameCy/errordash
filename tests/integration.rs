//! Integration tests that exercise `errordash` against the reusable sample
//! streams in `fixtures/`. These replace the ad-hoc inline samples used
//! earlier and are the canonical place to add new end-to-end coverage.

use errordash::{
    BuildDiagnostics, FilterConfig, Format, LevelSelection, collect_from_reader, dedup, render,
};

fn fixture(name: &str) -> String {
    let path = format!("{}/fixtures/{}", env!("CARGO_MANIFEST_DIR"), name);
    std::fs::read_to_string(path).expect("fixture should exist")
}

/// Run the binary against a fixture file and return its stdout.
fn run_binary(args: &[&str], fixture_name: &str) -> String {
    let exe = env!("CARGO_BIN_EXE_errordash");
    let out = std::process::Command::new(exe)
        .args(args)
        .stdin(std::fs::File::open(format!(
            "{}/fixtures/{}",
            env!("CARGO_MANIFEST_DIR"),
            fixture_name
        ))
        .unwrap())
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).to_string()
}

#[test]
fn cargo_stream_parses_both_errors_and_warning() {
    let input = fixture("sample-cargo-stream.ndjson");
    let got: BuildDiagnostics = collect_from_reader(std::io::Cursor::new(&input));
    assert_eq!(got.error_count(), 2, "two cargo errors expected");
    assert_eq!(got.warning_count(), 1, "one cargo warning expected");
    // artifact + build-finished are non-diagnostic but recognized
    assert!(got.recognized_lines >= 5);
}

#[test]
fn rustc_stream_parses_without_wrapper() {
    let input = fixture("sample-rustc-stream.ndjson");
    let got: BuildDiagnostics = collect_from_reader(std::io::Cursor::new(&input));
    assert_eq!(got.error_count(), 2);
    assert_eq!(got.warning_count(), 1);
    // "artifact" line is a known non-diagnostic rustc envelope
    assert!(got.skipped_lines >= 1);
}

#[test]
fn empty_pipe_hint() {
    // No stdin at all -> the binary should not hang and should run.
    let exe = env!("CARGO_BIN_EXE_errordash");
    let out = std::process::Command::new(exe)
        .stdin(std::fs::File::open("/dev/null").unwrap())
        .output()
        .unwrap();
    // /dev/null is not a tty, so the input is "empty" -> hint, then exit 0.
    assert!(out.status.success());
}

#[test]
fn nonjson_hint() {
    let input = fixture("sample-nonjson.txt");
    let got: BuildDiagnostics = collect_from_reader(std::io::Cursor::new(&input));
    assert!(got.looks_like_non_json_input());
    assert_eq!(got.error_count(), 0);
}

#[test]
fn code_filter_keeps_only_matching() {
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let mut cfg = FilterConfig::default();
    cfg.codes = vec!["E0308".into()];
    let kept = cfg.apply(all(&ds));
    assert_eq!(kept.len(), 1);
}

#[test]
fn file_filter_by_substring() {
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let mut cfg = FilterConfig::default();
    cfg.files = vec!["aggregator".into()];
    let kept = cfg.apply(all(&ds));
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].code.as_deref(), Some("E0432"));
}

#[test]
fn level_filter_warnings_only() {
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let mut cfg = FilterConfig::default();
    cfg.levels = LevelSelection::warnings_only();
    let kept = cfg.apply(all(&ds));
    assert_eq!(kept.len(), 1);
}

#[test]
fn cli_errors_only_by_default_and_warnings_opt_in() {
    let default_out = run_binary(
        &["--no-store", "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    assert!(default_out.contains("E0308"), "errors shown by default:\n{default_out}");
    assert!(
        !default_out.contains("unused_variables"),
        "warnings hidden by default:\n{default_out}"
    );

    let with_warnings = run_binary(
        &["--no-store", "--warnings", "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    assert!(
        with_warnings.contains("unused_variables"),
        "warnings shown with --warnings:\n{with_warnings}"
    );

    let warnings_only = run_binary(
        &["--no-store", "--no-errors", "--warnings", "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    assert!(
        !warnings_only.contains("E0308"),
        "errors suppressed with --no-errors:\n{warnings_only}"
    );
    assert!(warnings_only.contains("unused_variables"));
}

#[test]
fn workspace_only_keeps_only_inside_root() {
    // The cargo fixture's spans live under the crate dir; --workspace-only with
    // the manifest dir as root keeps everything, but a far-away root keeps none.
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));

    let mut inside = FilterConfig::default();
    inside.levels = LevelSelection::all();
    inside.workspace_root = Some(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    assert_eq!(inside.apply(all(&ds)).len(), 3);

    let mut outside = FilterConfig::default();
    outside.levels = LevelSelection::all();
    outside.workspace_root = Some(std::path::PathBuf::from("/nonexistent/far/away/root"));
    assert_eq!(outside.apply(all(&ds)).len(), 0);
}

/// A multi-crate workspace stream (T001-E): two member crates both emit a
/// relative `src/lib.rs` under different `manifest_path`s, plus one out-of-tree
/// member. Mirrors `cargo build --workspace`.
fn multi_crate_workspace_stream() -> String {
    [
        r#"{"reason":"compiler-artifact","package_id":"foo 0.1.0","manifest_path":"/ws/crates/foo/Cargo.toml"}"#,
        r#"{"reason":"compiler-message","package_id":"foo 0.1.0","manifest_path":"/ws/crates/foo/Cargo.toml","message":{"$message_type":"diagnostic","message":"boom in foo","code":{"code":"E0308","explanation":null},"level":"error","spans":[{"file_name":"src/lib.rs","byte_start":10,"byte_end":11,"line_start":2,"line_end":2,"column_start":5,"column_end":6,"is_primary":true}],"children":[],"rendered":"error[E0308]: boom in foo\n"}}"#,
        r#"{"reason":"compiler-message","package_id":"bar 0.1.0","manifest_path":"/ws/crates/bar/Cargo.toml","message":{"$message_type":"diagnostic","message":"boom in bar","code":{"code":"E0277","explanation":null},"level":"error","spans":[{"file_name":"src/lib.rs","byte_start":10,"byte_end":11,"line_start":3,"line_end":3,"column_start":5,"column_end":6,"is_primary":true}],"children":[],"rendered":"error[E0277]: boom in bar\n"}}"#,
        r#"{"reason":"compiler-message","package_id":"ext 0.1.0","manifest_path":"/other/Cargo.toml","message":{"$message_type":"diagnostic","message":"boom outside","code":{"code":"E0599","explanation":null},"level":"error","spans":[{"file_name":"src/lib.rs","byte_start":10,"byte_end":11,"line_start":4,"line_end":4,"column_start":5,"column_end":6,"is_primary":true}],"children":[],"rendered":"error[E0599]: boom outside\n"}}"#,
        r#"{"reason":"build-finished","success":false}"#,
    ]
    .join("\n")
}

#[test]
fn workspace_members_resolve_to_distinct_absolute_paths() {
    // Two members both named `src/lib.rs` must resolve to distinct absolute
    // paths anchored to their own manifest dirs (no collision).
    let input = multi_crate_workspace_stream();
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let all = all(&ds);
    assert_eq!(all.len(), 3);
    let files: Vec<&str> = all
        .iter()
        .map(|d| d.primary_span.as_ref().unwrap().file_name.as_str())
        .collect();
    assert!(files.contains(&"/ws/crates/foo/src/lib.rs"));
    assert!(files.contains(&"/ws/crates/bar/src/lib.rs"));
    assert!(files.contains(&"/other/src/lib.rs"));
    // Distinct — no collision.
    assert_eq!(files.iter().collect::<std::collections::HashSet<_>>().len(), 3);
}

#[test]
fn file_filter_selects_one_member() {
    // `--file crates/foo` must now match the member crate's diagnostics
    // (previously missed because the path was wrongly `<root>/src/lib.rs`).
    let input = multi_crate_workspace_stream();
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let mut cfg = FilterConfig::default();
    cfg.files = vec!["crates/foo".into()];
    let kept = cfg.apply(all(&ds));
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0].primary_span.as_ref().unwrap().file_name.as_str(),
        "/ws/crates/foo/src/lib.rs"
    );
}

#[test]
fn workspace_only_keeps_members_drops_outside() {
    // root = /ws: in-workspace members kept, the out-of-tree member dropped.
    let input = multi_crate_workspace_stream();
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let mut cfg = FilterConfig::default();
    cfg.workspace_root = Some(std::path::PathBuf::from("/ws"));
    let kept = cfg.apply(all(&ds));
    assert_eq!(kept.len(), 2);
    assert!(kept
        .iter()
        .all(|d| d.primary_span.as_ref().unwrap().file_name.as_str().starts_with("/ws/")));
}

#[test]
fn dedup_preserves_distinct_errors() {
    // Duplicate the first E0308 at a *different line in the same file*; dedup
    // should merge them into one entry carrying both locations, while the
    // genuinely different E0432 warning stay separate.
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let mut all_diags = all(&ds);
    let first = all_diags[0].clone();
    let mut second = first.clone();
    second.primary_span = Some(errordash::Span {
        file_name: first.primary_span.as_ref().unwrap().file_name.clone(),
        line_start: 42,
        line_end: 42,
        column_start: 1,
        column_end: 2,
    });
    all_diags.push(second);

    let deduped = dedup(all_diags);
    // E0308 (now 2 locations) + E0432 + unused_variables warning = 3 groups.
    assert_eq!(deduped.len(), 3);
    let e0308 = deduped
        .iter()
        .find(|d| d.diagnostic.code.as_deref() == Some("E0308"))
        .expect("E0308 present");
    assert_eq!(e0308.locations.len(), 2);
}

#[test]
fn compact_format_lists_locations() {
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let deduped: Vec<_> = dedup(all(&ds))
        .into_iter()
        .collect();
    let out = render(&deduped, Format::Compact, true);
    assert!(out.contains("E0308"));
    assert!(out.contains("E0432"));
    assert!(out.contains("WARNING"));
}

/// Flatten a grouped diagnostics document into `(file, entry)` pairs.
fn grouped_entries(v: &serde_json::Value) -> Vec<(String, &serde_json::Value)> {
    let mut out = Vec::new();
    if let Some(files) = v.get("files").and_then(|f| f.as_array()) {
        for f in files {
            let file = f.get("file").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if let Some(entries) = f.get("diagnostics").and_then(|d| d.as_array()) {
                for e in entries {
                    out.push((file.clone(), e));
                }
            }
        }
    }
    if let Some(un) = v.get("unattributed").and_then(|u| u.as_array()) {
        for e in un {
            out.push((String::new(), e));
        }
    }
    out
}

#[test]
fn json_format_is_grouped_by_file() {
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let deduped: Vec<_> = dedup(all(&ds)).into_iter().collect();
    let out = render(&deduped, Format::Json, false);
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    assert_eq!(parsed["version"], 2);
    assert!(parsed.get("files").is_some());
    assert!(parsed.get("unattributed").is_some());
    assert_eq!(grouped_entries(&parsed).len(), 3);
    // Each diagnostic is one line with inline tuples.
    assert!(out.contains("\"diag\": ["));
    assert!(out.contains("\"span\": ["));
}

/// End-to-end **library** flow (T001-F): no binary, no stderr scraping. Capture
/// a stream into a dash, reload it, and re-filter with different `FilterConfig`s.
#[test]
fn library_capture_load_and_refilter() {
    let dir = temp_store_dir("lib-flow");
    let input = fixture("sample-cargo-stream.ndjson");

    // capture() returns the dash id + full RunReport directly.
    let (id, report) = errordash::capture(std::io::Cursor::new(&input), &dir, None)
        .expect("capture should return an id");
    assert!(id.starts_with("D-"));
    assert_eq!(
        report.diagnostics.errors.len() + report.diagnostics.warnings.len(),
        3
    );

    // Reload the stored dash.
    let dash = errordash::load(&dir, &id).expect("load");
    assert_eq!(dash.diagnostics.len(), 3);

    // File filter via the structured path (no rendering).
    let mut cfg_file = FilterConfig::default();
    cfg_file.files = vec!["aggregator".into()];
    let only_agg = cfg_file.apply(dash.diagnostics.clone());
    assert_eq!(only_agg.len(), 1);
    assert_eq!(only_agg[0].code.as_deref(), Some("E0432"));

    // Code filter via run() (rendered path), exercising RenderOutput.
    let mut cfg_code = FilterConfig::default();
    cfg_code.codes = vec!["E0308".into()];
    let out = errordash::run(
        dash.diagnostics.clone(),
        &cfg_code,
        false,
        None,
        false,
        Format::Json,
        false,
    );
    let parsed: serde_json::Value = serde_json::from_str(&out.text).expect("valid json");
    assert_eq!(grouped_entries(&parsed).len(), 1);

    // BUG-1 guard is observable for a --workspace-only query that drops all.
    let mut cfg_ws = FilterConfig::default();
    cfg_ws.workspace_root = Some(std::path::PathBuf::from("/nonexistent/far/away/root"));
    let dropped = errordash::run(
        dash.diagnostics.clone(),
        &cfg_ws,
        false,
        None,
        false,
        Format::Json,
        false,
    );
    assert!(dropped.workspace_dropped_all);
}

/// Combine errors + warnings into one pool, as the CLI does.
fn all(ds: &BuildDiagnostics) -> Vec<errordash::Diagnostic> {
    let mut v = Vec::new();
    v.extend(ds.errors.clone());
    v.extend(ds.warnings.clone());
    v
}

/// Run the binary, returning (stdout, stderr).
fn run_binary_full(args: &[&str], fixture_name: &str) -> (String, String) {
    let exe = env!("CARGO_BIN_EXE_errordash");
    let out = std::process::Command::new(exe)
        .args(args)
        .stdin(std::fs::File::open(format!(
            "{}/fixtures/{}",
            env!("CARGO_MANIFEST_DIR"),
            fixture_name
        ))
        .unwrap())
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

/// A fresh, unique temp dir to use as the dash store dir.
fn temp_store_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("errordash-store-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// List dash files (store-*.json) in a store dir, sorted.
fn store_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with("store-"))
                .unwrap_or(false)
        })
        .collect();
    v.sort();
    v
}

/// Pull the `D-NNN` id out of the capture stderr line.
fn extract_dash_id(stderr: &str) -> String {
    stderr
        .lines()
        .find_map(|l| {
            l.split("dash id ")
                .nth(1)
                .map(|rest| rest.split_whitespace().next().unwrap_or("").to_string())
        })
        .expect("capture should announce a dash id")
}

#[test]
fn capture_stores_dash_and_prints_id() {
    let dir = temp_store_dir("capture");
    let (stdout, stderr) = run_binary_full(
        &["--store-dir", dir.to_str().unwrap(), "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    // A dash file was created.
    let files = store_files(&dir);
    assert_eq!(files.len(), 1, "expected exactly one dash file");
    // The id is announced on stderr.
    assert!(stderr.contains("dash id D-"), "stderr was:\n{stderr}");
    // Stdout still carries the formatted output.
    assert!(!stdout.is_empty());
    assert!(stdout.contains("E0308"));
}

#[test]
fn capture_stores_full_unfiltered_pool() {
    // Even when the printed view is errors-only (the default), the stored dash
    // keeps the whole pool so later queries can re-filter freely.
    let dir = temp_store_dir("full");
    let (_, stderr) = run_binary_full(
        &["--store-dir", dir.to_str().unwrap(), "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    let id = extract_dash_id(&stderr);
    let (out, _) = run_binary_full(
        &["--dash-id", &id, "--store-dir", dir.to_str().unwrap(), "--warnings", "--json-out"],
        "sample-cargo-stream.ndjson",
    );
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    // Fixture has 2 errors + 1 warning = 3 total (full pool, not just errors).
    assert_eq!(grouped_entries(&parsed["diagnostics"]).len(), 3);
}

#[test]
fn query_by_dash_id_replays_code_filter() {
    let dir = temp_store_dir("code");
    let (_, stderr) = run_binary_full(
        &["--store-dir", dir.to_str().unwrap(), "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    let id = extract_dash_id(&stderr);
    let (out, _) = run_binary_full(
        &[
            "--dash-id",
            &id,
            "--store-dir",
            dir.to_str().unwrap(),
            "--code",
            "E0432",
            "--json-out",
        ],
        "sample-cargo-stream.ndjson",
    );
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    let entries = grouped_entries(&parsed["diagnostics"]);
    assert_eq!(entries.len(), 1);
    // `diag` tuple is [level, code, message].
    assert_eq!(entries[0].1["diag"][1], "E0432");
}

#[test]
fn query_by_dash_id_replays_file_filter() {
    let dir = temp_store_dir("file");
    let (_, stderr) = run_binary_full(
        &["--store-dir", dir.to_str().unwrap(), "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    let id = extract_dash_id(&stderr);
    let (out, _) = run_binary_full(
        &[
            "--dash-id",
            &id,
            "--store-dir",
            dir.to_str().unwrap(),
            "--file",
            "aggregator",
            "--json-out",
        ],
        "sample-cargo-stream.ndjson",
    );
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    let entries = grouped_entries(&parsed["diagnostics"]);
    assert_eq!(entries.len(), 1);
    assert!(entries[0].0.contains("aggregator"));
}

#[test]
fn stored_dash_totals_visible_in_query_status_line() {
    // A warnings-only dash: default query output has nothing to render, so the
    // status line must report totals from the STORED pool.
    let dir = temp_store_dir("stored-totals");
    let (_, stderr) = run_binary_full(
        &["--store-dir", dir.to_str().unwrap(), "--format", "compact"],
        "sample-test-run.ndjson",
    );
    let id = extract_dash_id(&stderr);
    let (out, _) = run_binary_full(
        &["--dash-id", &id, "--store-dir", dir.to_str().unwrap()],
        "sample-cargo-stream.ndjson",
    );
    assert!(out.contains("0 error(s)"), "stored totals wrong:\n{out}");
    assert!(out.contains("1 warning(s)"), "stored totals wrong:\n{out}");
    assert!(out.contains("hidden"), "expected hidden hint:\n{out}");
}

#[test]
fn json_out_query_includes_full_stored_pool() {
    let dir = temp_store_dir("stored-json");
    let (_, stderr) = run_binary_full(
        &["--store-dir", dir.to_str().unwrap(), "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    let id = extract_dash_id(&stderr);
    let (out, _) = run_binary_full(
        &["--dash-id", &id, "--store-dir", dir.to_str().unwrap(), "--warnings", "--json-out"],
        "sample-cargo-stream.ndjson",
    );
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    assert_eq!(grouped_entries(&parsed["diagnostics"]).len(), 3);
    assert!(parsed.get("tests").is_none(), "query has no test data");
}

#[test]
fn default_output_reports_totals_when_nothing_to_render() {
    // 0 errors + hidden warnings: the default output must not be silent.
    let (out, _) = run_binary_full(&["--no-store"], "sample-test-run.ndjson");
    assert!(
        out.contains("errordash: 0 error(s), 1 warning(s)"),
        "expected totals status line:\n{out}"
    );
    assert!(out.contains("hidden"), "expected hidden-warnings hint:\n{out}");
    // And a default tests totals block, since tests were parsed.
    assert!(out.contains("errordash tests: 1 passed, 1 failed"), "expected tests totals:\n{out}");
    assert!(!out.contains("by module:"), "default tests block must be totals only:\n{out}");
}

#[test]
fn by_module_expands_tests_analytics() {
    let (out, _) = run_binary_full(&["--no-store", "--by-module"], "sample-test-run.ndjson");
    assert!(out.contains("by module:"), "expected module analytics:\n{out}");
    assert!(out.contains("by target:"), "expected target analytics:\n{out}");
    assert!(out.contains("model::tests"), "expected module name:\n{out}");
}

#[test]
fn default_output_status_line_does_not_replace_rendered_errors() {
    // With errors present, rendered blocks are shown (not just totals).
    let (out, _) = run_binary_full(&["--no-store"], "sample-cargo-stream.ndjson");
    assert!(out.contains("error[E0308]"), "rendered errors expected:\n{out}");
    assert!(
        !out.contains("0 error(s)"),
        "status line should only stand in for empty output:\n{out}"
    );
}

#[test]
fn json_out_stays_pure_without_status_or_human_tests_text() {
    let (out, _) = run_binary_full(&["--no-store", "--json-out"], "sample-test-run.ndjson");
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    assert_eq!(parsed["diagnostics"]["version"], 2);
    assert!(parsed.get("tests").is_some(), "tests section expected:\n{out}");
    assert!(!out.contains("errordash:"), "json must not carry a status line:\n{out}");
    assert!(!out.contains("tests summary"), "json must not carry a human tests block:\n{out}");
    // Default JSON summary has totals only.
    assert!(parsed["tests"]["summary"].get("by_module").is_none());
}

#[test]
fn json_out_by_module_includes_analytics() {
    let (out, _) = run_binary_full(&["--no-store", "--json-out", "--by-module"], "sample-test-run.ndjson");
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    assert!(parsed["tests"]["summary"]["by_module"].is_array());
    assert!(parsed["tests"]["summary"]["by_target"].is_array());
}

#[test]
fn capture_no_store_creates_no_file() {
    let dir = temp_store_dir("nostore");
    let _ = run_binary_full(
        &["--store-dir", dir.to_str().unwrap(), "--no-store", "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    assert!(
        store_files(&dir).is_empty(),
        "no dash should be written with --no-store"
    );
}

#[test]
fn query_missing_dash_errors() {
    let dir = temp_store_dir("missing");
    let (_, stderr) = run_binary_full(
        &["--dash-id", "D-999", "--store-dir", dir.to_str().unwrap()],
        "sample-cargo-stream.ndjson",
    );
    assert!(
        stderr.contains("no dash found"),
        "stderr was:\n{stderr}"
    );
}

#[test]
fn no_tests_block_when_no_tests_parsed() {
    let (out, _) = run_binary_full(&["--no-store"], "sample-cargo-stream.ndjson");
    assert!(out.contains("error[E0308]"), "rendered errors expected:\n{out}");
    assert!(
        !out.contains("errordash tests:"),
        "tests block must be absent when no tests were parsed:\n{out}"
    );
}

#[test]
fn summary_format_is_removed() {
    // `--format summary` no longer exists; clap rejects it.
    let (_, stderr) = run_binary_full(
        &["--no-store", "--format", "summary"],
        "sample-cargo-stream.ndjson",
    );
    assert!(
        stderr.contains("invalid value") || stderr.contains("possible values"),
        "expected clap rejection for --format summary, stderr:\n{stderr}"
    );
}
