---
trdd-id: 2DRHH1X6
title: Directory search skips extensionless shebang scripts (issue 36)
column: complete
status: archived
created: 2026-12-10T10:18:26+0100
updated: 2026-12-10T11:02:10+0100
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
implementation-commits: [3cfa1147]
---

# Directory search skips extensionless shebang scripts (issue 36)

GitHub issue 36. Reproduced 2026-12-10 on a release build of 1ff11507: a script with #!/bin/bash and no extension is found when named as the PATH (--lang bash, 1 file), but a directory search finds only the .sh copy and says nothing about the skipped one. SKILL.md documents that a directory walk does not search extensionless files. Wanted: the walk searches an extensionless file whose shebang matches the language, or the report says it was skipped. crates/tldr-core/src/fs/sniff.rs already classifies extensionless files.

## Approval log

- 2026-12-10T10:18:26+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-10T11:02:10+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Decisions

2026-12-10 (agent): a folder search takes an extensionless REGULAR file only when its #! line names a searched language (Bash, Python, JavaScript, Ruby), in regex, BM25 and hybrid. Files that sniff as Text or XML, hidden files and symlinks without an extension stay out. The raw pattern search of tldr-mcp and the tldr-daemon crate takes a caller extension list and is unchanged. This reverses decision (c) of J67Z5SR9 (agent decision, folder searches do not change) for shebang scripts only. The named-file half of issue 36 was already fixed by J67Z5SR9: found 1 file on a build of 1ff11507.
2026-12-10 (agent, from review): known limit, an extensionless regular file that cannot be opened is left out with no warning and no files_skipped entry, because it cannot be classified. The parser hint for a walked file accepts the same four shebang languages as the walk.
2026-12-10: fixed in 3cfa1147. By the worker report: the 3 new tests failed before, all six checks exit 0 after (search_named_file_v1 25 passed). Agent probe on the debug build: node, deno, ruby, zsh and sh scripts found, a hidden file and a symlink left out; no committed test covers those cases. Posting on or closing issue 36 waits for the owner.

## Acceptance checklist

- [x] A folder search finds an extensionless script whose #! line names the searched language, in regex, BM25 and hybrid; search_named_file_v1 passes (25, by the worker report), fix in 3cfa1147.
