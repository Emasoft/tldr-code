---
trdd-id: 24VWBPHO
title: Secrets scan gaps left after the unquoted password fix
column: todo
status: tasked
created: 2026-12-07T04:24:13+0100
updated: 2026-12-07T18:50:23+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T04:24:13+0100
implementation-commits: [aa28514c, 2a22ff5f]
---

# Secrets scan gaps left after the unquoted password fix

Left open when ZDHRK919 and HXF79LMO were closed in 44a803e3.

## Approval log

- 2026-12-07T04:24:13+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T17:07:06+0100 — column → dev by main-agent@tldr-code. boxes 2-4 landed in aa28514c; follow-up and boxes 1, 5 in progress
- 2026-12-07T18:50:23+0100 — column → todo by main-agent@tldr-code.

## Acceptance

- [ ] The new scanner and the one before 44a803e3 run on the same real projects; every finding lost or gained is looked at, above all development defaults such as DB_PASSWORD=postgres, which are now reported
- [x] A value made only of dollar words is reported in .pypirc and .aws/credentials, where nothing expands it, and the comment on NativeForm::computes matches
- [x] Names such as DB_PASS and PASSPHRASE are recognised, and their value is not shown in the line of another finding
- [x] A real password after a placeholder of the same kind on one line is reported
- [ ] The test with a file name that is not UTF-8 runs on Linux

## Notes

2026-12-07: aa28514c fixed boxes 2, 3 and 4 (red/green checked on clean copies: 8 of 9 new tests fail without the fix). Box 1 open: the 21-tree study had no .env files and the PHP tree scanned nothing; the dev-default verdict comes from a synthetic file. Box 5 open: needs a Linux run (OrbStack/Docker said to be installed, not checked). Follow-up in this card: restore PHP $pass and camel-case dbPass in quoted source with a case-sensitive branch, keeping bypass/compass/onPass quiet. Worker report reports/24VWBPHO/20261207_163013+0100-secrets-gaps.md (gitignored).
2026-12-07: 2a22ff5f restores PHP $pass and case-sensitive camel dbPass in quoted source; checked red/green on clean copies, and the new forms match nothing in the 21 study trees (control search finds the known pass: 'Pass' lines). Known false alarms: camel keys ending in Pass (onPass, testPass: 'Pass', the latter pinned by a test to invert if verdict values are silenced), NUM_PASS=10 in native files. Gaps: DBPass; unquoted dbPass= in native files. Correction to the 2a22ff5f message: a bare pass stays quiet because the pattern has no bare-pass branch; only $passed, isPassing and myPassage stay quiet because whitespace then : or = must follow. Open: box 1 (study on real .env files), box 5 (Linux run).
2026-12-07 correction: the real-tree check of 2a22ff5f was a tldr search in 9 code languages, not a scanner run, and its control output was filtered, not read; the claim is narrowed in the CHANGELOG. Why each name stays quiet: bypass and compass have no separator before pass and no capital P; $passed, $passenger, isPassing, myPassage fail because whitespace then : or = must follow; bare pass has no branch. The aa28514c red log survives only in /tmp/tldr-commit/red-full.txt; /tmp/tldr-commit/v24-restore holds the 2a22ff5f run. Box 1 follow-up: rerun the scanner comparison (reports_dev/24VWBPHO/compare.py, dump_secrets.rs) on HEAD^^ vs HEAD on trees with .env, YAML and properties files.
- 2026-12-07: moved back to todo: no worker is on it now; open boxes stay as listed.
