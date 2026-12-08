---
trdd-id: 0M2P188T
title: tldr coupling child hung 30 CPU-minutes once inside the test suite
column: todo
created: 2026-09-05T20:40:44+0200
updated: 2026-12-08T01:50:29+0100
current-owner: codebase-scan-2026-09-05
task-type: bugfix
min-approval-requirement: user
labels: [scan-2026-09-05, hang]
status: tasked
---

# tldr coupling child hung 30 CPU-minutes once inside the test suite

## ⏵ STATE — READ THIS FIRST ON RESUME (authoritative; supersedes the body) — 2026-09-06

- **IT RECURRED, and this time it was caught live and profiled.** On 2026-09-06, during
  `cargo test -p tldr-cli --no-fail-fast -j 2 -- --test-threads=2`.
- MEASURED on the live child (pid 26887,
  `tldr coupling <tmp>/mod.py <tmp>/client.py --format json -q`):

  | quantity | value |
  |---|---|
  | elapsed | 13 min 17 s, still running when killed |
  | CPU time | **15 min 42 s** |
  | CPU usage | 99.4-100 %, sustained |
  | RSS | 528 MB to 576 MB, climbing ~165 KB/s |

  It burns CPU continuously and ALLOCATES continuously. Same phenomenon as the body's original
  in kind (sustained CPU-minutes, not a slow test).
- **Thread attribution is UNRESOLVED, and the two numbers above disagree.** 15 min 42 s of CPU
  in 13 min 17 s elapsed is 118 %, which needs at least two threads burning — yet `ps` reported
  99-100 % and the 5-second profile showed the rayon workers parked in `registry::main_loop`.
  Both can be true if the early phase was parallel and it converged to one hot thread before
  sampling, but that is NOT established. Do NOT repeat the body's "on one core" as if it were
  measured here. `ps -M <pid>` gives per-thread CPU and settles it in one command; it was not
  run while the process was alive, which is the main thing to do differently next time.
- **A 60-second warning is NOT the signature — do not use it as one.** The same run printed
  libtest's 60 s warning for `verify_command::test_verify_default_current_dir`, and that test
  COMPLETED OK on the very next line. Both tests spawn the freshly built CLI, and a fresh
  binary stalls on first exec on this machine, so a 60 s warning alone is fully explained
  without any defect. What distinguishes the real thing is CPU TIME ACCUMULATING: a stalled
  binary burns ~0 % CPU; this one burned 15 CPU-minutes. Check CPU, not the wall clock.
- **Hot path, from `/usr/bin/sample` on the live process** (note: `sample` on PATH may resolve
  to an unrelated Python shim — use the absolute path):

  ```
  callgraph::builder_v2::build_project_call_graph_v2
    -> callgraph::resolution::resolve_call_with_receiver
      -> callgraph::resolution::resolve_local_fuzzy_match      (heaviest)
      -> callgraph::resolution::resolve_type_aware_fallback
        -> callgraph::type_resolver::find_var_in_line          (str::match_indices)
        -> callgraph::type_resolver::find_type_annotation
        -> callgraph::type_resolver::resolve_python_receiver_type
  ```

  `str::match_indices` / `TwoWaySearcher` inside `find_var_in_line` carries the deep-frame
  weight, and that part had real sample counts beside it.
- **CORRECTION — the top frame above is WRONG. `build_project_call_graph_v2` is NOT on this
  command's path.** It is called from `patterns/temporal.rs` and `commands/calls.rs`;
  `coupling.rs` uses its own `find_cross_calls` (coupling.rs:1409, invoked at 1920-1921). The
  bad symbol reached the diagram through a bad method: per-symbol counts taken with `uniq -c`
  over mangled names in the text dump, which measures call-graph BREADTH and sweeps in other
  threads' frames, not time. Only the deep-frame excerpt was weighted. Re-profile and read the
  per-thread breakdown before trusting any ordering here.
