---
trdd-id: H5A8IN11
title: G1 governor - machine-wide slots, queue, supervised 50 percent duty cycle
column: todo
status: tasked
created: 2026-12-06T17:16:20+0100
updated: 2026-12-07T21:10:21+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: feature
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T17:16:20+0100
parent-trdd: 20BE6NQT
---

# G1 governor - machine-wide slots, queue, supervised 50 percent duty cycle

## Approval log

- 2026-12-06T17:16:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance conditions

- [ ] kill -9 of the supervisor while its child is SIGSTOPped leaves no stopped orphan process holding memory or slots; Ctrl-C still kills the job on the same build (G1 step 0 tests 3, 3b, 4b).
- [ ] Real-time adaptive admission per design/specs/20BE6NQT-self-regulation-plan.md section 'G1 revision 2026-12-07': an external busy loop on k cores lowers the admitted slot count in tldr governor status, the count changes at most once per second under steady load, and one externally pegged core at T = 7 causes no duty back-off; per-thread (user+sys)/(wall x threads) of a governed job <= 0.55 from getrusage or /usr/bin/time -l.

## Step 0 status

Prototype paused at owner order. Review of its results: spawn gate NOT settled (tldr child added p95: +21 ms in 50 runs, +4.6 ms in 200 runs); throttled tldr body and a typed Ctrl-C were not measured; own-process-group fix for kill -9 worked in small samples and needs the child to keep SIGHUP at its default.
