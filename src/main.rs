//! `errordash` CLI — a thin shell over the library.
//!
//! Reads the piped NDJSON from stdin, hands it to the library (collect →
//! filter → dedup), and prints the chosen format. All logic lives in the
//! library; this file only parses flags and renders.
//!
//! Two modes:
//! - **capture** (default): read NDJSON from stdin, store the full pool to a
//!   dash file, and print the formatted result to stdout.
//! - **query** (`--dash-id`): load a previously stored dash and filter/format
//!   it, without reading stdin.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

use clap::Parser;
use errordash::{
    BuildDiagnostics, FilterConfig, Format, collect_from_reader, resolve_workspace_root,
    save, load, store_dir_default,
};

#[derive(Parser)]
#[command(name = "errordash", about = "Collect and filter Rust build diagnostics from piped compiler JSON")]
struct Cli {
    /// Keep only diagnostics with these codes (comma- or space-separated; OR).
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    code: Vec<String>,

    /// Exclude diagnostics with these codes (OR).
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    exclude_code: Vec<String>,

    /// Keep only diagnostics whose primary file matches this glob/substring
    /// (repeatable; OR).
    #[arg(long, num_args = 1..)]
    file: Vec<String>,

    /// Substring to require in the message (repeatable; OR unless --match-all).
    #[arg(long, num_args = 1..)]
    r#match: Vec<String>,

    /// Require *all* --match substrings (AND) rather than any.
    #[arg(long)]
    match_all: bool,

    /// Regex to require in the message (repeatable; OR).
    #[arg(long = "match-re", num_args = 1..)]
    match_re: Vec<String>,

    /// Keep only these levels (exact; e.g. `error`, `warning`; OR).
    #[arg(long, num_args = 1..)]
    level: Vec<String>,

    /// Keep only diagnostics whose primary span is inside the workspace root
    /// (auto-detected; override with --root).
    #[arg(long)]
    workspace_only: bool,

    /// Explicit workspace root (used by --workspace-only).
    #[arg(long)]
    root: Option<PathBuf>,

    /// Collapse repeating errors into one entry with all their locations.
    #[arg(long)]
    dedup: bool,

    /// Keep only the first N diagnostics after filtering.
    #[arg(long)]
    limit: Option<usize>,

    /// Keep only the first diagnostic after filtering.
    #[arg(long)]
    first: bool,

    /// Output format.
    #[arg(long, value_enum, default_value_t = FormatEnum::Rendered)]
    format: FormatEnum,

    /// Strip ANSI color codes from the output.
    #[arg(long)]
    no_ansi: bool,

    /// Capture mode: do NOT store the diagnostics to disk (still prints output).
    #[arg(long)]
    no_store: bool,

    /// Test-reporting mode: read the same stream, collect test records, and print
    /// the test report (JSON by default).
    #[arg(long)]
    tests: bool,

    /// Test-reporting mode: print the human test summary instead of the JSON
    /// report. Implies --tests.
    #[arg(long)]
    tests_summary: bool,

    /// Query mode: load a previously stored dash by id instead of reading stdin.
    #[arg(long)]
    dash_id: Option<String>,

    /// Override the dash store directory (default: <workspace-root>/target/.errordash).
    #[arg(long)]
    store_dir: Option<PathBuf>,
}

#[derive(clap::ValueEnum, Clone, Copy, PartialEq, Eq, Default)]
enum FormatEnum {
    #[default]
    Rendered,
    Compact,
    Json,
    Summary,
}

impl From<FormatEnum> for Format {
    fn from(f: FormatEnum) -> Self {
        match f {
            FormatEnum::Rendered => Format::Rendered,
            FormatEnum::Compact => Format::Compact,
            FormatEnum::Json => Format::Json,
            FormatEnum::Summary => Format::Summary,
        }
    }
}

