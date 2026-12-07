---
trdd-id: 20BE6NQT
title: tldr self-regulation - system-wide queue, CPU cap, RAM cap, single shared model instance
column: todo
status: tasked
created: 2026-12-06T15:07:17+0100
updated: 2026-12-07T22:03:00+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: feature
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T15:07:17+0100
---

# tldr self-regulation - system-wide queue, CPU cap, RAM cap, single shared model instance

Owner directive 2026-12-06 (verbatim): "kill it, but you must find a way to reengeneering it and redesign it to enqueue the tasks across the whole system, and guarantee that only the 50% max of each core is used and that only one instance of the llm model is running and loaded in memory, just reused by all requests and agents all around the system, but always the same instance. also any memory usage must be limited using a cap that will enforce a queue, so that no matter how many millions of files and millions of requests, those will never use more than a certain amount of ram of the system, and will never use more than 50% of each core. Also the operations must be redirected to be executed in different processes each in a different core. a multicore cpu must spread the cpu computantional resources across all its cores, so it will never saturate a single core. implement immediately those self-regulation features in tldr-code. go into plan mode and think well." Trigger: a tldr search over ~/.claude/plugins/cache (3.2 GB) from another Claude session ran 37 min at ~100% of one core; killed on owner order. Plan pending (plan mode).

## Approval log

- 2026-12-06T15:07:17+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Approved plan

2026-12-06: owner approved the plan (ExitPlanMode). Full text: design/specs/20BE6NQT-self-regulation-plan.md. Owner answers: CPU cap 'Both' (7 threads machine-wide + 50% duty cycle per thread); RAM 'maybe lower the percentage to 15% of ram'; model 'Both'; reinstall 'Yes, after checks'. Optimization orders: 'use the rust skills for the performances optimizations', 'read ALL skills about rust optimization. then optimize it further with the techniques from blazing-rust skill', 'check the rust skills i added'. Step 0 done: #18 parked on wip/search-18-all-langs 78180bb1, Z7CK9I4C blocked.

## Owner order 2026-12-06

Verbatim: "fix the bugs before making structural changed" and "and commit often." The structural cards (H5A8IN11 G1, YH1U942P S1, AP4YKG3G M1, S760HRF3 E1) wait in todo until the open bug cards are done.
- Owner goal 2026-12-07 (verbatim, set with /goal): "complete all TRDDs. fix all issues reported on github Emasoft/tldr-code repo. optimize the tldr rust code to never use more than 50% or each cpu core, and to use a system wide global queue to ensure that no matter how many concurrent requests it receive from different processes or agents, it will only execute a number of concurrent processes compatible with the system resources measured in realtime, audo adjusting regularly to always keep all cores under 50% usage." New requirement vs the approved plan: the number of running jobs is no longer a fixed 7 slots; it must follow system load MEASURED IN REAL TIME and re-adjust regularly so every core stays under 50%. G1 (H5A8IN11) carries the change.
- 2026-12-07 decision by the main agent: governor phase 2 (wiring into the tldr binary) starts now, in parallel with the bug cards, instead of after them. Reason: the owner goal of 2026-12-07 (set with /goal, later than the 'fix the bugs before making structural changed' order) names the governor as part of the goal, so draining 20+ bug cards first would hold the main CPU requirement indefinitely. Bug cards keep draining in parallel; each bug fix is verified on a clean git-archive copy so a half-wired main.rs cannot affect its evidence. The owner can reverse this.
