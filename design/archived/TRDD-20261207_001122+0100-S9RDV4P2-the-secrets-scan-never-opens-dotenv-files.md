---
trdd-id: S9RDV4P2
title: The secrets scan never opens dotenv files
column: complete
status: archived
created: 2026-12-07T00:11:22+0100
updated: 2026-12-07T01:09:09+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:11:22+0100
---

# The secrets scan never opens dotenv files

scan_secrets (crates/tldr-core/src/security/secrets.rs) filters by Path::extension, which is None for .env and is 'local' for .env.local, so neither is ever scanned in a folder. Reproduced 2026-12-07 through tldr_secrets: the same synthetic key is found in x.env, not in .env, .env.local or Dockerfile.

## Approval log

- 2026-12-07T00:11:22+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T00:11:29+0100 — column → dev by main-agent@tldr-code. assigned to a worker
- 2026-12-07T01:09:09+0100 — COMPLETE by main-agent@tldr-code. fixed and tested.

## Acceptance

- [x] Fixed, with a test that fails before the fix
- [x] A project under a folder such as latest/ or mock-api/ is scanned (the test-file rule matched the absolute path, so nothing was scanned and nothing was said)
- [x] Below the scanned root only words that start at a boundary count as tests; parent folders never count (so scanning mock-api/ itself works)
- [x] A named key file such as aws.key is still checked for every pattern except entropy
- [x] A PEM with one byte that is not UTF-8 still reports its private key
- [x] A file name that is not UTF-8 is still scanned by extension
- [x] An unreadable file without extension is listed as skipped
- [x] The PGP PRIVATE KEY BLOCK header is found
- [x] When the test-file rule leaves no file to scan, the report says so
