---
trdd-id: MC9W9PLZ
title: State of the 22 open GitHub issues
column: todo
status: tasked
created: 2026-12-07T00:35:17+0100
updated: 2026-12-12T09:25:49+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: docs
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:35:17+0100
---

# State of the 22 open GitHub issues

Closing an issue needs the owner. Fixed on main, not released: 15 to 22, 24 to 28, 31, 32, 35, and parts of 23 and 33. Open: 29 and 30 and the hang in 33 (call-graph cost, TRDD-YH1U942P and TRDD-30GUQQ9K), the rest of 23 (TRDD-XU7UBPFY), 34 on hold by the owner (TRDD-1X68TX57), 5 (TRDD-MPAX06TU). This list comes from the main agent's own notes and was not rechecked issue by issue.

## Approval log

- 2026-12-07T00:35:17+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance

- [ ] Each issue is rerun with the built binary and its result recorded here
- [ ] The owner has said which issues to close

## Rerun 2026-12-09

Reruns on the HEAD debug build (target/debug/tldr, mtime 09:40, newer than the last crates/ commit 43983b54), one run each at load 35-44, synthetic fixtures, no timing claims. Reports: reports/mc9w9plz-issue-rerun/20261209_095056+0100-issues-15-22.md and 20261209_094614+0100-issues-24-35.md. Symptom gone: 15 16 17 18 19 20 22 24 25 26 27 28 31 32 (24 and 31 share one run). Issue 17 is graded on the hint text only; the NAME DIR form is still not accepted. Issue 22: the large-tree slowness part is untested. NOT shown: 21 (needs a 37,700-file git root, not built) and 35 (the parent-root search timed out at 120 s, so the missed hit was neither seen nor fixed): the earlier claim here that 35 is fixed on main is unverified. Not rerun: 23, 29, 30, 33, 34, 5. Verified by the main agent: issues 28, 31 and 17 bodies match the reproducers used. No issue was closed or commented.
Issue 35 follow-up 2026-12-09 10:33 (load 48.6/60.9/61.1): search --regex tldr_daemon crates/tldr-cli --lang rust -k 1000 -f text --no-callgraph on target/debug/tldr, parent root, exit 0, 1 result in 388 files: fn main at src/bin/tldr_daemon.rs:4-6. So the missed hit is NOT reproduced when the call graph is off. The earlier 120 s timeout was the default run with the call graph, i.e. the slowness of issues 29, 30 and 33, not a miss. Issue 35 symptom (hit missing under the parent root) is not seen on this build, one run. Also: id -u is 501 (the count-assertion tests on 8C9BR81A run as non-root).
Contrast found 2026-12-09 10:55: search --regex duty on one explicit file with the unusual extension .trace (reports_dev/s1c/gov-loaded.trace, --lang text) returns 0 results from 0 files with the PATH tldr (~/.cargo/bin/tldr, the old Sep 24 build) and 1 result from 1 file with target/debug/tldr (HEAD). INFERRED, not shown: this looks like the issue 25 symptom (0 files searched) on the old binary; a synthetic .trace file and a .txt file both searched fine on HEAD, and the PATH binary was NOT run on that synthetic file, so a cause tied to that one file is not ruled out. One real file, one run per binary. It also means every search I ran with the bare tldr command in this session used the OLD binary; the reinstall of the PATH binary stays the owner's call.
Rerun 2026-12-11, debug build at 6013f668, synthetic fixtures. Issue 36: symptom gone (folder and named extensionless bash script both found). Issue 37: symptom gone for the named dotfile, with and without --lang text; a folder search still skips hidden files without a warning (tracked on TRDD-55TNC6W0). Issue 35: symptom gone on the issue's own default command (one run, exit 0, hit in src/bin/tldr_daemon.rs, 390 .rs files searched, 736 s wall for 33.6 CPU-seconds at 1-min load about 250, governed debug build). With --no-callgraph it took 3.6 s wall. This is one slow case, possibly related to issues 29, 30, 33 and 38; none of their reproducers was run. Tracked on TRDD-YH1U942P. Nothing was posted or closed on GitHub.
2026-12-11: the 2026-12-09 verdicts predate later search changes (78260ea5 and the ANSI search commits), so none may be quoted on GitHub until rerun on HEAD. GitHub 38 node_modules suggestion: on a two-file fixture neither the HEAD debug build nor the installed build returned a hit from node_modules.
2026-12-11 node_modules detail: on the two-file fixture the installed build reports '2 files' searched where HEAD reports 1, but a name present only in the node_modules file gives 0 results on the installed build. So it counts that file; whether it also reads it is not settled. GitHub 30 is not in today's rerun: its report is a loop over one installed plugin tree with no command that recreates the hang, and the reporter's own rerun finished in about a minute.
2026-12-11 rerun on the debug build of current code (report reports/mc9w9plz-issue-rerun/20261211_112321+0100-head-rerun.md; binary source commit not verified, no code commit since it was built). Main-agent grades: symptom gone 15 16 17 18 19 20 24 25 26 27 28 31 32 (the worker marked 17 and 19 partly; 17: the issue asked for a hint OR the NAME DIR form and the hint is there; 19: the cut is now announced and -k 0 works, the real total is in total_matches), plus 35 36 37. Partly: 22 (large-tree timing and its --quick form not run). Stand-in runs only: 29 and 33. Not verified: 21. Nothing posted on GitHub.
2026-12-11 control: the stand-ins for GitHub 29 and 33 on the installed old build are fast too (29: 0 results from 2000 files, regex+structure, no callgraph, 0.42 s wall; 33: 0 results from 0 files in 0.05 s, the symptom of 25). So they do not reproduce either hang and say nothing about whether current code fixes it. A real large TypeScript tree is still needed for 29 and 38.
2026-12-11 limit for any GitHub comment, replaces 'fixed in tldr search only': 25 and 27 are verified only through tldr search; no MCP or daemon run. Known gaps there, from TRDD-55TNC6W0, not run: MCP and tldr-daemon pattern search do not decode non-UTF-8 text and stop at 1000 files; MCP ranked search selects files by extension.
2026-12-11 correction to the line above: 1000 files is the MCP default, which a caller can raise (crates/tldr-mcp/src/tools/search.rs), not a hard stop; the decoding gap comes from the card note and the code was not re-read.
2026-12-11 second correction: the 1000-file limit differs by path. MCP: a default the caller can raise. CLI daemon pattern search: hard-coded 1000 (daemon.rs:1627, read today), so there it is a hard stop.

