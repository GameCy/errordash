# errordash — Library Integration Guide

How a tool should integrate `errordash`: **as a library, in process**, not by
shelling out to the `errordash` binary and scraping its stderr for a dash id.

This is the recommended integration path for any Rust consumer (AI agents, CI
harnesses, `arx`, or other tools) because it can call `errordash` directly. The
binary's capture/query CLI mode (documented in `errordash/ReadMe.md`, "Dash
store" section, and in ticket T001-F) stays for humans and standalone scripts —
this guide covers the in-process path, which is what consumers should use.

Everything here is **scope work for ticket T001-F**.

---

## Why the library and not the binary

A binary integration would look like:

```
cargo build <args> --message-format=json | errordash --store-dir <dir>
# then scrape stderr for:  errordash: stored in repo - dash id D-017  (...)
# later:  errordash --dash-id D-017 --file <file1>
```

That works, but the consumer would have to parse a human-readable stderr line to learn
the dash id — fragile. The library returns the id as a plain `String`, so there
is nothing to parse.

---

## Capture flow (in process)

The consumer owns the `cargo` invocation and just feeds the JSON stream into
`errordash`.

```rust
use std::process::Command;
use errordash::{capture, resolve_workspace_root};

// 1. Spawn cargo with JSON emission. Prefer `cargo check` over `cargo build`
//    when you want the FULL error set (see "Caveats").
let cargo = Command::new("cargo")
    .args(["check", "--message-format=json"]) // + any crate args
    .stdout(std::process::Stdio::piped())
    .spawn()?;
let reader = std::io::BufReader::new(cargo.stdout.unwrap());

// 2. Collect + persist in one call; get the dash id AND the full pool directly —
//    no stderr scraping. Returns `None` for an empty stream (no empty dash).
let store_dir = resolve_workspace_root(None)   // or an explicit dir the consumer controls
    .map(|r| r.join("target").join(".errordash"))
    .unwrap_or_else(|| std::path::PathBuf::from("target/.errordash"));
let (dash_id, _pool): (String, Vec<errordash::Diagnostic>) =
    capture(reader, &store_dir, resolve_workspace_root(None).as_deref())
        .expect("dash store write failed");
// hand `dash_id` back to the caller / keep it in the consumer's state for later queries.
```

If the consumer wants a **caller-chosen id** (e.g. a session or package name)
instead of the auto `D-NNN` sequence, use `save_as` instead of `capture`:

```rust
use errordash::{collect_from_reader, save_as, resolve_workspace_root};

// ... spawn cargo as above ...
let result = collect_from_reader(reader);
let mut all = Vec::new();
all.extend(result.errors);
all.extend(result.warnings);
save_as(&store_dir, "sess-7", &all, resolve_workspace_root(None).as_deref())
    .expect("dash store write failed");
// reload later via `load(&store_dir, "sess-7")`.
```

> **Prefer `cargo check` over `cargo build` when collecting all errors.**
> `cargo build` is incremental and only re-emits diagnostics for crates it
> actually recompiles; a "fresh" dash can therefore miss errors that didn't
> recompile. `cargo check` is cheaper and surfaces the whole set. See Caveats.

---

## Query flow (in process)

Later — e.g. "show only errors for `file1` while fixing it" — the consumer loads the
dash and re-filters:

```rust
use errordash::{load, run, FilterConfig, Format};

let dash = load(&store_dir, &dash_id).expect("dash missing (was it cleaned?)");

// Build the filter for THIS query. FilterConfig is a plain public struct, so
// the consumer constructs it directly — no need to go through clap.
let mut cfg = FilterConfig::default();
cfg.files = vec!["file1".into()];          // --file file1
// cfg.codes = vec!["E0308".into()];       // or --code, --match, --warnings, ...
// cfg.workspace_root = Some(root);        // re-filter inside the workspace root

// Option A — rendered text (what you'd show a human / agent):
let out = run(
    dash.diagnostics,      // full pool from the dash
    &cfg,
    false,                 // dedup?
    None,                  // limit?
    false,                 // first?
    &errordash::BuildDiagnostics::default(),
    Format::Compact,
    false,                 // no_ansi?
);
println!("{}", out.text);
if out.workspace_dropped_all {
    // BUG-1 guard signal: --workspace-only active, root resolved, nothing kept.
}

// Option B — structured results (counts, agent feeding) without rendering:
let filtered = cfg.apply(dash.diagnostics.clone());
// or, with dedup:  errordash::dedup(filtered)
```

