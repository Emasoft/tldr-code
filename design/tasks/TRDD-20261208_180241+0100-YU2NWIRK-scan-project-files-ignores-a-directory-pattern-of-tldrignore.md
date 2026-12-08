---
trdd-id: YU2NWIRK
title: scan_project_files ignores a directory pattern of tldrignore
column: todo
status: tasked
created: 2026-12-08T18:02:41+0100
updated: 2026-12-08T18:02:50+0100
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
---

# scan_project_files ignores a directory pattern of tldrignore

## Approval log

- 2026-12-08T18:02:41+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T18:02:50+0100 — column → todo by main-agent@tldr-code.

## Problem

Found by the WHGNOJ7M worker (reports/H5A8IN11/20261208_180126+0100-whgnoj7m.md): with .tldrignore holding ign/, cold tldr calls still lists ign/y.py edges (typed and canonical path); with ign/** it drops them. INFERRED cause: crates/tldr-core/src/callgraph/scanner.rs scan_project_files calls gi.matched(relative_path, false) on the file path only, so a directory pattern never matches, while filter_tldrignored uses matched_path_or_any_parents. Unchecked: whether structure and other walkers should honour tldrignore. Acceptance: a test with ign/ in tldrignore where calls drops ign/y.py, red before.
