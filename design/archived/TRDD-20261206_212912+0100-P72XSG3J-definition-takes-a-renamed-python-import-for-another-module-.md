---
trdd-id: P72XSG3J
title: definition takes a renamed Python import for another module's name
column: complete
status: archived
created: 2026-12-06T21:29:12+0100
updated: 2026-12-06T21:37:08+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:29:12+0100
---

# definition takes a renamed Python import for another module's name

Found in review of 11e80c87, read in the code, not run; the code before it had the same flaw. python_followed_name falls back to the original name inside each statement, so 'from .a import far as f' followed by 'from .b import far' resolves far to a.far. Acceptance: the statement that binds the name wins, with a test that fails first.

## Approval log

- 2026-12-06T21:29:12+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T21:37:08+0100 — COMPLETE by main-agent@tldr-code. Committed in 5817d33d; definition_fixes_v1 59 passed, lint passes.

## Acceptance checklist

- [x] Committed in 5817d33d; definition_fixes_v1 59 passed, lint passes
