---
trdd-id: 3PPUWCSL
title: whatbreaks can scan a huge folder when a file has no project marker, and PATH does not limit the scan
column: dev
status: tasked
created: 2026-12-06T18:57:45+0100
updated: 2026-12-06T19:05:13+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T18:57:45+0100
---

# whatbreaks can scan a huge folder when a file has no project marker, and PATH does not limit the scan

Review findings on issue 22 (e8e577a8), read in the code, not run. 1) With no PATH and no marker, the file's parent folder is scanned whole, for example /tmp or the home folder. 2) For a file inside an explicit PATH, analysis_root still returns the marker root above PATH. Bound or warn, and honour or document PATH.

## Approval log

- 2026-12-06T18:57:45+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance checklist

- [ ] whatbreaks on a file with no marker never scans the home, temp or filesystem root; it exits 2 and asks for PATH
- [ ] The docs say that PATH checks containment and that a project marker above it sets the scanned root
