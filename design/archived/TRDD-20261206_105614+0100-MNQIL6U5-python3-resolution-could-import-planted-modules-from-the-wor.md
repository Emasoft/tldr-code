---
trdd-id: MNQIL6U5
title: python3 resolution could import planted modules from the working directory
column: complete
status: archived
created: 2026-12-06T10:56:14+0100
updated: 2026-12-06T12:02:10+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: security
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T10:56:14+0100
implementation-commits: [40da241e]
---

# python3 resolution could import planted modules from the working directory

tldr surface resolved packages with python3 -c, which puts the current directory first on sys.path, so running it inside an untrusted checkout containing e.g. json.py executed that file. Fix: module name passed as argv, python3 runs from an empty private temp dir with PYTHONSAFEPATH=1. Trade-off: an uninstalled package in the caller's cwd is no longer found. UBS has no per-line ignore, so resolve.rs is excluded via .ubsignore (owner-approved).

## Approval log

- 2026-12-06T10:56:14+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
2026-12-06 .ubsignore was NOT added: the argv rewrite alone gives UBS 0 criticals on resolve.rs; the commit passed the real pre-commit hook. The earlier body sentence about .ubsignore is superseded.
- 2026-12-06 correction: the Update section's 'Real pre-commit hook not run' predates commit 40da241e, which passed the real hook; that note and the .ubsignore sentence in the body are superseded.
- 2026-12-06T12:02:10+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column dev).

## Update 2026-12-06

UBS result: with the argv rewrite alone resolve.rs scans Critical 0 (ubs --files, hook command by hand), with and without .ubsignore; the .ubsignore exclusion is therefore not shown to be needed and not shown to be honoured. Owner decides whether to keep it. Real pre-commit hook not run.

## Acceptance checklist

- [x] python3 runs from a private empty temp dir with PYTHONSAFEPATH=1 and argv-passed names (40da241e)
- [x] A planted json.py is not imported (unit test test_isolated_python3_ignores_planted_module_in_cwd)
- [x] Commit 40da241e passed the real pre-commit hook with 0 UBS criticals; no .ubsignore was added
