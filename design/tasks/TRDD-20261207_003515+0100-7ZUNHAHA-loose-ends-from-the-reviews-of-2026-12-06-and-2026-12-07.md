---
trdd-id: 7ZUNHAHA
title: Loose ends from the reviews of 2026-12-06 and 2026-12-07
column: todo
status: tasked
created: 2026-12-07T00:35:15+0100
updated: 2026-12-10T14:38:02+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-07T00:35:15+0100
implementation-commits: [13a06a5b, 884ddb30, d99b9709, 7982984a]
---

# Loose ends from the reviews of 2026-12-06 and 2026-12-07

Small items that reviews found and nobody has done. Each box is one item.

## Approval log

- 2026-12-07T00:35:15+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.
- 2026-12-07T18:50:45+0100 — column → dev by main-agent@tldr-code.
- 2026-12-07T20:18:11+0100 — column → todo by main-agent@tldr-code.

## Acceptance

- [ ] The first Unreleased block of CHANGELOG.md, which already shipped, has its version heading
- [x] The daemon and MCP suites run on the tree that holds commit 18e9911f
- [ ] The middle_man and inappropriate_intimacy passes of smells --deep have a test for -l
- [x] The CHANGELOG claim that -f compact prints one line in every analysis command is narrowed to the commands that were run
- [ ] The tldr_secrets sentence in docs/MCP.md and its copy matches the skip fields, and SKILL.md shows --lang for vuln and secure
- [ ] The tie-breaks of 4673d923 have a test
- [ ] The six suites of a47cb0e7, make lint and cargo fmt --all --check pass on a tree without other uncommitted edits
- [x] tldr dead --call-graph FILE works or says that it needs a folder (now: Path not found, exit 2, for a file that exists)
- [ ] The receiver type search of the generic resolver is probed on a line such as return x
- [ ] The receiver type search respects scopes, or the limit is documented
- [ ] A Go call through an interface reaches every implementor, or the limit is documented
- [ ] The identifier count of quality/dead_code.rs build_refcounts skips files outside the folder, or the limit is documented
- [x] tldr diff prints with println, which panics when the reader closes the pipe (moved to TRDD-BZCC3PSD, which covers every command)
- [x] Go specs names len or reflect.DeepEqual as the function under test when the if condition calls it on a stored result
- [x] definition --project on a folder named build, dist or target walks it (the skip list also drops the root itself; from reading the code)
- [ ] chop in a Kotlin function accepts the line of a compound assignment inside an if (now: no PDG node is anchored there; by a reviewer's report)
- [ ] dead (folder or file, with --call-graph) counts a call made at the top level of a sibling module; now used() called only from main.py top level is listed as possibly dead (seen on the fixed binary in folder and file mode; pre-existing status inferred from the unchanged folder path, not run on the old binary)
- [x] The CHANGELOG entry of embed-concurrent-cache-v1 names its 23-of-60 count as the worker's repro, not rerun by the main agent
- [x] Go specs: a call inside a non-call helper argument is taken before its identifiers are traced (math.Abs(Compute(x)-1) after x := Setup() names Setup, should name Compute); a builtin type conversion is descended through (Contains(string(out), x) names string, should name Parse); both len calls of len(tt.want) != len(got) are searched (names len, should name Parse); tt.want counts as the expected side. Seen on the fixed binary, /tmp/7zg2.

## Notes

- The single-file read of the use server tag in commands/dead.rs (ebdae8b2) has no test, because dead --call-graph FILE always exits 2.
- Seen by the worker of 2U7D9PNS, not checked: patterns analyses no file of a TypeScript tree under src/build/; clones finds nothing for two near-identical functions in one file; loc and patterns call a .h file C where extract says C++; Kotlin specs miss an assertion over a chained call; vuln found nothing in a Kotlin Runtime.exec and a C# fixture.
- Correction to the commit message of 41747af9 (TRDD-EU2KD3SR), which cannot be amended: reporting every val/let pair as one update does not reveal an interface that drifted from its implementation, since a matching pair is also an update. The rule is a deliberate choice: a signature and a body always differ as text, so the pair is reported as an update. Its cost is that an .ml that exactly implements its .mli is never identical; it reveals nothing about drift either way.
- tldr diff -g expression on two .mli files (one val removed) gives one delete row named val (the keyword, not the removed name close) with zero width (column 0 to 0), seen after 41747af9.
- tldr extract on a C# record (public record Point(int X, int Y) { public int Sum() ... }) lists no class: classes is empty and Sum is in functions with is_method true.
- BZCC3PSD (49378da1), checked in the code after it was archived: cache clear stops the daemon and clears files before print_output; daemon stop cleans up before each print, and --all prints its summary after the loop; fix apply writes its files before it prints. The commit message of d49967f4 says this went on the archived card; archived cards are immutable, so it is here.
- 2026-12-07: Go specs rule decided by the main agent (go-specs-stored-result-v1): a helper condition call (Go builtin len/cap/min/max or a stdlib package call) is skipped; then the if initializer, then the helper's own arguments first to last with want*/expect* last; a non-helper call argument is taken, a helper argument is searched recursively, any other argument is traced to the call that produced its variable (enclosing blocks too, nearest binding wins); the helper is named only when nothing resolves.
- 2026-12-07: the d99b9709 commit message says HEAD named the helper in the three open Go shapes; that is inferred from code, not run: HEAD took first_callable_inside(cond), which checks the node itself before its children (specs.rs:2521-2532), so it returns the outermost call (strings.Contains, math.Abs, len).
- 2026-12-07: three-shape follow-up: the old code failed 3 of the 4 new tests (arithmetic with a call, string conversion, two len calls). The []byte(out) test passed on the old code too: tree-sitter-go does not give []byte(out) as a call, so the []byte and []rune entries of is_go_builtin_type_name never match (dead, kept). Known limit of the expected-side rule decided by the main agent: a final selector segment starting with want or expect makes the argument expected-side even on the actual result, so reflect.DeepEqual(got.expectedLen, other) after other := Other() would rank other first (not tested).
- 2026-12-07: verified the []byte claim of 7982984a: in tree-sitter-go 0.23.4 grammar.js:758 a conversion whose type is not an identifier ([]byte, []rune) can only parse as type_conversion_expression, which looks_like_call (specs.rs:2732) does not accept; string(out) parses as call_expression. Probe /tmp/7zb: bytes.Equal([]byte(Name()), want) gives no spec on the old code (falls back to the helper) and Name on the fixed code. The []byte/[]rune entries of is_go_builtin_type_name are dead; the two code comments that claim them need fixing.
- 2026-12-07: correction to the previous note: 'falls back to the helper' for the old binary on bytes.Equal([]byte(Name()), want) is inferred, not traced; the discriminating evidence for []byte not being a call is that go_byte_slice_conversion_is_a_wrapper_not_the_function_under_test passed on d99b9709 and the call_expression rule (grammar.js:680-690) takes only an _expression as callee. Moved back to todo: no worker is on the remaining boxes now.

## Status 2026-12-08

Doc items landed per worker report (reports/H5A8IN11/20261208_205728+0100-doc-items.md, local): tldr_secrets row in docs/MCP.md and its skill copy, --lang for secure and vuln in the SKILL.md catalog (not the examples at 110-111). Wording from source reading, not a run, unverified against a current binary. Still open: the other boxes (CHANGELOG heading, compact claim, 4673d923 tie-break test, smells -l tests, Go and Kotlin items, two dead comments, six suites + lint + fmt).
2026-12-10, box 2 evidence: reports/7zu-daemon-mcp/20261210_085827+0100-suites.md (tldr-mcp, tldr-daemon and the tldr-cli integration files named *daemon* or *mcp*: 285 passed, 0 failed, 8 ignored), plus cargo test -p tldr-cli --lib daemon: 335 passed, 0 failed (1253 filtered out). HEAD holds 18e9911f. Not run: l2_daemon_cache_bench_test (test = false), and daemon-touching suites without daemon or mcp in the file name. Host load was high.

## Status 2026-12-10

compact_single_line_v1 (runs daemon status and daemon list) also passes: 3 passed, 0 failed. 18e9911f touches only callgraph/builder_v2.rs, type_resolver.rs and CHANGELOG.md, so it changes no daemon or MCP test file. Other test files that may start the daemon were not searched for.
Box 3 (-l tests for middle_man and inappropriate_intimacy) NOT ticked, probe on target/debug/tldr: smells <dir> --deep -l python|javascript --smell-type middle-man and inappropriate-intimacy each report 0 findings on small fixtures made to trigger them (a class with 4 delegating methods; two classes calling each other 6 times each way through a local instance). So no positive control exists and a test asserting only 'empty under the other language' would prove nothing. Cause not isolated: the unit tests in quality/smells.rs build FileIR by hand; whether the call graph built by the CLI sets the call_type and receiver_type these two detectors need was not read. Possible bug: neither smell may ever fire from the CLI.
CORRECTION of the box 3 probe above: middle_man DOES fire from the CLI. My fixtures could never trigger it: the JS class was named Proxy (excluded by name, smells.rs EXCLUDED_PATTERNS) and both delegated through self.t / this.t, which the detector treats as self. With class OrderForwarder whose 4 methods each call t.x() on a parameter, smells --deep -l python --smell-type middle-man reports 1 finding; the same shape in JavaScript reports 0 (cause not read). So a -l test for middle_man can use the Python fixture as positive control and -l javascript as the exclusion. inappropriate_intimacy is still unproven either way: its detector was not read against the fixture.

## middle_man test

2026-12-10: -l test for middle_man added (smells_deep 10 passed, by the worker report). Not shown: that the -l javascript half fails when the filter is removed. inappropriate_intimacy still has no triggering fixture, so the box stays open.
2026-12-10 control run: the same fixture without -l reports middle_man on fwd.py, with -l javascript reports nothing, so the negative half would fail if -l were ignored.

## Extensionless scripts and the structure cache

2026-12-10: not tested, a folder search with a structure cache (daemon) over extensionless shebang scripts (fix 3cfa1147). The name-boost pass in search/enriched.rs reads cache.by_file and gets no entries for such a file.
2026-12-10: after the card-kind fix 71667b51, enriched_cache_test (4), hybrid_search_test (8), search_root_v1 (2) and search_named_file_daemon_v1 (2) pass.
2026-12-10: also pass after 71667b51: search_bin_dir_v1 (4), search_dangling_symlink_v1 (11), search_tests (34, 1 ignored), scoped_walk_record_v1 (16). None of the suites run today adds the extensionless-script cache case: that path is still untested.
2026-12-10 correction: the daemon never passes a structure cache. Per the header of tldr-core/tests/search_named_file_structure_cache_v1.rs only library callers and an example reach that path, so the earlier daemon wording is wrong. That suite covers a NAMED extensionless script; a FOLDER search with a cache over such scripts is the untested case. All other non-bench search suites pass after 71667b51: search_all_langs_v1 12, search_top_k_notice_v1 16, search_match_lines_v1 8, search_exact_token_v1 3, search_callgraph_scope_v1 14, cli_search_context_tests 43, search_named_file_mcp_v1 5, search_named_file_structure_cache_v1 2, search_handler_named_file_test 3.
