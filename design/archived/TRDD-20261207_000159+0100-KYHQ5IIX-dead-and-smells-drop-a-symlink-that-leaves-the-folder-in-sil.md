---
trdd-id: KYHQ5IIX
title: dead and smells drop a symlink that leaves the folder in silence
column: complete
status: archived
created: 2026-12-07T00:01:59+0100
updated: 2026-12-07T00:40:11+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:01:59+0100
---

# dead and smells drop a symlink that leaves the folder in silence

A file symlink that resolves outside the scanned folder is rejected as path traversal. tldr health names it since U7HXF1C9; tldr dead (files_skipped 0) and tldr smells --deep say nothing. By the worker's report.

## Approval log

- 2026-12-07T00:01:59+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T00:02:42+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T00:40:11+0100 — COMPLETE by main-agent@tldr-code. fixed and tested.

## Acceptance

- [x] smells --deep names the file, with a test that fails on the code before
- [x] tldr dead was checked and its behaviour is pinned (it analyses the file, it never dropped it; the choice is on TRDD-GLZM153O)
