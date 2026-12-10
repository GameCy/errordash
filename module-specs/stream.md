# errordash::stream

## Purpose and intent

Own the **single input read loop**. Build diagnostics and test records come from
the same piped stream, so the read loop must have exactly one owner to keep
their line accounting consistent. `stream::drive` reads the stream once,
classifies each line as compiler JSON or human text, and routes it to the
buckets it was handed. It also owns the stream lifecycle, finishing every
consumer when the stream ends.

## Responsibilities

- Read the input `BufRead` line by line.
- Classify each non-empty line via `parse::classify_line`.
- Route a recognized envelope to the diagnostics bucket and an unrecognized
  (human) line to the test bucket when one is present.
- Own the diagnostic line accounting (`total_lines`, and — through the
  diagnostics bucket — `recognized_lines`/`skipped_lines`).
- At end-of-stream, call `finish()` on every consumer that has pending state.

## Behavioral contract

- Signature: `drive<R: BufRead>(reader, diagnostics: &mut BuildDiagnostics, tests: Option<&mut TestCollector>)`.
- Blank/whitespace-only lines are ignored entirely (they do not count toward
  `total_lines`).
- A line that `classify_line` reports as a diagnostic is absorbed by the
  diagnostics bucket.
- A recognized non-diagnostic envelope is absorbed as recognized + skipped.
- An unrecognized line is offered to the test bucket when present; if the test
  bucket reports it consumed the line, it is not skipped; otherwise it is
  counted skipped.
- `None` for the test bucket is diagnostics-only collection: no text line is
  offered to a test collector, so the skipped-line accounting is byte-for-byte
  identical to the pre-router behavior. Capture mode, by contrast, always passes
  a test bucket (so `summary` can report tests); explicit test report modes use
  the same bucket.
- At end-of-stream the test bucket's `finish()` is called (finalize a dangling
  panic block, compute incomplete targets), so the caller cannot forget it.

## Rules and invariants

- This is the only place that reads the input stream;
  `collect::collect_from_reader` (diagnostics-only) and
  `collect::collect_run_from_reader` (diagnostics + tests) both go through it.
- The router owns the *combination* decisions (skipped counting depends on
  whether any bucket consumed a line); an individual bucket cannot decide them.
- Behavior on a bad line never aborts the run: a read error ends ingestion
  gracefully as if the stream ended.
- Diagnostics gathered with a test bucket present equal those gathered without
  it (the JSON path is identical).

## Behavioral edge cases

- An empty stream ends immediately and calls `finish()` on the test bucket (if
  any), which yields an empty report with `success == true`.
- Interleaved JSON and human text are both captured on the same pass, in stream
  order within each bucket.
- A stream starting with human text (no preceding JSON) is handled the same way.

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/stream.rs`
- `testcollector` — [testcollector.md](testcollector.md)