`run` returns `RenderOutput { text, workspace_dropped_all }`. For structured
access, `FilterConfig::apply` and `dedup` are public, so the consumer can get the
filtered/`DedupedDiagnostic` list directly instead of rendered text.

---

## Convenience helpers (available)

These reduce consumer boilerplate and are implemented (T001-F). They are
re-exported from the crate root as `errordash::capture` and `errordash::save_as`.

### `errordash::capture`

Collect + save in one call, returning the dash id and the pool. This is exactly
the code shown in the capture example above:

```rust
pub fn capture(
    reader: impl std::io::BufRead,
    store_dir: &Path,
    root: Option<&Path>,
) -> Option<(String, Vec<Diagnostic>)> {
    let result = collect_from_reader(reader);
    let mut all = Vec::new();
    all.extend(result.errors);
    all.extend(result.warnings);
    if all.is_empty() { return None; }
    let id = save(store_dir, &all, root)?;
    Some((id, all))
}
```

The consumer then does: `let (dash_id, _pool) = capture(reader, &store_dir, root)?;`.

### `errordash::save_as` (caller-chosen id)

Let the consumer assign a deterministic/semantic id instead of the auto `D-NNN`
sequence (e.g. a session or package name), so dashes are addressable by name:

```rust
pub fn save_as(
    store_dir: &Path,
    id: &str,                 // e.g. "sess-7" or "crates/foo"
    diagnostics: &[Diagnostic],
    root: Option<&Path>,
) -> Option<()> {
    /* write store-<id>.json (with id_to_filename mapping) */
}
```

`load(store_dir, id)` reads it back. Note: `id_to_filename` already accepts
flexible input (`D-017` / `017` / `17`, and sanitizes non-numeric ids like
`crates/foo`), so a caller-chosen id reuses that mapping for the round-trip.

---

## Store location

- Default: `<workspace-root>/target/.errordash/store-NNN.json` (via
  `store_dir_default` / `resolve_workspace_root`). This lives **inside
  `target`**, so it is gitignored and removed by `cargo clean`.
- For dashes that should survive a `cargo clean` within a session, the consumer should
  pass an explicit `store_dir` it controls (e.g. a consumer-managed cache dir).

---

## Caveats

- **Incremental builds.** `cargo build` only re-emits diagnostics for crates it
  recompiles. A captured dash may therefore not contain *all* errors unless
  everything recompiled. **Use `cargo check`, or force a rebuild** (e.g. `touch`
  sources / `cargo clean`) when you need the complete set. This is
  cargo/errordash-agnostic but directly affects the "get all errors" expectation.
- **Dashes are semi-temporary.** They sit in `target/.errordash` and are wiped by
  `cargo clean`, parallel to the build artifacts. The user already expects this;
  a missing dash just means "re-run the capture".
- **Missing / empty dashes.** The library returns `Option`, so consumer handles a
  missing dash cleanly (re-run cargo + capture). The *binary* prints an error to
  stderr and exits 0 (see T001-D for exit-code policy) — another reason to
  prefer the library path.
- **Path accuracy (T001-E).** After T001-E, stored `file` paths are
  manifest-resolved (absolute), so `--file` / `--workspace-only` queries against
  a dash are accurate even in multi-package workspaces. Capture a dash *after*
  T001-E lands to get correct paths.

---

## 