- **RETRACTED: "the read-set is just those two files" and the 18-line argument built on it.**
  An earlier revision of this card asserted both, from reading only `coupling.rs::run`'s first
  40 lines. The full path was then traced and it is not what that claimed. `coupling.rs:1973`
  calls `analyze_coupling(&args.path_a, ...)` in `tldr_core::quality::coupling` (imported as
  `core_analyze_coupling`), and that function does:

  ```
  analyze_coupling(path, ..)                       quality/coupling.rs:441
    -> detect_dominant_language(path)
    -> build_project_call_graph(path, lang, None, true)   callgraph/builder.rs:29
         config.use_type_resolution = true                builder.rs:40
         WorkspaceConfig::discover(root)                  builder.rs:50
    -> analyze_coupling_with_graph(path, ..)
  ```

  So the command DOES walk the filesystem (workspace-marker discovery) and DOES enable type
  resolution. The two `read_file_safe` calls are only the pair-comparison half; the call-graph
  half takes a ROOT.
- ## ✅ HOT PATH LOCALIZED (main thread) — this bullet supersedes every earlier account
  Scope, stated up front because an earlier heading said "ROOT CAUSE LOCALIZED" and that was
  too strong. Locating a hot path is not knowing whether the work terminates, and this is one
  5-second window at minute 13 of a 13-minute burn.
- **The "second hot thread" question is ANSWERED for the sample window — there wasn't one.**
  An earlier revision called this permanently unanswerable. It is not. The histogram's largest
  entry is `__psynch_cvwait` at 47124, and the sample carries 15 thread headers — line 24 is
  `com.apple.main-thread`, lines 539-838 are workers `…468`-`…481`, so 1 main + 14 workers,
  each sampled 3366 times. **14 x 3366 = 47124 exactly**, so every worker was parked in a
  condvar wait at EVERY sample — zero work across the window.

  The whole histogram reconciles, which is what rules out the exact match being a coincidence
  or the counts being some other unit:

  **The complement closes it exactly, so this is an identity and not a coincidence:**

  ```
  total samples   = 15 threads x 3366 = 50490
  minus cvwait                        = 47124
  remainder                           =  3366   <- exactly the main thread's own count
  ```

  Nothing is unaccounted for. Every non-`cvwait` sample in that histogram belongs to the main
  thread, which is what makes the table below a main-thread profile rather than an aggregate.
  Corroborating from a second instrument: `ps` showed 99.4-100 % — one hot thread — not ~200 %.
  And the listed `>= 5` entries sum to 3340, leaving 26 in the collapsed sub-5 tail.

  **Confirmed by READING the worker subtrees, not only by the sum.** The arithmetic alone could
  not separate "all 14 parked throughout" from "mostly parked, with ~26 samples of work mixed
  across threads" — the residual is the same size as that ambiguity. Lines 539-860 settle it:
  14 worker headers, 14 `cvwait` occurrences, and every frame in those subtrees is
  `__rust_try` / `Condvar::wait` / `pthread condvar wait` at the FULL 3366 count, with no
  branching and no other leaf. Each worker sat on one unbranched parking chain for the whole
  window, so the 26 cannot be worker time.
