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
- `errordash (binary)` — [errordash-binary.md](errordash-binary.md)

## Cross-module rules

- The normalized diagnostic from `model` is the shared currency between `parse`,
  `collect`, `filter`, `fmt`, and `store`; no module re-derives its own shape.
- Parsing is tolerant and line-oriented; collection never aborts on bad input.
- Filtering uses AND across filter types and OR within a type; file/workspace
  filters require a primary span.
- The `pipeline` owns stage ordering (filter → truncate → dedup → render) and the
  single-call capture helper, so the library and binary cannot diverge.
- Storage is best-effort and lives under `target`, so dashes are disposable.

## References

- `/home/mastros/Desktop/arx/errordash/ReadMe.md`
- `/home/mastros/Desktop/arx/errordash/src/lib.rs`
