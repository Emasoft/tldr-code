---
trdd-id: 2DRHH1X6
title: Directory search skips extensionless shebang scripts (issue 36)
column: todo
status: tasked
created: 2026-12-10T10:18:26+0100
updated: 2026-12-10T10:18:26+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-10T10:18:26+0100
---

# Directory search skips extensionless shebang scripts (issue 36)

GitHub issue 36. Reproduced 2026-12-10 on a release build of 1ff11507: a script with #!/bin/bash and no extension is found when named as the PATH (--lang bash, 1 file), but a directory search finds only the .sh copy and says nothing about the skipped one. SKILL.md documents that a directory walk does not search extensionless files. Wanted: the walk searches an extensionless file whose shebang matches the language, or the report says it was skipped. crates/tldr-core/src/fs/sniff.rs already classifies extensionless files.

## Approval log

- 2026-12-10T10:18:26+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
