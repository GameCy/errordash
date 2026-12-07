# errordash::filter

## Purpose and intent

Decide which normalized diagnostics survive a query. Filtering is
producer-agnostic and structured around one rule that is easy to reason about:
different filter *types* combine with AND, while multiple values within one type
combine with OR. This module also owns path-containment logic used by
`--workspace-only`.

## Responsibilities

- Hold the resolved filter configuration (codes, exclusions, files, message
  matches, regexes, levels, workspace root).
- Build a single combined predicate from that configuration.
- Apply the predicate to a diagnostic list while preserving order.
- Provide file-pattern matching (glob or substring) and robust workspace-root
  containment.

## Behavioral contract

- Exclusion is evaluated before inclusion: a code named by `--exclude-code` is
  dropped even if `--code` would have kept it.
- When a code filter is active, only diagnostics with a matching code survive.
- When a file filter is active, a diagnostic must have a primary span whose file
  matches at least one pattern (glob when the pattern contains a glob
  metacharacter, otherwise a case-sensitive substring).
- Level matching is exact and OR-combined.
- When a workspace root is set, a diagnostic must have a primary span inside
  that root.
- Message matching uses the diagnostic message plus its rendered text. Regex
  matches and substring matches are combined with OR; `match_all` makes the
  *substrings* require all rather than any.
- An empty configuration is a pass-through.
- Applying a filter preserves input order.

## Rules and invariants

- AND across filter types, OR within a type.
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

## Test reporting

When test-reporting mode is active the file/message/match/limit/first semantics
apply to test records instead of diagnostics. Only two filter types are
meaningful for a record:

- A **file** filter matches a record's failure source `file`. A record without a
  `file` (i.e. anything that did not fail) cannot satisfy an active file filter
  and is dropped.
- A **message** filter matches the record's `message` together with its `name`
  (substring OR, or AND under `match_all`; regex OR), mirroring the diagnostic
  match policy.

Code, level, and workspace filters have no meaning for records and are ignored.
Order is preserved, and `limit`/`first` truncate after filtering, exactly as for
diagnostics. See [testcollector.md](testcollector.md).

## Child modules

None (the `tests` submodule is test-only).

## References

- `/home/mastros/Desktop/arx/errordash/src/filter.rs` (cfg(test) module `tests`)