## Issue 36

2026-12-10: issue 36 (opened after the reruns) is fixed locally in 3cfa1147, card 2DRHH1X6 complete. The named-file half was already fixed by J67Z5SR9. Not posted or closed on GitHub: owner only.

## Issue 21 rerun on HEAD (2026-12-12)

Release build target-shared/release/tldr, binary mtime 2026-12-12 07:06 = the 9de46e9b gate build, not rebuilt at HEAD; the only crate commit since is 9b54bdb8 (bugbot detect_changes), outside search and definition, so these paths match HEAD, by that commit list only. llm-externalizer scripts/llm-ext/src/bench-spawn.test.ts, no --project, -v: found spawnDetachedBench via its relative import in 0.86 s wall, 13 MB RSS, exit 0; absent symbol (worst case, full fallback walk) exits 20 'not found' in 1.92 s, 14 MB RSS. The -v line now names the auto-detected root (scripts/llm-ext, the package marker, not the ~37,700-file git root) and says it walks only if the name is missing from the file and its relative imports. Different pair from the issue's (it had a.ts and b.ts in a folder under the git root, root walk named there); here the root is the package marker, so this shows the root detection, not that the issue scenario is fixed. A folder with no package marker below the git root was not tested in this entry. Raw output reports_dev/issue21/. Nothing posted or closed on GitHub (owner-only).

## Issue 33 rerun and open count (2026-12-12)

Issue 33 command run as filed (search --regex curl on the home-folder .zshrc, -k 1000) with the same 9de46e9b-era release binary: 0.05 s wall, 11 MB RSS, exit 0, no stall. Stdout (126 bytes) was deleted unread because the file may hold credentials, so the result count is unknown; 0.05 s fits the quick empty of issue 25, not a walk. This does not show the stall fixed under load; no claim for GitHub. Live open list read from GitHub on 2026-12-12: 25 issues (5 and 15 to 38); the card title says 22 and predates 35 to 37.

