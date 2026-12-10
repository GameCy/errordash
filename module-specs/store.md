# errordash::store

## Purpose and intent

Persist a captured pool of diagnostics to disk ("dashes") so it can be queried
later without recompiling, and reload it by id. This module also owns workspace
root discovery and the default store location. Persistence is deliberately
best-effort: an unavailable store never aborts a capture.

## Responsibilities

- Define the on-disk dash schema (version, id, timestamp, root, source, stats,
  diagnostics).
- Save a pool under an auto-sequenced id or a caller-chosen id.
- Load a dash by id.
- Map ids to filenames and compute the next sequence id.
- Resolve the workspace root and the default store directory.

## Behavioral contract

- `save` writes a new dash with the next `D-NNN` id and returns the id, or `None`
  if the directory cannot be created or the write fails.
- `save_as` writes a dash under a caller-supplied id and returns success/failure.
- `load` returns `None` when the file is missing or unparseable.
- The stored dash body uses the same grouped-by-file JSON shape as
  `--format json` (version 2): `files` groups plus `unattributed`, with the
  diagnostic header (`version`, `id`, `created_at`, `root`, `source`, `stats`)
  on top. `Diagnostic` entries keep `rendered` for error context.
- `version: 1` dashes (flat `diagnostics` array) still load; new dashes are
  written as version 2.
- A dash records the workspace root captured at save time, so query-time
  `--workspace-only` can be replayed against the original build root.
- Ids with digits map to zero-padded `store-NNN.json` files (unpadded beyond
  999). Non-numeric ids are sanitized into a stable, loadable filename.
- The next id is `max(existing numeric suffix) + 1`, starting at `D-001`.
- The workspace root resolves in order: explicit override, `CARGO_MANIFEST_DIR`,
  `cargo locate-project --workspace`, then none.
- The default store directory is `<root>/target/.errordash`, falling back to
  `./target/.errordash` when no root is detected.

## Rules and invariants

- Store writes are atomic from the caller's perspective: either the id is
  returned after a successful write, or failure is reported and nothing usable
  is claimed.
- The id→filename mapping is symmetric: the sanitization used by `save_as` is
  the same mapping `load` resolves, so any caller id round-trips.
- Non-numeric dash files do not participate in the numeric sequence.
- Persistence failures degrade gracefully; callers continue without a dash.

## Behavioral edge cases

- Saving into a directory that cannot be created returns failure rather than
  panicking.
- `D-017`, `017`, and `17` all resolve to the same file.
- An id with no digits (e.g. `crates/foo`) still produces a unique, loadable
  file.
- Dashes live under `target`, so they are removed by `cargo clean`; a missing
  dash simply means "recapture".
- The `source` field is currently always the literal `stdin`.

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/store.rs` (cfg(test) module `tests`)
