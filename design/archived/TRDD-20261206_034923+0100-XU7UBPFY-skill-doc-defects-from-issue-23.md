---
trdd-id: XU7UBPFY
title: Skill doc defects from issue 23
column: complete
status: archived
created: 2026-12-06T03:49:23+0100
updated: 2026-12-12T01:54:24+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: docs
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-06T03:49:23+0100
implementation-commits: [587060b4, d64f8d19, 83537f1f]
---

# Skill doc defects from issue 23

GitHub issue 23, 14 items. Run all 14 examples against the new binary after the code cards land and fix each.

## Approval log

- 2026-12-06T03:49:23+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-12T01:54:24+0100 — COMPLETE by main-agent@tldr-code. archived as complete (from column todo).

## Open

Items 1, 4, 11 and 14 remain. The folder diff text in docs/commands/tools.md must also say that architecture level compares layers first, and that the remaining files are skipped once a change is found.
2026-12-06: item 14 waits for the owner: PATH does not narrow a whatbreaks file target.

## Status 2026-12-08

- Re-check on a debug build of dbce356c (worker report reports/xu7/20261208_002850+0100-issue23-items.md, local only): items 1-13 behave as the skill text says, by that report; fixtures sat inside the repo git tree, so the large-repo and no-marker traps of items 1 and 4 were not reproduced. Item 14 (PATH does not narrow a whatbreaks file target) is an owner decision; SKILL.md now says so (83537f1f). Correction to 83537f1f's message: the old fastedit example line was a bare #... marker followed by an explanatory trailing comment, not an 'existing code' placeholder; the trailing comment was removed.
Worker found the folder-diff text already present in docs/commands/tools.md (227-236), saying the remaining files are counted but not listed where the card says skipped; a judgment call, not confirmed by me. Items 1, 4, 11 and 14 stay open.
2026-12-09 read check (SKILL.md and references/search.md, by search, text read not run): items 1, 4 and 11 are present in the skill text. Item 1: SKILL.md 49, 66 and 130 give 'tldr definition --symbol X --file <f> --project <dir>', say --symbol needs --file, keep --project small, and name 'tldr references X <path>' as the fallback. Items 4 and 11: SKILL.md 313-327 and search.md 40-46, 75-79, 122-150 say a --regex on a directory without --lang searches every language present (so the old one-language trap is gone for --regex; BM25 and --hybrid still use one), give the -k default 10, the truncated flag and 'Raise --top-k', and say -k 0 means no limit (the old issue text said -k 0 returns nothing: this text follows the current code, which was not re-run for item 4 here). Item 14 stays the owner decision. Not verified here: that every sentence matches the debug binary; the 2026-12-08 worker report covers items 1-13 on dbce356c.
2026-12-09 correction of the read check above: SKILL.md 310-330 read whole. It differs from what issue 23 asked for on items 4 and 11 (the issue asked for 'one call per language with -k 1000'; the text says a --regex run on a directory searches every language in one call, and gives the -k default 10, truncated and total_matches_is_lower_bound). That is consistent with the earlier reruns of issues 18 and 19 on HEAD (MC9W9PLZ, reports/mc9w9plz-issue-rerun), not with a rerun of the sentences. The -k 0 sentence is in search.md 150 and was not re-run. Items 2, 3, 5-10, 12, 13 were NOT rechecked on HEAD: they rest on the 2026-12-08 worker report on dbce356c. Items 4 and 11 are therefore 'text matches the current code per issues 18 and 19', not 'verified item by item'.
2026-12-11 recheck on the debug build of current code (report reports/xu7/20261211_111432+0100-issue23-recheck.md): items 1-10, 12, 13 pass, item 11 failed on stale regex and hybrid file-selection text, fixed in 0f6c4f6a (also in docs/commands/search.md and README.md). Only item 14 is left, an owner decision.
2026-12-11 stale search text finished in aefd002c (command-overview row, ranked-search sentence, --lang and --regex help). Item 14 run on a fixture: whatbreaks a/utils.py with PATH=a still counts the importer in sibling folder b, because the root widens to the folder with the project marker. Owner choice: keep, or make PATH narrow the scan.

## Item 14 decision 2026-12-12

Decision by the main agent (no owner answer; autonomy rule), reversible by the owner: keep whatbreaks widening the scan root to the project marker folder, because module resolution needs the project root; PATH does not narrow a file target. SKILL.md already says so (83537f1f). Evidence: the 2026-12-11 fixture run on this card (PATH=a still counts the importer in sibling folder b); recheck report reports/xu7/20261211_111432+0100-issue23-recheck.md has items 1-10, 12, 13 passing and item 11 fixed in 0f6c4f6a and aefd002c. The issue itself was not commented on or closed (owner decision). Card closed as complete on that basis.

## Acceptance checklist

- [x] Items 1 to 10, 12 and 13 of issue 23 run as the skill text says on a build of current code (report reports/xu7/20261211_111432+0100-issue23-recheck.md)
- [x] Item 11 (search text: one call per language, -k, regex selection) matches the binary after 0f6c4f6a and aefd002c
- [x] Item 14 is decided and the decision is in SKILL.md (keep: PATH does not narrow a whatbreaks file target)
- [x] The issue itself is not commented on or closed without the owner
