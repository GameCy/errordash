# errordash

Collect, store, filter, and shape Rust build diagnostics from the compiler's piped JSON output.

`errordash` reads the newline-delimited JSON (NDJSON) that `cargo` or `rustc` emit,
parses it, and collects the build's **errors and warnings** into a structured result
that you can then **filter** and **re-format** for humans or agents. Its **binary**
reads from stdin and writes to stdout (stdin → collect → filter → format).

> **I/O contract (read this first).** `errordash` is **stdin-only**: it reads the
> piped compiler JSON from **stdin** and writes its output to **stdout**. Hints
> and warnings (e.g. "you forgot `--message-format=json`") go to **stderr**. So
> when capturing output programmatically, redirect **stdout** (e.g. `> out.json`)
> and keep stderr separate. All filter/format flags must come **before** the pipe
> (`|`), as arguments to `errordash`.

## Usage

Pipe the compiler's JSON stream into `errordash` on **stdin**.

### cargo (JSON goes to stdout)

```bash
cargo check --message-format=json | errordash
# or
cargo build --message-format=json | errordash
```

cargo's human progress ("Compiling foo…") stays on stderr and does not pollute
the stream.

### rustc (JSON goes to stderr — redirect it)

```bash
rustc --error-format=json foo.rs 2>&1 | errordash
```

Raw rustc emits diagnostics on **stderr**, so `2>&1` is required to route them
into the pipe.

### Colored rendered output

Both `--message-format=json` and `--message-format=json-diagnostic-rendered-ansi`
are accepted. The compiler's `rendered` block is stored verbatim; use `--no-ansi`
to strip color codes from the output.

## What it does

- Accepts **both** envelope formats and normalizes them into one `Diagnostic`:
  - cargo `{"reason":"compiler-message","message":{…}}`
  - raw rustc `{"$message_type":"diagnostic",…}`
- Skips non-diagnostic and unparseable lines without aborting.
- Collects **errors and warnings** (tagged by level).
- If you forget `--message-format=json` (or pipe nothing), it reminds you.

## Filtering

Filter *types* combine with **AND**; multiple *values* within a type combine with
**OR**.

| Flag | Description |
|---|---|
| `--code E0308,E0277` | Keep only these diagnostic codes (comma- or space-separated; OR). |
| `--exclude-code E0308` | Drop these codes (OR). |
| `--file <glob\|substr>` | Keep diagnostics whose primary file matches (repeatable; OR). Globs (`**/agg/*.rs`) or substrings (`aggregator`). |
| `--match "aggregator::" "sum()"` | Keep diagnostics whose message (or `rendered`) contains any of these substrings (OR). |
| `--match-all` | Require **all** `--match` substrings (AND). |
| `--match-re <regex>` | Keep diagnostics whose message matches the regex (repeatable; OR). |
| `--level error\|warning` | Keep only the given levels (exact; OR). |
| `--workspace-only` | Keep only diagnostics whose primary span is inside the workspace root (auto-detected from `CARGO_MANIFEST_DIR` / `cargo locate-project`; override with `--root <path>`). |
| `--dedup` | Collapse repeating errors into **one entry** carrying **all their distinct locations** (e.g. when cargo emits the same error once per target). |
| `--limit N` | Keep only the first N diagnostics after filtering. |
| `--first` | Keep only the first diagnostic after filtering. |

> `--package` / `--target` filters are **not** implemented yet (they require
> envelope fields the current model does not retain).

## Output formats

Choose with `--format <name>` (default `rendered`):

