---
trdd-id: WHGNOJ7M
title: calls warnings carry the canonical Skipped path on a daemon hit
column: complete
status: archived
created: 2026-12-08T17:13:48+0100
updated: 2026-12-08T18:31:22+0100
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
implementation-commits: [e1f84281]
---

# calls warnings carry the canonical Skipped path on a daemon hit

Found by the 85SG1M1M worker probe (reports/H5A8IN11/20261208_170617+0100-hitflags.md, local): cold tldr calls prints Skipped ./bad.py, a daemon hit prints Skipped /private/tmp/.../bad.py. Same cause as the structure warnings fixed in 85SG1M1M. Also seen, not investigated: cold calls listed ign/y.py:c despite .tldrignore ign/ (inferred, may be a separate bug). Acceptance: a test where the hit warnings equal the cold ones, red before.

## Approval log

- 2026-12-08T17:13:48+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T17:14:21+0100 — column → todo by main-agent@tldr-code.
- 2026-12-08T18:31:22+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Phase 3 decisions

2026-12-08 committed e1f84281, per worker report (reports/H5A8IN11/20261208_180126+0100-whgnoj7m.md): new test red on the warning bytes before, green after; hit_flags 7, never_computes 9, contract_coverage 23, clippy and fmt exit 0. NOT independently verified on a clean copy yet; do not close before that. The .tldrignore side note is split into its own card.
2026-12-08 independent clean-copy verify of 1910f7aa (reports/H5A8IN11/20261208_182926+0100-verify-whg-yu.md; result lines of the 23, 9 and 4 suites re-read by me in the log): 46 passed in 6 daemon and governor suites, 27 callgraph scanner and builder tests, clippy and fmt exit 0, CLI end-to-end drops ign/y.py with a directory pattern and keeps it without the ignore file.

## Acceptance conditions

- [x] a calls daemon hit prints the same Skipped warnings as a cold run (test red before, green after; clean-copy verified)
