Page: ~/.claude/plugins/data/ai-maestro-janitor-ai-maestro-plugins/memory/debugging-methodology-verify-before-concluding-instrumentation-measurement-fidelity.md
Atom id: ATOM-ZB9H-IXD9
Scope: USER
Desc: colony ledger-check.mjs snapshots DELEGATION.md at start and rewrites it whole at end, silently discarding edits made during the 10-20 min run
Keywords: ledger edits vanished, target sentence not found after checker, DELEGATION.md reverted, file rewritten from stale snapshot, background job clobbered my edit, two checkers running concurrently, colony ledger-check overwrote receipt, readFileSync snapshot writeFileSync whole file, checker discarded my edits while running, long-running tool rewrote file from stale in-memory copy, concurrent runs clobber each other
Source: verified 2026-09-05 in ~/.claude/skills/colony/scripts/ledger-check.mjs (readFileSync line 32, writeFileSync line 412)
validate: NONE (clean)
lint: 0 findings
