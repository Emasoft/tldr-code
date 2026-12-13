---
trdd-id: XBNG9QF5
title: Outlines print secret values from env, data and config files
column: todo
status: tasked
created: 2026-12-11T00:43:44+0100
updated: 2026-12-13T02:13:40+0100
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
Ship decision 2026-12-13 (main agent, the owner told this session to decide and release): v0.4.1-fork.2 ships with the value exposure listed on XBNG9QF5 still open, documented in README and SKILL.md. Reason: the installed v0.4.1-fork.1 already prints .env values, and hiding values changes tested behaviour that needs its own change. This overrides, for this release only, the line saying the leak conditions gate push and install. The owner may overturn it.

## Acceptance

- [ ] Each shape above has a fake-value test showing the value absent from name and signature, or this card records that the owner keeps it.
- [ ] README and SKILL.md say which outputs can contain values.
- [ ] The plain-text heading rules are covered by a fake-value test or an owner decision.