- **SEPARATE FINDING, do not weld it to the one above.** The cvwait identity proves only that
  the WINDOW was single-threaded; it says nothing about minutes 0-12. What says multi-core
  activity happened at all is a different calculation: 15 min 42 s of CPU over 13 min 17 s
  elapsed is 118 %, so more than one core was busy at SOME point. Combining the two: multi-core
  work occurred, and it was not at minute 13.
  It is tempting to call that "an earlier parallel phase", and an earlier revision did — but
  `ps` TIME is cumulative across threads INCLUDING ones that have already exited, and `%CPU` is
  a short-window average, so the two were never measured over the same interval and no phase
  structure has been observed. Sample EARLY as well as late next time; do not assume a phase.
  So the open question is not "who else was hot?" but "when did the parallel phase end, and
  what was it doing?" — materially smaller, and answerable on the next occurrence by sampling
  early as well as late.
  The profile was right from the beginning. My CODE SEARCHES were wrong, for one mundane
  reason: I grepped `coupling.rs` for `callgraph` and got ZERO hits, then built four
  conclusions on that zero. The function is `augment_with_project_call_graph` — `call_graph`
  WITH AN UNDERSCORE. The pattern could not match it.

  The real path, from the sample's own weights (3366 of 3366 samples, main thread):

  ```
  tldr::main                                          main.rs:460
   -> tldr::run_command                               main.rs:698
    -> patterns::coupling::run
     -> patterns::coupling::run_pair_mode             <- PAIR mode, as established
      -> patterns::coupling::augment_with_project_call_graph   coupling.rs:1487, CALLED AT 1936
       -> callgraph::builder::build_project_call_graph
        -> callgraph::builder_v2::build_project_call_graph_v2        3327
         -> extract_and_resolve_calls                                3327
          -> resolve_call_site_for_builder                           3327
           -> resolve_method_or_attr_call                            3326
            -> BuilderResolutionContext::resolve                     3326
             -> resolution::resolve_call_with_receiver          1451 + 1389
              -> resolution::resolve_global_fuzzy_match         1109  -> Vec::spec_from_iter
              -> resolution::resolve_local_fuzzy_match          1389  -> Vec::spec_from_iter
  ```

  Consequences, each replacing an earlier claim on this card:
  - `build_project_call_graph_v2` IS on the pair-mode path. Retracted, un-retracted, then
    re-retracted across four commits; the UN-retraction was the correct one.
  - The read-set is NOT the two files. `augment_with_project_call_graph` builds a project call
    graph, so the earlier "18 lines is the whole input" argument does not hold. Terminating vs
    non-terminating remains open on the evidence here.
  - **INCLUSIVE vs SELF time — read this before quoting the numbers above.** Every count in
    that tree is INCLUSIVE: 3327 at `build_project_call_graph_v2` means it was ON THE STACK in
    3327 samples, not that it burned CPU itself. The tree establishes the PATH; it does not by
    itself locate the cost.
    The actual self-time leaves, read from the deepest frames, are spread rather than
    concentrated: `std::collections::hash::map::Iter<String, ..>` over a `tldr_core::callgraph`
    map (429), `hashbrown::raw::RawIterRange<(String, ..)>` (159), `_platform_memmove` (141),
    plus a tail of smaller unnamed frames — summing well below 3366, which is what a hot loop
    doing varied work looks like.
    **SELF TIME, read from `sample`'s own "Sort by top of stack" histogram** (line 913 of the
    dump — the section that answers this directly, rather than inferring from the call graph):

    | self time | symbol |
    |---|---|
    | 47124 | `__psynch_cvwait` — parked threads, i.e. the idle rayon pool |
    | **725** | `hashbrown::raw::RawIterRange<(String, ..)>` |
    | 358 | `hashbrown::map::Iter<(String, ..)>` |
    | **354** | `core::str PartialEq::eq` **in the `glob` crate** |
    | 217 | `callgraph::types::FuncIndex::iter` closure |
    | 209 | `String::as_str` (in `tldr_core`) |
    | 183 | `_platform_memmove` |
    | **151** | `callgraph::resolution::resolve_local_fuzzy_match` closure |
    | 102 / 97 / 44 | `PartialEq` eq/ne **in the `ignore` crate** |
    | 89 | `ControlFlow` in `callgraph` |
    | 45 | `FuncIndex::find_by_name` closure |

    Two distinct cost centres, and the second was invisible until this table was built properly:
    - **Hash-index iteration + resolution** — 725 + 358 + 75 + 42 hash iteration, plus
      `FuncIndex::iter` 217, `resolve_local_fuzzy_match` 151, `find_by_name` 45,
      `String::as_str` 209. Consistent with scanning the whole function index per call site.
    - **STRING COMPARISON INSIDE THE `glob` AND `ignore` CRATES** — 354 + 102 + 97 + 63 + 44
      ~= 660 samples, identified by the crate hashes in the mangled symbols (`..4glob`,
      `..6ignore`), which is VERIFIED. That those calls come from the file walk under
      `respect_ignore: true` is the obvious reading but is INFERRED — the call path was not
      traced, and both crates could in principle be reached elsewhere. Either way it is a
      comparable share of identifiable self time to the resolution work, so a fix aimed only
      at resolution would leave it untouched.
      By contrast the two big hashbrown entries ARE callgraph's: both carry the suffix
      `tldr_core::callgraph::types`, checked, so they are not `ignore`'s internal maps.

    `TwoWaySearcher::next` at 7 confirms `find_var_in_line` / `match_indices` — twice named on
    this card as the hot path — is noise.

    **How the previous version of this table was wrong**, since it was published: I rendered it
    through a `sed` that stripped mangled symbol names, so lines whose symbol was stripped
    showed as BARE NUMBERS and I attributed them to the symbol above. `RawIterRange` is 725, not
    358; the 354 belongs to `glob`; and the "`memmove` long tail" never existed. Read this
    section from the raw dump, not through a filter that can silently drop the label.
  - The `find_var_in_line` frames I once called the hot path were 7 and 3 samples out of 3366,
    under 0.2 % — a negligible branch I mistook for the peak because my symbol grep matched
    `tldr_core` names and structurally EXCLUDED `tldr_cli`'s own frames, where the real chain
    starts.
  - **The timeout gap is now exact:** the last check is line 1912 and the expensive call is
    line 1936, so `augment_with_project_call_graph` runs entirely unguarded.
    Why this was NOT fixed on the spot, having been called small: there is no knob to set.
    `BuildConfig` (`core/src/callgraph/types.rs:92-111`) carries `language`,
    `use_workspace_config`, `workspace_roots`, `use_type_resolution`, `respect_ignore`,
    `parallelism`, `verbose` — and NO deadline or budget field. Adding a check around line 1936
    would report lateness after the fact without bounding anything, since the time is spent
    inside the call. A real bound means threading a deadline through
    `build_project_call_graph_v2` -> `extract_and_resolve_calls` -> the resolution loop, which
    changes a signature every callgraph consumer uses. That is a genuine piece of work, not a
    few lines, and it is the reason this is filed rather than patched.
