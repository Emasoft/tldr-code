---
trdd-id: QLCVHO8W
title: Shebang detection of a named script is untested in MCP and the structure cache
column: complete
status: archived
created: 2026-12-06T21:23:47+0100
updated: 2026-12-06T21:51:55+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T21:23:47+0100
---

# Shebang detection of a named script is untested in MCP and the structure cache

TRDD-90PAM0Z3 was closed saying it is tested there. Those tests use a Python script under a Python default, so they pass with no shebang detection. Only the CLI daemon test discriminates, through its Bash script. Acceptance: a Bash shebang script tested on both surfaces, or a statement that the language does not affect their output.

## Approval log

- 2026-12-06T21:23:47+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T21:51:55+0100 — COMPLETE by main-agent@tldr-code. Committed in c28357a7.

## Acceptance checklist

- [x] Commit c28357a7: the structure cache has a discriminating Bash test; for the MCP search tools a test shows that the language does not change the output
