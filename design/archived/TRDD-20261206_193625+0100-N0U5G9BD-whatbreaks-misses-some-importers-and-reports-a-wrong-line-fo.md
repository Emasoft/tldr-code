---
trdd-id: N0U5G9BD
title: whatbreaks misses some importers and reports a wrong line for re-exports
column: complete
status: archived
created: 2026-12-06T19:36:25+0100
updated: 2026-12-06T20:36:13+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T19:36:25+0100
implementation-commits: [2b4d2b61]
---

# whatbreaks misses some importers and reports a wrong line for re-exports

Known misses after TRDD-E5HGBZN4, all with exit 0. Importers not found: dynamic import(), a .js file importing a .ts file, .mts/.cts importers, package exports maps, tsconfig path aliases, and 'from . import x' for a package __init__.py. Re-exports (export ... from) are found, but the probe showed the invented statement 'import ./lib' at line 1; find_import_line probably falls back (inferred).

## Approval log

- 2026-12-06T19:36:25+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-06T20:36:13+0100 — COMPLETE by main-agent@tldr-code. The listed importers are found except tsconfig aliases and package exports maps, which stay known limits; whatbreaks suites pass, lint and fmt are clean..

## Findings

2026-12-06, probed: a re-export on line 3 is reported at line 1 as 'import ./lib'. A src-layout Python import (from pkg.lib, target src/pkg/lib.py, marker above src) gives 0 importers; the docs do not list this yet. Not probed: a .ts file importing a .js target, and a symlinked target spelled relative to a folder below the marker root.
2026-12-06: the broad-root refusal of e1ef5477 covers file targets only; function and module targets run from home or a temp folder still scan it whole.
2026-12-06: fixed, with two limits left: a symlinked target outside the current folder still uses its real name, and a .pyi or compiled submodule counts as an __init__.py name.

## Decisions

2026-12-06: fix all listed misses except tsconfig aliases and package exports maps; apply the broad-root refusal to function and module targets too.

## Acceptance checklist

- [x] The listed importers are found except tsconfig aliases and package exports maps, which stay known limits; whatbreaks suites pass, lint and fmt are clean.