- NEXT ACTION: read `resolve_global_fuzzy_match` and `resolve_local_fuzzy_match` in
  `core/src/callgraph/resolution.rs`, looking at what they collect per call site and how many
  times the builder retries them. Two candidate shapes, both fitting the weights above: a
  per-call-site full-index scan that is quadratic in (call sites x functions), or a retry that
  never converges. The Vec allocation per attempt is the handle either way.
- Superseded detail, kept only so the earlier commits are readable — the pair-mode surface
  below is accurate as far as it goes, but INCOMPLETE: it omits the 1936 call above, which is
  exactly the omission that produced the wrong conclusions.

  ```
  run_pair_mode              coupling.rs:1844-1968
    1872-73  read_file_safe(path_a), read_file_safe(path_b)   <- the ONLY file reads
    1907-08  extract_module_info(..)   local, coupling.rs:359
    1912     timeout check             <- the LAST one
    1920-21  find_cross_calls(..)      local, coupling.rs:1409
    1965     output_pair_report -> return
  ```

  `core_analyze_coupling` — the entry that reaches `build_project_call_graph` and thence
  `build_project_call_graph_v2` — is at line 1973, inside `run_project_mode`, a DIFFERENT
  function that pair mode never enters. So:
  - the READ-SET IS the two files, now checked across the whole of `run_pair_mode` rather than
    its first 40 lines, and `coupling.rs` has no `read_dir` / `WalkDir` / other `File::open`;
  - `build_project_call_graph_v2` IS NOT on the hung path. The original retraction was right;
    the un-retraction that followed it was wrong, made by tracing a chain without checking
    that its first hop executes in this mode.
