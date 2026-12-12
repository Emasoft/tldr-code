---
trdd-id: AP4YKG3G
title: M1 memory budget - machine-wide RAM tokens and bounded BM25 and call graph
column: todo
status: tasked
created: 2026-12-06T17:16:21+0100
updated: 2026-12-12T10:28:44+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: feature
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T17:16:21+0100
parent-trdd: 20BE6NQT
---

# M1 memory budget - machine-wide RAM tokens and bounded BM25 and call graph

## Approval log

- 2026-12-06T17:16:21+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Design slice 1

Source: M1 section of the plan in TRDD-20BE6NQT. Owner caps: all tldr processes together use at most 15 percent of physical RAM (about 9.6 GB on this 64 GB host); jobs queue while the budget is used; a job that cannot fit exits non-zero with an explicit error, never a partial answer.
SLICE 1 = RAM tokens and footprint watchdog only. No BM25 or call-graph rewrite in slice 1.
1. Cap = TLDR_RAM_CAP, default 15 percent of physical RAM (sysctl hw.memsize on macOS, MemTotal of /proc/meminfo on Linux), cut into 256 MB tokens, one flock file per token (ram-0..M-1.lock) in the governor dir, same crash-safe pattern as the CPU slots: the kernel drops a token when its holder dies.
2. A job reserves max(1, ceil(estimate / 256 MB)) tokens together with its CPU slots, under the same turnstile, so the reservation is atomic. Estimate = input bytes times a per-command factor (a constant with its reason written next to it); unknown input size = 1 token.
3. The supervisor (front process, already polling the child) reads the child footprint every 100 ms: proc_pid_rusage ri_phys_footprint on macOS, resident pages of /proc/PID/statm on Linux. Footprint above the reservation: try to take more tokens at once; none free within 5 s: SIGKILL the job group, drop the buffered stdout (the supervisor already prints it only on success), write 'tldr: memory budget exceeded (used X, reserved Y, cap Z)' to stderr with write(2) and exit 76.
4. governor status lists tokens held and free. Docs: exit code 76 and TLDR_RAM_CAP in docs/governor.md, SKILL.md, CHANGELOG and --help.
5. Tests, each must fail on the current binary: TLDR_RAM_CAP=64M with an over-budget job exits 76 and stdout is empty; two jobs whose reservations do not fit together run one after the other (trace overlap 1); a killed holder frees its tokens; governor status JSON lists tokens.
Open before code: the per-command factors (measure peak RSS per command on a 30k-file tree with /usr/bin/time -l); whether a running job may take extra tokens while others queue (starvation of queued jobs). SLICE 2 later: bounded BM25 postings (u32 doc id, u16 tf, no per-document content), chunked call-graph build, ParserPool cap, each measured before and after with output byte-identical.

## Measured RSS 2026-12-12

Report reports/AP4YKG3G/20261212_003242+0100-rss-per-command.md (cheap-worker, read whole by the main agent). Release build c410858a, one run per cell, host load 20 to 103, two-point data only.
Max RSS (the __job child, /usr/bin/time -l): crates folder (1191 files, 26.8 MB): call-graph search 202 MB, calls 201 MB, structure 42 MB; 420-file synthetic Python tree (1.67 MB): structure 18 MB, calls 59 MB. Process floor about 12.7 MB. The front adds 10 to 21 MB on its own. Not scaling data: the two zero-hit T1 searches and the T2 search stopped at its 200-match limit after 9 files.
Consequences for the design: no per-input-MB factor can be set from two points of different language mixes. A 202 MB peak on a 27 MB tree against 256 MB tokens means one token is too small for a call-graph job on a few thousand files; a 30k-file tree was NOT measured, and the footprint (ri_phys_footprint) the watchdog reads was not measured either (the report quotes max RSS, which can differ). Before the 5 s kill is switched on, measure footprint on a 30k-file tree and make the first release warn instead of kill, because a wrong factor kills correct jobs.

## Slice 1a done 2026-12-12

crates/tldr-governor/src/ram.rs added (parse_size, physical_ram_bytes, cap_bytes, token_count, tokens_for_estimate, footprint_bytes) with no change to any job path; worker report reports/AP4YKG3G/20261212_014523+0100-ram-module.md (it lists its tool-contract breaches). Main agent read ram.rs whole, fixed one wrong doc claim, added a known-allocation footprint test (touch 200 MiB, footprint grows by 100 MiB or more), ran tldr-governor lib ram tests (10 passed) and clippy -D warnings on macOS (exit 0, logs in reports_dev/starve). Linux branches compiled by the worker (musl clippy), never run. Not done: the Linux target clippy fails on an older slots.rs:235 unnecessary_cast. Still open for slice 1: token flock files and atomic reservation with the CPU slots, the supervisor footprint watchdog (warn first), governor status fields, exit 76 and docs.

## Slice 1c done 2026-12-12

Correction: governor status fields (ram_cap_bytes, ram_tokens, ram_enforced=false) were committed in 8acca8e8, so they are no longer open. ram.rs now also has token_path, TokenGuard, try_acquire_tokens (all or nothing) and tokens_held; 16 ram tests pass (read whole, log reports_dev/starve/test-ram2.log), clippy -D warnings clean, worker mutation check (no rollback) failed the leak test. Tokens are tested inside one process only (flock conflicts between two descriptors of one process, no cross-process test); a status probe can make a concurrent acquirer skip a free token for one round. Not wired into the gate. Still open for slice 1: reserve tokens together with the CPU slots under the turnstile, the supervisor footprint watchdog (warn first), exit 76, docs.

