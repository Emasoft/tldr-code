---
trdd-id: P0NWECVB
title: whatbreaks scans only the nearest package of a monorepo, even with a wider PATH
column: complete
status: archived
created: 2026-12-06T21:33:02+0100
updated: 2026-12-06T22:30:13+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:33:02+0100
---

# whatbreaks scans only the nearest package of a monorepo, even with a wider PATH

Found by the worker on TRDD-EC868AMY, by its report, not rerun. The scanned root is the target's nearest project marker, so a file in packages/core (with a package.json) is scanned with packages/core as root: importers in packages/app are missed with exit 0, also when PATH names the whole repository. Acceptance: an explicit PATH that contains the marker folder is the scanned root; without PATH the report keeps naming its root. Tests fail first.

## Approval log

- 2026-12-06T21:33:02+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T22:30:13+0100 — COMPLETE by main-agent@tldr-code. Fixed in 0c86975f; whatbreaks_root_v1 passes with a marker at the workspace root..

## Acceptance checklist

- [x] Fixed in 0c86975f; whatbreaks_root_v1 passes with a marker at the workspace root.
