# Open-issue verification, Emasoft/tldr-code, HEAD 908ec488 (2026-12-05)

Binary: target/debug/tldr 0.4.1-fork.1 (HEAD). PATH tldr is also 0.4.1-fork.1; A/B runs (#15, #16, #24) gave identical output.
Commit refs in `git log` (#5 #17 #20 #21 #23 #26 #29 ...) mostly use UPSTREAM-repo numbering. Commits 458a07d4 "(issue #34)" and 074aeeea "(issue #21)" are dated 2026-09-18, before this fork issues #34 (created 2026-12-05) and #21 (created 2026-11-27), so they cannot fix them. No commit found that fixes any of the 22 open issues (judged by subject and date, not by diff content). Fixtures: /tmp/triage-fixtures. Raw issue text: reports_dev/issue-triage/. Method note: #16 A/B compared uncut outputs with cmp (identical); some intermediate reads used grep/head on scratch output (tool-contract slip), verdicts rest on the uncut outputs.

## Verdicts

| # | title (short) | verdict | evidence | sev |
|---|---|---|---|---|
| 5 | fastedit exposed / "Ignore fastedit" guidance | GUIDANCE HALF FIXED; component still exposed (open by design) | "Ignore fastedit"/"It is buggy" text: 0 hits in repo (`tldr search` on skills/tldr-code, `grep -rl` repo-wide). `install-fastedit` and a "Companions (optional)" section exist by TEXT SEARCH only (doctor.rs:430-474, README.md, CHANGELOG.md, command-overview.md); not exercised (`tldr install` is not a subcommand, `tldr doctor` output not read). SKILL.md still documents fastedit at length; issue comment says it stays open until fastedit is fixed upstream | low |
| 15 | logs --grep returns all lines for `gh run view --log` | STILL-REPRODUCES | fixture: `logs gh-run.log --grep FAIL` prints all 4 lines | medium |
| 16 | search --regex: no matching line; empty `file` for single-file path | STILL-REPRODUCES | JSON `"file": ""`, `matched_terms: []`, only function ranges 1-7 / 9-10, no match line | medium |
| 17 | `definition NAME DIR` LINE parse error, no hint | STILL-REPRODUCES | `error: invalid value '<dir>' for '[LINE]'` exit 2; `--symbol` w/o `--file`: "--file is required" exit 1 | low |
| 18 | search --regex w/o --lang searches one language | STILL-REPRODUCES | a.py+b.md: `(python)` 0 results; `-l markdown` finds b.md:3 | high (false absence) |
| 19 | -k default 10, no truncation notice; -k 0 returns none | STILL-REPRODUCES | full uncut text output for 15 matches ends at card 10 with header "10 results from 1 files" and no "showing N of M" line; JSON `total_results` is 10 (no `truncat` string in JSON); `-k 0` "No results found."; `-k 100` gives 15 | high (false absence) |
| 20 | definition by position stops at import (Kind: Module) | STILL-REPRODUCES | `definition app.ts 4 9` Kind Module app.ts line 1; name form Function lib.ts:1:17 | medium |
| 21 | definition --symbol --file w/o --project slow in large repo | PARTIAL (slow path shown at 106 s, under the 120 s cap; not a "timed out at 120 s" case) | synthetic 20,000-.ts tree with .git marker: ONE run, no --project 106 s wall (user 5.8 s, sys 3.5 s, so wall may be IO/host contention; no variance check), exit 0, correct result; with --project 0.04 s. Reporter saw >120 s on a 37,700-file repo; not reproduced at that scale. Small subtree of this repo: 0.3 s (no slowness) | medium |
| 22 | whatbreaks file form scans cwd; outside-PATH target -> 0 importers exit 0 | STILL-REPRODUCES (point 2); slowness partial | abs target outside cwd: "Warning: AST extraction failed ... Path traversal detected", `Importing modules: 0 files`, exit 0; with PATH given: 1 file. Slowness: cwd=20k-file tree, one run 23.7 s (not >120 s). UNRESOLVED extra, possibly a new bug not investigated: abs target + abs PATH (pkg dir) with cwd=parent 20k-file tree gave 0 importers, while relative `a.ts` run from its own dir gave 1 | medium |
| 23 | 14 doc defects in skills/tldr-code (item numbers follow the issue body list 1-14, re-read uncut) | PARTIAL: 4 fail when run, 1 behaviour confirmed, 1 partial, 1 fixed, 3 text-only, 4 not checked | RUN AND FAIL: #2 `tldr resources <dir>` exit 1 "Is a directory (os error 21)" (SKILL.md:108); #3 `hotspots` on a non-git dir exit 1 "Not a git repository" (SKILL.md:113 has no note); #8 `patterns -c behavioral` exit 2 "Unknown pattern category" (patterns.md:28); #9 `fix diagnose -e "TS2339: ..."` exit 1 "Could not parse or diagnose" (tools.md:104,113,122,134). BEHAVIOUR CONFIRMED: #14 whatbreaks file form defaults PATH to cwd (callgraph.md:225,231; ran `whatbreaks a.py`, exit 0, the #22 defect, not a doc-example failure). PARTIAL: #1 (SKILL.md:49 lacks --project, :66/:125 improved; `--symbol` w/o `--file` exit 1 confirmed). FIXED: #7 in SKILL.md:383 ("only: vuln, clones"). TEXT-PRESENCE ONLY (not run): #4 SKILL.md:296-297 lists -k but not the traps (traps themselves proven by #18/#19); #5 SKILL.md ~435-468 "`--replace` auto-preserves the signature" (needs fastedit); #12 callgraph.md ~44-64 sample still shows `functions` map. NOT CHECKED: #6, #10, #11, #13, and command-overview.md:232-233 sarif/dot scoping | low-medium |
| 24 | body --from 1 --to 0 on empty file exits 1 | STILL-REPRODUCES | exit 1 "--from must be <= --to ... got 1..0" (also hit on empty `cargo fmt --check` output during this run) | low |
| 25 | search --regex explicit file, unmapped ext: 0 files, exit 0 | STILL-REPRODUCES | t.out `--lang text` "0 results from 0 files" exit 0; t.diff same; t.txt `--lang text` finds; t.txt `--lang log` 0 files (comment-2 case) | high (false absence) |
| 26 | definition --symbol: exported generic TS type alias not found | STILL-REPRODUCES (broader) | `export type SplitJob<...>`, plain `type`, `interface`, `enum` all exit 20 "not found"; function and class found | medium |
| 27 | search --regex silently searches nothing in .jsonl | STILL-REPRODUCES | t.jsonl: total_files_searched 0, exit 0, also with `--lang text` | high (false absence) |
| 28 | search aborts os error 2 on one dangling symlink | STILL-REPRODUCES | dir with a.js + dangling broken.js: `Error: No such file or directory (os error 2)` exit 1 | medium |
| 29 | typescript search >90 min no output | CANNOT-VERIFY | synthetic 20,000 .ts tree (80 MB): `--lang typescript` finished in 5.4 s (0 matches, 20002 files). Real plugin cache is under $HOME: not searched per task rules. Reporter notes confounds (shared host) | medium (unproven) |
| 30 | search loop ran >60 min once, re-run 52 s | CANNOT-VERIFY | reporter: not reproduced; cold-run/host-contention candidates; no repro on synthetic tree. Candidate to close as not-reproducible; progress-line ask is a feature | low |
| 31 | body --from 1 --to 0 empty file errors | STILL-REPRODUCES (duplicate of #24) | same output as #24 | low |
| 32 | diff reports identical:true for differing Markdown | STILL-REPRODUCES | default and `-g statement`: identical true, total_changes 0; `-g token` identical false, 2 changes | medium (false assurance) |
| 33 | search on one extensionless file in home never returns | CANNOT-VERIFY (hang) | extensionless file next to a 20k-file tree under /tmp: returns in 0.2-0.3 s, "(typescript)" 0 results from 0 files, exit 0 (the #25 silent skip). $HOME itself not tested (task rule). Reporter's comment lists load as uncontrolled confound | low-medium |
| 34 | [feature] threat inspection | FEATURE-REQUEST (nothing to reproduce; not implemented) | `tldr threats` -> "unrecognized subcommand"; `body --help` has no escape/rev option. Commit 458a07d4 "(issue #34)" is upstream numbering, unrelated | n/a |
| 35 | search --regex misses literal under parent root | STILL-REPRODUCES | `search --regex tldr_daemon crates/tldr-cli --lang rust` 0 results from 330 files (regex+structure); `crates/tldr-cli/src/bin` 1 result tldr_daemon.rs:4-6; `grep -rl` confirms the file holds it | high (false absence) |

Counts: STILL-REPRODUCES 15 (#15 #16 #17 #18 #19 #20 #22 #24 #25 #26 #27 #28 #31 #32 #35; #24 and #31 are duplicates); PARTIAL 2 (#21 one 106 s run; #23 breakdown in its row: 4 fail when run, 1 behaviour confirmed, 1 partial, 1 fixed, 3 text-only, 4 not checked); GUIDANCE-HALF-FIXED, open by design 1 (#5); CANNOT-VERIFY 3 (#29 #30 #33); FEATURE-REQUEST 1 (#34). Total 22 (15+2+1+3+1). Commit dismissal rests on subject and date only, diffs not read.

## Build / lint / fmt (HEAD 908ec488, clippy of rust 1.100.0)

- `cargo build -p tldr-cli`: exit 0 (59.9 s).
- `cargo clippy --workspace -- -D warnings`: exit 101. 6 distinct errors, all in tldr-core; clippy aborted there, so other crates were not linted:
  - needless_bool x5: crates/tldr-core/src/callgraph/cross_file_types.rs:811, surface/cpp.rs:112, surface/examples.rs:174, surface/resolve.rs:1073, security/taint.rs:6409
  - needless_late_init x1: crates/tldr-core/src/fix/rust_lang.rs:641
- `cargo fmt --check`: exit 0, no output.
- No `cargo test` run.

## Duplicate / related groups

- #24 = #31 (identical symptom and fix; keep one).
- Silent-skip / false-absence family: #25 = #27 (explicit file with unmapped extension filtered, 0 files, exit 0; #25 comments add `--lang log` on .txt and `.out`), related #18, #19, #35, #33 (extensionless file shows the same 0-files skip). #34 item 8 cites #18 #19 #25 #27.
- #29, #30, #33: unproven long-run hang reports on search; treat as one group.
- #21, #22: root/scan-scope derivation (cwd or .git above instead of the target); #20 and #26 are separate definition bugs.
- #23 doc items depend on #17, #18, #19, #20, #21, #22.
- #5: keep open by design (external dependency).
