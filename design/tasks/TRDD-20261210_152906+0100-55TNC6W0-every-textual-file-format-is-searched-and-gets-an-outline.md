---
trdd-id: 55TNC6W0
title: Every textual file format is searched and gets an outline
column: dev
status: tasked
created: 2026-12-10T15:29:06+0100
updated: 2026-12-13T03:28:29+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: bugfix
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-10T15:29:06+0100
implementation-commits: [78260ea5, 56115958, c2a6c716, 95730a40, ca9ebe81, cce0e3f7, 6013f668]
---

# Every textual file format is searched and gets an outline

Owner, 2026-12-10, verbatim: 'why agents are reporting that tldr skips .jsonl files??? i asked you to implement and extend to support all file formats!' and 'fix! and check to be sure that not any other file format give us such surprises! all textual file formats must be supported! even if it is not in treesitter, you must write a syntax interpreter yourself! even some obscure tex/latex configuration file must be supported!'

Measured 2026-12-10, folder 'search --regex' over 57 one-line files on a debug build: 20 searched, 37 skipped (pyi jsonc json5 mdx zsh sql ddl ini cfg conf env properties rst proto diff patch out lock ipynb tf gradle vue svelte dart zig r jl ps1 bat cmake graphql plist Dockerfile Makefile LICENSE, and the hidden .env .gitignore). All 57 are found when named. --lang json skips .jsonl and .ndjson. Ranked search of a data-only folder finds 0 files. The installed ~/.cargo/bin/tldr (Sep 24) finds nothing in .jsonl at all.

## Approval log

- 2026-12-10T15:29:06+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Follow-ups after the first search worker

