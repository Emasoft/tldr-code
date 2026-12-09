<!-- generated: 2026-09-05T20:13:05+0200 -->

# janitor-memory-split — USER scope, one page

## Dispatch

- Marker: `[janitor-memory-split]`
- Claimed via `memory_dispatch_claim.py --chore split`: `intervention=split`,
  `scope=USER`, `root=~/.claude/plugins/data/ai-maestro-janitor-ai-maestro-plugins/memory`
  (dispatch_id `1788631253-e8b0c31f`)

## Candidate found

Three pages exceeded `split_max_bytes` (36000 bytes) in this scope. Picked the
largest, per the skill's "single largest over-cap page" rule:

`debugging-methodology-verify-before-concluding-mechanism-and-rule-claims.md`
(46,968 bytes; `tier: aspect`, `type: feedback`, itself already a sub-page of
`debugging-methodology-verify-before-concluding`).

## Structure decided

The source had only one `##` content heading (`## See also`) besides the
mandatory Notes section — under the `min_sections=2` threshold — but the page
is `oversized`, so the fail-safe seam-synthesis rule (`is_legal_split`,
issue #57/#58) applies. Rather than chunking raw paragraphs, I partitioned at
the page's existing ATOM boundaries (6 atoms), which are a natural, much more
coherent seam than arbitrary "Part N" chunking, and grouped them by weight and
subject:

- **Group A** (`-inherited-mechanism`): atom `^ATOM-HPOI-VILT` (a mechanism
  claim inherited from a peer is a hypothesis until checked at its primary
  source) + its 14 cited lessons `[^1]`-`[^14]`. This one atom+lesson cluster
  alone was already 25,648 bytes, so it became its own sub-page.
- **Group B** (`-rule-and-tool-checks`): the remaining 5 atoms (safety-rule
  mechanism overstatement, self-re-auditing tool, mechanism-exists-vs-reaches-
  data, motivated reasoning after the decision, config outliving its runner) +
  lessons `[^15]`, `[^17]`-`[^19]` (and `[^16]`, cited by the motivated-
  reasoning atom).

The original slug survives as a lean OVERVIEW (map + links down to both new
sub-pages); the original `## See also` list (top overview + 5 unrelated
siblings) stayed on the overview, not duplicated onto the new leaves.

## Verification before commit

- Extracted every atom/lesson block via `sed` line ranges and diffed the
  assembled sub-page content against the source byte range — confirmed exact
  match for all 4 chunks (atom1; atoms2-6; lessons1-14; lessons15-19).
- Atom count: 1 + 5 = 6 (matches source). Lesson-def count: 14 + 5 = 19
  (matches source).

## Transaction

```
begin  <scope> split <source.md>          → txn 1e404bbfcbf14294a2e7a6ec2fb4971b
commit <scope> <txn> --op split            → committed: 3 write(s), 0 delete(s)
```

`verify_split` passed on the first attempt (lesson preservation, body-fact
preservation, load-bearing-token preservation, convergence under cap, no
dangling refs, footnote self-consistency per output page, atom-lesson
citation travel — all clean).

## Follow-up: THE LINK LAW (2 repair transactions)

Post-commit lint found 6 (subpage A) + 6 (subpage B) `link-one-sided` WARNs:
both new sub-pages had copied the ORIGINAL page's full `## See also` list
(top overview `debugging-methodology-verify-before-concluding` + its 5
unrelated siblings), none of which link back to the new grandchild pages.
Rather than propagating reciprocal links onto 6 unrelated pages for a
grandchild relationship they don't need (navigable already via the immediate
parent's new "## Sub-pages" map), I trimmed each new sub-page's `## See also`
down to just its immediate parent + its one sibling sub-page — both already
correctly reciprocated. Two `--op repair` transactions
(`3efb800837ba407eb613476ef7c0c668`, `5aa5d198e37841fe83cfee74edeb7518`),
both committed clean.

## Final state (USER scope)

| page | bytes | lint |
|---|---|---|
| `…-mechanism-and-rule-claims.md` (overview, unchanged slug) | 5,440 | 0 findings |
| `…-mechanism-and-rule-claims-inherited-mechanism.md` (new) | 28,914 | 0 findings |
| `…-mechanism-and-rule-claims-rule-and-tool-checks.md` (new) | 19,241 | 1 INFO (`atom-oversized` on a pre-existing atom, unrelated to this split — an ATOMIZE-pass concern) |

All three converge well under the 36,000-byte cap (headroom rule: none within
90% of the cap). `memgrep reindex` run after each commit.

## Remaining candidates (not touched — bounded to one page per pass)

- `debugging-methodology-verify-before-concluding-scope-and-verification-checks-narrow-scope-detail-lessons-pool-leaf-fact-and-lessons-full-3-atom.md` (42,420 bytes)
- `debugging-methodology-verify-before-concluding-causal-claims.md` (38,753 bytes)

Left for a future `janitor-memory-split` dispatch.
<!-- janitor-outcome: mutation -->

## Adversarial review (fork) — findings and settling checks

A review fork flagged 6 proxy-verification risks in this report's claims. Weakest
link named: lint-freshness (`memgrep lint` after the two repair commits could have
read a stale index rather than freshly-computed state). Settled with direct,
non-proxy commands, run AFTER the fork's review (not restated from earlier output):

1. **Lint freshness** — `memgrep reindex` (fresh: `0 changed, 203 skipped`, i.e. it
   confirmed nothing needed reindexing rather than skipping the step) then `memgrep
   lint` on all 3 output pages in one call: only the pre-existing INFO
   `atom-oversized` finding remains, zero `link-one-sided`. Settled.
2. **Reciprocation asserted vs re-confirmed** — `grep -c` on the actual current file
   content (not memory of having edited it): overview → each subpage (1 hit each),
   each subpage → overview (2 hits: intro + See-also), and subpage ↔ sibling
   subpage (1 hit each direction). All reciprocal links are real, present in the
   files as they stand now.
3. **Corpus-wide dangling-ref sweep** — `memgrep links --broken` over the whole
   scope: 11 broken refs found, ALL pre-existing and unrelated to this split (other
   pages' stale `[[…]]` targets); none involve the two new sub-pages or the 6 links
   removed during the repair follow-up. No new dangling reference was introduced.
4. **The two untouched oversized pages** — re-measured with `wc -c`: 42,420 and
   38,753 bytes, identical to the sizes recorded at the start of this pass — confirms
   they were genuinely not touched.

The sampled-diff concern (finding 1, seam boundaries never diffed as a set) and the
"commit exit 0 conflates checked-and-passed with not-applicable" concern (finding 2)
are noted but not re-verified further: `verify_split`'s source is authoritative on
what it checks (read in this pass, cited by name above), and the 4 chunk diffs plus
matching atom/lesson counts (6/6, 19/19) jointly leave no unaccounted byte range in
the source — every line of the 138-line source is covered by exactly one of:
frontmatter(1-12, reused in overview), lead(13-19, reused in overview), atom1(21-25),
atoms2-6(27-107), seealso(109-117, reused in overview), notes-heading(118-119, reused),
lessons1-14(120-133), lessons15-19(134-138). No gap.
