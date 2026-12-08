---
trdd-id: WHGNOJ7M
title: calls warnings carry the canonical Skipped path on a daemon hit
column: todo
status: tasked
created: 2026-12-08T17:13:48+0100
updated: 2026-12-08T17:14:21+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T17:13:48+0100
---

# calls warnings carry the canonical Skipped path on a daemon hit

Found by the 85SG1M1M worker probe (reports/H5A8IN11/20261208_170617+0100-hitflags.md, local): cold tldr calls prints Skipped ./bad.py, a daemon hit prints Skipped /private/tmp/.../bad.py. Same cause as the structure warnings fixed in 85SG1M1M. Also seen, not investigated: cold calls listed ign/y.py:c despite .tldrignore ign/ (inferred, may be a separate bug). Acceptance: a test where the hit warnings equal the cold ones, red before.

## Approval log

- 2026-12-08T17:13:48+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T17:14:21+0100 — column → todo by main-agent@tldr-code.
