---
trdd-id: YRBG3NZJ
title: Governor job watchdog misses a front that dies before the job starts it and a SIGHUP-ignoring group member
column: todo
status: tasked
created: 2026-12-08T14:24:59+0100
updated: 2026-12-08T16:41:01+0100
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

## Status

2026-12-08 item 1 (watchdog start race) fixed in afc0ffa8: the supervisor passes its pid in TLDR_GOVERNOR_SUPERVISOR_PID and the leader compares its parent with it at the first check. Per the worker report (read whole, not re-run by the main agent): real-binary test red on the old job.rs and green on the fix, control test, tldr-governor 92, governor_cli_v1 16, governor_router_v1 4, governor_kill_v1 9 plus 9 more runs, clippy and rustfmt clean. Caveats: the pure-function tests were never red; the status check accepts SIGKILL or exit code 1 (the SIGKILL-then-exit(1) race is inferred from code, a control test shows only the pid mismatch ends the job); supervisor::leftover_that_ignores_sigterm_is_killed_after_the_term_grace failed once in 15 fixed runs and 0 in 10 HEAD runs, inconclusive, not proven pre-existing. STILL OPEN, card stays todo: item 2 (a stopped-group member that ignores SIGHUP survives; a red test needs a behaviour fix such as a SIGHUP handler in the leader, which touches signal dispositions that children inherit) and item 3 (the front has no SIGTERM handler).
