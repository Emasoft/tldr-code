---
trdd-id: EC868AMY
title: whatbreaks misses tsconfig path aliases and package exports maps
column: complete
status: archived
created: 2026-12-06T20:53:27+0100
updated: 2026-12-06T21:37:09+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T20:53:27+0100
---

# whatbreaks misses tsconfig path aliases and package exports maps

Left by TRDD-N0U5G9BD. An importer that uses a tsconfig path alias or a package exports map is not found, with exit 0.

## Approval log

- 2026-12-06T20:53:27+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T21:37:09+0100 — COMPLETE by main-agent@tldr-code. Aliases and own package name committed in 99a23213; other packages of a monorepo are TRDD-P0NWECVB.

## Acceptance checklist

- [x] Aliases and own package name committed in 99a23213; other packages of a monorepo are TRDD-P0NWECVB
