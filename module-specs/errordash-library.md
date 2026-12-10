# errordash (library)

## Purpose and intent

Hold all of `errordash`'s logic so it can be used in-process by consumers (agents,
CI, `arx`) as well as by the thin binary. The library accepts the compiler's piped
JSON in either envelope shape, normalizes it, and exposes collection, filtering,
formatting, workspace-root discovery, and diagnostics persistence behind a small
public surface.

## Responsibilities

- Parse both compiler envelope shapes into one producer-agnostic diagnostic.
- Collect build errors and warnings with skipped-line accounting.
- Filter, deduplicate, and render diagnostics in stable formats.
- Persist and reload diagnostic pools ("dashes").
- Expose the shared pipeline and capture helper so consumers get identical
  behavior without reimplementing the ordering rules.
- Expose test collection: the same one-pass collection yields test records
  alongside diagnostics, and the formatter renders their totals/analytics.

## Behavioral contract

- Consumers feed a `BufRead` (typically stdin) into collection; the library does
  not spawn the compiler.
- Normalized diagnostics are the single currency: parsing produces them,
  collection stores them, filtering selects them, formatting renders them, and
  the store persists them.
- Test records are collected in the same pass as diagnostics
  (`collect_run_from_reader`) and rendered as a separate report; diagnostics and
  tests are both always on, with no test-only mode.
- `capture` collects and persists in one call, returning the dash id and the
  full pool (or nothing for an empty stream).
- `run` applies the fixed filter → truncate → dedup → render pipeline for
  diagnostics.
- `collect_from_reader` (diagnostics-only) and `collect_run_from_reader`
  (diagnostics + tests) both drive the one shared read loop (`stream::drive`).
- Public re-exports are the integration surface; internal modules stay
  reachable but consumers should prefer the re-exports. Nothing is re-exported
  that the tool does not use.

## Rules and invariants

- All parsing is tolerant and line-oriented; no input can abort collection.
- The library never exits the process and never panics on malformed input.
- Filter semantics are fixed: AND across filter types, OR within a type.
- Pipeline ordering is owned here, not by callers.
- Store operations are best-effort and report failure by returning `None` rather
  than erroring.

## Behavioral edge cases

- A clean incremental build may emit no diagnostics, which is indistinguishable
  from "nothing recompiled"; callers force a rebuild when they need the full set.
- A dash may be missing after `cargo clean`; consumers recapture.
- An empty diagnostic pool produces no capture id.

## Child modules

- `collect` — [collect.md](collect.md)
- `filter` — [filter.md](filter.md)
- `fmt` — [fmt.md](fmt.md)
- `model` — [model.md](model.md)
- `parse` — [parse.md](parse.md)
- `pipeline` — [pipeline.md](pipeline.md)
- `store` — [store.md](store.md)
- `stream` — [stream.md](stream.md)
- `testcollector` — [testcollector.md](testcollector.md)

## References

- `/home/mastros/Desktop/arx/errordash/src/lib.rs`
- `/home/mastros/Desktop/arx/errordash/ReadMe.md`