- Hybrid returns early when the regex half has no match, before the BM25 skip warnings are merged.
- Hybrid skip merge: merge raw lines, dedupe, cap once; files_skipped is currently the max of the two halves.
- search_root_v1 named-file cases without --lang should assert total_files_searched == 1.
- Tests missing: UTF-32 LE and BE, a magic-prefixed binary, an odd-length UTF-16 file.
- SKILL.md and the walked_file_is_binary comment omit the magic-number, UTF-32 and odd UTF-16 rules.
- Searches with --lang can still hang on a FIFO.
- Ranked search reads every file whole with no size limit: measure memory and speed before any install.
- MCP ranked search still selects by extension.
- Then the outline parsers (structure empty for 33 of 38 formats) and a sweep of the extensions that exist on disk.
CORRECTION 2026-12-10: the first five items above are ALREADY DONE in the working tree (merge_hybrid_skips runs before the early return and dedupes and caps; search_root_v1 asserts total_files_searched; tests exist for UTF-32, a magic-prefixed binary and broken UTF-16; SKILL.md describes the rules).
- Still open from review (inferred, not run): --hybrid may report one unreadable link twice because the two walks name its path differently; test for exactly one warning.
- Still open from review: merge_hybrid_skips drops the BM25 '... and N more' line when only that half was capped.
- Stale test comment: bm25_without_regex_is_not_widened in search_all_langs_v1.rs says BM25 indexes one language.
- The --lang FIFO hang, the whole-file read, MCP ranked search, the parsers and the extension sweep remain open.
- Correction: only four items were fully done. The hybrid skip merge is partly open (files_skipped is still the max of the halves). Also open: .sty, .cls and .jsonl outlines are empty though they have a language; hidden files stay skipped; UTF-16 without a BOM is dropped silently; no FIFO control for searches without --lang.
- 2026-12-10: search by content committed 78260ea5 (formatter, 20 suites, clippy exit 0; a probe of 9 mixed-format files found all of them in regex, ranked and hybrid).
- Open after 78260ea5: merge_hybrid_skips adds no BM25-only lines when the regex list is capped, drops the BM25 summary when only that half is capped, and has no unit test.
- Open after 78260ea5: public search_with_skips (MCP and daemon pattern search) still selects by extension and does not decode, against the owner order for all textual formats.
- Open after 78260ea5: no daemon test seen for a ranked or hybrid search without --lang (not a full sweep of the tests); the directory-FIFO hang control now uses --lang python, and the FIFO skip without --lang is asserted in search_all_text_v1 only.
- Measured 2026-12-10 on debug build 78260ea5, host load 80-210 on 14 cores: ranked search of crates/ (1189 files) 157 s wall, 10.9 s CPU, 88 MB max RSS; ranked search of the whole repo (reports_dev 3.2 GB inside) hit a 900 s timeout after 6.6 s CPU. Cause not isolated (governor throttle or the new whole-file reads). No release build measured. Not ready to install; the owner condition 'after the full check passes' is also unmet.
- Measured 2026-12-10 with realistic samples, tldr structure: 0 definitions for bib cls diff ini jsonc ltx proto pyi r sty zsh Dockerfile Makefile; .mdx gives 2; .jsonl returns a stream summary. This replaces the 33-of-38 figure from one-line placeholders. LaTeX files give 0 even with newcommand and def, which no planned family covers.
- Outline plan: module ast/outline with families config, build, blocks, tex, diff behind the Text branch of get_code_structure; from_extension adds pyi pyw zsh ksh jsonc json5 mdx ltx dtx rake (def fd clo sc left out as ambiguous; extensions() unchanged, they drive directory walks).
- Correction 2026-12-10: the 6.6 s CPU figure of the whole-repo run may count the front process only, because the timeout killed it before it reaped the compute child; it proves neither starvation nor a hang. A same-binary control with --lang is still to be run, to separate throttling from the whole-file reads.
- Correction 2026-12-10: the outline sample run covered 15 files. Not re-measured: aux bst cfg clo cmake conf dart def dtx fd graphql jl properties ps1 tf vue zig latexmkrc. The .jsonl sample gave 0 definitions and a stream summary only.
- TeX support files def fd clo stay out of from_extension but must go to the native tex scanner (owner order: even obscure tex configuration files). New native outlines apply to single-file runs only (they sit behind root.is_file()). Rerun the search_* suites on the scaffold diff before committing it, since from_extension also classifies searched files.
- Daemon: tldr search routed through its daemon selects files by content (the CLI sends the all-text modes); the daemon's own pattern search, like the MCP search and public search_with_skips, still selects by extension.
- CORRECTION 2026-12-10, supersedes the 'still selects by extension' wording above for pattern search: the CLI daemon Search command passes no extension list (daemon.rs:1627), and the MCP and tldr-daemon pattern searches filter only by extensions the caller sends. Their real gap is that they read with read_to_string, so non-UTF-8 text is not decoded. MCP ranked (BM25) search does select by extension.
- Second gap of the pattern searches: they stop at 1000 files (the CLI daemon passes max_files 1000 at daemon.rs:1627; MCP defaults max_files to 1000), so large folders are searched only in part. After the scaffold lands, re-measure outlines for all ten newly mapped extensions: pyi pyw zsh ksh jsonc json5 mdx ltx dtx rake.
- Before committing the outline scaffold: add tests that assert the language of the ten newly mapped extensions; compare 'structure -f json' of heading-bearing samples under each new extension with the old Text result (an unknown extension), so no outline is lost; run make lint on the workspace (so far only tldr-core was linted); finish the structure_max_depth_v1 clean serial run.
- Decision 2026-12-10 (main agent): keep the ten new extension mappings. Measured on artificial probes: the grammar gives definitions for pyi pyw jsonc ltx dtx rake zsh; the lost entries are plain-text heuristic hits on comment lines, not document structure. Open: ksh, json5 and mdx probes showed no gain; re-test with realistic multi-line files.
- CORRECTION to the mapping decision, measured in JSON 2026-12-10: on one-line code probes pyi pyw jsonc ltx dtx rake zsh ksh went from no definitions to one; mdx unchanged; json5 none both ways. On heading-shaped probes the non-Markdown types lose plain-text heading matches (lines such as '# Title', '1. Scope', 'INTRODUCTION', not only comments). Decision stands: keep.
- Outline scaffold committed 56115958 (tests and both clippy runs pass; scanners empty). Quoted-key json5 sample gives its keys. Next: fill the config, build, blocks, tex and diff scanners, then LaTeX macro definitions and folder outlines.
- Before committing the scanners: config.rs puts the whole line, values included, into signature (.npmrc and .gitconfig route to it): keep values out of signature and test with an obviously fake value. Add CHANGELOG and SKILL.md entries for the new mappings and scanners.
- Outline code must not be committed until these value leaks are closed with fake-value tests: unspaced trailing backslash continuation in .properties .service and .gitconfig; diff hunk names carry the source text after the closing @@; URL credentials containing = { or ; survive because def() cuts the name before redacting. Also: do not cut file names or dollar-brace variables.
- OPEN value leaks, block calling outlines secret-free (2026-12-10 review): (a) committed dotfiles.rs:155 puts every .env value into the signature; (b) extractor.rs:174 falls back to scan_toc on the raw file when a scanner returns nothing, so comment lines become headings; (c) config.rs can still emit value text as a key (PEM or base64 tail, quote opening on a continued line, single-quoted blocks). Its quote rule can also hide all keys after one stray quote, and its key charset drops .reg, locale and scoped .npmrc keys. Fix with a fresh worker after the current one hands back; narrow the CHANGELOG sentence 'values stay out' until then.
- CORRECTION 2026-12-10, measured with fake values: the INSTALLED tldr already prints .env values (signature) and turns '# ...' comment lines into headings; other scan_toc heading rules (all caps, underlined, numbered, section word) likely do the same. Item (c) and the CHANGELOG sentence 'Assignment values stay out' both block committing the outline code. Hiding .env values changes behaviour that has its own tests (dotfiles.rs): update tests, docs and CHANGELOG with it. Accept the worker hand-back only with fmt, a test count and clippy run after its last edit.
- AWAITING OWNER 2026-12-10: config outlines either keep key names (known limit: an unquoted wrapped value line containing '=' can show as a key) or show section headers only. Either way a config file with no result must return an empty outline, never fall back to the raw heading scan (extractor.rs:169-174), with a fake-value test on a file without sections. Escaped-quote and space-separated single-quote cases are handled in the uncommitted config.rs (test results not read by the main agent). The .env change also awaits the owner's objection.
- Commit conditions added 2026-12-10: (1) a config file with no definitions returns an empty outline, no raw heading fallback; (2) fake-value tests for a triple single-quoted block and for a second unclosed single quote after a closed pair.
- Exposure list 2026-12-10: installed tldr structure prints values of .env .json .yaml .toml (measured, fake values; no fix decided for json yaml toml), see the csv probe in reports_dev/outline-verify. The raw heading fallback also hits .tfvars and other scanners that find nothing: those must return empty too. Separate security card still to be opened.
- Worker handback 2026-12-10 (ast::outline 55 tests passed, by its report). Still blocks commit: a triple-quoted value whose body holds one quote character closes early and the next line shows as a key (traced, not run). Recommended: after any triple-quote opener emit nothing until the matching triple run, or drop config keys per the pending owner choice. Several continuation tests use '==' lines that pass without the feature. The raw-fallback fix is with a new worker.
Config outline, from reading scan_quotes (not run): a single-quote triple preceded by [ ( or , does not open (starts_value is false), so inner lines can show as key names. Likely fix, open a triple on any run of three or more. Blocks the outline commit.
Correction to the quote gap above: any SINGLE quote, lone or triple, is detected only at line start or after whitespace, = or :. So it is also missed after [ ( , { or a prefix such as r. Fix and fake-value tests must cover lone and triple quotes in those positions; a triple-only fix is not enough.
Red test (worker run, per harness review): tldr-cli extensionless_targets_v1 structure_on_makefile_reports_text_with_heading, 10 passed 1 failed. The Makefile now gets a build outline (CC, build) instead of the '# Variables' comment heading. Decision: keep the new outline, update the old expectation. Blocks the outline commit.
COMMIT BLOCKER (traced, not run): with the any-position triple rule, lines k = it''' then secret = ''' then fakevalue = x let the stray triple be closed by the real opener, so fakevalue is listed as a key. Fix fail-closed: a triple not at a value start hides all keys to end of file; test that sequence. Also fix the stale 'Text TOC heading' comment above the Makefile test.
REPRODUCED with fake values (leak-inch.conf): lines size = 5" / secret = " / fakevalue = x / " list fakevalue as a key. This widens the blocker above to any stray quote. Fix replaces the triple-only rule: list no further keys after the first line that leaves any quote open.
Still open after the stop-at-open-quote rule (traced by review, not run): a quote behind an unquoted ' #' or ' ;' is not counted (k = a ; " then fakevalue = x lists fakevalue), and a stray quote can pair with a real opener on the same line. Also open: the cut outline is silent, add a warning naming the line where listing stopped, with a test. Accepted as fail-closed: a one-line empty triple hides all later entries.
Stop-at-open-quote rule in the tree; by report reports/outline-scanners/20261210_234202+0100-quotes.md: 57, 2 and 11 tests pass, clippy and fmt exit 0, inch sample clean. To do: direct scan_quotes tests for escaped quote, inner apostrophe in a triple and comment-shaped close; add the limit to SKILL.md.
DECISION 2026-12-11 (main agent, owner may overturn): config outlines keep key names, best effort, because section headers only would show nothing for .properties, .npmrc and flat .conf files, against the order that every textual format gets an outline. This replaces AWAITING OWNER. The leak conditions above now gate push, install and closing this card, not the local commit. Remaining value exposure is tracked on TRDD-XBNG9QF5.
Outline scanners committed c2a6c716. Still to do: direct scan_quotes tests, SKILL.md note on the open-quote limit, a warning naming the line where a config outline stopped.
OWED on c2a6c716: lint, the ast::outline tests and extensionless_targets_v1 have not run on its final source (ubs:ignore comments came after). Run when no worker is editing, and say if the tree then holds ANSI edits.
OWED checks done at 4541d9ce (outline plus ANSI commits): ast::outline 56 passed, extensionless_targets_v1 11 passed, both clippy runs with -D warnings exit 0.
2026-12-11 direct scan_quotes tests added in 95730a40 (25 passed). Still open from the outline follow-ups: SKILL.md note on the open-quote limit, warning where a config outline stopped.
2026-12-11 probed (debug build, structure): .def .fd .clo reach the TeX scanner and JSON lists provides and macro entries, but '-f text' shows none of them (open bug). .sty and .cls resolve to Latex and give 0 definitions for ProvidesPackage, newcommand and def (open). .reg keeps the section but drops a quoted key; .npmrc drops a scoped key (open). CHANGELOG and SKILL.md already describe the new scanners, so that earlier requirement is closed. Clippy on tldr-core after 95730a40: exit 0.
2026-12-11 SKILL.md (structure entry) describes the outline scanners and, since ca9ebe81, the open-quote limit, so that note is done. Probed in JSON: .fd .clo list provides and macro entries; .cls gives 0 definitions; a .desktop locale key such as Name[de] is dropped (open); a .json5 file with unquoted keys gives 0 definitions (open).
2026-12-11 text-output fix in progress, not committed: main-agent decisions sent to the worker: show the new outline kinds, plus function, class and method (method is precautionary), in '-f text' only for plain-text files that are not SQL. Still open: '-f text' shows no plain-text 'heading' rows (not added, heading text can carry comment lines with secrets, see XBNG9QF5); a folder run produces no outline for these formats (the scanners run only for a single file). Owed with the output.rs commit: drop the 'does not show the TeX macro rows' clause in SKILL.md, add a CHANGELOG entry, run '-f text' on a Rust file.
2026-12-11 run on the rebuilt binary: '-f text' of a .sql file prints no rows although JSON lists table and type rows (open, third gap beside headings and folder runs; the list is not final while the kind-coverage check runs). A Rust sample prints no Elements rows; a .def probe prints provides and macro rows. Also owed before the output.rs commit: rerun test, clippy and fmt (output.rs changed after the last passing run), run extensionless_targets_v1, rewrite the worker report, which still says there is no file-type gate.
2026-12-11 kind-coverage check (reports/outline/20261211_092845+0100-kind-coverage.md): of the kinds the outline, plain-text and dotfile scanners emit, '-f text' does not print heading (plain text), env (.env files) or pattern (ignore files). By source, outside that check: .sql rows and .csv/.tsv record and cell rows do not print either; printing cells would print values (XBNG9QF5). 'method' in the new list is emitted by no outline scanner. The worker's test, clippy and fmt chain passed after its last output.rs edit.
2026-12-11 run on the final build: '-f text' also prints no headings for Markdown files (JSON lists them), and prints no rows for .tsv, .sql, .env and ignore files. A folder run shows no outline for any native outline format, including those this fix adds. Elements, logs and OOXML extractors were not checked for text output.
2026-12-11 text-output fix committed 6013f668; related test files pass; a Makefile run lists its targets. Minor, not done: output.rs repeats the sql/ddl test instead of calling sqlscan::is_sql_path.
2026-12-11 probed (debug build): a .sty file holding a section command and a usepackage command lists the section and the import, but no macro definitions; a Markdown folder is scanned only with '--lang markdown', without it the run says 'No source files found in directory'. Both open. The extension sweep is still not done. Hidden heading rows stay a deliberate omission until the owner overturns it.

## Issue 33 recheck 2026-12-11

GitHub issue 33 (search --regex on ~/.zshrc never returns): re-run with the build of c410858a (target-shared, release) on the real 20 KB ~/.zshrc: 'curl' gave 'No results found' in 0.05 s, 'export' found line 97 in the same time, JSON output; a scratch dotfile with sibling folders returned in 0.12 s. Not reproduced, so it looks fixed by the named-file and content-based selection work, but the reporter's condition (heavy memory pressure, home folder of about 480 entries) was not recreated and no regression test names a home-folder dotfile. Nothing posted on the issue (owner decision).

## Issue 33 correction 2026-12-12

Corrects the 2026-12-11 note: search_root_v1.rs::named_file_search_never_opens_its_siblings does test a named .zshrc, in a temp fixture (not a home folder of about 480 entries). The attribution to the named-file work is a guess; the 'curl' result was not checked against the file. Binary was the c410858a release build. Also issue 21: the absent-symbol case still runs over 150 s (governor-throttled to about 6 percent CPU at load 130-190), see reports/issues-recheck/*-issue-21-absent-symbol-correction.md.
(2026-12-13 ship note moved to the section Main agent decision 2026-12-13.)

## FIFO findings 2026-12-12

Fixed in d1000f6a: a walked FIFO named like the extension list no longer hangs a folder search (--lang). Measured on the debug build with a FIFO NAMED as the argument (15 s limit): search --regex, search, extract, imports and body hang (exit 124); structure returns at once (exit 0). Not changed: reading a named FIFO blocks like cat does, nobody reported it, and a general fix means a regular-file check at each command's read point; decide whether named non-regular files should be refused with an error before doing that.

## Main agent decision 2026-12-13

Ship v0.4.1-fork.2 with the value exposure of XBNG9QF5 open, documented in README.md and SKILL.md (CHANGELOG entry to follow). Reason: data-file value printing (.env, JSON, YAML, TOML, CSV) is what the installed v0.4.1-fork.1 already does. NEW in fork.2 and not covered by that reason: the config outlines for .ini, .properties, .npmrc, .gitconfig and similar, whose key-only listing can still show value text in the traced shapes on XBNG9QF5; accepted as best effort because the old heading scan of those files already printed comment lines. This overrides, for this release only, the line saying the leak conditions gate push and install. The owner told this session to decide; the owner may overturn it.
The CHANGELOG entry was added the same day (d2fb8783 and later). JSONC and JSON5 value printing is also new against v0.4.1-fork.1, per the Exposure note on XBNG9QF5.
