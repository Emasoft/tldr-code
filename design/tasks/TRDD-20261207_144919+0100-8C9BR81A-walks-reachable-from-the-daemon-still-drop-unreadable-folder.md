---
trdd-id: 8C9BR81A
title: Walks reachable from the daemon still drop unreadable folders silently
column: todo
status: tasked
created: 2026-12-07T14:49:19+0100
updated: 2026-12-09T11:07:23+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T14:49:19+0100
---

# Walks reachable from the daemon still drop unreadable folders silently

Left by TRDD-3RTDMPCX (6585f7f3). The per-request walk record names unreadable folders only for walks that record. Still silent, per the 3RTDMPCX worker report: the separate tldr-daemon HTTP crate (no walk record at all; handlers on spawn_blocking, cached call graph and BM25 in DaemonState); analysis/importers.rs rust_bin_files and collect_rs_files (read: let Ok(..) = read_dir else continue); callgraph/module_index.rs detect_python_src_root (read: walker.flatten()) and build_with_workspace_roots; analysis/importers/ts_alias.rs; types.rs from_path_with_siblings, dir_has_file_with_extension, collect_child_dirs; contracts/verify.rs find_test_dirs; remaining/diff.rs walk_tree_folder (the last six listed by regex, not read). The daemon Search arm (plain regex search, an array answer) and text::search_collect report skips only in their own list. Wanted: each of these names a folder it could not open, or a stated reason why not.

## Approval log

- 2026-12-07T14:49:19+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Notes

2026-12-07: the daemon spec (crates/tldr-cli/src/commands/daemon/spec.md) describes the {result, walk_issues} wrapper in three sections, but its untagged DaemonResponse sketch shows no such shape (the docs worker flagged it). The code parses the wrapper as the Result variant (test in 6585f7f3); the spec sketch should be brought in line and the three paragraphs reduced to one.

## Fix status 2026-12-09

