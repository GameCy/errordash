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
- The test record from `testcollector` is the test-mode analog of the normalized
  diagnostic: `testcollector` presents records, `filter` selects them, `fmt`
  renders the report, and `pipeline` sequences the test-mode stages. The
  JSON/text discrimination and target attribution live in exactly one place
  (`testcollector`).
- There is exactly one input read loop: `stream::drive`. `collect` and the
  test-mode entry both delegate to it, so the diagnostic and test paths cannot
  drift; `drive` finishes every consumer at end-of-stream.
- Parsing is tolerant and line-oriented; collection never aborts on bad input.
- Filtering uses AND across filter types and OR within a type; file/workspace
  filters require a primary span (diagnostics) or a failure `file` (records).
- The `pipeline` owns stage ordering for both the diagnostic path (filter →
  truncate → dedup → render) and the test path (classify → collect → filter →
  truncate → report → render), plus the single-call capture helper and the
  shared test-mode entry, so the library and binary cannot diverge.
- Storage is best-effort and lives under `target`, so dashes are disposable;
  test results are never persisted.

## References

- `/home/mastros/Desktop/arx/errordash/ReadMe.md`
- `/home/mastros/Desktop/arx/errordash/src/lib.rs`
