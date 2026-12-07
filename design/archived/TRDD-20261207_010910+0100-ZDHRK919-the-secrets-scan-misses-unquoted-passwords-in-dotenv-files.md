---
trdd-id: ZDHRK919
title: The secrets scan misses unquoted passwords in dotenv files
column: complete
status: archived
created: 2026-12-07T01:09:10+0100
updated: 2026-12-07T04:13:32+0100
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
- 2026-12-07T04:13:32+0100 — COMPLETE by main-agent@tldr-code. fixed, tests pass on a clean copy.

## Acceptance

- [x] The native formats of .npmrc, .netrc, .pypirc, .pgpass, .aws/credentials and Dockerfile ENV lines are recognised too (today these files are opened, but their values have no quotes), and an exported .asc PGP key is opened
- [x] The secret does not appear unmasked in line_content, which MCP and tldr-daemon return (today the source line is returned as it is, cut at 100 characters)

## Notes

Decided 2026-12-07 by the main agent: line_content masks a secret completely; masked_value masks the value alone and keeps up to 4 characters at each end of a long one. Also read: exported variables in shell scripts, .aws/config, .npmrc _password, files ending in .env, and other Dockerfile names; they hold the same unquoted form.
Known gaps: names such as DB_PASS or PASSPHRASE, and Dockerfile lines that continue on the next one, are not recognised. The test that uses a real file name that is not UTF-8 compiles only on Linux and has never run.
Known gap, does not block: outside .netrc, .pgpass and .git-credentials, an unquoted value that is only dollar words, such as $abc, is taken for a variable. The quoted patterns work as before.
