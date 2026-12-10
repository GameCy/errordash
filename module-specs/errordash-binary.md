# errordash (binary)

## Purpose and intent

Be a thin command-line shell over the library: translate flags, choose between
capture and query mode, and print results. All diagnostic/test logic lives in the
library; the binary only wires input/output and user messaging.

## Responsibilities

- Parse the command-line flags (filters, formats, store location, query id).
- Choose the full diagnostic pool source: piped stdin (capture) or a stored dash
  (query).
- Resolve the store directory and the workspace root for filtering.
- Print input-sanity hints and non-fatal warnings to stderr.
- Write the formatted result (human or JSON) to stdout.

## Behavioral contract

- Capture mode (default) reads NDJSON from stdin; it guards against an
  interactive terminal (printing usage instead of blocking).
- Query mode (`--dash-id`) loads a stored dash and ignores stdin; a missing dash
  prints an error and returns without output.
- The full pool (errors plus warnings) is persisted in capture mode unless
  storing is disabled or the pool is empty; the dash id is reported on stderr.
- Filter flags map to the library filter configuration; an invalid regex is
  skipped with a warning rather than aborting.
- Capture always scans the stream for both compiler JSON and human test-harness
  text. There is **no** test-only mode and no `--tests`/`--tests-summary` flag.
- Human output: `--format rendered|compact` (default `rendered`) renders
  diagnostics; a tests block is appended when tests were parsed. Default tests
  block = one totals line; `--by-module` expands it to per-module/per-target
  analytics.
- `--json-out` emits one JSON document for **all** output (diagnostics and, when
  present, tests); it overrides `--format`.
- If a human format has nothing to render (0 errors, warnings hidden), a one-line
  total-pool status is printed instead of an empty body, so a clean run is never
  silent.
- Level (noise) selection defaults to **errors only**. `--warnings` additionally
  prints warnings; `--no-errors` suppresses errors (combine `--no-errors
  --warnings` for warnings only). The selection is **output-only** — it applies to
  the human formats, `--json-out`, and `--dash-id` queries but never reduces what
  is stored. There is no `--level` flag and no `--format summary`.
- `--workspace-only` prefers an explicit root, then the dash's captured root (in
  query mode), then live detection; if no root can be resolved the filter is
  disabled with a warning.
- Results go to stdout; hints/warnings go to stderr.
- The process exits `0` on normal runs.

## Rules and invariants

- No parsing, filtering, dedup, or formatting logic may live in the binary.
- Flags must precede the pipe (they belong to `errordash`, not `cargo`).
- Query mode never mutates the store and never reports test results (they are not
  stored).
- Diagnostic filters, `--dedup`, `--limit`, and `--first` affect diagnostics only;
  the tests block always reports the full parsed run.
- `--by-module` affects both the human tests block and the `--json-out` tests
  section.
- Input hints and the workspace drop-all warning are advisory; they do not change
  the exit code.

## Behavioral edge cases

- Piping zero bytes yields an empty-stream hint.
- Input that contains no recognized envelope yields a "did you forget
  `--message-format=json`?" hint.
- A workspace-only filter that keeps nothing prints a warning suggesting
  `--root`.
- A dash id that cannot be loaded prints an error and produces no stdout.
- `--json-out` on a diagnostics-only stream omits the `tests` key.

## Child modules

None.

## References

- `/home/mastros/Desktop/arx/errordash/src/main.rs`
- `/home/mastros/Desktop/arx/errordash/ReadMe.md`
