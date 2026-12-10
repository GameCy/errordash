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
    BuildDiagnostics, FilterConfig, Format, LevelSelection, resolve_workspace_root,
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

    /// Also include warnings (errors are shown by default).
    #[arg(long)]
    warnings: bool,

    /// Suppress errors (combine with --warnings to show warnings only).
    #[arg(long)]
    no_errors: bool,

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

    /// Output format for the human diagnostic rendering.
    #[arg(long, value_enum, default_value_t = FormatEnum::Rendered)]
    format: FormatEnum,

    /// Emit a single JSON document for all output (diagnostics and tests).
    #[arg(long)]
    json_out: bool,

    /// Expand the tests block to per-module and per-target analytics.
    #[arg(long)]
    by_module: bool,

    /// Strip ANSI color codes from the output.
    #[arg(long)]
    no_ansi: bool,

    /// Capture mode: do NOT store the diagnostics to disk (still prints output).
    #[arg(long)]
    no_store: bool,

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
}

impl From<FormatEnum> for Format {
    fn from(f: FormatEnum) -> Self {
        match f {
            FormatEnum::Rendered => Format::Rendered,
            FormatEnum::Compact => Format::Compact,
        }
    }
}

fn main() {
    let cli = Cli::parse();

    // Resolve the store dir up front (used by both modes).
    let store_dir = cli.store_dir.clone().unwrap_or_else(store_dir_default);

    // Two modes differ only in where `all` (the full, unfiltered pool) comes
    // from. Diagnostics and tests are always collected together from stdin.
    let mut test_report: Option<errordash::TestReport> = None;
    let (all, query_root, result): (
        Vec<errordash::Diagnostic>,
        Option<PathBuf>,
        BuildDiagnostics,
    ) = if let Some(id) = &cli.dash_id {
        // Query mode: load a stored dash, ignore stdin.
        match load(&store_dir, id) {
            Some(dash) => {
                let result = BuildDiagnostics::from_pool(&dash.diagnostics);
                (dash.diagnostics, dash.root.map(PathBuf::from), result)
            }
            None => {
                eprintln!(
                    "errordash: no dash found for id `{id}` in {}",
                    store_dir.display()
                );
                return;
            }
        }
    } else {
        // Capture mode: read NDJSON from stdin, parsing test text alongside it.
        if io::stdin().is_terminal() {
            print_usage();
            return;
        }

        let collected = errordash::collect_run_from_reader(io::stdin().lock());
        let result = collected.diagnostics;

        if result.is_empty_input() || result.looks_like_non_json_input() {
            hint(&result);
        }

        if !collected.tests.records().is_empty() {
            test_report = Some(errordash::TestReport::from_records(
                collected.tests.records().to_vec(),
                collected.tests.incomplete_targets().to_vec(),
            ));
        }

        // Combine errors + warnings into one pool to filter uniformly.
        let mut all: Vec<errordash::Diagnostic> = Vec::new();
        all.extend(result.errors.clone());
        all.extend(result.warnings.clone());

        // Persist the FULL pool (best-effort; never abort if storage is
        // unavailable). Skipping an empty capture avoids useless dashes.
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

        (all, resolve_workspace_root(None), result)
    };

    // Translate the CLI flags into a filter configuration.
    let cfg = build_filter_config(&cli, &query_root);

    // JSON output covers diagnostics and tests in one document; otherwise the
    // chosen human format renders the diagnostics.
    let format = if cli.json_out {
        errordash::Format::Json
    } else {
        cli.format.into()
    };

    let input_count = all.len();
    let out = errordash::run(
        all,
        &cfg,
        cli.dedup,
        cli.limit,
        cli.first,
        format,
        cli.no_ansi,
    );

    // BUG-1 guard: surface the silent-failure case instead of emitting nothing.
    if out.workspace_dropped_all {
        eprintln!(
            "errordash: --workspace-only dropped all {input_count} diagnostics; \
             check the root (try --root <path>)"
        );
    }

    let text = if cli.json_out {
        errordash::render_json_output(
            &out.text,
            test_report.as_ref(),
            cli.by_module,
            cli.no_ansi,
        )
    } else {
        let mut text = out.text;
        // Human formats: if there is nothing to render (e.g. 0 errors, warnings
        // hidden), still report the totals so a clean run is not silent.
        if text.trim().is_empty() {
            text = errordash::render_status_line(&result, cli.warnings);
        }
        if let Some(report) = &test_report {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push('\n');
            text.push_str(&errordash::render_tests_summary(
                report,
                cli.by_module,
                cli.no_ansi,
            ));
        }
        text
    };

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
    cfg.levels = LevelSelection {
        errors: !cli.no_errors,
        warnings: cli.warnings,
    };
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
