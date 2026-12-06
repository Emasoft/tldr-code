---
trdd-id: 9LWUVMOU
title: Folder walks drop unreadable subfolders in silence
column: complete
status: archived
created: 2026-12-06T23:33:28+0100
updated: 2026-12-07T00:11:13+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T23:33:28+0100
---

# Folder walks drop unreadable subfolders in silence

ProjectWalker::iter (crates/tldr-core/src/walker.rs, about line 300) discards traversal errors, so tldr vuln, tldr secure and other commands look complete when a subfolder cannot be opened. Reproduced 2026-12-06 with a mode 000 folder: vuln and secure say nothing. scan_secrets (security/secrets.rs, about 250 and 291) also swallows unreadable files and folders, by a worker's report.

## Approval log

- 2026-12-06T23:33:28+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T23:33:50+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T00:11:13+0100 — COMPLETE by main-agent@tldr-code. fixed in ca6e5c54.

## Acceptance

- [x] Fixed, with a test that fails before the fix or a stated reason there is none
