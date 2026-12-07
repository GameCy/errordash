# errordash::model

## Purpose and intent

Define the data concepts `errordash` works with. This module owns the *shape* of
a diagnostic — both the tolerant raw structs that mirror the compiler/cargo JSON
and the single normalized `Diagnostic` value every other module consumes. Its
goal is producer-independence: callers never need to know whether a diagnostic
arrived as a raw `rustc` object or wrapped in a cargo envelope.

## Responsibilities

- Model the subset of the compiler JSON that `errordash` needs: level, message,
  code, the primary span, and the rendered block.
- Provide the tolerant deserialization structs for both envelope shapes
  (`CargoEnvelope` wrapping a `RawDiagnostic`, and a top-level `RawDiagnostic`).
- Normalize a raw diagnostic into the producer-agnostic `Diagnostic`.
- Model deduplication: the identity that makes two diagnostics "the same error"
  and the `DedupedDiagnostic` value that carries every distinct location.

## Behavioral contract

- A `Diagnostic` exposes: `level`, `message`, `code`, `primary_span`, `rendered`.
- `is_error` is true for level `error` and for the internal-compiler-error level;
  `is_warning` is true only for level `warning`.
- `to_json` produces the stable normalized object (`level`, `message`, `code`,
  `file`, `line`, `column`, `rendered`), with `null` for absent values.
- Normalization keeps the **first** span with `is_primary == true`; an empty code
  string is normalized to `None`.
- Deduplication groups diagnostics that share `(code, message, level, primary
  file)` and merges their distinct primary spans into `locations`.

## Rules and invariants

- `level` is stored as a raw string, never a closed enum: the compiler may add
  level values, and an unknown level must still parse.
- Raw deserialization is forward-compatible: unknown fields are ignored and
  optional values are modeled as `Option`/defaulted.
- Deduplication identity includes the primary file, so identical messages in
  different files stay distinct.
- A repeated identical span is not added twice to a deduplicated entry.

## Behavioral edge cases

- A diagnostic with no primary span is valid and normalizes with
  `primary_span == None`; its JSON `file/line/column` are `null`.
- A top-level diagnostic (e.g. a note) normalizes the same way; level-based
  selection happens in `collect`, not here.
- Deduplicated output order is **not guaranteed** (the grouping structure does
  not preserve input order); callers must not rely on order across a dedup pass.

## Test reporting

The test-reporting model (a test record, its status, the target it ran under,
and the assembled report) lives in `testcollector`, not here, so this module stays
focused on build diagnostics. The two models are the two currencies the tool
carries: a normalized `Diagnostic` for build output and a `TestRecord` for test
execution. They share one convention — the status/level is a raw string, never a
closed enum, so an unknown value still parses. See
[testcollector.md](testcollector.md).

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/model.rs` (cfg(test) module `tests`)
