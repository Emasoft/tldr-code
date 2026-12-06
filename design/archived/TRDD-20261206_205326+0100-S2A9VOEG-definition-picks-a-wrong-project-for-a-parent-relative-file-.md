---
trdd-id: S2A9VOEG
title: definition picks a wrong project for a parent-relative file and misses imports
column: complete
status: archived
created: 2026-12-06T20:53:26+0100
updated: 2026-12-06T21:15:42+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T20:53:26+0100
---

# definition picks a wrong project for a parent-relative file and misses imports

Reproduced 2026-12-06 at 5a37ce6e. 1) From a folder with a marker, --file ../out/a.ts searches the current folder, which is not above the file, and returns a same-named symbol from it with exit 0. 2) A JS/TS name on its own line of a multi-line import from a package is reported as not found in scope; it should be the import-only answer with the real source. 3) An imported JS/TS constant (export const) stops at the import line. 4) --workspace=false promises to stay in the source file but follows imports. 5) docs/commands/ast.md and the progress line say the project root is searched, which is false for Python. 6) The refusal to walk home or temp is invisible in JSON. 7) The name check of 5a37ce6e has no test. Acceptance: each has a test that fails first, suites, make lint and fmt pass.

## Approval log

- 2026-12-06T20:53:26+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T21:15:42+0100 — COMPLETE by main-agent@tldr-code. Committed in 7605339f.

## Acceptance checklist

- [x] Items 1 to 6 have tests recorded as failing first; item 7 is pinned by a 13-language table that also passed before: commit 7605339f, definition_fixes_v1 50 passed
