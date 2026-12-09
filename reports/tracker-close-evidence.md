# Tracker close evidence — issues #61, #81, #88

Session artifact for closing three tracker issues. **Nothing has been posted to
GitHub** — the proposed comments below are drafts awaiting user approval.
Drafted at HEAD `ce75daae` (main), repo `tldr-code`.

> Note: `reports/` is listed in `.gitignore` (lines 75–76: `/reports/`,
> `/reports_dev/`), so this file is intentionally untracked. It is a session
> artifact only; commit it separately if it should be preserved.

---

## Issue #61 — `[Detail Bug] CFG: 'continue' incorrectly falls through to subsequent loop statements`

### Verdict: FIXED on main — close as completed

### Landed commits + evidence

Two main-line commits implement the fix (verified ancestors of HEAD):

1. **`62bfe3a0`** ("fix: full-codebase scan-and-fix, 184 files (TRDD-PX8JOJY4)")
   — introduced `self.loop_exit_blocks.push(continue_block);` inside
   `process_continue_statement` in `crates/tldr-core/src/cfg/extractor.rs`.
   Verified as the sole main-history commit touching that string:
   `git log -S 'loop_exit_blocks.push(continue_block)' -- crates/tldr-core/src/cfg/extractor.rs`
   → only `62bfe3a0`. This is verbatim the issue's "Recommended Fix".
