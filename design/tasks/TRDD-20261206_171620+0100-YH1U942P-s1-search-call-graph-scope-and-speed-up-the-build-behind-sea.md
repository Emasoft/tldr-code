---
trdd-id: YH1U942P
title: S1 search call graph - scope and speed up the build behind search
column: todo
status: tasked
created: 2026-12-06T17:16:20+0100
updated: 2026-12-09T08:10:56+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: feature
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T17:16:20+0100
parent-trdd: 20BE6NQT
implementation-commits: [e9601318]
---

# S1 search call graph - scope and speed up the build behind search

## Approval log

- 2026-12-06T17:16:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Plan corrections from reading the code (2026-12-06)

- Scope (inferred from try_enrich_with_callgraph, enriched.rs:1922 on main; not yet tested): callers come from the reverse graph of the whole project. Scoping to matched files plus the files they import would drop callers that live elsewhere. Candidate scope: matched files, their imports, and every file whose text contains the name of a result function. Aliased and re-exported calls may still be missed, so compare against the full graph on fixtures and warn when the scope is narrowed.
- Step 10 parallelism: the comment at builder_v2.rs (high-bundle-progress-determinism-coverage-v1) says the order of queries to the shared ImportResolver cache and ReExportTracer changes which calls resolve (flask: 935, 910, 922 edges). Per-thread resolvers could therefore change the edge set. Parallelize only the per-file read and type resolution first; keep resolution serial and sorted unless the edges prove identical.
- Silent failure: try_enrich_with_callgraph returns results unchanged on any build error, with no warning. Add a warning. Also, the plan's enriched.rs line numbers came from the parked #18 tree; on main the count walk is in do_regex_search (499-568).

## Revised S1 proposal (2026-12-06, replaces the Scope correction; wins over the plan spec)

- Keep parsing and the function/class/module indices project-wide (builder_v2.rs steps before 10): alias slots are first-writer-wins and Go interface dispatch uses the whole class index, so leaving files out could change callers, not only omit them. Narrow only Step 10, to result files plus files whose parsed calls or import aliases name a result function. TLDR_CALLGRAPH_MAX_FILES bounds that expanded set (common names such as new or run); above it, skip with the warning. Fixture comparison against the full graph must cover inheritance, Go interfaces, aliases, re-exports and same-named functions. The flask 935/910/922 counts predate the sorted-path fix; results do not vary that way today. Not measured yet: time spent in Step 10 versus the steps before it; baseline first.

## Resolver order check

Read import_resolver.rs 56-215 and 763-882: the resolve cache key includes the current file, and the trace cache stores the result for (module, name) without max_depth. No order dependence seen in those lines; resolve_uncached and all_cache were not read in full. Still open: files that define a same-named function, constructor callers (class name), and a project-wide bound for the parse.

## Status

