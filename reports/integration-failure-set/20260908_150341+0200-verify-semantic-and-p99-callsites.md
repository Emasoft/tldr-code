# Verification: semantic_lang_flag_test vacuity + l2_daemon_cache_bench_test p99_us call sites

Safety check: `ps -eo pid,ppid,etime,command` snapshot grepped for `cargo test`/`run_it2.sh` — none live (only the ps command itself appeared). Proceeded.

## Claim 1 — semantic_lang_flag_test is VACUOUS

Command: `cargo test -p tldr-cli --test semantic_lang_flag_test -- --test-threads=1`

Verbatim result line:
```
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```
cargo exit=0.

Cause, verified by reading `crates/tldr-cli/tests/semantic_lang_flag_test.rs`:
- Line 1: `#![cfg(feature = "semantic")]` — gates the ENTIRE file behind the non-default `semantic` feature (confirmed in `crates/tldr-cli/Cargo.toml:27`: `semantic = ["tldr-core/semantic"]`, not in `[features].default`).
- The file DOES contain 3 `#[test]` functions: `test_semantic_langs_flag_does_not_panic` (line 30), `test_semantic_global_lang_flag_does_not_panic` (line 59), `test_embed_langs_flag_does_not_panic` (line 91).
- Since the plain `cargo test` invocation does not enable `semantic`, the crate-attribute `cfg` compiles out the whole file, so 0 tests execute. This is a feature-gating omission, not "zero tests written" or per-test `#[ignore]`.

## Claim 2 — l2_daemon_cache_bench_test PASSES cleanly

Command: `cargo test -p tldr-cli --test l2_daemon_cache_bench_test -- --test-threads=1`

Verbatim result line:
```
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.90s
```
cargo exit=0. All 12 listed tests reported `ok`.

## p99_us call sites in l2_daemon_cache_bench_test.rs

Definition: line 217 (`fn p99_us(&self) -> f64`), method on `TimingStats`.

| call site | function | sample count `n` reaching it | how determined |
|---|---|---|---|
| line 244 (inside `Display::fmt`) | generic — prints whatever `stats` it's given | N/A (helper, n = caller's) | Not itself a fill loop; reused by every bench via `println!("{}", stats)`. |
| line 280, 282 | `bench_cold_query_latency_cache_miss` | **1000** | `for i in 0..1000 { … stats.record(...) }` at line 260 — literal loop bound, one `record` per iteration. |
| line 325, 327 | `bench_warm_query_latency_small_payload` | **1000** | `for _ in 0..1000 { … stats.record(...) }` at line 303 — literal loop bound, one `record` per iteration. |
| line 805, 808 | `bench_concurrent_access_latency` | **variable by thread role**: readers **250** each, writer **50** | Per-thread `stats` object; readers loop `for i in 0..reads_per_thread` (line 754) where `reads_per_thread = 250` (literal, line 748); writer loop `for i in 0..writes_per_thread` (line 774) where `writes_per_thread = 50` (literal, line 749). The call site at 805/808 sits in `for (role, handle) in handles { let stats = handle.join()...; ... stats.p99_us() ... }` (loops over all 5 threads: 4 readers + 1 writer), so n=250 on 4 of the 5 iterations and n=50 on 1. |
| line 1092, 1094, 1095 | `bench_full_project_scale_245_files` | **100** | `lookup_stats` filled by `for i in 0..100 { … lookup_stats.record(...) }` at line 1052 — literal loop bound, one `record` per iteration. |

All five sample-count values are statically determinable literals (no config/duration-driven loops involved).