- **CONSEQUENCE — a genuine, narrow contradiction. Do not paper over it.**
  Two things are separately true and they do not fit:
  1. The weighted frames ARE the main thread's. They were read from the sample's lines 24-538,
     where line 24 is `Thread_… com.apple.main-thread` and the next thread header is 539. So
     the main thread really was inside `callgraph::type_resolver::find_var_in_line`.
  2. Pair mode's traced path cannot reach it. `coupling.rs` has ZERO occurrences of `callgraph`
     or `type_resolver`; `extract_module_info` (359) and `find_cross_calls` (1409) are both
     local and their bodies call no `tldr_core` entry point; and pair mode uses none of
     `core_analyze_coupling` / `compute_martin_metrics_from_deps` / `analyze_dependencies`.

  So the gap is in a helper NOT yet traced, not in the profile. `coupling.rs` does use
  `tldr_core::quality::coupling` 18 times and `tldr_core::analysis::deps` 8 times somewhere in
  the file, and `quality/coupling.rs:43` imports `crate::callgraph::build_project_call_graph` —
  so a reachable route plausibly exists through a helper called below `extract_module_info`.
  That is the thread to pull, and it is a SMALL search now that pair mode's own two functions
  are excluded.
- **STANDING INSTRUCTION for the next occurrence — this one can no longer be answered.**
  118 % CPU means two or more threads burned CPU; only one (the main thread) was ever
  accounted for. `ps -M <pid>` would have named the second, and the process is now killed, so
  for THIS occurrence it is permanently unanswerable. Next time, before anything else:
  `ps -M <pid>` first, then `/usr/bin/sample`, then read code. Do not write a causal story
  before the busy thread is named.
- Because of that, the earlier `build_project_call_graph_v2 -> resolve_* -> find_var_in_line`
  diagram has been REMOVED rather than annotated. It was produced by an unsound method
  (`uniq -c` over mangled symbols) and then defended twice; leaving it visible with a caveat
  invited exactly the re-derivation it caused.
- **DISPROVED, recorded so nobody re-runs it:** discovery does not ascend into `/tmp`.
  `WorkspaceConfig::discover` (`core/src/types.rs:1799`) probes workspace markers AT the given
  path only, with no `parent()` walk, returning `None` when none match. (This mattered only
  under the project-mode reading, which no longer applies — kept because the walk-up idea is
  the obvious next guess and it is wrong.)
- Consequence for the earlier reasoning: "no terminating super-linear algorithm reaches 15
  CPU-minutes on 18 lines" was sound ONLY under the read-set claim that has now been retracted.
  If the real input is `/tmp`, an expensive-but-terminating walk explains everything and there
  may be no loop bug at all. Both processes were killed (at 13 and 45 minutes) and neither was
  observed terminating, so nothing here settles terminating vs not.
- **SEPARATE DEFECT FOUND WHILE CHECKING THIS — `coupling`'s `--timeout` cannot fire during
  the analysis.** `coupling.rs` checks `start.elapsed() > timeout` exactly three times, at lines
  1864, 1876 and 1912 — after path validation, after the file read, and once more — and
  `find_cross_calls` runs at 1920-1921 with NO further check. Verified by scanning every line
  after 1912 for another check: there is none. So the timeout bounds only setup, and the phase
  that actually hangs is unbounded by construction. That is why a child with a timeout argument
  ran 13 minutes. This is worth fixing REGARDLESS of the hang's root cause, because it is what
  turns a slow analysis into an unkillable one, and it is a much smaller change than the loop.
  It deserves its own card when someone picks this up.
- NEXT ACTION, two hypotheses, not one:
  1. **Non-terminating loop** — read `resolve_local_fuzzy_match` and `resolve_type_aware_fallback`
     for a loop whose termination depends on resolution succeeding. The steadily growing RSS is
     a second handle on it.
  2. **Unbounded growth on an unresolvable import** — `client.py` opens
     `from .mod import Service`, a RELATIVE import, while `mod.py` is in a DIFFERENT directory,
     so it can never resolve. That is a specific candidate trigger fitting the same hot path.
     Test it by making the import resolvable and re-running. Marked hypothesis, not finding.
- Killed with `kill 26887` at 03:16:46 to unblock the gate — the same action the body records
  for occurrence 1. The run resumed immediately and the test failed at
  `crates/tldr-cli/tests/path_and_schema_cleanup_v3.rs:60`, matching the body's account.
