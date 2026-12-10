# errordash::filter

## Purpose and intent

Decide which normalized diagnostics survive a query. Filtering is
producer-agnostic and structured around one rule that is easy to reason about:
different filter *types* combine with AND, while multiple values within one type
combine with OR. This module also owns path-containment logic used by
`--workspace-only`.

## Responsibilities

- Hold the resolved filter configuration (codes, exclusions, files, message
  matches, regexes, level selection, workspace root).
- Build a single combined predicate over [`model::FilterTarget`](model.md)
  (diagnostics or test records) from that configuration.
- Apply the predicate to a list while preserving order.
- Provide file-pattern matching (glob or substring) and robust workspace-root
  containment.

## Behavioral contract

- Exclusion is evaluated before inclusion: a code named by `--exclude-code` is
  dropped even if `--code` would have kept it.
- When a code filter is active, only diagnostics with a matching code survive.
- When a file filter is active, a diagnostic must have a primary span whose file
  matches at least one pattern (glob when the pattern contains a glob
  metacharacter, otherwise a case-sensitive substring).
- Level selection keeps **errors by default and hides warnings**; warnings are
  opt-in via `--warnings`, and errors can be dropped via `--no-errors`.
- When a workspace root is set, a diagnostic must have a primary span inside
  that root.
- Message matching uses the diagnostic message plus its rendered text. Regex
  matches and substring matches are combined with OR; `match_all` makes the
  *substrings* require all rather than any.
- A configuration with no code/file/match/workspace filters still applies the
  level selection (it is not a pass-through of warnings).
- Applying a filter preserves input order.

## Rules and invariants

- AND across filter types, OR within a type.
- One generic `apply<T: FilterTarget>` serves diagnostics and test records. The
  capability traits ([`Located`], [`Searchable`], and the `FilterTarget` code/
  level hooks) live in [model.md](model.md); there is no separate test filter.
  Code/level/workspace filters apply only to build diagnostics
  (`FilterTarget::is_diagnostic`); file/match filters apply to both.
- The level selection is two independent toggles: **errors** (default on) and
  **warnings** (default off). `--warnings` turns warnings on; `--no-errors`
  turns errors off. `--no-errors` *without* `--warnings` selects nothing and
  yields empty output.
- Only errors and warnings are ever retained upstream, so there are no other
  selectable levels. The selection applies to the human formats and to
  `--json-out` / `--dash-id` queries; it never applies to the tests block.
- The level selection (and every filter) affects only the formatted/queried
  **output**; it never reduces what is **stored**. Capture always persists the
  full errors + warnings pool, so a later `--dash-id … --warnings` query shows
  warnings with no recapture.
- `apply_tests` is a library helper for filtering a record list; the binary does
  **not** filter test records (diagnostic filters, `--dedup`, `--limit`, and
  `--first` affect diagnostics only). For a record only a `file` filter (matches
  the failure source file) and a `message` filter (matches message + name) are
  meaningful; code/level/workspace filters are ignored, and `limit`/`first`
  truncate after filtering. See [testcollector.md](testcollector.md).
- A diagnostic without a primary span cannot satisfy a file filter or a
  workspace-root filter and is therefore dropped when those are active.
- Path containment resolves `.`/`..` without touching the filesystem and treats
  a path equal to the root as *not* inside (containment requires being strictly
  below the root).
- Glob patterns that fail to compile match nothing rather than erroring.
- Regexes are expected pre-compiled; invalid-pattern handling (skip + warn) is
  the CLI's responsibility.

## Behavioral edge cases

- Relative diagnostic paths are anchored to the workspace root before
  containment, mirroring builds run from the workspace root.
- Absolute paths under a different tree are excluded; sibling prefixes that only
  share a byte prefix (e.g. `projx` vs `proj`) are not treated as contained.
- A `.cargo` registry path physically under the root is considered inside; a
  genuinely external path is not.
- `match_all` with no substring patterns is a harmless no-op; regex matching is
  not affected by `match_all`.

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/filter.rs` (cfg(test) module `tests`)
