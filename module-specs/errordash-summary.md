# errordash

## Purpose and intent

A Rust build-diagnostics tool: it reads the compiler's piped JSON, collects the
build's errors and warnings, and filters/renders/ persists them in stable forms.
A library holds the logic and a thin binary provides the CLI.

## Module map

- `errordash (library)` — [errordash-library.md](errordash-library.md)
- `collect` — [collect.md](collect.md)
- `filter` — [filter.md](filter.md)
- `fmt` — [fmt.md](fmt.md)
- `model` — [model.md](model.md)
- `parse` — [parse.md](parse.md)
- `store` — [store.md](store.md)
- `pipeline` — [pipeline.md](pipeline.md)
- `stream` — [stream.md](stream.md)
- `testcollector` — [testcollector.md](testcollector.md)
- `errordash (binary)` — [errordash-binary.md](errordash-binary.md)

## Cross-module rules

- The normalized diagnostic from `model` is the shared currency between `parse`,
  `collect`, `filter`, `fmt`, and `store`; no module re-derives its own shape.
- The serialized diagnostic JSON (both `--format json` and the dash) is grouped
  by primary file with inline `diag`/`span` tuples; `unattributed` holds spanless
  diagnostics and `rendered` is retained for context (see [model.md](model.md)).
- The test record from `testcollector` is the test-mode analog of the normalized
  diagnostic: `testcollector` presents records, `filter` selects them, `fmt`
  renders the report. The JSON/text discrimination and target attribution live
  in exactly one place (`testcollector`).
- There is exactly one input read loop: `stream::drive`. Diagnostics-only
  collection and combined diagnostics+tests collection both delegate to it, so
  the two paths cannot drift; `drive` finishes every consumer at end-of-stream.
- Parsing is tolerant and line-oriented; collection never aborts on bad input.
- Filtering uses AND across filter types and OR within a type; file/workspace
  filters require a primary span (diagnostics) or a failure `file` (records).
- Noise reduction is the default: the level selection keeps **errors only** and
  hides warnings unless `--warnings` is given (`--no-errors` hides errors). The
  rule lives in `filter`, applies to all formats and dash queries, and affects
  only the **output** — the stored dash always keeps the full errors+warnings pool.
- The `pipeline` owns diagnostic stage ordering (filter → truncate → dedup →
  render) and the single-call capture helper; test collection shares the one
  input pass but renders separately, so the library and binary cannot diverge.
- There is no `summary` format. Default human output reports a diagnostics totals
  line when nothing renders, and a tests block (totals by default, `--by-module`
  for analytics) when tests were parsed. `--json-out` wraps diagnostics + tests in
  one document.
- Storage is best-effort and lives under `target`, so dashes are disposable;
  test results are never persisted.

## References

- `/home/mastros/Desktop/arx/errordash/ReadMe.md`
- `/home/mastros/Desktop/arx/errordash/src/lib.rs`