- **The kill changed the machine mid-gate. What that did to the results is NOT established.**
  It freed a core pegged at 100 % and 576 MB of RSS. The `tldr-daemon` + `tldr-mcp` run started
  after it and so ran wholly in the freed environment, and two of the three tests
  `reports/colony/classified-failures.txt` documents as load-sensitive wall-clock thresholds
  passed there: `cache::tests::bench_cache_key_construction ... ok` and
  `tools::tests::bench_call_tool_cache_hit_clone_cost ... ok`.
  **No causal claim is available from that**, and an earlier revision of this bullet made one
  ("THE KILL PERTURBED THE GATE, and not hypothetically") which its own baseline file refutes:
  that header records `bench_call_tool_cache_hit_clone_cost` as having PASSED in run 1. These
  tests vary run to run — that is why they are in the disclaimed ten. One observation of them
  passing in a run that happened to follow the kill is consistent with the kill mattering AND
  with ordinary variance. The counterfactual was never measured either: one core and 576 MB is
  a marginal change on a 64 GB machine still running a 17.5 GB process, eight other sessions,
  simulators and a VM.
  One datum is often reached for here and it does NOT support what it looks like it supports.
  The baseline records `bench_call_tool_cache_hit_clone_cost` at 21.3 us against a 15 us target
  "with only the batch workers running". It is tempting to argue: it fails even under light
  load, so freeing one core cannot explain a pass. That argument needs the 21.3 us run to have
  been LIGHTER than the post-kill one, and there is no basis for that — the post-kill machine
  still carried a 17.5 GB process, eight sessions, simulators and a VM, and may well have been
  heavier. So the comparison does not run in the direction it first appears to.
  What remains is the honest position: these tests vary (the same header records this one
  PASSING in run 1), one observation cannot separate variance from a kill effect, and the
  passing run printed no timing (a passing test captures stdout) so the post-kill value is
  unknown. Do not attribute either way without a controlled re-run.
  Those are exactly the names expected to FAIL under load. Timing verified by file BIRTH times
  (`/usr/bin/stat -f %SB` — mtime alone could not settle it, since a run starting before the
  kill and ending after has the same mtime; and note `stat` on PATH may be a non-BSD shim that
  silently rejects `-f`, so use the absolute path):

  | run | birth | modified | vs kill at 03:16:46 |
  |---|---|---|---|
  | `gate-core2` (tldr-core) | 03:01:56 | 03:06:49 | wholly BEFORE — unaffected |
  | `gate-cli` | 02:53:19 | 03:18:22 | STRADDLES the kill |
  | `gate-rest` (daemon+mcp) | 03:18:50 | 03:19:06 | wholly AFTER |
  A pass is never a regression, so the gate's zero-regression verdict stands. But do NOT read
  that package's clean result as an independent measurement, and note the sharper risk: these
  two tests are wall-clock THRESHOLDS, so a freed machine is exactly the condition under which
  a genuine performance regression would slip past them unnoticed. Nothing here suggests one
  exists; the point is that this run could not have detected one. Re-run under comparable load
  before treating those two passes as evidence about performance.
- Still NOT established: why it triggers only sometimes. Standalone runs finish in ~1.2 s (see
  the body) and this test passes in other runs. The trigger is unknown; the loop is located.

## Why
During the second full `cargo test --workspace` run of the scan landing (2026-09-05, parent
7f50527 plus the scan edits), the test
`path_and_schema_cleanup_v3::coupling_path_preserves_user_supplied`
(`crates/tldr-cli/tests/path_and_schema_cleanup_v3.rs`) never returned. Its child process,
`tldr coupling <tempdir>` with no `--format` flag (so the JSON path), spun from about 19:50 for
more than 45 minutes of wall time and over 30 CPU-minutes on one core. The temp dir still held
the python package fixture the test expects. Only the child was killed (`kill <pid>` at
20:37:28); the test then failed with the usual assert_cmd "Unexpected failure" and the run went
on. A hang inside a shipped command is a live defect even if it happened once, so it gets its
own card instead of a line in the pre-existing-failures list, where it does not belong: it was
never observed at the parent commit.

