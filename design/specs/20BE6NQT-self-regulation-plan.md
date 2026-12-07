# tldr self-regulation (TRDD-20BE6NQT)

## Context

Several `tldr search --regex` runs from other Claude sessions held one core at about 100% for 16 to 37 minutes. One of them searched the 3.2 GB plugin cache. Measured cause, on the janitor repo (33,895 `.py` files):
- With `--no-callgraph`: 24.6 s.
- With the call graph (the default): still running past 16 min.
- `sample` showed the main thread busy and all 14 rayon workers idle.

So the cost is the whole-project call-graph build that `search` runs after the regex pass, in its serial part (`callgraph/builder_v2.rs` Step 10, `scanner.rs`, `module_index.rs`). The binary is stripped, so the exact function is unconfirmed.

Nothing in tldr limits itself:
- no thread-pool sizing (rayon defaults to all cores);
- no CPU throttle;
- no machine-wide queue (the per-project daemon is the only lock, and it locks one project only);
- no memory accounting (the BM25 index keeps every file's full text; the call graph collects the whole tree into memory);
- every process and daemon loads its own copy of the fastembed model.

Owner directive (verbatim on TRDD-20BE6NQT) plus answers of 2026-12-06:
- CPU cap = **Both**: at most 7 tldr worker threads machine-wide (half of 14 cores), and each thread duty-cycled to at most 50% of the core it runs on.
- RAM cap = **15% of RAM** (owner revised from 25% on 2026-12-06; about 9.6 GB here) for all tldr processes together. Jobs queue while the budget is in use. A job that cannot fit stops with an explicit error and a non-zero exit, never a partial answer.
- Model = **Both**: one shared fastembed instance for every tldr process, plus the other local model as a separate task in its own repo.
- Reinstall = **yes, after the full check passes**, with a backup of the old binary.

What macOS can and cannot do here: no cgroups, no per-process CPU quota, no core pinning on Apple Silicon. The 50% per-core cap is therefore enforced by tldr itself (duty cycling), not by the OS. Work is spread across cores by the scheduler. On Linux, the same code can add `sched_setaffinity` and a cgroup `cpu.max` later; that is not in this plan.

## Step 0 — park the #18 work (blocks everything else)

The stopped #18 worker left unreviewed edits in `enriched.rs`, `search.rs`, `output.rs` and docs, and this redesign touches the same files.
1. Save the patch to `reports_dev/search-18/wip-<ts>.patch`.
2. Commit those files on branch `wip/search-18-all-langs`, then return to `main`.
3. Move TRDD-Z7CK9I4C to `blocked` (blocked-by 20BE6NQT).

#18, #19 and #22 resume after this plan lands.

## Cards (one card per step, each step committed separately)

| card | content | order |
|---|---|---|
| G1 governor | machine-wide queue, worker-slot cap, duty cycle, QoS | 1 |
| S1 search call graph | stop the whole-project call graph from making `search` take minutes | 2 |
| M1 memory budget | machine-wide RAM tokens, footprint watchdog, bounded BM25 and call graph | 3 |
| E1 model server | one shared fastembed process | 4 |
| X1 other model | issue in its own repo (fastedit or mlx-decision; owner to name it) | 5 |

### G1 — governor (new crate `crates/tldr-governor`, used by every entry point)

- **G1 step 0: throttle prototype. It gates the rest of G1.**
  - Problem: SIGSTOP on the very process a caller waits on looks like a suspended job to an interactive zsh ("suspended (signal)", prompt returned). It also sends the caller about 100 SIGCHLD per second.
  - Prototype a supervisor shape:
    - the front `tldr` process stays running, never stopped;
    - it holds the slots and RAM tokens;
    - it re-execs the compute as a child (`tldr __job …`);
    - it duty-cycles that child itself, so there is no separate watchdog process;
    - it buffers the child's stdout and prints it whenever the child exited on its own, with any exit code (`diagnostics` exits 60 and `bugbot check` 1-3 after printing their report); never when the governor ended the job (75, 76) or a signal killed it. This makes "exit 76, no partial JSON" enforceable. (Main-agent decision recorded on TRDD-H5A8IN11, 2026-12-07; it replaces "prints it only on success".)
  - The child dies with the supervisor. As built in phase 2: the `__job` child polls `getppid()` every 250 ms and exits when its parent changed; when the front dies while the child is stopped, the job group becomes orphaned, and by the POSIX orphaned-group rule the kernel sends it SIGHUP plus SIGCONT (rule stated, not tested here). The phase 2 grant rule (inherited slot descriptor, recorded process group, flock) and the job-end group cleanup are recorded on TRDD-H5A8IN11 and in `docs/governor.md`.
  - Measure in an interactive zsh:
    - no "suspended" message;
    - Ctrl-C reaches the child;
    - the spawn cost per call, against the 20 ms `tldr body` contract.
  - If spawning costs more than the contract allows, bring the trade-off to the owner. Options: light-lane jobs run in-process within the "bursts under one period" limit, or the contract is raised. Never decide silently.
  - M1's watchdog wording follows whichever shape wins.

- **State dir**: `<dirs::cache_dir()>/tldr/governor/`, override `TLDR_GOVERNOR_DIR` (tests use a temp dir). It holds `slot-0..N-1.lock`, `ram-0..M-1.lock`, `turnstile.lock` and `light-turnstile.lock`.
- **Crash-safe slots**: each slot is a `flock(LOCK_EX|LOCK_NB)` on one file, reusing the pattern of `commands/daemon/pid.rs:183-261` (Windows `LockFileEx`, as there). The kernel releases a slot when its process dies, so there is no coordinator and nothing goes stale.
- **Queue**:
  - Every waiter polls `flock(LOCK_EX|LOCK_NB)` on `turnstile.lock` with backoff and a deadline. A blocking `flock` cannot honour the timeout. The turnstile holder polls for free slots, and releases the turnstile once it has its slots.
  - Only the turnstile holder polls slots, so the herd is small. The order is roughly FIFO, not strict.
  - Queue timeout `TLDR_QUEUE_TIMEOUT` (default 90 s, so it fits inside an agent's 2-minute Bash timeout). On timeout: exit code 75 and a stderr line `tldr: busy — N jobs queued, retry` (JSON on `-f json`).
- **Two lanes, so `tldr body` never waits behind a long search**:
  - Light lane: 2 of the 7 slots, own turnstile. It takes single-file commands on inputs up to 2 MB (body, structure/extract on one file, search on a named file).
  - Heavy lane: everything else, the other 5 slots.
  - Both lanes count against the same 7-thread total.
- **Threads per job**:
  - A heavy job takes 1 slot, plus any free slots up to `TLDR_MAX_THREADS_PER_JOB` (default 4). It then sizes rayon with `ThreadPoolBuilder::num_threads(slots).build_global()` in `main.rs` before any rayon use.
  - `daemon_router.rs:67,183` switches to a current-thread tokio runtime.
  - The daemon's and tldr-daemon's tokio workers drop to 2. CPU work runs in a rayon pool sized to the slots held. Jobs go in through `pool.spawn` with a `oneshot` reply, never `ThreadPool::install`, which would block a tokio worker; two jobs would freeze a 2-worker daemon.
  - Long-lived servers (daemon, MCP, tldr-daemon) cannot be stopped as a whole while serving others. They run each job in a supervised `tldr __job` child, as step 0 does, or they refuse the job. The step 0 prototype decides which.
- **50% duty cycle** (final shape set by step 0):
  - The supervisor alternates `SIGSTOP`/`SIGCONT` on the compute child, with a 20 ms period at `TLDR_CPU_DUTY` (default 0.5). Every thread of the job, including tree-sitter and regex internals, then runs at most half of each period, so at most 50% of whatever core it is on.
  - If duty cycling fails, the job exits non-zero; it never runs unthrottled.
  - The child sets `QOS_CLASS_UTILITY`, so macOS prefers efficiency cores.
- **Defaults**: `TLDR_MAX_WORKERS` = floor(logical cores / 2), here 7. Config file `<config_dir>/tldr/governor.toml` overrides the defaults, and env overrides the file. There is no off switch. Ungoverned baselines come from a build made before G1.
- **Entry points**, each acquiring slots only around the compute, never while waiting on another tldr process (so there is no deadlock):
  - CLI direct compute: the router is tried first with no slot held; the fallback acquires.
  - CLI daemon per request.
  - MCP per tool call (`tldr-mcp/src/server.rs`).
  - The `tldr-daemon` binary per handler.
  - The `tldr_differential` self-spawn inherits the gate, because the child is a `tldr` process.
- **New command `tldr governor status`**: slots in use, holders (pid and command), queue length, RAM tokens, model server pid.

### G1 revision 2026-12-07 — real-time adaptive admission (owner goal)

Owner goal 2026-12-07 (verbatim on TRDD-20BE6NQT): the number of running jobs follows system resources "measured in realtime, audo adjusting regularly to always keep all cores under 50% usage". This section replaces the fixed 7-slot rule above; everything else in G1 stands. Reviewed in two rounds on 2026-12-07.

- **Measured facts it rests on.**
  - `kern.clockrate` hz = 100, and the per-core counters of `host_processor_info(PROCESSOR_CPU_LOAD_INFO)` were sampled on 2026-12-07 with `scripts_dev/governor-proto/src/bin/ticks.rs`: 99-100 ticks per core in 1 s, 24-25 in 250 ms. So they advance every 10 ms. Over a window W, one core reads in steps of 1/(100·W): 10% at 100 ms, 4% at 250 ms, 1% at 1 s. The 14 cores summed read in steps of 1/(1400·W): 0.3% at 250 ms.
  - 14 logical CPUs here (10 performance, 4 efficiency).
  - Supervised `tldr body main.rs --from 1 --to 200`, duty 0.5, period 20 ms: mean 7.7 ms, max 10.3 ms over 100 runs; plain 4.6 ms mean (hyperfine, not alternating, no cargo or rustc running, other load not measured). Mean overhead +3.1 ms; the max bounds the total. Earlier step 0 figures are p95 with a `tldr --version` child (+21 ms over 50 noisy runs, +4.6 ms over 200), a different statistic.
  - `libc` 0.2.180 (the locked version) declares `host_processor_info` and `PROCESSOR_CPU_LOAD_INFO`: no new crate.
- **Sampler.** Per-core `[user, system, nice, idle]` ticks from `host_processor_info(PROCESSOR_CPU_LOAD_INFO)` (macOS) or `/proc/stat` (Linux).
  - `<governor dir>/load.snap` holds a ring of the last 5 samples, each `(t_ns, ticks[ncpu][4])`, with `t_ns` from `CLOCK_MONOTONIC`, which is system-wide on macOS and Linux and does not jump with NTP.
  - A reader takes a fresh sample and diffs it against the newest stored sample at least 250 ms old (aggregate load) and the newest at least 1 s old (per-core load). It never sleeps when such samples exist.
  - It appends its sample when the newest stored one is at least 250 ms old and it gets `load.lock` without blocking (write temp file, then `rename`).
  - No sample at least 250 ms old: a heavy job takes one synchronous 250 ms sample. A light job does not wait (see light lane) and appends its own sample when it finishes, so the next caller has a baseline.
  - No sample at least 1 s old: `free(x)` cannot be read to 1%, so the per-core check is skipped and only the aggregate rule decides; it is applied again once a 1 s window exists.
- **Signals.**
  - `E` (external load, in cores) = aggregate busy cores over the window minus `R` (tldr CPU rate, in cores).
  - `R` = sum of the CPU rates the supervisors write into their slot files (from `getrusage`/`proc_pid_rusage` deltas of their child, refreshed every 500 ms).
  - `T` = threads held by tldr jobs (from the slot files).
  - `free(x)` = cores whose 1 s busy fraction is below x.
- **Heavy admission** (turnstile holder, at most one new slot per 250 ms tick): admit while `E + 0.5·(T+1) ≤ 0.5·ncpu − 0.5` and `free(0.45) ≥ 1`. Hard ceiling `floor(ncpu/2)` threads, light slots included.
  - Admission example, ncpu = 14, one core pegged by another program (E = 1.0): at T = 6, 1.0 + 0.5·7 = 4.5 ≤ 6.5, so a seventh thread is admitted; at T = 7 the hard ceiling blocks admission whatever the load.
  - Progress rule: with T = 0 one heavy job is admitted regardless, so tldr never starves.
- **Heavy back-off.** A supervisor re-samples every 500 ms.
  - When `E + R > 0.5·ncpu`, it multiplies its duty by 0.8, floor 0.1.
  - When `E + R ≤ 0.5·ncpu − 1`, it adds 0.05, cap 0.5.
  - Back-off example at the ceiling, same machine: T = 7 threads at duty 0.5 give R = 3.5, so E + R = 4.5 ≤ 7. No back-off.
  - The test runs at T = 7 with one externally pegged core and asserts no back-off.
- **Light lane.** 2 reserved slots out of the `floor(ncpu/2)` ceiling (so at most 5 heavy threads), always supervised, counted in `T` and `R`. Duty stays fixed at 0.5 (no back-off), so a light job keeps the 20 ms contract measured above and never exceeds 50% per thread.
  - Members: `body` and other line-range reads. `structure`/`extract` of one file stay heavy: on 2026-12-07 a hyperfine run of `structure` on a 2 MB file (2 warm-up plus 20 runs per command, supervised and plain) had not finished after about 20 minutes and was stopped (synthetic input, one file repeated seven times; machine load average up to 105). So they are not light. A clean measurement sets any size bound later.
- **Contract wording for the docs.**
  - Each tldr compute thread runs at most 50% of every 20 ms period.
  - Heavy work starts only while external load plus tldr load stays at or below half the machine with half a core of margin.
  - Light work starts on its reserved slots and refreshes the load reading.
  - tldr cannot hold a core under 50% against another program. macOS has no core pinning, so two tldr threads may briefly share a core.
- **Memory.** CPU is adaptive. RAM keeps M1 fixed 15% cap (owner answer of 2026-12-06), and M1 admission additionally refuses a reservation larger than currently available memory (`host_statistics64` free + inactive pages on macOS, `MemAvailable` on Linux), read at admission.
- **Tests.**
  - Primary instrument: (user + sys) ÷ (wall × threads) of the child from `getrusage` or `/usr/bin/time -l`, at most 0.55. `ps -M` is a cross-check only.
  - An external busy loop on k cores must lower the admitted slot count reported by `tldr governor status`, and the count must not change more than once per second under steady load (oscillation check).
  - One pegged core at T = 7: no back-off.
  - Step 0 tests: no "suspended"; kill -9 of the supervisor leaves no stopped orphan.

### S1 — search call graph (root cause of the incident)

- Build the call graph only over files that hold a match plus the files they import, not the whole root. If the project has more than `TLDR_CALLGRAPH_MAX_FILES` (default 5,000) files and the narrowed scope cannot be built, skip the call graph and add a warning to the report (`warnings`, the existing serde-default field): "call graph skipped: 33,895 files; pass --callgraph-full to force". Search must not exit 0 with missing caller/callee data unless the output says so.
- Parallelize Step 10 (`builder_v2.rs:903-989`) through per-file rayon with a final merge.
- Stop the second full-tree count walk (`enriched.rs:573-606`) by counting during the regex walk.
- Switch the structure parse in `enriched.rs:~973` from the global parser lock to `parse_file_threadlocal` (`ast/parser.rs:807`).

> S1 is superseded in part: the revised proposal on card TRDD-YH1U942P wins over this section.

### M1 — memory budget

- **RAM tokens**:
  - Cap = `TLDR_RAM_CAP` (default 15% of physical RAM, from `sysctl hw.memsize` on macOS, `/proc/meminfo` on Linux), cut into 256 MB tokens: 38 here (9.6 GB).
  - A job reserves an estimate (input bytes × per-command factor, at least 1 token) atomically under the turnstile, together with its CPU slots.
- **Enforcement**:
  - The supervisor (G1 step 0) reads the compute child's footprint every 100 ms (`proc_pid_rusage` `ri_phys_footprint` on macOS, `/proc/<pid>/statm` on Linux).
  - Above the reservation, it tries to take more tokens. If none frees up within 5 s, it signals the parent, which writes `tldr: memory budget exceeded (used X, reserved Y, cap Z)` with `write(2)` and exits with code 76.
- **Bounded rewrites, so whole-project commands fit**:
  - BM25 (`search/bm25.rs:74-83,313-370`) stops keeping `content: String` per document and stores term frequencies only, re-reading a file for previews.
  - The call-graph build (`builder_v2.rs:~108`) processes files in chunks instead of collecting the whole tree.
  - `ParserPool` (`ast/parser.rs:113`) is capped.
  - The daemon cache keeps its 512 MiB limit, now counted against the tokens it holds.

### E1 — one shared fastembed instance

- `tldr model-server`: a machine-wide singleton through `flock` on `<cache_dir>/tldr/model/server.lock`, with a Unix socket at `<cache_dir>/tldr/model/embed.sock`.
  - It loads one `Embedder` (`semantic/embedder.rs`) and serves embed requests from a single internal queue.
  - Its RAM tokens are held for its lifetime, and it runs under the same governor (slots and duty cycle).
  - It exits after 30 min idle.
- The first client starts it (`setsid`, waiting up to 10 s for the socket).
- Every `Embedder::new` call site (`semantic/index.rs:312,388`, `commands/embed.rs:146`, the daemon's `semantic_index`) goes through an `EmbedClient` instead. Dropping an index no longer reloads the model.
- **Owner decision needed, asked before E1 starts:** should `--features semantic` be on in shipped releases?
  - Turning it on in `fork-release.yml` changes all 5 shipped targets: ONNX Runtime must build for each one, plus a 110 MB download on first use.
  - The default in this plan is local only: the reinstall uses `--features semantic`, and `fork-release.yml` stays unchanged until ONNX Runtime has been verified on all 5 targets.

### X1 — the other model

- Open an issue on the owning Emasoft repo with the same single-instance and queue requirements.
- The owner did not name the model, so ask: fastedit's merge model, or the mlx-decision server.

## Rust performance discipline (rust-performance-skills, rust-skills; owner order)

Every implementation worker loads `rust-performance-skills:rust-performance-engineering` plus the specialist each card needs:
- G1: `rust-async-concurrency`, `rust-unsafe-soundness`. The flock/kill/proc_pid_rusage FFI needs a `// SAFETY:` comment per unsafe block. Tokio CPU work moves to a slot-sized rayon pool through `pool.spawn` and a `oneshot` reply.
- S1: `rust-performance-core`, `rust-math-algorithms-performance`.
- M1: `rust-memory-simd-io-performance`.
- E1: `rust-architecture-patterns`. The server is an actor with one bounded request queue.

Each card states its performance contract and bottleneck class, and follows profile-first (`perf-profile-first`): no optimization without a before/after measurement.
- **Profiling build**: the env-var build in the blazing-rust section below (no `Cargo.toml` change). Use it to pin the exact S1 hot function before rewriting it.
- **S1 contract**: the janitor-repo search under 60 s **governed wall time** (50% duty cycle on; the ungoverned regex floor is 24.6 s, so duty cycling alone roughly doubles it), and under 30 s of user+sys CPU time. Before/after numbers come from `hyperfine` (at least 5 runs) on the profiling build, plus a `sample` flamegraph showing Step 10 is gone from the top.
- **G1 contract**: overhead per `tldr body` call at most 20 ms (p95 over 50 runs, measured), and slot handoff under 50 ms. A criterion bench `governor_acquire` covers this.
- **M1 contract**: peak footprint on a 30k-file BM25 build reduced (measured with `/usr/bin/time -l` max RSS before/after), and never above the reserved tokens.
- **Rule checks per diff**: bounded channels only (`async-bounded-channel`); no lock across `.await`; `with_capacity` and buffer reuse in walkers; `FxHashMap` only for trusted internal keys, never paths from untrusted input (`perf-ahash`); `#[cold]` error paths; review findings cited by rule id.

## blazing-rust method, applied to every card (owner order)

Read in full from `~/Downloads/blazing-rust-master.zip`; it is not installed, only extracted to `/tmp` to read.

1. **Baseline before any edit.**
   - Build: the release profile (`lto = true`, `codegen-units = 1`, `opt-level = 3`) with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_STRIP=false`. The environment variables keep `Cargo.toml` unchanged, and the build has symbols, so profiles become readable. This replaces the `[profile.profiling]` idea above.
   - Record the input, exact command, toolchain, CPU (M-series, 10P + 4E cores) and thread count.
   - Timing: `hyperfine` (installed), at least 5 runs, warm-up 1, alternating baseline and candidate. Report the median and variability.
   - Profiler: `samply` is not installed, so use macOS `/usr/bin/sample` and Instruments. Installing samply needs authorization, so it is not assumed.
2. **Floor first.** On the incident repo the regex pass already costs 24.6 s wall but only 2.3 s user plus 7.6 s sys. It is syscall- and I/O-bound (33,895 files opened, `stat` and `canonicalize` per directory), not CPU-bound.
   - The S1 floor is about the read time of the matched file bytes plus one walk.
   - Step 10's cost is the gap above that floor, and it is mostly removable work.
3. **S1 candidates in evidence order (one change at a time, each measured, kept only above the noise):**
   1. Remove unnecessary work:
      - Scope the call graph to matched files and their imports.
      - Drop the second full-tree count walk; count during the regex walk.
      - Stop Step 10 re-reading each file: carry the source loaded in the parse step, or its line-offset table.
   2. Algorithm: the type resolver's backward scans rebuild a `String` per line, for each call site. Build the line index once per file, borrow `&str` slices, and bound or memoize the backward search. This turns call sites × lines into roughly linear work.
   3. Walk:
      - Skip `canonicalize` per directory unless a symlink is followed.
      - Use the `ignore` crate's `WalkParallel`, already a dependency, with the worker count set from governor slots.
      - Read files into one reused `Vec<u8>` buffer per worker, not a fresh `read_to_string`.
   4. Text search:
      - Compile the regex once, already true; check it.
      - Use `find` and `is_match`, never captures.
      - For literal needles, std search is the default. `memchr` is in `Cargo.lock` but only as a transitive dependency, so a direct `memchr` dependency is new: propose it only with a measurement, and only with authorization.
   5. Parallel: Step 10 per file with rayon `fold` plus `reduce` (task-local maps, merge at the end), `with_min_len` tuned from measurement, and threads bounded by the governor.
   6. Collections:
      - `sort_unstable` where order of equal elements does not matter (output order must stay byte-deterministic, so sort keys stay total).
      - `entry` API.
      - `FxHashMap` only for internal ids, never for paths from untrusted input.
   7. Compiler, reported only and never shipped without authorization: thin vs fat LTO, and PGO trained on the search and structure workloads. These are measured and reported.
4. **Resource contract.**
   - tldr-core is a library, so it must not grab threads or global state on its own. The governor lives in a new small crate `crates/tldr-governor`, used by the binaries (tldr-cli, tldr-mcp, tldr-daemon).
   - tldr-core takes a `ThreadBudget` / `MemoryBudget` argument (defaulting to serial and unbounded for library callers), and only the binaries install the global rayon pool. This updates G1's "new module in tldr-core".
5. **Lines not to cross:**
   - Output stays byte-identical on every fixture, checked by diffing JSON before and after over the search, structure and calls suites plus the incident repo.
   - No `unsafe` beyond the FFI the governor needs (`flock`, `kill`, `proc_pid_rusage`, `pthread_set_qos_class_self_np`). Each such block has a `// SAFETY:` comment and a safe wrapper.
   - No new dependencies without saying so. G1 and S1 expect no new crates. `libc` and `windows-sys` are already in the lock; the new `tldr-governor` crate takes them directly. Making `memchr` or `ahash` a direct dependency counts as new, because both are only transitive.
6. **Report per card:**
   - the bottleneck;
   - each change with its keep or revert decision;
   - the hyperfine commands and medians with spread;
   - max RSS (`/usr/bin/time -l`) before and after;
   - the remaining gap to the floor;
   - the next candidate not taken, with its expected gain;
   - multicore wall-clock gains kept separate from single-core efficiency.

## Rust skills digest applied (owner orders: "read ALL skills about rust optimization", "check the rust skills i added")

Skills read:
- the 20 rust-performance-skills specialists plus `rules/index.json`;
- the rust-skills `perf-`, `opt-`, `mem-`, `conc-`, `async-`, `unsafe-` and `anti-` rule cards, each from its `## Why` heading onward (every card has one);
- rust-ci-performance, the `rust` skill and blazing-rust.

No skill covers flock slots, the SIGSTOP duty cycle, QoS or footprint watchdogs. Those parts rest on this plan's own design.

**G1 additions**
- Runtime flavour per production site:
  - `current_thread` for the 10 CLI clients: `daemon_router.rs:67,183` and `daemon/{notify,start,stop,query,cache_clear,cache_stats,warm,status}.rs`.
  - `multi_thread().worker_threads(2).max_blocking_threads(held slots)` for the daemon server and `tldr-daemon/src/lib.rs:55`.
  - The 3 sites in `daemon_registry.rs` (`:998,1046,1105`) are test-only according to the digest, which places them after `#[cfg(test)]` at `:517`. This was not re-verified; the worker checks it before skipping them.
  - Rejected: the async-tokio-runtime example (`parallelism * 2` workers, 32 blocking threads), because it breaks the 7-thread cap.
- `spawn_blocking` is not a CPU pool.
  - Today the `tldr-daemon` crate uses it (20 sites in handlers and `server.rs`), plus one in `bugbot/l2/daemon_client.rs`. The per-project `TLDRDaemon` and MCP do not use it (verified by search).
  - Long-lived servers hand CPU work to a slot-sized rayon pool through `pool.spawn` and a `oneshot` reply, never `install`, which blocks the tokio worker.
  - The CLI, one job per process, may call `build_global`.
- Threads outside any pool count against slots:
  - the detached timeout thread of `limits.rs:374,402` (it keeps running after a timeout);
  - `quality/churn.rs:356`;
  - one thread per tool in `diagnostics/runner.rs:516`.
  The timeout thread must join or be cancelled cooperatively, so it never runs unaccounted.
- Keep `panic = "unwind"`. `abort` would skip the slot and SIGCONT drop guards and break the `catch_unwind` sites in `tldr-mcp/src/tools/mod.rs:124` and `semantic/enrichment.rs`.
- RAII order (`mem-drop-order`): the job's pool is dropped before its slot guard. The duty-cycle guard sends SIGCONT on drop.
- MSRV: no manifest declares `rust-version`. Avoid APIs newer than the release CI toolchain (`AtomicUsize::try_update`, `DropGuard`, the `Allocator` trait); use `compare_exchange` loops and plain guards.

**S1 additions**
- Baseline on `main` after Step 0 has parked the #18 diff, and measure again when #18 is merged: its `RegexAllLangs` change widens the set of files read.
- Folding the count walk (`enriched.rs:573-606`, inside `do_regex_search`) must keep `languages_searched` and the `files_skipped` subtraction.
- Use one parser per worker through `thread_local!`. A `par_iter` over Step 10 gains nothing while the global parser Mutex serializes the workers.
- Intern names to `u32` and keep the call graph as `Vec` adjacency (`math-graph-compact-ids`). Use sets instead of `Vec::contains`.
- Hashing: `FxHashMap` only on interned `u32` ids. Strings from scanned repos keep SipHash: `ahash` is only a transitive dependency, so making it direct is new and needs authorization.
- Backward scans: a line-start offset index built once per file and binary-searched, with borrowed `&str`. `memchr` is only transitive too, so std byte search is the default, and a direct `memchr` is proposed only with a measurement.
- Pipeline stages (walk → parse → resolve) use `std::sync::mpsc::sync_channel(N)` under `thread::scope`. Do not add crossbeam-channel: it is not in `Cargo.lock`.
- Report single-core and multicore gains separately. The machine-wide ceiling is about 3.5 cores (7 threads × 50%).

**M1 additions**
- BM25 postings use a `u32` doc id and a `u16` term frequency, with interned terms. Call `shrink_to_fit` or convert to `Box<[T]>` after the build. Snippets come from byte offsets and a re-read.
- One `bumpalo` arena per file, reset after the file. `bumpalo` is a direct dependency of tldr-cli but not of tldr-core, where BM25 lives. Adding it to tldr-core adds no new crate to the lock, but it is stated in the commit. Drop each file's text once it has been extracted (`mem-take-replace`).
- `ParserPool`: a `Vec` capped at the held slots, behind a `Condvar`.
- Retained capacity counts against the 15% cap: buffers above a threshold are shrunk, and per-worker scratch is charged against the job's tokens. Do not switch the global allocator; mimalloc would be a new dependency.

**E1 additions**
- An actor with a bounded `mpsc` queue and `oneshot` replies. When the queue is full, it replies "busy" (`try_send`), never blocks without limit.
- It drains up to N queued requests into one embed call.
- Framing is length-delimited, with the read buffer outside `select!`, because `read_exact` is not cancel-safe there.
- Connections go into a `JoinSet` with a concurrency cap.
- ONNX Runtime intra-op threads equal the held slots.
- Client timeouts exceed one duty-cycle slice plus the queue timeout.

**Measurement additions**
- Report user and sys time next to wall time, because time spent stopped under SIGSTOP is not CPU time.
- Report the build (before G1 = ungoverned, after G1 = governed), the slot count, the profile and the toolchain with each number. There is no off switch.
- Ask which profile produced the 24.6 s / >16 min figures (release with fat LTO, or dist with thin LTO), and use the same one.
- Governor tests use controlled clocks, not sleeps, and cover cancellation, saturation and shutdown. A flaky test is never fixed by raising limits or adding retries.
- These need authorization first:
  - loom (a new dev dependency), dhat and tokio-console (new dependencies);
  - samply and cargo-instruments (tool installs).
  Until then: `/usr/bin/sample`, `/usr/bin/time -l` and hyperfine.

## Docs (owner order: update `--help`, skills and README, including stale parts)

- `--help` for the new `governor` command and the env vars.
- README, `docs/` (new `docs/governor.md`) and `skills/tldr-code/SKILL.md`: exit codes 75 and 76, the queue and lanes, the caps.
- Reread each touched section against `target/release/tldr --help` and fix stale claims found there.
- One CHANGELOG entry per card under `## Unreleased`. First fix the mislabelled first `## Unreleased` block: it is already shipped, so it gets its version heading.

## Verification (each test must fail on the current binary; fixtures stay under 4 GB)

- `governor_slots_v1`: 20 concurrent `tldr` processes on a fixture with `TLDR_MAX_WORKERS=3`. Each holder logs start and end through `TLDR_GOVERNOR_TRACE`, and the test asserts no more than 3 overlap.
- Crash release: `kill -9` a slot holder, and a queued job proceeds within 1 s.
- Queue timeout: with every slot held and `TLDR_QUEUE_TIMEOUT=2`, exit is 75 with the busy message.
- Light lane: `tldr body` finishes in under 2 s while the 5 heavy slots are busy.
- Duty cycle: a CPU-bound job sampled with `ps -o %cpu` every 200 ms stays at or below 55% per thread. Also check the ratio of CPU time to wall time from `getrusage` of the child.
- RAM: with `TLDR_RAM_CAP=64M`, a job over budget exits 76 with the message, and no partial JSON on stdout.
- Model server: two concurrent `tldr semantic` runs see one `model-server` pid; killing it makes the next client restart it.
- Search: the janitor-repo command from the incident finishes in under 60 s, with the call graph warning or a narrowed call graph.
- Gates: the new suites, the existing search suites, `make lint`, `cargo fmt --check`, then one `make check`.
- Install: copy the old `~/.cargo/bin/tldr` to `tldr.bak-0.4.1-fork.1`, then `cargo install --path crates/tldr-cli --features semantic --locked`. Check `command -v tldr`, `tldr --version` and `tldr governor status` through the bare command name.

## Critical files

- New: `crates/tldr-governor/` (`Cargo.toml`, `src/{lib.rs,slots.rs,supervisor.rs,memory.rs}`). It is added to the root `Cargo.toml` members and to the tldr-cli, tldr-mcp and tldr-daemon manifests, and it takes `libc`/`windows-sys`, already in the lock. `crates/tldr-cli/src/commands/governor.rs`, `crates/tldr-cli/src/commands/model_server.rs`, `crates/tldr-core/src/semantic/client.rs`, `docs/governor.md`
- Changed: `crates/tldr-cli/src/main.rs`, `commands/daemon_router.rs`, `commands/daemon/{daemon.rs,start.rs}`, `crates/tldr-mcp/src/server.rs`, `crates/tldr-daemon/src/handlers/*`, `crates/tldr-core/src/search/{enriched.rs,bm25.rs}`, `crates/tldr-core/src/callgraph/{builder_v2.rs,scanner.rs}`, `crates/tldr-core/src/ast/parser.rs`, `crates/tldr-core/src/semantic/{index.rs,embedder.rs}`, `Makefile`, `.github/workflows/fork-release.yml`, README, SKILL.md, CHANGELOG.md
- Reused: `pid.rs` flock pattern, `parse_file_threadlocal`, `references.rs:656-690` parallel scan, `limits.rs` cancel context, the `warnings` report field from #28.

## Known limits (stated in the docs)

- The 50% cap is a 20 ms duty cycle, not an OS guarantee: short bursts within one period can reach 100%.
- The FIFO order is approximate.
- An external process that links tldr-core as a library bypasses the governor unless it calls it.
