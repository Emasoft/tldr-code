---
trdd-id: YRBG3NZJ
title: Governor job watchdog misses a front that dies before the job starts it and a SIGHUP-ignoring group member
column: todo
status: tasked
created: 2026-12-08T14:24:59+0100
updated: 2026-12-08T14:25:11+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-08T14:24:59+0100
---

# Governor job watchdog misses a front that dies before the job starts it and a SIGHUP-ignoring group member

Found by the kill-the-front worker (reports/H5A8IN11/20261208_140824+0100-governor-kill-tests.md, local). (1) watch_orphan records getppid() when it starts; if the front dies after the job pgid is recorded but before the watchdog starts, it records a dead parent and never fires, so the job runs unthrottled holding the slot. Read from code, untested. Fix direction: the supervisor passes its pid down in an env var and the group leader compares it. A deterministic red test is the acceptance condition and none was found yet: a pure function parent_gone(expected, current) tested first is a candidate. (2) In the stopped phase a group ends only by the kernel SIGHUP, so a member that ignores SIGHUP survives; not tested. (3) The front has no SIGTERM handler: SIGTERM of the front ends the group through the job watchdog SIGKILL within about 250 ms, not by SIGTERM then SIGKILL from the front. The gate text was amended to the outcome.

## Approval log

- 2026-12-08T14:24:59+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-08T14:25:11+0100 — column → todo by main-agent@tldr-code.