## What is known
- Not reproducible standalone. The parent-commit binary and the edited binary both finish
  `tldr coupling` on a comparable two-file python fixture in under 1.2 s for `json`, `text`
  and `compact`, with byte-identical output, from the repo root and from a temp cwd.
- The scan's hunks in `crates/tldr-core/src/quality/coupling.rs` add no loop (6 insertions,
  19 deletions, dead-code removal); the `text` formatting hunk is on a path the hung child
  never took. No scan hunk is implicated, but the cause is unknown.
- The sibling tests of that binary run in parallel threads, each with its own temp dir; only
  one child hung.

## What to do
1. Run the binary alone in a loop, 20 iterations each with `--test-threads=1` and with the
   default thread count, and record whether the hang recurs.
2. If it recurs, sample the child while it spins (`/usr/bin/sample <pid> 5` on macOS; the bare
   `sample` name can be shadowed by a Python shim) and attach the stack to this card.
3. Read coupling's directory walk and import resolution for an input that can loop or explode:
   a symlink cycle under the temp dir, or a cwd-relative path that resolves to the repo root
   and walks the whole workspace including `target/`.
4. Give the test's command a wall-clock bound (assert_cmd `.timeout(...)`) so a recurrence
   fails instead of stalling the whole suite.

## Acceptance
- [ ] cause identified with file:line, or 20 clean iterations per thread setting recorded here
- [x] the test carries a timeout

## Approval log

- 2026-09-05T21:33:13+0200 — APPROVED by the session Claude under the user's 2026-09-05 directive to decide from verified facts and implement what is good. Work is authorized; no push.

## Progress 2026-12-06

- Commit d240c4fb. Pair mode (the 2026-09-06 hang): likely cause is the call graph over the folder shared by the two files, the temp folder for the named test; it is now skipped for home, temp and root folders. The test has a 120 s bound. The hang was not reproduced.
- Still open: the single-folder hang of 2026-09-05 has no known cause, so this card stays open. A large ordinary shared folder still has no bound.
- 2026-12-07: at HEAD 592f81b2, 20 runs with --test-threads=1 and 20 with the default thread count of the path_and_schema_cleanup_v3 test file all passed (40/40 exit 0, 1-3 s each, no hang); report reports/0M2P188T/20261207_204029+0100-coupling-loop.md. Box 1 stays OPEN: these runs had d240c4fb's temp-folder skip active, so they never exercise the call graph over the temp folder, the suspected pair-mode trigger; 0/20 is not proof of absence, the runs were sequential on an idle machine, and the single-folder hang of 2026-09-05 still has no cause. Box 2 ticked: the test bounds the child with assert_cmd .timeout(120 s), read at path_and_schema_cleanup_v3.rs:328-332.
- 2026-12-07 check: the skip claim above is now VERIFIED, not taken from the card: the test binary at 592f81b2 run on /tmp/0m2-ska/mod.py + /tmp/0m2-skb/client.py (same shape as the test's /tmp/<unique> fixtures) printed call_graph_skipped 'a system temp folder (/private/tmp)' (broad_common_root_reason, coupling.rs:1657-1668). Correction: machine load during the 40 runs was NOT measured; 'idle machine' above is unmeasured.

## Status 2026-12-08

- Investigation (worker report reports/0M2P188T/20261208_014750+0100-coupling-cause.md, local; its lines 'same frames as the 09-06 profile' and 'cause already fixed on HEAD' are superseded by this entry): cause NOT established. A quadratic call-resolution pattern was reproduced in a SYNTHETIC tree with a binary built from 4673d923^ (46 s at 800 files, over 150 s at 1600; HEAD 1-4 s, debug builds, single runs, 1 s resolution), and 4673d923 removed it. That old binary already contained the /tmp skip d240c4fb, so the old code was never run on the real /tmp or the 09-05 project-mode folder; the link to the original hang is inferred. Frame tallies were grep line counts (breadth, not time) and the per-thread view was cut. Next: a deterministic regression guard (count index scans per resolved call, not wall time) and, if wanted, a run of 4673d923^ with the /tmp skip reverted on a copy of a large real tree. Scratch build dir removed (cargo clean, 3.2 GiB).