## Issue 21 git-root pair (2026-12-12)

Issue's own pair (a.ts, b.ts importing ./a, folder with no package marker, under the llm-externalizer git root; binary 07:06 gate build, only later crate commit bugbot). -v line: 'Cross-file project root: /Volumes/EmaUITEK4TBSSD/Code/llm-externalizer (auto-detected ...)'; other markers than package.json were not checked. Relative-import case, no --project: exit 0, a.ts line 1, 0.08 s wall. Symbol absent from the pair (full fallback walk): killed by the 130 s cap, exit 124, no output, wall 130.16 s but only 0.13 s user and 0.72 s sys, 10 MB RSS: the lookup was waiting, not computing; cause not shown (directory walk I/O, governor duty or load all fit). So the import-first half of the issue's Expected is met on its own pair; the fallback walk on the 37,700-file root still does not finish in 130 s. Scratch fixtures deleted. Nothing posted on GitHub (owner-only).

## Issue 21 correction (2026-12-12)

The previous entry's 'waiting, not computing' is withdrawn. 0.13 s user and 0.72 s sys came from /usr/bin/time wrapped around timeout, which counts only reaped children; the compute ran in the governed __job child that timeout killed. The ps row taken at 48 s (4.9 percent of 48 s, about 2.4 CPU-seconds) already exceeds that total. Cause of the 130 s run stays not shown: it needs the discriminating rerun (sample plus ps state T versus running plus governor status at about 20 s). No orphan __job process was left after the kill (ps snapshot, none listed).

## Issue 21 discriminating rerun (2026-12-12)

Same absent-symbol lookup (pair under the llm-externalizer git root, 9de46e9b-era binary, no --project) rerun with the scripted probe reports_dev/issue21/disc.sh. It FINISHED: exit 20 'not found', about 43 s wall (launch about 08:35:22, exit file 08:36:04; launch time inferred from the script, not timed by time -l). Load at the 20 s probe: 1-min 13.3 (the 130 s kill earlier ran at 1-min about 43), governor status: 1 heavy slot held by the job, duty 0.4, external_load_cores 6.99, queued 0, free_cores 6. Job process states at three instants one second apart: UN, TN, UN (U = uninterruptible I/O wait, T = stopped by the duty cycle), CPU time 2.47 s, 2.61 s, 2.75 s (about 14 percent), RSS 15 MB. The sample(1) stack was not produced (file missing). Reading, one run per load: the full fallback walk of the 37,700-file root is I/O-bound and duty-throttled, about 43 s at load 13 and more than 130 s at load 43; it is not a hang. It is still slow for a not-found lookup: the unbounded part is the walk itself, which a bounded walk with a warning would cut (not built, no stack to name the call). Scratch fixtures deleted by the script (ls confirms). Nothing posted on GitHub (owner-only).

## Issue 23 reread against HEAD docs (2026-12-12)

Issue 23 (14 documentation defects) read against the skills/tldr-code text at HEAD by text search plus one reading of callgraph.md 268-300 and whatbreaks --help; not run item by item against the binary. Items 1 (definition row with --project and references fallback), 2 (resources: ONE FILE), 3 and 10 (hotspots needs git), 4 and 11 (search -k and --lang traps, line 314-340 and the search reference), 5 (fastedit --replace needs the definition line, SKILL.md 510 and 544), 6 (split --by element json top level, line 525), 7 (sarif only vuln and clones, command-overview 232), 8 (patterns categories, patterns.md 21), 9 (fix diagnose full compiler line, tools.md 107 125 137), 12 (calls sample has root, call_type, total_edges, files_skipped, no functions map), 13 (structure and imports samples use definitions, method_infos, is_from) and 14 (whatbreaks: the file form now takes the target's own project root; documented in callgraph.md and --help) match their suggested fix by those reads. Samples of items 12 and 13 were checked for field names only, not diffed against a fresh run. No item found still open. Nothing posted or closed on GitHub (owner-only); the issue stays open until the owner closes it.