## Gate RAM reservation 2026-12-12

3f218d0f: gate reserves RAM tokens with the CPU slots, opt-in (ram_tokens_per_job 0 in from_env, nothing sets it). OPEN: token miss keeps the lane turnstile during the wait, starving token-free jobs; no cross-process or killed-holder token test; per-command factors undecided; from_env reads sysctl on every command (20 ms body contract not measured); watchdog, exit 76, docs not built. The quiet-gates runner built bd5ac92e (build exit=0 at 02:13), so the gate tests that build, not 3f218d0f.
2026-12-12 checked by search of crates/: ram_tokens_per_job is set outside tests only to 0 (Config::from_env, gate.rs:86; governor_cli_v1.rs literals are 0), so no tldr command reserves tokens; docs/governor.md says so (fd8440df, wrapped in the next commit).
2026-12-12 design note (read of gate.rs acquire_light and acquire_heavy, not run): on a token miss finish_grant releases the slots and the caller waits while still holding its lane turnstile, so a job needing many tokens would block lighter jobs of the same lane behind it. Harmless today because ram_tokens_per_job is 0 in every non-test path. Before enabling the reservation, wait for tokens outside the turnstile.

## Watchdog wiring 2026-12-12

fc7c873c: MemWatch in the gate run, kill after 5 s grace (provisional), CLI front exits 76 with no stdout; inert while ram_tokens_per_job is 0. OPEN: no end-to-end kill test; trace and MCP still show 137; direct child only; no more-tokens-before-kill; mib rounds down; 5 s grace and 100 ms interval unmeasured; docs updated in fd8440df and 1506e44a (exit 76, watchdog, no caller reserves tokens); turnstile held on token miss; nothing sets ram_tokens_per_job so the cap is still not enforced.

## Candidate token factors 2026-12-12

From reports/AP4YKG3G/20261212_003242+0100-rss-per-command.md (one run per cell, loaded host, two trees): peak RSS of the job child on 26.8 MB of mixed-language input was structure 42 MB, calls 201 MB, search with call graph 202 MB; on 1.7 MB of Python, calls 59 MB, structure 18 MB; process floor about 13 MB. Candidate estimate in bytes: 13 MB plus 2 x input for structure, plus 8 x input for calls and call-graph search, 1 token (256 MB) minimum; a job over its estimate is killed by the watchdog so the factors must err high. NOT adopted: needs a measurement on a large tree (30k files), and an input-size scan before admission would cost a walk per command. Decision for the main agent or owner: adopt these as the first factors, or keep per_job at 0 until measured.

## Exit 76 outcome and kill test 2026-12-12

d71f95d5: run_cancellable sets outcome.code to gate::EXIT_MEMORY on a watchdog kill, so MCP and trace see 76 (by reading; no test reads a trace line). New gate-level test kills a 320 MiB child under a one-token reservation: passed 4 times at load 33-51, never run at load 60+. run_cancellable_stops_the_job_on_cancel fails inside the run_ group at load 40+ (assertion < 10 s, took 30-36 s) and passes alone (0.4 s at load 41); it also failed in the group before this slice, so it is a group-under-load flake, cause not found. Reader search for code 137 in tldr-cli/src never finished.

## Decision: per-job RAM reservation stays 0 2026-12-12

Main agent decision, reversible: ram_tokens_per_job stays 0 in from_env until a run on a large tree (about 30k files) measures both peak RSS and physical footprint for structure, calls and call-graph search. Reason: the candidate factors are single runs of peak RSS, the watchdog kills on physical footprint (different metric), and a wrong factor kills legitimate jobs after 5 s with exit 76. Checked readers of code 137: only tldr-mcp job.rs lines 207-226 and governor_front run_front; governor_cli_v1.rs only asserts signaled is false for a zero-token run.

## Memory measurement on a substitute tree 2026-12-12

Tree: the llm-externalizer repo root (TypeScript; about 37,700 .ts files per issue 21, not counted here), NOT the 33,895-file Python tree of the incident; release binary 07:06 (9de46e9b gate build), governed, one run per command, 1500 s cap each, 1-min load 8 to 91 during the runs (start 9, end 90.8). Structure: exit 124 at 1500 s, no peak (the time -l row is the front only, 9.9 MB; the job was not sampled for this run). Calls: exit 124 at 1500 s; job RSS sampled every 30 s from ps (rss.log): 0.43 GB at 5 min, 1.54 GB at 11 min, 2.78 GB at 24.5 min and still growing at the kill, so the true peak is higher and unmeasured. Search --regex spawnDetachedBench --lang typescript -k 1000: exit 0, 613 s wall, 86.7 s user + 14.8 s sys, max RSS 1.84 GB by time -l (sampled job maximum 1.74 GB, so sampling at 30 s missed about 0.1 GB). RSS only, not the physical footprint the watchdog kills on; one run each; a different language and tree than the earlier 33,895-file Python figures, so it is not a basis for a per-command factor and ram_tokens_per_job stays 0. What it does show: whole-tree calls on a 37k-file tree exceeds the 2.78 GB RSS after 25 governed minutes, about 11 of the 38 tokens of 256 MB, roughly 29 percent of the 15 percent RAM cap, for one job; a search of the same tree peaks near 1.8 GB. Raw files reports_dev/m1mem/.
