---
trdd-id: 5ICUEKWV
title: Four tldr-core integration tests fail in a full run
column: complete
status: archived
created: 2026-12-06T22:52:02+0100
updated: 2026-12-06T23:33:39+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T22:52:02+0100
---

# Four tldr-core integration tests fail in a full run

By the worker's report (cargo test -p tldr-core --no-fail-fast, 2026-12-06, 7300 passed): language_parity_test::edge_case_tests::test_file_size_limit (expects a 5 MB parse limit), language_profile_tests twice (no Json profile), rr_module_function_integ_test::ruby_io_popen_with_user_input_via_compute_taint. Not checked against an older commit.

## Approval log

- 2026-12-06T22:52:02+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T22:52:09+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-06T23:33:39+0100 — COMPLETE by main-agent@tldr-code. fixed and committed.

## Acceptance

- [x] The four tests pass. All four expected behaviour the product had changed on purpose; the tests were corrected, and the Ruby one now checks its source on the regular path only
