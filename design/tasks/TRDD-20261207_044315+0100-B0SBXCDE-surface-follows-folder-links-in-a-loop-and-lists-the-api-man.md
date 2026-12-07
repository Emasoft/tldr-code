---
trdd-id: B0SBXCDE
title: surface follows folder links in a loop and lists the API many times
column: dev
status: tasked
created: 2026-12-07T04:43:15+0100
updated: 2026-12-07T12:00:55+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T04:43:15+0100
---

# surface follows folder links in a loop and lists the API many times

tldr surface DIR --lang ruby, on a folder with one Ruby file and a link to itself (ln -s . again), lists 64 entries in place of 2. Seen on 2026-12-07. The walk of each language in crates/tldr-core/src/surface uses path.is_dir(), which follows links; only the C walk skips linked folders.

## Approval log

- 2026-12-07T04:43:15+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T12:00:55+0100 — column → dev by main-agent@tldr-code. assigned to a worker

## Acceptance

- [ ] surface on a folder with a link to itself or to a parent lists each entry once, in all 18 languages