Commit 7fb95232 (partial). Nine sites now record the unreadable folder (importers x2, ts_alias, module_index build walk, types x3, verify). Evidence: 8 new tests red then green, tldr-core lib 5330 ok, tldr-cli lib 1588 ok, scoped_walk_record_v1 16 ok and scoped_walk_client_v1 6 ok, fmt and clippy all-targets clean (result lines read by search, load 16 to 25 one-sample gates). Still open on this card: tldr-daemon HTTP crate (no walk record), the daemon Search arm and text::search_collect, detect_python_src_root (left on purpose, record would depend on readdir order), per-entry flatten drops, walk_tree_folder (propagates the error, path not checked); the spec.md wrapper paragraph is done (see the 2026-12-09 update below), only the sketch variant order and other sketch/code mismatches remain. Caveats: the new tests fail under root by design; a case-insensitive disk may name one src twice; the ts worker test does not isolate the scope propagation from the read_dir_or_record change; the record caps at MAX_RECORDED_WALK_ISSUES without a marker. target-shared removed.
Review findings accepted, not yet done (code edits held back while the governor gates worker builds from the working tree): (1) make the 8 unreadable_8c9 tests return early when read_dir on the locked folder still succeeds, as search_dangling_symlink_v1.rs does, instead of panicking under root; (2) search crates/tldr-core/tests and the cpp, structure and exhaustive_matrix suites for tests that reach from_path_with_siblings, collect_child_dirs, dir_has_file_with_extension and run them; (3) a count assertion for one locked folder; (4) commit 7fb95232 was committed without the parent reading the source diff, treat it as provisional.
Update 2026-12-09, commit 43983b54: the spec.md paragraph is done. crates/tldr-cli/src/commands/daemon/spec.md now has one {result, walk_issues} wrapper paragraph (line 474) and the sketch shows Result(serde_json::Value); the sketch still lists Result before Error and other sketch/code mismatches (Error message vs error, FullStatus fields, PutEntriesResponse) are not fixed. Worker report: reports/daemon-spec/20261209_082550+0100-spec-walk-issues.md.
Check 2026-12-09, read in the source: review finding (1) is already done. All 8 unreadable_8c9 tests skip when the mode-000 folder stays readable (Locked8c9::new returns None in importers.rs and types.rs; verify.rs:744 and module_index.rs:1891 test read_dir().is_ok() and return). The note above that says it is held back is stale for (1). Still open: (2) run the other suites that reach from_path_with_siblings, collect_child_dirs and dir_has_file_with_extension; (3) a count assertion for one locked folder; (4) a read of the 7fb95232 source diff.
Suites run 2026-12-09 (reports/8c9br81a-suites/20261209_101743+0100-suites.md): tldr-core lib filters unreadable_8c9 (7), from_path_with_siblings (1), collect_child_dirs (1), dir_has_file_with_extension (1) and tldr-cli lib unreadable_8c9 (1) pass, one run each, nice, load 27-65. No test under crates/tldr-core/tests references the three helpers. Review item 2 stays PARTLY open: the cpp, structure and exhaustive_matrix suites named in it were not run. Items 3 and 4 open.
Item 3 done 2026-12-09 (importers.rs, rust_bin_files and collect_rs_files tests assert the locked folder is named once; tldr-core lib unreadable_8c9 7 passed as uid 501, one run, loaded host). The other 6 tests have no count assertion. Items 4 (read the 7fb95232 source diff) and the remainder of 2 stay open.
Item 4 PARTLY done 2026-12-09, read in the source (not git show): walker.rs:430 read_dir_or_record records every read_dir error except NotFound and returns None, callers return early or continue; importers.rs collect_rs_files (323) and types.rs dir_has_file_with_extension (1069) and collect_child_dirs (1159) call it at the top of the function and keep their old result on None (false, empty list, return). No defect seen in those. NOT read: rust_bin_files body, from_path_with_siblings body, ts_alias, module_index build walk, verify.rs find_test_dirs, the CHANGELOG lines. One read, no run beyond the earlier test results.
Item 4 read, second part 2026-12-09: importers.rs rust_bin_files (293) and types.rs from_path_with_siblings (385) also call read_dir_or_record first and fall back to the old result on None (continue, or the C classification); no defect seen. As already listed open, the entries.flatten() calls still drop a per-ENTRY error silently. Still NOT read: module_index build_with_workspace_roots walk, verify.rs find_test_dirs (294-378), ts_alias package walk, CHANGELOG lines.
Item 4 read, third part 2026-12-09: every site of 7fb95232 now read in the source (CHANGELOG lines excepted). verify.rs find_test_dirs (294-378) records an unreadable src, Src and the project root through read_dir_or_record, and the is_dir() checks on the fixed test names are untouched; ts_alias packages() (243-279) records the unreadable folder and continues; module_index build_with_workspace_roots (191+) records every walk Err through WalkIssue::from_ignore and continues. Observations, none a defect found: (a) module_index records ALL ignore-walk errors, unlike walker::ok_or_record which skips loops and broken links, so the two may differ on a dangling symlink; whether from_ignore filters was not read; (b) verify.rs and the others still drop a per-ENTRY error with filter_map(ok)/flatten (already listed open); (c) read once, no run beyond the earlier tests. Item 4 is done except the CHANGELOG lines and observation (a).
Check 2026-12-09 11:08 (read walker.rs, nothing run): WalkScope::record (316) keys each issue by its canonical path and drops a second record of the same folder, up to MAX_RECORDED_WALK_ISSUES = 1000 with no marker; so find_test_dirs reading an unreadable project root through read_dir_or_record twice (verify.rs 341 and 364) records it ONCE, and the count assertion on the two importers tests is sound. Not tested for find_test_dirs itself (no count test there). walker.rs from_ignore (131) returns Self and does not filter NotFound or loops, so observation (a) stands: module_index records those where ok_or_record would skip them; whether the ignore walk ever yields them was not checked.
