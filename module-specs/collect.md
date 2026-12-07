# errordash::collect

## Purpose and intent

Drive a whole NDJSON stream and gather the build's diagnostics. Collection is
where per-line classification becomes a build result: errors and warnings are
retained, everything else is counted, and the counts enable the
"forgot `--message-format=json`" hints. It performs no filtering or rendering.

## Responsibilities

- Iterate a `BufRead` line by line and classify each line via `parse`.
- Retain error-level and warning-level diagnostics in separate lists.
- Track total non-empty lines, recognized envelopes, and skipped lines.
- Expose the input-sanity predicates used to decide whether to print hints.

## Behavioral contract

- `BuildDiagnostics` carries `errors`, `warnings`, `skipped_lines`,
  `total_lines`, and `recognized_lines`, with convenience count accessors.
- Error diagnostics (including internal compiler errors) go to `errors`;
  warnings go to `warnings`; any other recognized diagnostic level is dropped
  but still counts as recognized.
- A recognized non-diagnostic envelope increments both `recognized_lines` and
  `skipped_lines`.
- An unrecognized line increments only `skipped_lines` (and `total_lines`).
- `looks_like_non_json_input` is true when at least one line was read but no
  recognized envelope was seen.
- `is_empty_input` is true when no non-empty lines were read.
- A read error ends ingestion gracefully as if the stream ended.

## Rules and invariants

- Blank lines are ignored entirely: they do not increment `total_lines` and are
  not counted as skipped.
- `total_lines` counts non-empty lines only.
- Ingestion is best-effort and never aborts on a bad line.
- Only errors and warnings are retained; this module does not retain notes or
  other levels.

## Behavioral edge cases

- An empty stream yields zero counts and both predicate flags in the correct
  state (`is_empty_input` true, `looks_like_non_json_input` false).
- A stream of only human text (no envelopes) flips `looks_like_non_json_input`,
  signalling the missing JSON flag.
- A recognized but non-error/non-warning diagnostic is neither an error nor
  "skipped noise" for the purposes of the skipped count.

## Test reporting

`collect` keeps the diagnostic behavior above unchanged, but it no longer owns
the read loop. `collect_from_reader` delegates to the shared router
[`stream::drive`](stream.md) with no test bucket, and `BuildDiagnostics` exposes
the per-kind absorb methods (`note_diagnostic`, `note_known_non_diagnostic`,
`note_skipped`) the router calls. In test-reporting mode the same router drives
the same bucket **and** a `TestCollector`, so one pass retains the build
diagnostics and builds the ordered test records. The record/attribution rules
live in [testcollector.md](testcollector.md), and the routing lives in
[stream.md](stream.md); `collect` stays thin. Diagnostics gathered in test mode
are identical to diagnostics gathered without it.

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/collect.rs` (cfg(test) module `tests`)
- `stream` — [stream.md](stream.md)
