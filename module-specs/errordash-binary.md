# errordash (binary)

## Purpose and intent

Be a thin command-line shell over the library: translate flags, choose between
capture and query mode, and print results. All diagnostic logic lives in the
library; the binary only wires input/output and user messaging.

## Responsibilities

- Parse the command-line flags (filters, formats, store location, query id).
- Choose the full diagnostic pool source: piped stdin (capture) or a stored dash
  (query).
- Resolve the store directory and the workspace root for filtering.
- Print input-sanity hints and non-fatal warnings to stderr.
- Write the formatted result to stdout.

## Behavioral contract

- Capture mode (default) reads NDJSON from stdin; it guards against an
  interactive terminal (printing usage instead of blocking).
- Query mode (`--dash-id`) loads a stored dash and ignores stdin; a missing dash
  prints an error and returns without output.
- The full pool (errors plus warnings) is persisted in capture mode unless
  storing is disabled or the pool is empty; the dash id is reported on stderr.
- Filter flags map to the library filter configuration; an invalid regex is
  skipped with a warning rather than aborting.
- `--workspace-only` prefers an explicit root, then the dash's captured root (in
  query mode), then live detection; if no root can be resolved the filter is
  disabled with a warning.
- Results go to stdout; hints/warnings go to stderr.
- The process exits `0` on normal runs.

## Rules and invariants

- No parsing, filtering, dedup, or formatting logic may live in the binary.
- Flags must precede the pipe (they belong to `errordash`, not `cargo`).
- Query mode never mutates the store.
- Input hints and the workspace drop-all warning are advisory; they do not change
  the exit code.

## Behavioral edge cases

- Piping zero bytes yields an empty-stream hint.
- Input that contains no recognized envelope yields a "did you forget
  `--message-format=json`?" hint.
- A workspace-only filter that keeps nothing prints a warning suggesting
  `--root`.
- A dash id that cannot be loaded prints an error and produces no stdout.

## Test reporting

Two flags select test-reporting mode:

- `--tests` enables it: read the same stdin stream, discriminate JSON
  diagnostics from human test-harness text, and write the test report.
- `--tests-summary` writes the human summary instead of the JSON report and
  implies `--tests`.

In test mode the binary shares the `pipeline` test-mode entry point with the
library, so output is identical. Results still go to stdout, hints/warnings to
stderr, and the exit code stays `0`. Test mode neither reads a dash nor writes
one. Without either flag the binary behaves exactly as before.

## Child modules

None.

## References

- `/home/mastros/Desktop/arx/errordash/src/main.rs`
- `/home/mastros/Desktop/arx/errordash/ReadMe.md`
