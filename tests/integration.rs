//! Integration tests that exercise `errordash` against the reusable sample
//! streams in `fixtures/`. These replace the ad-hoc inline samples used
//! earlier and are the canonical place to add new end-to-end coverage.

use errordash::{
    BuildDiagnostics, FilterConfig, Format, collect_from_reader, dedup, render,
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
    cfg.levels = vec!["warning".into()];
    let kept = cfg.apply(all(&ds));
    assert_eq!(kept.len(), 1);
}

#[test]
fn workspace_only_keeps_only_inside_root() {
    // The cargo fixture's spans live under the crate dir; --workspace-only with
    // the manifest dir as root keeps everything, but a far-away root keeps none.
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));

    let mut inside = FilterConfig::default();
    inside.workspace_root = Some(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    assert_eq!(inside.apply(all(&ds)).len(), 3);

    let mut outside = FilterConfig::default();
    outside.workspace_root = Some(std::path::PathBuf::from("/nonexistent/far/away/root"));
    assert_eq!(outside.apply(all(&ds)).len(), 0);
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
    let out = render(&deduped, &ds, Format::Compact, true);
    assert!(out.contains("E0308"));
    assert!(out.contains("E0432"));
    assert!(out.contains("WARNING"));
}

#[test]
fn summary_format_counts_by_code_and_file() {
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let deduped: Vec<_> = dedup(all(&ds)).into_iter().collect();
    let out = render(&deduped, &ds, Format::Summary, false);
    assert!(out.contains("by code:"));
    assert!(out.contains("by file:"));
    assert!(out.contains("E0308"));
}

#[test]
fn json_format_emits_array() {
    let input = fixture("sample-cargo-stream.ndjson");
    let ds = collect_from_reader(std::io::Cursor::new(&input));
    let deduped: Vec<_> = dedup(all(&ds)).into_iter().collect();
    let out = render(&deduped, &ds, Format::Json, false);
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    assert!(parsed.is_array());
    assert_eq!(parsed.as_array().unwrap().len(), 3);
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
    // Even when the printed view is filtered (--level error), the stored dash
    // keeps the whole pool so later queries can re-filter freely.
    let dir = temp_store_dir("full");
    let (_, stderr) = run_binary_full(
        &["--store-dir", dir.to_str().unwrap(), "--level", "error", "--format", "compact"],
        "sample-cargo-stream.ndjson",
    );
    let id = extract_dash_id(&stderr);
    let (out, _) = run_binary_full(
        &["--dash-id", &id, "--store-dir", dir.to_str().unwrap(), "--format", "json"],
        "sample-cargo-stream.ndjson",
    );
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    // Fixture has 2 errors + 1 warning = 3 total (full pool, not just errors).
    assert_eq!(parsed.as_array().unwrap().len(), 3);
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
            "--format",
            "json",
        ],
        "sample-cargo-stream.ndjson",
    );
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    let arr = parsed.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["code"], "E0432");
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
            "--format",
            "json",
        ],
        "sample-cargo-stream.ndjson",
    );
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
    let arr = parsed.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert!(arr[0]["file"].as_str().unwrap().contains("aggregator"));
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