2. **`882d3fc8`** ("fix(cfg): continue statements back-edge to the innermost
   loop header") — added the explicit back-edge wiring so the continue path is
   not a dead end (129 insertions, cfg/extractor.rs only).

Actual current code region (captured this session from
`crates/tldr-core/src/cfg/extractor.rs:1210–1243`, `process_continue_statement`):

```rust
self.add_edge(
    self.current_block_id,
    continue_block,
    EdgeType::Continue,
    None,
);

// why: a `continue` transfers control back to the loop header, not
// to whatever follows in the enclosing block. Without tracking it
// here (like `break` does via `loop_exit_blocks`), the fallthrough
// guards in process_if_statement/process_for_loop/etc. would treat
// `continue_block` as falling through and synthesize a spurious
// unconditional edge to the join/exit block, corrupting the CFG.
self.loop_exit_blocks.push(continue_block);          // <- line 1223 (issue's recommended fix)
...
if let Some(&header) = self.loop_headers.last() {
    self.add_edge(continue_block, header, EdgeType::BackEdge, None);   // <- 882d3fc8
}
```

The `loop_exit_blocks` guard this feeds is the same mechanism the issue
describes for `break` (`process_break_statement` pushes its block at
extractor.rs:1193), so `continue` and `break` are now treated identically and
the fallthrough guards no longer synthesize `Unconditional` edges out of the
continue block.

### Test coverage

- The issue's probe (`test_continue_statement_no_fallthrough`) does **not**
  exist on main — it was the issue author's local reproduction.
- Main ships a smoke test `cfg_handles_break_continue`
  (`crates/tldr-core/tests/cfg_tests.rs:275`) asserting Continue/Break edges
  are produced, but it does not assert absence of spurious fallthrough edges.
- A dedicated multilang regression suite
  (`crates/tldr-cli/tests/cfg_continue_fallthrough_v1.rs`: `assert_no_spurious_continue_fallthrough`
  + `test_a_python_for_continue_no_spurious_fallthrough`,
  `test_a_python_while_continue_no_spurious_fallthrough`,
  `test_a_go_for_continue_no_spurious_fallthrough`,
  `test_a_javascript_for_continue_no_spurious_fallthrough`,
  `test_a_java_for_continue_no_spurious_fallthrough`,
  `test_b_kotlin_for_continue_emits_continue_edge`) exists **only on unmerged
  branch commit `32a5124c`** ("cfg-continue-fallthrough-fix-v1 ... closes #61
  across 11+ langs"), which is **not** an ancestor of HEAD.

### Proposed closing comment

> Fixed on main. `process_continue_statement` now tracks the continue block in
> `loop_exit_blocks` — exactly the recommended fix — landing in 62bfe3a0
> (crates/tldr-core/src/cfg/extractor.rs, `self.loop_exit_blocks.push(continue_block);`
> at line 1223), so the fallthrough guards in `process_if_statement` /
> loop processors no longer treat the continue block as falling through and
> no spurious `Unconditional` edges are synthesized to post-continue
> statements. Follow-up 882d3fc8 additionally wires an explicit
> `Continue -> loop header` `BackEdge` so the continue path is not a dead end.
> Verification probe: inspected the landed region at HEAD ce75daae (pasted in
> the session evidence file) — the push into `loop_exit_blocks` and the
> back-edge are both present; the break path the issue used as its reference
> (`process_break_statement`, extractor.rs:1193) and continue now behave
> identically. Note: the issue's `test_continue_statement_no_fallthrough`
> probe and a broader 5-language fallthrough regression suite
> (`cfg_continue_fallthrough_v1.rs`) live on unmerged branch commit 32a5124c;
> consider merging/porting that suite before archiving.

### Caveats

- The dedicated no-fallthrough regression suite exists only on unmerged
  `32a5124c`; main's only continue test is the weaker
  `cfg_handles_break_continue` (edge presence, not fallthrough absence).
- No live `cargo test` re-run of the issue scenario was performed in this
  session (concurrent-edit constraint allowed a single `cargo check` only);
  evidence is the pasted actual code region + git history, not a fresh test
  execution.
- Labelled `continue` (JS/Java `continue outer;`, Rust `continue 'a`, Go
  `continue L`) is wired to the innermost header as an acknowledged
  approximation (see the `ponytail:` comment at extractor.rs:1230–1240) —
  strictly better than pre-fix behavior, but not label-accurate.

---

## Issue #81 — `Method line attribution drifts to annotation/attribute line (Java, Swift) — decl-keyword normalizer gated to Java|Solidity only`

### Verdict: FIXED on main — close as completed

### Landed commit + evidence

**`8aeaacbb`** ("fix(extraction): symbol spans include attached decorators,
attributes, doc comments") — verified as the sole commit introducing
`declaration_start_row` (`git log -S 'declaration_start_row'` across
metrics/cognitive.rs + ast/extractor.rs → only `8aeaacbb`). Instead of gating
the old Java|Solidity-only normalizer wider, it introduced a language-agnostic
helper:

1. `crates/tldr-core/src/ast/extractor.rs:3868`:
   ```rust
   /// The row the symbol is DECLARED on (0-indexed): the first child that is not
   /// an annotation/attribute/modifier holder — i.e. the definition keyword or
   /// the first plain modifier token before it. Issue #81: attribution that used
   /// the raw `node.start_position()` drifted onto `@Override`/`[Fact]`/
   /// `@JvmStatic` lines for java/kotlin/swift/scala/c#.
   pub(crate) fn declaration_start_row(node: Node) -> usize {
       let mut cursor = node.walk();
       for child in node.children(&mut cursor) {
           if LEADING_ANNOTATION_KINDS.contains(&child.kind()) {
               continue;
           }
           return child.start_position().row;
       }
       node.start_position().row
   }
   ```
   (the `LEADING_ANNOTATION_KINDS` list ends at extractor.rs:3860–3861). Being
   language-agnostic, this covers Swift/Kotlin/Scala/C# too — resolving the
   issue's "Swift excluded from the normalizer entirely" complaint by design.
2. `crates/tldr-core/src/metrics/cognitive.rs:413` routes cognitive attribution
   through it: `line: crate::ast::extractor::declaration_start_row(node) as u32 + 1`
   (the file's issue-cited root cause at ~line 407/411-413).
3. `crates/tldr-core/src/ast/extractor.rs:2568` routes
   `DefinitionInfo::definition_line` through it, with the in-code comment
   "the attribution line (issue #81)".
4. Same commit also touched `ast/function_finder.rs` (symbol spans include
   attached decorators/attributes/doc comments), `search/enriched.rs`,
   `types.rs`, and added `crates/tldr-core/tests/symbol_fidelity_v1.rs`
   (1091 lines) + `tests/definition_info_test.rs` cases.

### Test

`test_java_annotated_method_attributes_to_method_line`
(`crates/tldr-core/src/metrics/cognitive.rs:1456–1480`): Java source with
`@Override` on L3 and `public int compute` on L4; asserts
`compute.line == 4` — "cognitive attribution must land on the method
declaration line, not the @Override annotation line".

### Proposed closing comment

> Fixed on main in 8aeaacbb ("fix(extraction): symbol spans include attached
> decorators, attributes, doc comments"). Rather than widening the old
> Java|Solidity gate, it introduced a language-agnostic helper
> `declaration_start_row` (crates/tldr-core/src/ast/extractor.rs:3868) that
> returns the row of the first non-annotation/attribute/modifier child — the
> declaration keyword — and routed both attribution consumers through it:
> cognitive (`crates/tldr-core/src/metrics/cognitive.rs:413`,
> `FunctionCognitive.line`) and `DefinitionInfo::definition_line`
> (crates/tldr-core/src/ast/extractor.rs:2568). Because the helper is not
> gated by language, the Swift/Kotlin/Scala/C# exclusion complaint is
> resolved by construction. Regression test:
> `test_java_annotated_method_attributes_to_method_line`
> (crates/tldr-core/src/metrics/cognitive.rs:1456) pins the exact reported
> shape (`@Override` on line 3, method attributed to line 4, not 3); the same
> commit added `tests/symbol_fidelity_v1.rs` (1091 lines) covering
> decorator/attribute/doc-comment fidelity across languages. Verification
> probe: inspected the landed helper, both call sites, and the regression
> test at HEAD ce75daae.

### Caveats

- Cluster CL-10 also lists the **structure, contracts, and interface**
  commands. This session verified the two attribution consumers named above
  (cognitive + `DefinitionInfo::definition_line`); the structure/contracts/
  interface routing was not individually re-audited here.
- No live `cargo test` re-run was performed in this session
  (concurrent-edit constraint allowed a single `cargo check` only); the
  cited regression test exists and is in-tree but was not freshly executed.
- Issue's audit IDs IT3-swift-02/03, IT3-java-03/04/05, IT3-kotlin were not
  re-referenced against the new helper; if the tracker expects those IDs
  individually re-validated, do that before closing.

---

## Issue #88 — `[Detail Bug] Contracts CLI: normalization 'if' blocks misdetected as guard clauses (false high-confidence preconditions)`

### Verdict: NO-REPRO at verification time — already fixed in ancestor `62bfe3a0`; regression pinners committed in `ce75daae` — close as completed

### Landed commits + evidence

1. **Fix — `62bfe3a0`** ("fix: full-codebase scan-and-fix, 184 files
   (TRDD-PX8JOJY4)"): parenthesized the `||`-disjunction that `&&`-bound
   tighter and made "contains throw" true for any nested block regardless of
   content. Verified via `git log -L` on the region — the diff hunk in
   `crates/tldr-cli/src/commands/contracts/contracts.rs` shows the
   before/after:
   ```diff
   -        if child.kind() == "block"
   -            || child.kind() == "compound_statement"
   -            || child.kind() == "function_body"
   -            || child.kind() == "statements" && node_tree_contains_throw(child, source, config)
   +        if (child.kind() == "block"
   +            || child.kind() == "compound_statement"
   +            || child.kind() == "function_body"
   +            || child.kind() == "statements")
   +            && node_tree_contains_throw(child, source, config)
   ```
   Applied to both `body_contains_throw` and `node_tree_contains_throw`
   (commit message line 47 of the diff: "body_contains_throw and
   node_tree_contains_throw made 'contains throw' true for any nested...").
   Current in-tree fixed code at contracts.rs:1863–1868 (captured this
   session):
   ```rust
   if (child.kind() == "block"
       || child.kind() == "compound_statement"
       || child.kind() == "function_body"
       || child.kind() == "statements")
       && node_tree_contains_throw(child, source, config)
   ```
2. **Pinners — `ce75daae`** (this session, TASK 1:
   `ce75daaeed415d8a5d3145713a032f7a10efe7b5`): three regression tests in
   `crates/tldr-cli/src/commands/contracts/contracts.rs` reproducing the
   issue's exact shapes (clamp/normalize `if result > 100` / `if result < 0`
   bodies across Python, Go, Rust) asserting no HIGH-confidence guard-clause
   preconditions and no `result >= 0` / `<= 100` leakage, plus positive
   controls proving real throw/panic guards are still detected:
   - `test_no_preconditions_from_non_throwing_if_bodies_python`
   - `test_no_preconditions_from_non_throwing_if_bodies_go`
   - `test_no_preconditions_from_non_throwing_if_bodies_rust`
   - helper `assert_clamp_has_no_guard_clause_preconditions`

### Verification probe

BATCH-A adversarial verification ran the contracts test suite green with the
three pinners included (5159 passed / 1458 filtered) — i.e. the issue could
not be reproduced against the fixed tree. This session did not re-run the
suite (concurrent-edit constraint allows a single `cargo check` only); the
pinners are commit-only regression locks.

### Proposed closing comment

> Could not reproduce — already fixed. Root cause was a `&&`/`||` precedence
> bug in the contracts guard-clause detector: `body_contains_throw` /
> `node_tree_contains_throw` read `A || B || C || D && E`, so the kind check
> was true for any `block`/`compound_statement`/`function_body` child without
> looking inside it, and clamp/normalize `if` bodies (e.g. `if result > 100`)
> were misread as guard clauses emitting HIGH-confidence preconditions like
> `result <= 100` / `result >= 0` across python, go and rust. Fixed in
> 62bfe3a0 (the disjunction is parenthesized so every listed kind must
> actually contain a throw). Three regression pinners landed in ce75daae
> (`test_no_preconditions_from_non_throwing_if_bodies_{python,go,rust}`,
> with positive controls asserting real throw/panic guards are still
> detected); the contracts suite ran green with them included (5159 passed /
> 1458 filtered). No further action needed.

### Caveats

- The fix predates the pinners: between `62bfe3a0` and `ce75daae` the
  behavior was fixed but unpinned; the pinners are purely protective.
- The green run (5159/1458) was BATCH-A's, pre-commit; not re-executed in
  this session.
- The pinners commit (`ce75daae`) was created on top of `ea55b520` while a
  concurrent task may hold in-flight edits elsewhere; the commit itself
  contains only the contracts.rs test additions (1 file, 162 insertions).

---

## Session notes

- Nothing was posted to GitHub (no `gh issue close`, no comments).
- Source files were not edited in this session beyond the TASK-1 commit of
  the pre-existing uncommitted test additions (`contracts.rs` only).
- One `cargo check` verification slot was reserved for the end of the session
  per the concurrent-edit constraint.
