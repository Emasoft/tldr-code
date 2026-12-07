---
trdd-id: BZCC3PSD
title: Many commands crash when the reader closes the pipe
column: complete
status: archived
created: 2026-12-07T03:31:20+0100
updated: 2026-12-07T11:57:01+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T03:31:20+0100
---

# Many commands crash when the reader closes the pipe

Probed on committed code with a closed stdout: diff, coupling, interface, vuln, secure, resources, cohesion, temporal, daemon list and daemon status end with a Rust panic and exit code 101, in JSON and in text. So a plain pipe into head can crash them. structure, calls, deps, diagnostics and change-impact exit 0, as issue 12 asked of every command. Cause: they print with println, which panics on a closed pipe; main.rs only handles the error that OutputWriter returns. Not probed: fix, bugbot and the other daemon subcommands, which also use println.

## Approval log

- 2026-12-07T03:31:20+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T11:26:51+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T11:57:01+0100 — COMPLETE by main-agent@tldr-code. fixed in 49378da1, red then green in a clean copy.

## Acceptance

- [x] No command panics when stdout is closed, and the exit code is 0
- [x] A test runs every command that prints a report with a closed stdout
- [x] daemon start in the foreground does not stop because its stdout is closed

## Notes

Fixed in 49378da1. Not covered: a closed stderr (a panic on eprintln), and Windows (its error codes in the hook are untested).
