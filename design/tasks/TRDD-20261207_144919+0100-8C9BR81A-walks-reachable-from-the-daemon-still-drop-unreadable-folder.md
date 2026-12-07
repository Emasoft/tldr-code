---
trdd-id: 8C9BR81A
title: Walks reachable from the daemon still drop unreadable folders silently
column: todo
status: tasked
created: 2026-12-07T14:49:19+0100
updated: 2026-12-07T15:03:03+0100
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
