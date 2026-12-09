# Report: 4-hour cargo-test agent hang (test-hang-investigation)

Date: 2025 session · Repo: Emasoft/tldr-code · Trigger: researcher subagent ran `cargo test` without filters

## Symptom

A researcher subagent ran `cargo test` and appeared hung for 4+ hours with no output.

## Root cause (verified)

1. `crates/tldr-cli/tests/` holds ~120 integration test files, `crates/tldr-core/tests/` ~84. Bare `cargo test` compiles and runs ALL of them (~200 test binaries).
2. Ten benchmark-style suites live under `tests/` and ran as ordinary tests: tldr-cli `bench_cli_multilang.rs` (70KB), `bench_quality_multilang.rs` (72KB), `bench_remaining_multilang.rs` (64KB), `l2_daemon_cache_bench_test.rs` (43KB), `l2_ir_cost_bench_test.rs` (49KB); tldr-core `bench_dataflow_multilang.rs`, `bench_l1_multilang.rs`, `bench_l2_multilang.rs`, `bench_patterns_security_multilang.rs`, `bench_surface_search_multilang.rs`. They exercise all 17 supported languages exhaustively. Before the fix, zero `[[test]]` sections existed in any crate manifest, so nothing was excluded.
3. Additional hours-long correctness suites also ran: `exhaustive_matrix.rs` (111KB), `remaining_test.rs` (123KB), `language_command_matrix.rs` (101KB, generates 600+ tests), `contracts_test.rs` (89KB).
4. `daemon_test.rs` (84KB) spawns real `tldr`/`tldr-daemon` processes (daemon idle timeout: 30 minutes; two tests already `#[ignore]`d as unimplemented: connection timeout, idle timeout). Interrupted runs can leave a daemon lingering.
5. Not a deadlock: the suite grinds for hours. The Makefile's blessed path was always `cargo test -p tldr-core --lib` + `cargo test -p tldr-cli --lib` (`make test`), and `.late/allowed_commands.json` whitelists exactly `--lib`, `--test`, `-p`, `--` cargo flags.

## Fix applied

1. `crates/tldr-cli/Cargo.toml` + `crates/tldr-core/Cargo.toml`: the 10 bench_* targets above are now declared with `[[test]] name = "<stem>"` + `test = false` — excluded from default `cargo test`, still runnable explicitly via `cargo test --test <name>`.
2. New root `AGENTS.md`: mandatory test-safety policy for agents (make test only; single suites via explicit `--test <name>` under `timeout`; never bare `cargo test`/`--workspace`; always wrap in `timeout` 900s lib / 600s suite; daemon cleanup via `tldr daemon stop --project <path>`; never run two cargo commands concurrently).

## Verification results (all green, post-fix)

- `timeout 900 cargo check --workspace` → `Finished dev profile in 0.58s`, exit 0.
- `timeout 900 cargo test -p tldr-core --lib` → `4841 passed; 0 failed; 293 ignored; finished in 4.73s`, exit 0.
- `timeout 900 cargo test -p tldr-cli --lib` → `1445 passed; 0 failed; finished in 4.98s`, exit 0.
- `timeout 600 cargo test -p tldr-cli --test bench_quality_multilang --no-run` → compiled in 2.74s, exit 0 (explicit opt-in still works for `test = false` targets).

## Safe-command cheat sheet (for future agents)

- Default verification: `make test` (lib-only, ~10s).
- One integration suite: `timeout 600 cargo test -p tldr-cli --test <name>` (same for tldr-core).
- Opt-in benchmarks: `timeout 1800 cargo test -p tldr-cli --test bench_quality_multilang` — never part of a default run.
- After interrupted test runs: `tldr daemon stop --project <path>` or kill lingering `tldr-daemon`.
- Never run cargo concurrently from two agents (build lock).
