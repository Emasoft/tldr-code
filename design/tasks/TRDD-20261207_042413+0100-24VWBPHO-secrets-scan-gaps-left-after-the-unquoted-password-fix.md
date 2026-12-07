---
trdd-id: 24VWBPHO
title: Secrets scan gaps left after the unquoted password fix
column: todo
status: tasked
created: 2026-12-07T04:24:13+0100
updated: 2026-12-07T04:24:19+0100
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
---

# Secrets scan gaps left after the unquoted password fix

Left open when ZDHRK919 and HXF79LMO were closed in 44a803e3.

## Approval log

- 2026-12-07T04:24:13+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Acceptance

- [ ] The new scanner and the one before 44a803e3 run on the same real projects; every finding lost or gained is looked at, above all development defaults such as DB_PASSWORD=postgres, which are now reported
- [ ] A value made only of dollar words is reported in .pypirc and .aws/credentials, where nothing expands it, and the comment on NativeForm::computes matches
- [ ] Names such as DB_PASS and PASSPHRASE are recognised, and their value is not shown in the line of another finding
- [ ] A real password after a placeholder of the same kind on one line is reported
- [ ] The test with a file name that is not UTF-8 runs on Linux
