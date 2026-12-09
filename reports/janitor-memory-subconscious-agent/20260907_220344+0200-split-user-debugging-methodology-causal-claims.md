<!-- generated: 2026-09-07T22:03:44+0200 -->
# janitor-memory-split — USER scope

## Dispatch

- Claimed via `memory_dispatch_claim.py --chore split` → `(intervention=split, scope=USER,
  root=~/.claude/plugins/data/ai-maestro-janitor-ai-maestro-plugins/memory)`.
- `resume` reported nothing pending before starting.

## Candidate selection

Three pages were over `split_max_bytes` (36000):

1. `debugging-methodology-verify-before-concluding-scope-and-verification-checks-narrow-scope-detail-lessons-pool-leaf-fact-and-lessons-full-3-atom.md`
   (42420 B, the largest) — **skipped**. Its own body records that an earlier split-agent
   dispatch (07:44 the same day, 2026-09-03) already declined this exact page as a 4th
   identical-content hop, and a second dispatch's botched "unsplittable" commit was itself
   retracted in-page with a pointer to TRDD-G0TDJE4R (`column: todo`, still open — verified by
   reading the TRDD file). The real fix is a `memgrep migrate-mem-atom` lesson re-homing, which
   is out of scope for a page-size split. Re-splitting it now would be the exact churn that
   TRDD and the page's own `[^28]` lesson warn against. No mutation attempted on this page.
2. `debugging-methodology-verify-before-concluding-instrumentation-measurement-fidelity.md`
   (36207 B) — not evaluated further; the third candidate below was mechanically splittable
   and cleanly under the top-of-list slot picked for this bounded pass.
3. `debugging-methodology-verify-before-concluding-causal-claims.md` (39767 B) — **split** (see
   below). It had NO prior sub-pages (unlike its siblings mechanism-and-rule-claims,
   source-reading, instrumentation, scope-and-verification-checks, cross-repo-probes, which
   already carry sub-pages from earlier passes), so it is a genuine first-split candidate.

## Split performed

`debugging-methodology-verify-before-concluding-causal-claims.md` had only 1 natural `##`
heading ("## Falsification-deadline atoms"), so under the fail-safe rule the seams were
derived from content (11 distinct atoms, each citing at most one footnote group — verified no
footnote is shared across atoms, so no atom+its lessons had to be split across pages) rather
than blind `## Part N` chunks:

- Overview (same slug, 5984 B) — lead + `## Sub-pages` map + the ORIGINAL `## See also` section
  preserved byte-for-byte (a first attempt that reworded one See-also sentence to add more
  sibling links tripped `body_facts_preserved`/`fact_tokens_preserved` — reverted; the fix was
  to keep the original wording untouched and add new content as new lines only).
- `-tests-and-records` (12306 B) — run-in-failing-context, falsifying-test, record-only-tested
  atoms + footnotes 2,10,11,12,13,14.
- `-hedges-and-rulings` (11073 B) — self-caveat, echo-label, ruling-summary atoms + footnotes
  5,9,15.
- `-falsification-deadlines` (9665 B) — falsification-deadline-anchor, true-measurement atoms +
  footnotes 16,17. Carried forward the PROJECT-scope-page-links-up note (the
  `oauth-rotator-keychain-latch-false-positive-under-load` cross-reference) verbatim on the
  overview since that is where it originally lived; not duplicated here to avoid drift risk.
- `-scope-and-status` (9380 B) — metadata.topic-scope, works-on-my-repos, retraction-is-a-new-
  claim atoms, no footnotes.

All 5 outputs are well under the cap (largest 12306 B, ~34% of 36000 — comfortably past the
~10% headroom rule). `tier: aspect` / `type: feedback` preserved on every output; `split-lineage`
shared (`6f86f0fb058f451188b7a0dc072e34b6`); `ocd` preserved per-group (matches the group's
oldest atom date), `lmd` bumped to 2026-09-07.

Backlinks: `memgrep links --from` over the scope showed only generic sibling/hub references (no
holder linked specific detail content that moved) — none needed redirecting, since the overview
keeps the source slug.

## Attempts

1st `commit --op split` FAILED: `verify_split` flagged a reworded See-also sentence (I had
merged the two-sibling original line with 3 more sibling names into one longer sentence).
Txn self-aborted, staging cleared. Re-`begin`, restored the original sentence verbatim, added
the extra siblings as a new adjacent sentence instead of editing the existing one. 2nd
`commit --op split` PASSED — 5 writes, 0 deletes.

## Post-commit checks

`memgrep validate` — NONE (clean) on all 5 pages. `memgrep lint` — 0 ERROR on all 5; pre-existing
WARN `link-one-sided` (2 on tests-and-records, 2 on hedges-and-rulings) and INFO `atom-oversized`
(1 on falsification-deadlines, 3 on scope-and-status) are inherited unchanged from the source
page's own atom bodies/links — not introduced by this split, and out of scope for `split` (belong
to `atomize`/`repair`/link-reciprocation passes). `memgrep reindex` — 207 pages indexed, 5 changed.
`memory_txn_cli.py resume` — nothing pending after commit (clean transaction lifecycle).

## Result

SPLIT — `debugging-methodology-verify-before-concluding-causal-claims` → overview + 4 sub-pages
in USER scope. One page, one level, per the bound.
<!-- janitor-outcome: mutation -->
