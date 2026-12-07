# errordash::parse

## Purpose and intent

Turn a single line of compiler NDJSON into a classified result. This module is
the only place that knows the two envelope shapes (`cargo` `reason` envelopes and
raw `rustc` `$message_type` objects); everything downstream works with the
normalized `Diagnostic` from `model`. The parser is intentionally total: any line
it cannot make sense of becomes an "unrecognized" outcome rather than an error.

## Responsibilities

- Classify one line as a normalized diagnostic, a recognized non-diagnostic
  envelope, or unrecognized input.
- Detect and unwrap the two producer envelope shapes.
- Anchor cargo diagnostics whose `file_name` is relative to the member crate's
  `manifest_path` directory.
- Expose a convenience entry point that yields only diagnostics.

## Behavioral contract

- `classify_line` never fails. Blank lines, non-JSON text, JSON arrays, and JSON
  objects with no known tag all classify as unrecognized.
- A cargo `reason == "compiler-message"` line deserializes into `CargoEnvelope`;
  its nested message normalizes into a `Diagnostic`. A missing nested message is
  a recognized non-diagnostic. A malformed envelope is unrecognized.
- Any other cargo `reason` value is a recognized non-diagnostic.
- A raw `$message_type == "diagnostic"` line normalizes directly. Any other
  `$message_type` value is a recognized non-diagnostic.
- For cargo diagnostics carrying both a `manifest_path` and a primary span, the
  span's `file_name` is resolved against the directory containing
  `manifest_path`. An already-absolute `file_name` is left unchanged; a relative
  one is anchored to the member crate.
- `parse_line` returns `Some` only for the diagnostic outcome.

## Rules and invariants

- Envelope detection prefers the cargo `reason` tag, then the raw
  `$message_type` tag; an object without either is unrecognized.
- Only cargo diagnostics receive `manifest_path` path resolution; raw `rustc`
  input has no such anchor and keeps its compiler-emitted path.
- Parsing is line-oriented: each line is an independent JSON value, never a
  stream-level deserialize.
- Unknown fields and novel level strings must not break classification.

## Behavioral edge cases

- Empty / whitespace-only lines and unparseable JSON are unrecognized, not
  fatal.
- A `compiler-message` envelope with a null/missing `message` is recognized but
  carries no diagnostic.
- Raw rustc relative paths are preserved verbatim (root anchoring, if any, is a
  filtering concern, not a parsing one).
- A diagnostic with an unfamiliar level still parses and normalizes.

## Test reporting

`parse` stays diagnostic-only. In test-reporting mode the JSON/text
discrimination is automatic and one-directional: the [`stream`](stream.md) router
first offers a line to this module's `classify_line`; a recognized compiler/cargo
envelope (diagnostic or known-non-diagnostic) is build output, and a line that
`classify_line` calls unrecognized is then offered to `testcollector`'s
human-harness classifier. A line that parses as neither an envelope nor a known
harness shape is skipped, never fatal. The harness shapes are owned by
[testcollector.md](testcollector.md).

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/parse.rs` (cfg(test) module `tests`)
