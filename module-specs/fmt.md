# errordash::fmt

## Purpose and intent

Render a filtered (and optionally deduplicated) diagnostic list, and the test
report, into human- or machine-facing text. Formatting is a pure presentation
concern: it consumes already-selected results plus collection metadata and emits
text. It never filters or mutates the diagnostic set.

## Responsibilities

- Render the human diagnostic formats (`rendered`, `compact`).
- Render the grouped-by-file diagnostics JSON (library `Format::Json`).
- Render the `--json-out` envelope covering diagnostics **and** tests.
- Render the tests block: totals by default, per-module/per-target analytics with
  `by_module`.
- Supply the one-line diagnostics status when there is nothing to render.
- Optionally strip ANSI escape codes.

## Behavioral contract

- `rendered` prints each diagnostic's verbatim `rendered` block, falling back to
  a compact line when no rendered block exists. With `--dedup`, multiple
  locations are listed beneath the representative diagnostic.
- `compact` prints one line per diagnostic in `file:line:col LEVEL CODE message`
  form, using `-` for a missing location or code.
- `json` prints a pretty **grouped-by-file** object (see [model.md](model.md)):
  one `files` entry per primary file with its diagnostics, plus an
  `unattributed` list, and a `locations` array on deduplicated entries. Each
  diagnostic is one line with inline `diag`/`span` tuples; `rendered` is kept.
- `render_json_output` wraps the diagnostics JSON and an optional test report in
  one envelope `{ "diagnostics": {…}, "tests": {…}? }`. `tests` is omitted when
  no test records were parsed. The diagnostics JSON is embedded verbatim so its
  inline tuples survive.
- `render_tests_summary(report, by_module)` prints a single totals line by
  default; with `by_module` it prints a row per module and per target plus grand
  totals (when more than one module is listed). It always reports the full parsed
  run.
- `render_status_line` supplies a one-line total-pool status for an empty human
  body: `errordash: E error(s), W warning(s) (N lines skipped)`, plus a
  hidden-warnings hint when warnings exist but `--warnings` was not passed.
- `no_ansi` strips escape codes from the final body.

## Rules and invariants

- The `json` format groups by the displayed entries' primary file, preserving
  first-appearance order of files and entry order within a file. Filtering and
  truncation are reflected in the grouped output.
- Diagnostics without a primary span go to `unattributed` in JSON.
- The diagnostics status line (when used) reports the **total collected pool**,
  not the filtered slice.
- The tests block is derived from the **full parsed run**; diagnostic filters,
  `--dedup`, `--limit`, and `--first` do not narrow it.
- There is no `summary` format; the former code/file histogram output is gone.
- Formatting consumes `DedupedDiagnostic` values; single-entry results are the
  common case (empty `locations`).

## Behavioral edge cases

- A rendered block lacking a trailing newline is normalized to end with one.
- `render_json_output` with no test report emits only the `diagnostics` key.
- `by_module` with a single module omits the grand-totals line but still lists
  the module and target rows.
- Incomplete targets are appended to the tests block when present.

## References

- `/home/mastros/Desktop/arx/errordash/src/fmt.rs` (cfg(test) module `tests`)
- `testcollector` — [testcollector.md](testcollector.md)
- `model` — [model.md](model.md)