//! `errordash` CLI — a thin shell over the library.
//!
//! Responsibilities (and nothing more): guard against an interactive terminal,
//! read the piped NDJSON from stdin, hand it to the library collector, and print
//! a minimal summary. All parsing/collection logic lives in the library.

use std::io::{self, IsTerminal, Write};

use errordash::{BuildDiagnostics, collect_from_reader};

fn main() {
    let stdin = io::stdin();

    // tty guard: nothing is being piped in.
    if stdin.is_terminal() {
        print_usage();
        return;
    }

    let result = collect_from_reader(stdin.lock());
    print_summary(&result);
}

fn print_summary(result: &BuildDiagnostics) {
    // Best-effort "did you forget the JSON flag?" hints (T001-A basic version).
    if result.is_empty_input() {
        eprintln!(
            "errordash: no input received. If using cargo, run:\n  \
             cargo check --message-format=json | errordash"
        );
        return;
    }
    if result.looks_like_non_json_input() {
        eprintln!(
            "errordash: input doesn't look like compiler JSON \
             — did you forget `--message-format=json`?"
        );
        // fall through and still print the (zeroed) summary
    }

    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = writeln!(
        out,
        "errordash: {} error(s), {} warning(s) ({} lines skipped)",
        result.error_count(),
        result.warning_count(),
        result.skipped_lines,
    );
}

fn print_usage() {
    eprintln!(
        "errordash — collect Rust build diagnostics from piped compiler JSON.\n\n\
         Usage:\n  \
         cargo check --message-format=json | errordash\n  \
         rustc --error-format=json foo.rs 2>&1 | errordash\n\n\
         Reads NDJSON from stdin; nothing was piped in."
    );
}