fn main() {
    let cli = Cli::parse();

    // Test-reporting mode is its own path: read the same stream, collect test
    // records alongside diagnostics, and print the report. Everything below
    // (the diagnostic capture/query path) is untouched when this is off.
    if cli.tests || cli.tests_summary {
        run_test_mode(&cli);
        return;
    }

    // Resolve the store dir up front (used by both modes).
    let store_dir = cli
        .store_dir
        .clone()
        .unwrap_or_else(store_dir_default);

    // Two modes differ only in where `all` (the full, unfiltered pool) comes
    // from. Everything below (filter → dedup → limit → render) is shared.
    let mut result: BuildDiagnostics = BuildDiagnostics::default();
    let (all, query_root): (Vec<errordash::Diagnostic>, Option<PathBuf>) = if let Some(id) = &cli.dash_id {
        // Query mode: load a stored dash, ignore stdin.
        match load(&store_dir, id) {
            Some(dash) => (dash.diagnostics, dash.root.map(PathBuf::from)),
            None => {
                eprintln!("errordash: no dash found for id `{id}` in {}", store_dir.display());
                return;
            }
        }
    } else {
        // Capture mode: read NDJSON from stdin.
        if io::stdin().is_terminal() {
            print_usage();
            return;
        }

        result = collect_from_reader(io::stdin().lock());

        // Input sanity hints (best-effort).
        if result.is_empty_input() || result.looks_like_non_json_input() {
            hint(&result);
            // still print whatever the chosen format yields (likely empty).
        }

        // Combine errors + warnings into one pool to filter uniformly.
        let mut all: Vec<errordash::Diagnostic> = Vec::new();
        all.extend(result.errors.clone());
        all.extend(result.warnings.clone());

        // Persist the FULL pool (best-effort; never abort if storage is
        // unavailable). Skipping an empty capture avoids writing useless dashes.
        if !cli.no_store && !all.is_empty() {
            match save(&store_dir, &all, resolve_workspace_root(None).as_deref()) {
                Some(dash_id) => {
                    let path = store_dir.join(errordash::id_to_filename(&dash_id));
                    eprintln!(
                        "errordash: stored in repo - dash id {dash_id}  ({})",
                        path.display()
                    );
                }
                None => eprintln!(
                    "errordash: could not write dash store to {}; continuing without persistence",
                    store_dir.display()
                ),
            }
        }

        (all, resolve_workspace_root(None))
    };

    // Translate the CLI flags into a filter configuration.
    let cfg = build_filter_config(&cli, &query_root);

    // Run the shared filter → dedup → limit → render pipeline (also exported by
    // the library, so arx reuses identical behavior).
    let input_count = all.len();
    let out = errordash::run(
        all,
        &cfg,
        cli.dedup,
        cli.limit,
        cli.first,
        &result,
        cli.format.into(),
        cli.no_ansi,
    );

    // BUG-1 guard: surface the silent-failure case instead of emitting nothing.
    if out.workspace_dropped_all {
        eprintln!(
            "errordash: --workspace-only dropped all {input_count} diagnostics; \
             check the root (try --root <path>)"
        );
    }

    let stdout = io::stdout();
    let mut writer = stdout.lock();
    let _ = writer.write_all(out.text.as_bytes());
    let _ = writer.flush();
}

/// Test-reporting mode: collect the mixed stream and render the shared report.
///
/// Delegates to the library entry point `errordash::run_test_mode`, so the CLI
/// and a library caller produce byte-identical output for the same input.
fn run_test_mode(cli: &Cli) {
    if io::stdin().is_terminal() {
        print_usage();
        return;
    }

    let cfg = build_filter_config(cli, &None);
    let text = errordash::run_test_mode(
        io::stdin().lock(),
        &cfg,
        cli.limit,
        cli.first,
        cli.tests_summary,
        cli.no_ansi,
    );

    let stdout = io::stdout();
    let mut writer = stdout.lock();
    let _ = writer.write_all(text.as_bytes());
    let _ = writer.flush();
}

/// Translate the filter-relevant CLI flags into a [`FilterConfig`].
///
/// Kept in the binary (it knows about the clap `Cli`); the library exposes the
/// resulting `FilterConfig` and [`errordash::run`] so consumers like `arx` can
/// build a `FilterConfig` directly without going through clap.
fn build_filter_config(cli: &Cli, query_root: &Option<PathBuf>) -> FilterConfig {
    let mut cfg = FilterConfig::default();
    cfg.codes = cli.code.clone();
    cfg.exclude_codes = cli.exclude_code.clone();
    cfg.files = cli.file.clone();
    cfg.matches = cli.r#match.clone();
    cfg.match_all = cli.match_all;
    for pat in &cli.match_re {
        match regex::Regex::new(pat) {
            Ok(re) => cfg.match_res.push(re),
            Err(e) => {
                eprintln!("errordash: invalid --match-re `{pat}`: {e}");
            }
        }
    }
    cfg.levels = cli.level.clone();
    if cli.workspace_only {
        // Prefer an explicit --root, then the dash's captured root (so queries
        // re-filter against the original build root), then live detection.
        let chosen = cli
            .root
            .clone()
            .or_else(|| query_root.clone())
            .or_else(|| resolve_workspace_root(None));
        match chosen {
            Some(root) => cfg.workspace_root = Some(root),
            None => eprintln!(
                "errordash: --workspace-only: could not detect workspace root; filter disabled"
            ),
        }
    }
    cfg
}

fn hint(result: &BuildDiagnostics) {
    if result.is_empty_input() {
        eprintln!(
            "errordash: no input received. If using cargo, run:\n  \
             cargo check --message-format=json | errordash"
        );
    } else {
        eprintln!(
            "errordash: input doesn't look like compiler JSON \
             — did you forget `--message-format=json`?"
        );
    }
}

fn print_usage() {
    eprintln!(
        "errordash — collect and filter Rust build diagnostics from piped compiler JSON.\n\n\
         Usage:\n  \
         cargo check --message-format=json | errordash [--format compact] [--code E0308] ...\n  \
         rustc --error-format=json foo.rs 2>&1 | errordash\n  \
         errordash --dash-id D-017 [--code E0308] [--format summary] ...\n\n\
         Reads NDJSON from stdin (or a stored dash via --dash-id); nothing was piped in."
    );
}
