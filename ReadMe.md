# errordash

Collect Rust build diagnostics from the compiler's piped JSON output.

`errordash` reads the newline-delimited JSON (NDJSON) that `cargo` or `rustc`
emit, parses it, and collects the build's **errors and warnings** into a
structured result. It is split into a **library** (all logic) and a thin
**binary** (stdin → collect → summary).

> Scope note: this is the ingestion foundation (ticket T001-A). Filtering,
> output formats, exit-code fidelity, and autofix are planned in later tickets.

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
are accepted. The compiler's `rendered` block is stored verbatim (ANSI escapes,
if any, are preserved).

## What it does today

- Accepts **both** envelope formats:
  - cargo `{"reason":"compiler-message","message":{…}}`
  - raw rustc `{"$message_type":"diagnostic",…}`
- Normalizes both into one `Diagnostic` (`level`, `message`, `code`,
  primary span, `rendered`).
- Skips non-diagnostic and unparseable lines without aborting.
- Prints a summary: error / warning / skipped counts.

If you forget `--message-format=json`, `errordash` will notice that the input
isn't compiler JSON (or is empty) and remind you.

## Notes / caveats

- On a re-run, `cargo check` may emit **no** diagnostics for already-compiled
  crates (caching), so "0 errors" can mean "clean" *or* "nothing recompiled."
- Exit code is currently always `0` on a normal run; meaningful exit codes are
  planned for a later ticket.
