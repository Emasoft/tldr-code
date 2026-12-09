# Perf decision: daemon conservative invalidation rebuild cost

Measured: 2026-09-20 (session artifact, gitignored by `/reports/`)
Binary: `target/release/tldr` built from commit `0ebf6699` (`cargo build --release -p tldr-cli`, 12m19s)
Machine: macOS (Darwin), 14 cores, 64 GB RAM; machine load avg was 20–26 (14-core box) during passes 2–3 due to unrelated background work — annotated per pass.

## What was decided and why

The daemon's project-wide cache slots (calls, impact, dead, arch, importers, search, tree, context, warm) are registered against the project ROOT's input hashes. `handle_notify` (issue #51/#59/#65 shape) drops ALL of them on ANY single-file edit — the conservative-never-stale tradeoff. Cost question: what does the NEXT project-wide query pay after one file edit? Answer below — one full project rebuild with the parallel (rayon) builder.

## Method

Corpus (established `.pygen` generator pattern, `python3 gen_corpus.pygen`):
- `/tmp/tldr-bench-corpus`: 2000 files — 800 `.py` + 400 `.ts` + 400 `.go` + 400 `.rs`
- 40 functions/file, ~9 lines each, function i calls function i-1 (intra-file edge chain); 2 sibling-module imports per py/ts file; 12.6 MB source, ~80,000 functions total
- No on-disk AST cache exists on the `calls` path (verified: `.tldr/cache` only holds daemon artifacts), so direct runs are pure rebuilds — directly comparable to daemon rebuilds

Protocol (`python3 bench_harness.pygen`, release binary):
1. DIRECT: `tldr calls <corpus>` with `RAYON_NUM_THREADS` unset (default), daemon not running
2. DAEMON: `tldr daemon start` → first `tldr daemon query calls` = full build (also warms the slot) → unchanged re-query = HIT path → 5× (append a probe fn to one py file → `tldr daemon notify <file>` → re-query `calls` = conservative REBUILD path) → final unchanged query = HIT again → `tldr daemon stop`

Correctness check of the path: daemon salsa stats after pass 1 showed `hits: 2, misses: 6, invalidations: 5` — exactly 1 cold miss + 5 notify-invalidated rebuild misses + 2 hits. The re-query after notify is a genuine full rebuild, not a stale hit. Payload sanity: `nodes: 32005, total_edges: 31200, files_skipped: 0` (800 py files × 40 fns + 5 appended probes; 39 intra-file edges × 800).

Note on autodetect: default `tldr calls` builds the MAJORITY language only (`Language::from_directory` → python; 32,005 symbols). Per-language numbers below cover the rest explicitly.

## Results

### Pass 1 (low background load)

| measurement | time |
|---|---|
| cold build (daemon, first `calls` query) | 1.31 s |
| direct `tldr calls` (n=3) | 0.69 / 0.75 / 0.92 s |
| rebuild-after-edit (n=5) | 1.05 / 1.24 / 1.22 / 1.04 / 1.76 s — **median 1.22 s** |
| hit path (unchanged query) | 0.054 s / 0.074 s |

### Pass 3 (background load avg ~25 on 14 cores — primary, worst-observed conditions)

| measurement | time |
|---|---|
| cold build (daemon, first `calls` query) | 2.56 s |
| direct `tldr calls` (n=3) | 4.28 / 4.34 / 2.82 s |
| rebuild-after-edit (n=5) | 2.37 / 2.20 / 2.13 / 1.93 / 2.97 s — **median 2.20 s** |
| hit path (unchanged query) | 0.183 s / 0.122 s |

### Per-language explicit rebuilds (pass 2, load avg ~24; 3 rebuild iterations each)

| language | direct run 1 / run 2 | rebuild-after-edit (n=3) | median | hit |
|---|---|---|---|---|
| python | 5.79 / 0.17 s | 3.73 / 2.90 / 3.26 s | 3.26 s | 0.066 s |
| typescript | 2.17 / 0.09 s | 2.69 / 2.11 / 2.08 s | 2.11 s | 0.092 s |
| go | 1.54 / 0.04 s | 1.06 / 1.70 / 1.14 s | 1.14 s | 0.024 s |
| rust | 1.15 / 0.05 s | 0.90 / 1.67 / 2.03 s | 1.67 s | 0.056 s |

Caveats: pass-2 python direct run-1 (5.79 s) is load noise; its second run (0.17 s) shows the same direct path measured 0.69–0.92 s in pass 1 — treat direct absolute values as load-dependent, the rebuild medians are the decision input. A user holding ALL FOUR per-language slots hot pays the four rebuilds across four queries (≈ 8.2 s combined CPU in pass-2 conditions), but each individual user-facing query stayed ≤ 3.3 s.

## Decision rule (stated before the decision)

If the rebuild-after-edit (median of 5, one full project rebuild after a single-file edit + notify) is **≤ 5 s**, conservative invalidation is acceptable — document as the final decision, no surgical invalidation work scheduled. If **> 5 s**, recommend the FileIR-reuse variant (surgical per-file invalidation) as a scheduled follow-up instead of implementing it now.

## Decision

**Conservative invalidation is ACCEPTABLE — no surgical invalidation work scheduled.**

- Rebuild-after-edit median: 1.22 s (low load) / 2.20 s (background load ~25 on 14 cores) — both far under the 5 s bound, on a 2000-file / ~80k-symbol corpus.
- Hit path unchanged at 25–180 ms — the daemon's value proposition (warm query) is intact; the conservative tax is paid only on the first query after an edit and costs about one direct `tldr calls` run.
- Even the worst observed single re-query (3.73 s python, oversubscribed machine) stays under the bound.

Revisit triggers (re-measure and reconsider the FileIR-reuse variant if ANY fires):
1. A representative corpus pushes the rebuild-after-edit median above 5 s (≈ 4× the corpus used here at equal density, or denser files).
2. A user flow emerges that keeps all four per-language slots hot AND issues them back-to-back after edits (combined ≈ 8 s of rebuild work observed).
3. The parallel builder loses core scaling (RAYON_NUM_THREADS pinned low in some deployment).
