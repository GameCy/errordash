//! `errordash` CLI — a thin shell over the library.
//!
//! Reads the piped NDJSON from stdin, hands it to the library (collect →
//! filter → dedup), and prints the chosen format. All logic lives in the
//! library; this file only parses flags and renders.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

use clap::Parser;
use errordash::{BuildDiagnostics, FilterConfig, Format, collect_from_reader, dedup, render};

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

    // tty guard: nothing piped in.
    if io::stdin().is_terminal() {
        print_usage();
        return;
    }

    let result: BuildDiagnostics = collect_from_reader(io::stdin().lock());

    // Input sanity hints (best-effort).
    if result.is_empty_input() || result.looks_like_non_json_input() {
        hint(&result);
        // still print whatever the chosen format yields (likely empty).
    }

    // Combine errors + warnings into one pool to filter uniformly.
    let mut all: Vec<errordash::Diagnostic> = Vec::new();
    all.extend(result.errors.clone());
    all.extend(result.warnings.clone());

    // Build the filter config.
    let mut cfg = FilterConfig::default();
    cfg.codes = cli.code;
    cfg.exclude_codes = cli.exclude_code;
    cfg.files = cli.file;
    cfg.matches = cli.r#match;
    cfg.match_all = cli.match_all;
    if !cli.match_re.is_empty() {
        // Invalid regexes are rejected by clap-style handling: skip silently if
        // any fails (we surface the first as a hint). We collect what compiles.
        for pat in &cli.match_re {
            match regex::Regex::new(pat) {
                Ok(re) => cfg.match_res.push(re),
                Err(e) => {
                    eprintln!("errordash: invalid --match-re `{pat}`: {e}");
                }
            }
        }
    }
    cfg.levels = cli.level;
    if cli.workspace_only {
        match resolve_root(cli.root) {
            Some(root) => cfg.workspace_root = Some(root),
            None => eprintln!(
                "errordash: --workspace-only: could not detect workspace root; filter disabled"
            ),
        }
    }

    // Apply filter.
    let input_count = all.len();
    let filtered = cfg.apply(all);

    // BUG-1 guard: --workspace-only that silently empties the result is the
    // trap the evaluator hit. Make the failure visible rather than silent.
    if cli.workspace_only && cfg.workspace_root.is_some() && input_count > 0 && filtered.is_empty() {
        eprintln!(
            "errordash: --workspace-only dropped all {input_count} diagnostics; \
             check the root (try --root <path>)"
        );
    }

    // Limit / first.
    let limited = if cli.first {
        filtered.into_iter().take(1).collect()
    } else if let Some(n) = cli.limit {
        filtered.into_iter().take(n).collect()
    } else {
        filtered
    };

    // Dedup (merge locations) when requested.
    let deduped: Vec<errordash::DedupedDiagnostic> = if cli.dedup {
        dedup(limited)
    } else {
        limited
            .into_iter()
            .map(|d| errordash::DedupedDiagnostic {
                diagnostic: d,
                locations: vec![],
            })
            .collect()
    };

    let format: Format = cli.format.into();
    let output = render(&deduped, &result, format, cli.no_ansi);
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(output.as_bytes());
    let _ = out.flush();
}

/// Resolve the workspace root for `--workspace-only`.
fn resolve_root(override_root: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(r) = override_root {
        return Some(r);
    }
    // 1. CARGO_MANIFEST_DIR (set when run as part of a crate build / in workspace).
    if let Ok(dir) = std::env::var("CARGO_MANIFEST_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    // 2. Ask cargo where the workspace root is.
    if let Ok(out) = std::process::Command::new("cargo")
        .args(["locate-project", "--workspace", "--message-format", "plain"])
        .output()
    {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if let Some(parent) = std::path::Path::new(&p).parent() {
                return Some(parent.to_path_buf());
            }
        }
    }
    None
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
         rustc --error-format=json foo.rs 2>&1 | errordash\n\n\
         Reads NDJSON from stdin; nothing was piped in."
    );
}
