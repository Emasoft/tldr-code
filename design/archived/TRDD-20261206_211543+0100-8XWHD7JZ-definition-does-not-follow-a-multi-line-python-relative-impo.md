---
trdd-id: 8XWHD7JZ
title: definition does not follow a multi-line Python relative import
column: complete
status: archived
created: 2026-12-06T21:15:43+0100
updated: 2026-12-06T21:23:47+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:15:43+0100
---

# definition does not follow a multi-line Python relative import

Left by TRDD-S2A9VOEG. 'from .m import (' with the names on the next lines is not followed to the local module, because extract_imports reads one line; only the import line is reported. Reported by the worker, not rerun. Acceptance: it resolves like the one-line form, with a test that fails first.

## Approval log

- 2026-12-06T21:15:43+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T21:23:47+0100 — COMPLETE by main-agent@tldr-code. Committed in 11e80c87.

## Acceptance checklist

- [x] Multi-line local imports resolve like the one-line form: commit 11e80c87, definition_fixes_v1 54 passed; four new tests recorded as failing first, each at its first assertion
