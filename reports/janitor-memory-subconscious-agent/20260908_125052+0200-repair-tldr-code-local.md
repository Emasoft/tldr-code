<!-- generated: 2026-09-08T12:50:52+0200 -->
# REPAIR pass — LOCAL scope (tldr-code)

dispatch_id: 1788639229-c806cffd
scope: LOCAL
root: ~/.claude/projects/-Users-USER-Code-tldr-code/memory

## Candidate discovery

`memory_candidates_cli.py --intervention repair --scope LOCAL --root <root>` returned
exactly ONE candidate:

- `tldr-code-local-overview.md` — reason: `nested-only-dates`

## Repair performed

The page carried `ocd`/`lmd` nested inside `metadata:` instead of at the top level
(the canonical shape per `markdown-memory-recall.md` / the write skill). Fixed via
the transaction core:

1. `memory_txn_cli.py begin <root> repair tldr-code-local-overview.md`
2. Staged edit: moved `ocd: 2026-09-05T18:04:25+0200` and
   `lmd: 2026-09-05T21:00:47+0200` to top-level frontmatter keys, verbatim (no value
   change — rule 4, `ocd` immutable). `metadata:` retained `node_type`, `type`, `tier`,
   `originSessionId`, `modified`.
3. `memory_txn_cli.py commit <root> <txn_id> --op repair` → PASS,
   `1 write(s), 0 delete(s)`, applied atomically.

No fact was rewritten (pure frontmatter-location normalization), so no `[^N]` lesson
was warranted — a PostToolUse hook fired a generic memory-correction reminder on the
staged-copy Edit; judged not applicable (structural repair, not a fact correction) per
the `janitor-memory-repair` skill's own iron rules (additive/structural only, never a
fact rewrite).

## Post-commit verification

- `memgrep validate` → NONE
- `memgrep lint` → 0 findings

## Other candidates

None. The candidate list from `memory_candidates_cli.py` contained only the one page,
so this pass processed all available work within the top-K bound.
<!-- janitor-outcome: mutation -->
