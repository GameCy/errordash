# errordash::fmt

## Purpose and intent

Render a filtered (and optionally deduplicated) diagnostic list into one of the
human- or machine-facing output formats. Formatting is a pure presentation
concern: it consumes already-selected results plus collection metadata and emits
text. It never filters or mutates the diagnostic set.

## Responsibilities

- Provide the output formats: rendered, compact, JSON, and summary.
- Render deduplicated entries, including their aggregated locations when more
  than one exists.
- Optionally strip ANSI escape codes.
- Build the summary's counts and histograms from the same result slice that is
  displayed.

## Behavioral contract

- `rendered` prints each diagnostic's verbatim `rendered` block, falling back to
  a compact line when no rendered block exists.
- `compact` prints one line per diagnostic in `file:line:col LEVEL CODE message`
  form, using `-` for a missing location or code.
- `json` prints a pretty stable array of normalized objects; each object gains a
  `locations` array only when the entry has more than one location.
- `summary` prints a header with error/warning counts and skipped-line count,
  followed by a by-code histogram and a by-file histogram.
- When a deduplicated entry has multiple locations, rendered and compact output
  list those locations beneath the representative diagnostic.
- `no_ansi` strips escape codes from the final body.

## Rules and invariants

- The summary header counts are derived from the *same* displayed results slice
  as the histograms, so the header can never disagree with the histograms after
  filtering or deduplication.
- Histograms are ordered deterministically (by code and by file).
- Diagnostics without a code are bucketed under a `<none>` label; diagnostics
  without a primary span contribute to no by-file bucket.
- Formatting consumes `DedupedDiagnostic` values; single-entry results are the
  common case (empty `locations`).

## Behavioral edge cases

- An empty result yields an empty body for rendered/compact/json and a
  zero-count summary with no histogram rows.
- A rendered block lacking a trailing newline is normalized to end with one.
- Diagnostics absent from the histogram (no code / no span) still appear in the
  counts derived from the results.

## Test reporting

In test-reporting mode, formatting renders a `TestReport` rather than a
diagnostic list:

- the default is a stable JSON report object with `tests`, `summary`
  (`by_module`, `by_target`, `totals`), `incomplete_targets`, and a `success`
  boolean;
- `--tests-summary` renders a human summary that names each module with its
  passed/failed/ignored/measured counts and its target counts, and prints grand
  totals only when more than one module is listed.

`success` is false if and only if some record failed or some target is
incomplete. `--no-ansi` still strips escape codes. See
[testcollector.md](testcollector.md).

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/fmt.rs` (cfg(test) module `tests`)
