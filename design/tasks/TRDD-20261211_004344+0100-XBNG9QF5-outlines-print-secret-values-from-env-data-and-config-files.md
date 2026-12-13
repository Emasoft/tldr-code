---
trdd-id: XBNG9QF5
title: Outlines print secret values from env, data and config files
column: todo
status: tasked
created: 2026-12-11T00:43:44+0100
updated: 2026-12-13T03:32:00+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: security
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-11T00:43:44+0100
---

# Outlines print secret values from env, data and config files

## Approval log

- 2026-12-11T00:43:44+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Exposure

- Measured 2026-12-10 with fake values on the installed tldr: 'structure' prints values of .env (signature), .json, .yaml, .toml, every .csv cell, and '#' comment lines of text files as headings. The new build also does so for .jsonc and .json5.
- .env is deliberate and tested: dotfiles.rs:155 puts the value into signature.
- Config outlines still leak in these shapes (traced, not all run): a stray quote pairing with a real opener on one line; a quote after an unquoted ' #' or ' ;'; an unquoted wrapped value line read as a key; a value line shaped [..].
- Likely, not run: the other plain-text heading rules (all caps, underlined, numbered, section word) can print secret lines too.
2026-12-11 probed with fake values: structure of a .tsv file prints cell values (JSON output). A .jsonl file gave no definitions, only a stream summary. The owner question must name TSV too.

## Owner decisions

- Open: should .env, JSON, YAML, TOML and CSV outlines show names only? It changes tested behaviour, so it waits for the owner.
(2026-12-13 ship note moved to the section Main agent decision 2026-12-13.)

## Acceptance

- [ ] Each shape above has a fake-value test showing the value absent from name and signature, or this card records that the owner keeps it.
- [ ] README and SKILL.md say which outputs can contain values.
- [ ] The plain-text heading rules are covered by a fake-value test or an owner decision.

## Main agent decision 2026-12-13

Ship v0.4.1-fork.2 with the value exposure of XBNG9QF5 open, documented in README.md and SKILL.md and in the CHANGELOG. Reason: data-file value printing (.env, JSON, YAML, TOML, CSV) is what the installed v0.4.1-fork.1 already does. NEW in fork.2 and not covered by that reason: the config outlines for .ini, .properties, .npmrc, .gitconfig and similar, whose key-only listing can still show value text in the traced shapes on XBNG9QF5; accepted as best effort because the old heading scan of those files already printed comment lines. This overrides, for this release only, the line saying the leak conditions gate push and install. The owner told this session to decide; the owner may overturn it.
The CHANGELOG entry was added the same day (d2fb8783 and later). JSONC and JSON5 value printing is also new against v0.4.1-fork.1, per the Exposure note on XBNG9QF5.
The pre-install memory conditions are also overridden for this release. Ranked search reading whole files was measured on 2026-12-10 (debug build, crates/, 1189 files: 157 s wall, 88 MB max RSS, per card 55TNC6W0); no release-build measurement exists. The ANSI parse costs about 25 bytes per input byte (card AFBD76TV) and applies only to files up to 8 MiB, so about 200 MB at worst for one file.