| Format | Description |
|---|---|
| `rendered` | The verbatim `rendered` blocks from the compiler. With `--dedup`, lists each error's locations. |
| `compact` | One line per diagnostic: `file:line:col LEVEL CODE message`. |
| `json` | A stable normalized JSON array (one object per diagnostic) with these fields: `level` (string), `message` (string), `code` (string or `null`), `file` (for `cargo` input: an **absolute path resolved against the emitting member crate's `manifest_path` directory** — a member built from `crates/foo` with a relative `file_name` becomes `<root>/crates/foo/<file_name>`; already-absolute paths are kept as-is; for raw `rustc` input: the compiler-emitted path, relative to the build root or absolute as rustc emitted it), `line` (primary span start, integer), `column` (primary span start, integer), `rendered` (compiler `rendered` block or `null`). When `--dedup` is used, each object also has `locations`: an array of `{ "file", "line", "column" }` for every distinct occurrence. This schema is intended to be stable for programmatic consumers. |
| `summary` | Counts + a **histogram of codes** and **per-file counts** (the "epicenter" of the build). |

## Test reporting (`--tests`)

When tests run, the harness prints human-readable text (`running N tests`,
`test <name> ... ok`, panic blocks, `test result: …`) onto the same stream as the
compiler's JSON. `--tests` reads that mixed stream, automatically distinguishes
the JSON diagnostics from the harness text, and writes one record per executed
test (plus a summary) instead of a diagnostic report.

```bash
cargo test --message-format=json 2>&1 | errordash --tests --format json
cargo test --message-format=json 2>&1 | errordash --tests-summary
```

### `2>&1` is needed for target attribution

Cargo splits the two outputs across streams:

| Line | Stream |
|---|---|
| `test <name> ... ok\|FAILED\|ignored`, `running N tests`, `test result: …` | stdout |
| `Running unittests src/lib.rs (…)` / `Running tests/…` / `Doc-tests …` target banner | stderr |
| JSON build messages | stdout |

So:

- **Without `2>&1`** (`cargo test --message-format=json | errordash --tests-summary`),
  the per-test lines still arrive and **per-module counts are correct** (because
  `module` is derived from the test name), but the target banner never reaches
  errordash: `by target` is `unknown`, and a target that crashed without a
  `test result:` line cannot be reported as incomplete.
- **With `2>&1`**, the banner is included, so errordash reports real targets
  (`by target: src/lib.rs`) and can list `incomplete targets:`.

Use `2>&1` whenever you want target-level rows or incomplete-target detection;
stdout-only (`... | errordash --tests-summary`) is enough if you only need
per-module counts. Merging stderr also brings cargo's `Compiling`/`Finished`
progress into the stream; errordash skips those lines.

- `--tests` enables test-reporting mode (JSON report by default).
- `--tests-summary` prints the human summary instead (and implies `--tests`).
- Each record carries `name`, `module`, `target`, `status`
  (`passed|failed|ignored|measured`), and, for failures, `message` and
  `file`/`line`/`column`. Ignored tests may carry `ignored_reason`.
- The report is `{ "tests": [...], "summary": { "by_module", "by_target",
  "totals" }, "incomplete_targets": [...], "success": bool }`. `success` is false
  if any test failed or any target started but emitted no final `test result:`
  line.
- The file/message/limit/first filters apply to records: `--file` matches a
  failure's source file, `--match` matches the name/message.
- Without `--tests`/`--tests-summary`, behavior is exactly as before, and test
  results are never persisted.

## Dash store (capture & query)

errordash can persist the diagnostics it collects to a *dash* file and replay
filters against that file later — no recompile needed. This is handy when you
want to slice the same error set many ways while iterating.

### Capture

Pipe the compiler JSON as usual. By default errordash stores the FULL,
unfiltered pool to a dash and also prints the formatted output to stdout:

    cargo build --message-format=json | errordash
    # stderr: stored in repo - dash id D-017  (/target/.errordash/store-017.json)

The stored id is printed to **stderr** (stdout stays machine-parseable). Each
dash gets a sequential, zero-padded id (D-001, D-002, ...). Use --no-store to
disable persistence (pure passthrough), and --store-dir <path> to override
where dashes live.

### Query

Pass --dash-id <id> to read a stored dash instead of stdin, then apply any
normal filter/format:

    errordash --dash-id D-017 --code E0308,E0277
    errordash --dash-id D-017 --file model.rs
    errordash --dash-id D-017 --format summary

All filters (--code, --exclude-code, --file, --match, --match-all,
--match-re, --level, --workspace-only, --dedup, --limit, --first)
and formats work exactly as on the live stream. For --workspace-only the
original capture root is reused so relative-path containment matches the build.


### Store location & schema

Dashes live in <workspace-root>/target/.errordash/store-NNN.json by default
(create_dir is best-effort; if it fails, capture still prints and just skips
persistence). The JSON file is a stable DashStore with version, id,
created_at, root, stats, and the full diagnostics array.
`--no-ansi` strips ANSI color codes from any format.

## Examples

```bash
# Only type errors, as compact lines
cargo check --message-format=json | errordash --code E0308 --format compact

# Errors mentioning a specific module, showing all their locations
cargo check --message-format=json | errordash --match "aggregator::" --dedup

# Where are the errors concentrated? (code + file histogram)
cargo check --message-format=json | errordash --format summary

# Machine-readable, only inside the current workspace
cargo check --message-format=json | errordash --workspace-only --format json

# One error at a time (agent loop)
cargo check --message-format=json | errordash --first --format compact

# Per-module test summary (2>&1 so the target banner on stderr is included)
cargo test --message-format=json 2>&1 | errordash --tests-summary

# Machine-readable test report (records + summary + incomplete targets)
cargo test --message-format=json 2>&1 | errordash --tests --format json
```

## Capture once, then query the SAME dash many times with NO rebuild.

```
# 1st call: compile once, store the full unfiltered pool to a dash (id on stderr).
cargo build --message-format=json | errordash
#   stderr -> stored in repo - dash id D-017  (/target/.errordash/store-017.json)

# 2nd call: re-slice the stored dash by code, no recompile.
errordash --dash-id D-017 --code E0308,E0277 --format compact

# 3rd call: same dash, a different filter (per file) + a different format.
errordash --dash-id D-017 --file model.rs --format summary

# 4th call: same dash, workspace-only structured JSON for an agent to parse.
errordash --dash-id D-017 --workspace-only --level error --format json
```

## For agents

A copy-paste starting point: capture machine-readable diagnostics to a file,
keeping only errors inside the current workspace.

```bash
cargo check --message-format=json 2>/dev/null \
  | errordash --workspace-only --level error --format json > diagnostics.json
# parse diagnostics.json (stable schema, see `json` above)
```

Notes when driving errordash programmatically:

- **Output is on stdout; hints/warnings on stderr.** Redirect stdout to capture
  results; let stderr flow to the user/logs.
- **Flags precede the pipe** and follow `errordash`, not `cargo`.
- **`--format json` is stable** — rely on the documented field names; `locations`
  appears only when `--dedup` is passed.
- **Exit code is always `0`** in the current version; do not branch on it. Detect
  success via the parsed JSON (e.g. empty array = no matching diagnostics).
- **Caching:** a clean `cargo check` may produce an empty stream. To guarantee a
  fresh result, force a rebuild (e.g. `touch` a source file or `cargo clean`)
  before piping.

## How filters combine

Understanding two rules explains every combination:

1. **Different filter types are ANDed.** A diagnostic is kept only if it passes
   *every* active filter type. Adding more types always *narrows* (never widens)
   the result.
2. **Multiple values within one type are ORed.** Within a single flag, any one
   matching value keeps the diagnostic.

So a query reads like: "keep diagnostics that are (`--code` A **or** B) **and**
(`--file` X **or** Y) **and** (`--level` error) **and** (`--match` P **or** Q) …".

```bash
# AND across types, OR within each type:
#   code is E0308 OR E0277
#   AND file is under src/agg OR matches "core"
#   AND level is error
cargo check --message-format=json \
  | errordash --code E0308,E0277 --file 'src/agg/*.rs' 'core' --level error
```

Result: only error-level diagnostics whose code is E0308 or E0277 **and** whose
primary file is under `src/agg/` or contains `core`. If no diagnostic satisfies
all gates at once, the output is simply empty — that is correct narrowing, not a
conflict.

### `--dedup` and `--limit` apply *after* filtering

Filtering runs first, then `--dedup` merges repeats, then `--limit`/`--first`
truncate. So `--limit 1` keeps the first entry *after* dedup, and `--dedup`
shrinks the pool before limiting.

### Notes on specific combinations

- **`--code` already excludes everything else.** `--code E0308` keeps *only*
  E0308; any `--exclude-code` naming a code outside that set is redundant (it
  could never pass `--code` anyway). Don't mix `--code` and `--exclude-code` —
  use one or the other. The only effect of combining them is when
  `--exclude-code` names a code *inside* `--code` (e.g. `--code E0308,E0277
  --exclude-code E0308`), which yields just E0277 (exclude is checked first).
- **`--match` vs `--match-all`.** By default multiple `--match` substrings are
  ORed ("contains any"). Add `--match-all` to require *all* of them ("contains
  every"). `--match-all` with no `--match` values is a harmless no-op.
- **`--workspace-only` without a detectable root.** If you're not inside a cargo
  workspace and don't pass `--root`, the filter is disabled with a warning (it
  degrades to "keep all") rather than silently emptying the result.
- **`--workspace-only` and relative paths.** `cargo check`/`build` run from the
  workspace root emit **relative** `file` paths (e.g. `src/lib.rs`). For a
  **single crate** errordash anchors those against the detected workspace root;
  for a **multi-package workspace** (`cargo ... --workspace`) each member is
  resolved against *its own* `manifest_path` directory, so `crates/foo/src/lib.rs`
  and `crates/bar/src/lib.rs` stay distinct and correct. If `--workspace-only`
  drops *every* diagnostic, a warning is printed to stderr (rather than silently
  producing empty output) — check that the auto-detected root is correct, or pass
  `--root <path>`.
- **Invalid `--match-re`** is skipped with a warning, not a fatal error.

## Notes / caveats

- On a re-run, `cargo check` may emit **no** diagnostics for already-compiled
  crates (caching), so "0 errors" can mean "clean" *or* "nothing recompiled."
- Exit code is currently always `0` on a normal run; meaningful exit codes and a
  `run` wrapper that owns the compiler invocation are planned for a later ticket.
