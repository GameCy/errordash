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
