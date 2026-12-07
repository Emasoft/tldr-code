---
trdd-id: EVR9DZBA
title: C++ export-macro classes still lose later inline members and label methods as functions
column: todo
status: tasked
created: 2026-12-07T23:11:35+0100
updated: 2026-12-07T23:13:59+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T23:11:35+0100
---

# C++ export-macro classes still lose later inline members and label methods as functions

Left open by TRDD-Y5QF9M88 (e74b55ff). (1) In class API Widget : public Base { public: void Run() {...} void Stop() {...} }; only the first inline member after an access label is recovered; later members with bodies come out as top-level functions in calls. (2) structure labels inline methods of macro classes function where a plain class gives method. (3) interface lists bases for macro classes but not for plain classes. (4) No negative test shows the misparse_inline_method recovery stays silent for a plain class or a function-local declaration. (5) Variable declarations that only name a type (struct timeval tv;) still yield a type node in inheritance and extract (from the Y5QF9M88 notes). Acceptance: tests for each, red on e74b55ff, green after.

## Approval log

- 2026-12-07T23:11:35+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07 note: e74b55ff was verified on clean copies archived from HEAD ed128617 (reports_dev/verify-y5q, local only), not '592-plus-later' as its commit message says. The two new tldr-core unit tests (test_macro_class_name_and_bases_in_every_misparse_shape, test_extract_calls_export_macro_class_methods) had no red run.
