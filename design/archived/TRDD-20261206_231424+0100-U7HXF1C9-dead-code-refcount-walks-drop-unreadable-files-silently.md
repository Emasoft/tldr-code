---
trdd-id: U7HXF1C9
title: Dead code refcount walks drop unreadable files silently
column: complete
status: archived
created: 2026-12-06T23:14:24+0100
updated: 2026-12-07T00:02:00+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T23:14:24+0100
---

# Dead code refcount walks drop unreadable files silently

crates/tldr-core/src/quality/dead_code.rs collect_module_infos_for_dead (about line 460) and health.rs build_refcounts ignore files whose extraction fails. Reported by the MYB7R6UC worker. Check which public command reaches them. Also, when every file fails, health's details.dead names no file (the complexity and cohesion entries do).

## Approval log

- 2026-12-06T23:14:24+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T23:33:52+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T00:02:00+0100 — COMPLETE by main-agent@tldr-code. fixed in 68c1a962.

## Acceptance

- [x] Fixed with tests in skipped_files_v1; the symlink leftover has its own card
