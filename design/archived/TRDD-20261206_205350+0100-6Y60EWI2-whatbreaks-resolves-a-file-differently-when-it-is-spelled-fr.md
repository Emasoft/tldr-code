---
trdd-id: 6Y60EWI2
title: whatbreaks resolves a file differently when it is spelled from the current folder with PATH
column: complete
status: archived
created: 2026-12-06T20:53:50+0100
updated: 2026-12-06T21:37:07+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T20:53:50+0100
---

# whatbreaks resolves a file differently when it is spelled from the current folder with PATH

Found by the docs worker on issue 23. 'whatbreaks fx/b.ts fx' joins the target onto PATH, the joined file does not exist, and the scan root and importers differ from the absolute spelling. Read by the worker in analysis_root (whatbreaks.rs), not checked by the main agent.

## Approval log

- 2026-12-06T20:53:50+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T21:37:07+0100 — COMPLETE by main-agent@tldr-code. Committed in 99a23213; whatbreaks_spelling_v1 7 passed, lint passes.

## Acceptance checklist

- [x] Committed in 99a23213; whatbreaks_spelling_v1 7 passed, lint passes
