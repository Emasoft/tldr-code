---
trdd-id: 55TNC6W0
title: Every textual file format is searched and gets an outline
column: dev
status: tasked
created: 2026-12-10T15:29:06+0100
updated: 2026-12-10T15:29:06+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-10T15:29:06+0100
---

# Every textual file format is searched and gets an outline

Owner, 2026-12-10, verbatim: 'why agents are reporting that tldr skips .jsonl files??? i asked you to implement and extend to support all file formats!' and 'fix! and check to be sure that not any other file format give us such surprises! all textual file formats must be supported! even if it is not in treesitter, you must write a syntax interpreter yourself! even some obscure tex/latex configuration file must be supported!'

Measured 2026-12-10, folder 'search --regex' over 57 one-line files on a debug build: 20 searched, 37 skipped (pyi jsonc json5 mdx zsh sql ddl ini cfg conf env properties rst proto diff patch out lock ipynb tf gradle vue svelte dart zig r jl ps1 bat cmake graphql plist Dockerfile Makefile LICENSE, and the hidden .env .gitignore). All 57 are found when named. --lang json skips .jsonl and .ndjson. Ranked search of a data-only folder finds 0 files. The installed ~/.cargo/bin/tldr (Sep 24) finds nothing in .jsonl at all.

## Approval log

- 2026-12-10T15:29:06+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
