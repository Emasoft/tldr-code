silent=2 warned=0 propagated=7 excluded=1

# Other read primitives — bucketed survey

Scope: production Rust sources under `~/Code/tldr-code/crates`,
grepped for `File::open`, `read_to_end`, `.read(&mut …)` (glob quoted: `--include='*.rs'`,
actually run via `find … -name '*.rs' -type f | xargs grep -n`). 47 raw hits; the bulk
were comments, string literals (API-name tables, lint-message text), or raw-string test
fixtures embedded in test files — none of those are real invocations of the primitives and
are not counted in any bucket below.

## propagated (7)

- `crates/tldr-daemon/src/lib.rs:137` — `let n = stream.read(&mut buf).await?;` — `?` bubbles the I/O error out of the async status-check fn.
- `crates/tldr-core/src/encoding.rs:357` — `let file = std::fs::File::open(path)?;` in `is_binary_file`, returns `Result<bool, TldrError>`.
- `crates/tldr-core/src/encoding.rs:362` — `let bytes_read = reader.read(&mut buffer)?;` same function, same `?`.
- `crates/tldr-cli/src/commands/daemon/salsa.rs:472` — `let file = File::open(path)?;` in `load_from_file`, doc comment confirms "a missing file … is propagated as a real error to the caller".
- `crates/tldr-cli/src/commands/daemon/salsa.rs:530` — `reader.read_to_end(&mut data).map_err(|e| format!("read payload: {}", e))?;` inside `try_load_payload`, error leaves the function via `?` (its caller then catches and warns — see note below).
- `crates/tldr-cli/src/commands/daemon/stats.rs:216` — `let file = fs::File::open(stats_path)?;` in `read_and_aggregate_stats`, returns `anyhow::Result`.
- `crates/tldr-core/src/semantic/cache.rs:200` — `let file = File::open(path)?;` in `load_with_lock`, returns `TldrResult`.

Note on salsa.rs:530 — the immediate site propagates via `?` per the bucket definition
(error leaves the function). One level up, `load_from_file`'s `match` on
`try_load_payload`'s `Err(reason)` prints an `eprintln!` warning and discards the file —
that outer handling is itself a "warned" pattern, but it acts on the *already-propagated*
error from a different (caller) function, not at this call site.

## warned (0)

None found — no production site of these three primitives caught the error and surfaced a
user-visible warning/log at the call site itself (the closest case, salsa.rs, warns one
call frame up, not at the primitive call site — see note above).

## silent (2)

- `crates/tldr-core/src/metrics/file_utils.rs:315` — `match fs::File::open(path) { … Err(_) => false }` in `is_binary_file` — open failure silently treated as "not binary".
- `crates/tldr-core/src/metrics/file_utils.rs:318` — `match file.read(&mut buffer) { … Err(_) => false }` same function — read failure silently treated as "not binary".

## excluded — test-only (1)

- `crates/tldr-cli/tests/fixtures/vuln_migration_v1/rust/path_traversal_positive.rs:3` — `std::fs::File::open(&p).unwrap();` — a genuine Rust fixture file under `tests/fixtures/`, used as scanner input, not production code.

## Noise excluded from every bucket (not real call sites)

Comment/doc lines, string-literal message text used by lint rules, static
pattern-match tables (`taint.rs`), and raw-string (`r#"…"#`) fixture bodies embedded
inside test files count `File::open`/`read_to_end`/`.read(` as *text*, not as an actual
invocation in that file, and were excluded from all counts:
`tldr-cli/tests/remaining_test.rs:788`, `tldr-cli/tests/detection_accuracy_v1.rs:20,21,318,329`,
`tldr-core/tests/bench_remaining_multilang.rs:1623`,
`tldr-cli/src/commands/patterns/resources.rs:1623`,
`tldr-cli/src/commands/remaining/types.rs:1638`,
`tldr-cli/src/commands/remaining/api_check.rs:1197,1200,1570,2614,2619,2625,2626,3138,3145`,
`tldr-cli/src/commands/remaining/vuln.rs:637,638`,
`tldr-cli/src/commands/bugbot/check.rs:3015,3035`,
`tldr-cli/src/commands/archived/behavioral.rs:59`,
`tldr-core/src/fix/benchmark_tests.rs:1493`,
`tldr-core/src/security/taint.rs:2559,2589`,
`tldr-core/src/analysis/architecture_tests.rs:403` (inside a raw-string test fixture, and the
whole file is `#[cfg(test)] mod architecture_tests;` declared from `analysis/mod.rs:105` anyway),
`tldr-cli/tests/fixtures/vuln_migration_v1/rust/{command_injection,path_traversal,ssrf,deserialization}_string_literal_fp.rs:4,8`.
