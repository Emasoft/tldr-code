---
trdd-id: E5HGBZN4
title: whatbreaks on a TypeScript file reports 0 importers when files import it by relative path
column: todo
status: tasked
created: 2026-12-06T18:25:54+0100
updated: 2026-12-06T18:25:54+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T18:25:54+0100
---

# whatbreaks on a TypeScript file reports 0 importers when files import it by relative path

Reproduced 2026-12-06 on target/debug/tldr. Folder with package.json, src/lib.ts (exports betaFn) and src/app.ts (imports it from "./lib"): tldr whatbreaks src/lib.ts prints Importing modules 0 files, exit 0, while tldr importers ./lib finds app.ts. A false nothing-breaks answer. run_importers_analysis (tldr-core analysis/whatbreaks.rs:580) passes a root-relative module name from derive_module_name that relative imports do not match.

## Acceptance checklist

- [ ] The reproducer reports 1 importer, also from nested folders, index files and parent-relative imports
- [ ] No same-named file in another folder is counted as imported

## Approval log

- 2026-12-06T18:25:54+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
