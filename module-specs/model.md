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
- Own the **common model** shared across the crate: `SourcePath` (a file path),
  the `Span` location, and the `Located` / `Searchable` / `FilterTarget`
  capability traits.
- Normalize a raw diagnostic into the producer-agnostic `Diagnostic`.
- Model deduplication: the identity that makes two diagnostics "the same error"
  and the `DedupedDiagnostic` value that carries every distinct location.

## Behavioral contract

- A `Diagnostic` exposes: `level`, `message`, `code`, `primary_span`, `rendered`.
- `is_error` is true for level `error` and for the internal-compiler-error level;
  `is_warning` is true only for level `warning`.
- `to_json` produces a flat per-diagnostic object for convenience; it is **not**
  the wire schema.
- Normalization keeps the **first** span with `is_primary == true`; an empty code
  string is normalized to `None`.
- Deduplication groups diagnostics that share `(code, message, level, primary
  file)` and merges their distinct primary spans into `locations`.
- **Serialized JSON (version 2).** Diagnostics are serialized **grouped by
  primary file** to avoid repeating the path and span keys on every entry; the
  in-memory `Diagnostic` is unchanged and the grouped form is produced by
  `grouped`:

  ```json
  {
    "version": 2,
    "files": [
      {
        "file": "src/main.rs",
        "diagnostics": [
          { "diag": ["error", "E0308", "mismatched types"], "span": [3, 5, 3, 9], "rendered": "…" }
        ]
      }
    ],
    "unattributed": [
      { "diag": ["error", null, "internal compiler error"], "span": null, "rendered": "…" }
    ]
  }
  ```

  `diag` is the positional tuple `[level, code-or-null, message]`; `span` is
  `[line_start, column_start, line_end, column_end]` or `null`; `rendered` is the
  compiler block, kept for error context; `unattributed` holds diagnostics without
  a primary span; a deduplicated entry may add `locations` (span tuples, all under
  the group's file). The outer object is pretty-printed; each diagnostic stays on
  one line so the tuples remain readable.

## Rules and invariants

- `level` is stored as a raw string, never a closed enum: the compiler may add
  level values, and an unknown level must still parse.
- Raw deserialization is forward-compatible: unknown fields are ignored and
  optional values are modeled as `Option`/defaulted.
- Deduplication identity includes the primary file, so identical messages in
  different files stay distinct.
- A repeated identical span is not added twice to a deduplicated entry.
- The build model (`Diagnostic`) and the test model (`TestRecord`) are two
  separate currencies; the test model lives in `testcollector`, and both use a raw
  string for status/level (never a closed enum). See
  [testcollector.md](testcollector.md).
- The **common model** is shared, not duplicated: `Span.file_name` and
  `TestRecord.target` are `SourcePath`; `Span` is the one location type (test
  failures use a point span); and `Located` / `Searchable` / `FilterTarget` let
  one filter predicate serve both currencies.

## Behavioral edge cases

- A diagnostic with no primary span is valid and normalizes with
  `primary_span == None`; its JSON `span` is `null`.
- A top-level diagnostic (e.g. a note) normalizes the same way; level-based
  selection happens in `collect`, not here.
- Deduplicated output order is **not guaranteed** (the grouping structure does
  not preserve input order); callers must not rely on order across a dedup pass.

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/model.rs` (cfg(test) module `tests`)