- 2026-12-08 S1b committed (early stop before the whole-project parse) without a measured gain: every 22k-tree run timed out under host load 12-136. Tests prove warning text and kept unreadable-file warnings only. Owed: one clean run at a time on an idle host, narrowed vs --no-callgraph vs FULL, CPU and wall; issues 29, 30, 33 stay open until then. Worker report: reports/search-callgraph-s1/20261208_120911+0100-s1b-early-cap.md (local).
- 2026-12-08 open questions for the clean measurement: (1) after the stop, parse_files_until_cap read-checks every unparsed file (read_source) so unreadable-file warnings do not depend on the stop point; that is a full read of the rest of the tree and its cost is unmeasured, it may erode the gain (alternative: compute M without reading). (2) a plain files-over-cap pre-check was not shown to be insufficient. (3) no test compares the early-stop verdict with the full selection across languages. The c238bac5 CHANGELOG lines were written by the main agent, not the S1b worker (the worker was told not to edit it).
- 2026-12-08 S1b state, read from the worker report and m2/m3 logs (reports_dev/s1b, local): S1b (c238bac5, f4e6a43e) is on HEAD with NO measured gain. The tests prove the warning text and the kept IR warnings only, not that parsing stops (no parsed-file counter). The 22k-tree run of the new build hit the 1500 s timeout at 3.4 s user + 10.4 s sys while load fell 126 to 43; the --no-callgraph run, started at load 44 falling to 14, finished in 672.8 s wall with 66.5 s user + 13.2 s sys. Load does not obviously explain the new run (two single runs in different load windows do not discriminate), so a stall in parse_files_until_cap or in the post-stop read-check of the unparsed files is NOT ruled out. Evidence for the new code: per the worker report the early stop completed on the 528-file janitor scripts tree at cap 100 (not reproducible from the files on disk now), and the last cmp-all.txt re-run shows jscripts-cap100 new exit=75 (governor busy), so that parity check did not complete in the final run; graph-built output was byte-identical on four trees. Next: a CPU-time comparison (user+sys, not wall) of narrowed vs --no-callgraph vs the commit before c238bac5 on the 22k tree, then decide keep, gate or revert; add a parsed-file counter. Issues 29, 30 and 33 stay open.
- 2026-12-08 S1b CPU measure (reports/search-callgraph-s1/20261208_155439+0100-s1b-cpu-measure.md, read whole): the new build FINISHED on the 22k-file tree (exit 0, CPU grew at every sample), so the stall worry is answered for this run. Governed debug runs, 1 thread, one run each, load varied (base ran under heavier load), HEAD carries commits besides S1b, final duty differed (new 0.100, base 0.500). user+sys: new-default 279.3 s, base 338.3 s (-17 percent, trace -19 percent), new-nocg 71.6 s. Not claimed as a gain. Max RSS 728 MiB vs 1941 MiB (-63 percent), fits an early stop but not attributed to S1b alone. new-default still costs about 3.9x new-nocg. The skip warning reads '5001 or more files' (new) vs '8788 files' (base). Open: the 19 s gap between /usr/bin/time and the trace is a guess (supervisor overhead); a parsed-file counter is still missing; why skipped search costs 3.9x --no-callgraph is the next question (the walk and parse before the stop). Issues 29, 30, 33 stay open.
2026-12-09 S1c clean measure (report reports/search-callgraph-s1/20261209_062104+0100-s1c-clean-measure.md), PARTIAL, no gain claimed. Release, one run each, shared host. new-default at c8f2ce2b: user+sys 78.9 s, 709 MiB, load 18 before and after. base-default at 3f7ce76a: user+sys 153.0 s, 1811 MiB, NOT CONCLUSIVE (load 72 at end). new-nocg NOT RUN (load above 25). The -48 percent and -61 percent RSS gap is suggestive only: NEW is c8f2ce2b, not HEAD, so it carries other commits, and the base run overlapped rising load. Worker claimed HEAD 5eddcb15 failed to compile from git archive (E0603, extract_base_class_clause private); UNVERIFIED, later not reproduced (see the HEAD build note below); the function is pub at cpp.rs:411 in the current tree, and the worker's cited line 381 differs. Not carded; re-check with one clean HEAD build before believing it. Open: parsed-file counter, post-stop read-check cost (needs new-nocg), base re-run on a quiet host. Issues 29, 30, 33 stay open.
2026-12-09 HEAD build check (local report reports/search-callgraph-s1/20261209_065337+0100-head-build-check.md, untracked, reports/ is ignored): git archive of HEAD 663afa74 builds with cargo build -p tldr-cli --bin tldr, debug, default features: exit 0, Finished in 2m31s, no E0603. The worker claim that HEAD 5eddcb15 fails with E0603 is NOT reproduced in that scope; its cause stays unknown (its error named cpp.rs:381, the file has the function at 411, so its archive may not have been HEAD). Not covered: other crates, features, test and bench targets, release. Per worker: log read via tldr, conclusion rests on exit 0 plus the Finished line.
2026-12-09 S1d rerun (local report reports/search-callgraph-s1/20261209_080953+0100-s1d-rerun.md, untracked). Release binaries from S1c, one run each, shared host, prebuilt, no builds. user+sys: new-default c8f2ce2b 82.99 s (702 MiB, no sampled 1-min load above 40, samples 120 s apart); base-default 3f7ce76a 125.45 s (1758 MiB, same); new-nocg 15.68 s (40.5 MiB) NOT CONCLUSIVE (130.91 load spike mid-run) and at governor duty 0.450 not 0.100, cause not investigated. Both default runs print call graph skipped (base: 8788 files need resolution; new: 5001 or more), so the base also skips the graph yet costs more. Spread: base 125.45 vs 153.03 in S1c is 18 percent for the same binary, new 82.99 vs 78.88 is 5 percent. The new-vs-base gap of -34 percent user+sys and -60 percent RSS is larger than that spread but rests on one run each, NEW is c8f2ce2b (carries commits beyond c238bac5), the tree differs by one file, and no output-equivalence check was done: no gain is claimed. Open: parsed-file counter, the 15.68 s vs 82.99 s gap (skipped search still costs about 5 times no-callgraph, duty difference unexplained), a pure S1b comparison on a quiet host with repeated runs.
