# errordash::pipeline

## Purpose and intent

Assemble the end-to-end transformation that the CLI and library consumers share:
filter, signal the workspace-drop case, truncate, deduplicate, and render. By
lifting this ordering into one place, every consumer gets identical behavior
instead of re-implementing the sequencing rules. This module also provides the
single-call capture helper that collects and persists in one step.

## Responsibilities

- Run the fixed pipeline: filter → workspace guard signal → limit/first →
  dedup → render.
- Report whether a workspace-only filter silently dropped everything.
- Provide `capture`, which collects a stream, combines errors and warnings, and
  persists the full pool, returning the dash id and pool.

## Behavioral contract

- Filtering is applied first; deduplication and truncation happen strictly after
  filtering.
- `first` selects one result and takes precedence over `limit`; otherwise
  `limit` caps the count.
- Deduplication runs after truncation and before rendering.
- `workspace_dropped_all` is true only when a workspace root was set, at least
  one diagnostic entered, and filtering kept none.
- `capture` returns `None` for an empty pool and writes no dash in that case;
  otherwise it returns the new dash id alongside the full pool.

## Rules and invariants

- The pipeline order is fixed; consumers must not reorder stages.
- Counts shown by the summary come from the post-filter, post-dedup results, not
  from raw collection totals.
- `capture` persists the full combined pool (errors plus warnings), not a
  filtered subset.
- The library `run` and the CLI share this exact pipeline so their behavior
  cannot drift.

## Behavioral edge cases

- A filter that drops all diagnostics while a workspace root is active raises
  the drop-all signal so callers can warn instead of silently emitting nothing.
- An empty stream produces no dash and no capture id.
- `first` on an empty result yields empty output rather than failing.

## Test reporting

A second pipeline is owned here for test-reporting mode:
**drive the stream → filter/truncate records → assemble report → render**. It is
exposed as the single public entry `run_test_mode`, which the binary calls, so
their report output cannot diverge. The diagnostic pipeline above is untouched
and remains the default; test mode is entered only when the caller explicitly
selects it. The read loop is shared with the diagnostic path via
[`stream::drive`](stream.md); the record rules live in
[testcollector.md](testcollector.md).

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/pipeline.rs` (cfg(test) module `tests`)
