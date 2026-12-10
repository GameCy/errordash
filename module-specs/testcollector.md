# errordash::testcollector

## Purpose and intent

Own test collection. When tests run, the harness writes human-readable text
onto the same stream as the compiler's NDJSON diagnostics. `testcollector`
classifies those human lines, collects one record per executed test, and
assembles a report. It is the test-mode analog of `model` + `collect`: it turns
the human text of a mixed stream into test records while the build diagnostics
continue to flow through `parse`/`collect` unchanged.

Capture always drives this collector alongside the diagnostics. There is no
test-only mode; the collected report feeds the default tests block and the
`--json-out` `tests` section.

A `TestRecord` reuses the common model: its `target` is a
[`model::SourcePath`](model.md), its failure location is a
[`model::Span`](model.md) (a point span), and it implements `Located`,
`Searchable`, and `FilterTarget` so the shared filter applies to records too.

The module is split by the **data each part operates on**:

- `model` — the value types (a record, its status, the target kind, the counts
  summary and the report) and the behavior that belongs to them. Nothing here
  reads a stream.
- `classify` — reading text (a `&str` line, or a panic block's `&[String]`) and
  yielding classified values. This is where the harness shapes are known.
- `collector` — the `TestCollector` state machine: it consumes already-classified
  *text* lines and accumulates the ordered records, the active target, and any
  open panic block.

The module does **not** read the stream and does **not** count diagnostic lines;
`stream::drive` owns the single read loop and routes lines here.

## Responsibilities

- Model the test-record concepts; derive `module`/`target`; compute the summary,
  `success`, and `incomplete_targets`.
- Classify one human-harness line into a target banner, a `running N tests`
  marker, a per-test result, a panic-block header, or the terminal
  `test result:` line; parse panic location/message.
- Accumulate test records in stream order, tracking the active target, and mark
  unfinished targets incomplete at end-of-stream.

## Behavioral contract

- **Status** is `passed`, `failed`, `ignored`, or `measured`, stored as a raw
  string (forward compatible). A `measured` status is never a failure.
- A **record** carries `name`, `module`, `target`, `status`, optional
  `ignored_reason`, optional panic `message`, and optional `file`/`line`/`column`.
  Its JSON has `null` for absent values.
- **Module derivation**: drop the final `::` segment of the name when a prefix
  exists; otherwise the module is the target (integration/doc) or `(root)`
  (unit/unknown).
- **Target attribution**: a cargo banner names the running target — unit tests
  use the crate source file, integration tests the test file, doc tests the
  crate. When no banner is recognized the target is `unknown` and a prefix-less
  unit name maps to `(root)`.
- **Same name, two targets** yields two distinct records, in stream order.
- A failed record carries the captured panic message and, when present, the
  panic `file`/`line`/`column`.
- An ignored record carries its reason when the harness surfaced one inline; an
  ignored test is never `failed`.
- A target that started (a banner or a `running N tests` marker) but produced no
  terminal `test result:` line is **incomplete**.
- **Success** is false if and only if some record failed or some target is
  incomplete.
- `collector::observe` reports whether a text line was recognized, so the router
  can apply skipped-line accounting; `collector::finish` performs the
  end-of-stream flush (finalize a dangling panic block, compute incomplete
  targets) and is idempotent.

## Rules and invariants

- Classification is total: blank, malformed, and unknown lines are skipped and
  never abort the run; no input panics.
- Recognized harness shapes: `test <name> ... ok|FAILED|ignored|measured`, the
  target banner that names the running test binary/source, the panic-block
  header `---- <name> stdout ----`, the panic message + location line, and the
  terminal `test result:` line.
- The summary and `success` are **derived** from the records, not stored; the
  report stores only the records and the incomplete-target list.
- Records are kept in stream order; filtering preserves that order.
- Test results are never persisted to the store.

## Behavioral edge cases

- An unknown status token that still reads as measured/bench maps to `measured`,
  never a failure.
- A target with zero tests still emits a terminal `test result:` line, so
  "started without a result line" reliably means crashed/aborted.
- A panic block whose location cannot be parsed still yields the record (as
  `failed`); only `file`/`line`/`column` are left absent.
- Doc-test names (`<file> - <name> (line N)`) contain no `::`, so their module is
  the crate target.

## Child modules

- `model` (values) — the record, status, target kind, counts, summary, report.
- `classify` (text → values) — harness line/panic classification.
- `collector` (text lines → state) — the `TestCollector` state machine.

## References

- `/home/mastros/Desktop/arx/errordash/src/testcollector/`
