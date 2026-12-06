---
trdd-id: FTUZ01GV
title: smells --deep runs its extra passes on every language despite -l
column: complete
status: archived
created: 2026-12-06T23:14:24+0100
updated: 2026-12-07T00:01:59+0100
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

# smells --deep runs its extra passes on every language despite -l

tldr smells --deep -l python calls analyze_cohesion and analyze_complexity with language None (crates/tldr-core/src/quality/smells.rs), so findings and skipped-file warnings cover files of other languages. Seen 2026-12-06 with a UTF-16 z.js next to g.py: two warnings name z.js.

## Approval log

- 2026-12-06T23:14:24+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T23:33:51+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T00:01:59+0100 — COMPLETE by main-agent@tldr-code. fixed in 68c1a962.

## Acceptance

- [x] Fixed with tests in skipped_files_v1; the symlink leftover has its own card
