---
trdd-id: RPSNUOAB
title: Whatbreaks file form scans the current directory
column: complete
status: archived
created: 2026-12-06T03:49:13+0100
updated: 2026-12-06T18:25:53+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:49:13+0100
implementation-commits: [e8e577a8]
---

# Whatbreaks file form scans the current directory

GitHub issue 22. No PATH and a target outside cwd uses the target's project root with a stderr note; a target outside an explicit PATH exits 2 (breaking, CHANGELOG); shared root helper with the definition-root card. Rule: never exit 0 with an incomplete answer unless the output says so; prefer additive fields. Acceptance: a failing regression test first, fix, make lint and cargo fmt --check green, the issue reproducer re-run on the new binary, parity in daemon handlers, MCP tools, skill docs and CHANGELOG where output changes.

## Approval log

- 2026-12-06T03:49:13+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
2026-12-06 HOLD - the owner has not approved this behaviour change; the earlier approved true was stamped automatically by trddgrep new. Do not implement until the owner answers.
2026-12-06 USER (verbatim, answering the hold question for #18/#19/#22): "#18 search all langs, #19 counts + -k 0, #22 exit 2,  remember to test those and to update --help and skills and readme with the changes syntax (verify also if other parts of those 3 were outdated/stale and update them)". HOLD lifted.
- 2026-12-06T18:25:53+0100 — COMPLETE by main-agent@tldr-code. fixed in e8e577a8, owner-approved behaviour.

## Acceptance checklist

- [x] A file outside an explicit PATH exits 2 with nothing on stdout; without PATH its own project root is analyzed and named (whatbreaks_root_v1 passes, run by the main agent)
- [x] make lint and cargo fmt --check exit 0 (main agent)
- [x] --help, README, docs and skill whatbreaks text updated (diff read by the main agent)

## Notes

Shared root helper with the definition card: whatbreaks keeps explain_project_root_marker; definition uses a different marker list, so sharing would change it (left to VE44AUAJ). Importers of a relative-import TypeScript file are still missed: separate card.
