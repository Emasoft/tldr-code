---
trdd-id: 5ES9BZB8
title: Governor queue timeouts under many concurrent clients - 9 percent exit 75 in the soak
column: backburner
status: tasked
created: 2026-12-09T04:50:55+0100
updated: 2026-12-09T04:50:55+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-09T04:50:55+0100
---

# Governor queue timeouts under many concurrent clients - 9 percent exit 75 in the soak

Measured twice on a shared host (reports/H5A8IN11 quiet-host-gates and gates3): with up to 24 concurrent front clients the mixed soak saw 13 of 181 runs (7.2 percent) and 13 of 144 runs (9.0 percent) exit 75, that is the 90 s queue timeout, mostly for calls, extract and imports. The heavy lane never filled (max 3 of 5 heavy) because external load stayed near 10 cores, above the governor ceiling 7. An agent Bash call times out after about 2 minutes, so a 90 s wait plus the job can pass it. Not judged yet: whether 9 percent is expected queue behaviour for 24 clients on an overloaded host or a defect in admission, for example heavy jobs waiting while free_cores is 0. Needs a run on a host with external load below the ceiling, or a unit test of the admission logic with a fake load. Related card H5A8IN11.

## Approval log

- 2026-12-09T04:50:55+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
