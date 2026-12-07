---
trdd-id: ZDHRK919
title: The secrets scan misses unquoted passwords in dotenv files
column: dev
status: tasked
created: 2026-12-07T01:09:10+0100
updated: 2026-12-07T03:21:21+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T01:09:10+0100
---

# The secrets scan misses unquoted passwords in dotenv files

The Password, Secret and API Key patterns need a quoted value, so PASSWORD=value in a .env file is not found. Placeholders such as ${VAR} must stay quiet.

## Approval log

- 2026-12-07T01:09:10+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T01:16:24+0100 — column → dev by main-agent@tldr-code. assigned to a worker

## Acceptance

- [ ] The native formats of .npmrc, .netrc, .pypirc, .pgpass, .aws/credentials and Dockerfile ENV lines are recognised too (today these files are opened, but their values have no quotes), and an exported .asc PGP key is opened
- [ ] The secret does not appear unmasked in line_content, which MCP and tldr-daemon return (today the source line is returned as it is, cut at 100 characters)
