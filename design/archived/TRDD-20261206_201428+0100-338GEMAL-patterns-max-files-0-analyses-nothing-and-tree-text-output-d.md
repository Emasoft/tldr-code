---
trdd-id: 338GEMAL
title: patterns max-files 0 analyses nothing and tree text output draws wrong branches
column: complete
status: archived
created: 2026-12-06T20:14:28+0100
updated: 2026-12-06T20:36:14+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T20:14:28+0100
implementation-commits: [e266474c]
---

# patterns max-files 0 analyses nothing and tree text output draws wrong branches

Found by the docs worker on issue 23, both reproduced on the binary. When the fixes land, also remove the two notes that 587060b4 added about them: docs/commands/patterns.md and docs/commands/ast.md, with their copies under skills/tldr-code/references/.

## Approval log

- 2026-12-06T20:14:28+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T20:36:14+0100 — COMPLETE by main-agent@tldr-code. patterns --max-files 0 and tree branches are fixed; small_command_fixes_v1 passes, lint and fmt are clean..

## Open

The core still treats PatternConfig.max_files 0 as no files although its comment says unlimited; only the CLI maps it.

## Acceptance checklist

- [x] patterns --max-files 0 and tree branches are fixed; small_command_fixes_v1 passes, lint and fmt are clean.
