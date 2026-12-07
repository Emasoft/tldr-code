---
trdd-id: 9CGFR6M8
title: Eight bugbot_tests still run against the developer repository and have no green run
column: todo
status: tasked
created: 2026-12-07T21:36:50+0100
updated: 2026-12-07T21:36:50+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T21:36:50+0100
---

# Eight bugbot_tests still run against the developer repository and have no green run

Left open by the TRDD-M2MUQ7QH / SFY0AS3N work (both archived). By the worker's report reports/bugbot-paths/20261206_200711+0100-bugbot-paths.md: (1) five tests run 'bugbot check .' in the developer's own checkout, so their result depends on the working tree; moving each to a temp repo needs its own fixture repo, and custom_base_ref also needs a main ref; (2) 8 of the 10 tests in crates/tldr-cli/tests/bugbot_tests.rs have no completed green run (five were killed after more than 6 minutes); (3) the new staged test (ef36d7c9) was never run against a dirty or ambient index, so its red proof is only partly met. Closed already: the two SFY0AS3N pinning lib tests ran and passed (18 passed under commands::bugbot::changes, by the worker's report). Acceptance: every bugbot_tests test uses its own temp repository, each passes within its timeout, and the staged test fails when run against an index holding an unrelated staged file before the fix.

## Approval log

- 2026-12-07T21:36:50+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
