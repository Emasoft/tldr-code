---
trdd-id: YU2NWIRK
title: scan_project_files ignores a directory pattern of tldrignore
column: todo
status: tasked
created: 2026-12-08T18:02:41+0100
updated: 2026-12-08T18:23:39+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T18:02:41+0100
implementation-commits: [1910f7aa]
---

# scan_project_files ignores a directory pattern of tldrignore

## Approval log

- 2026-12-08T18:02:41+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T18:02:50+0100 — column → todo by main-agent@tldr-code.

## Problem

Found by the WHGNOJ7M worker (reports/H5A8IN11/20261208_180126+0100-whgnoj7m.md): with .tldrignore holding ign/, cold tldr calls still lists ign/y.py edges (typed and canonical path); with ign/** it drops them. INFERRED cause: crates/tldr-core/src/callgraph/scanner.rs scan_project_files calls gi.matched(relative_path, false) on the file path only, so a directory pattern never matches, while filter_tldrignored uses matched_path_or_any_parents. Unchecked: whether structure and other walkers should honour tldrignore. Acceptance: a test with ign/ in tldrignore where calls drops ign/y.py, red before.

## Phase 3 decisions

2026-12-08 committed per worker report (reports/H5A8IN11/20261208_182242+0100-yu2nwirk.md): both new tests red before and green after; scanner 22 and builder 5 tests, clippy and fmt pass. NOT verified on a clean copy and no CLI run on the fixed build; do not close before. Open leads: module_index.rs seems to ignore .tldrignore (inferred); crates/tldr-core/tests and tldr-mcp/tldr-daemon not searched for the same pattern.

## Acceptance conditions

- [ ] a .tldrignore directory pattern drops files under it from calls, verified on a clean copy and through the CLI
