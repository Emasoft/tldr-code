---
trdd-id: AFBD76TV
title: Search ANSI terminal text and its control codes separately
column: dev
status: tasked
created: 2026-12-10T20:17:48+0100
updated: 2026-12-13T03:45:55+0100
current-owner: main-agent@tldr-code
created-by: main-agent@tldr-code
task-type: feature
min-approval-requirement: none
assignee: main-agent@tldr-code
mandate: true
mandated-by: none
approved: true
approval-judge: main-agent@tldr-code
approval-datetime: 2026-12-10T20:17:48+0100
implementation-commits: [0ef4d285, f59bd269, 36a079f6, 8b98f3c8, 11f37147, fc23fe9b, bc51607f, 3c325c08, a1705bae, df62a648, 94c23b94, 4752b380]
---

# Search ANSI terminal text and its control codes separately

Owner, 2026-12-10, verbatim: 'you forgot to add support for ansi text files. for example a scrollback buffer of a terminal contains the full set of ansi escape codes, with control characters that are invisible. the search for a text or a word may need to get the word even if every character of the word is colored or blinking or bold or have a mouse click control, an embedded link, etc. ansi is complex and full of strange control codes. so tldr must be able to distinguish between control codes and the text content, so it can search one or the other.'

Measured 2026-12-10 (build of 56115958): a file with ANSI codes is searched, but a word with a different code before each letter (NEEDLE) is not found. A link text between OSC 8 sequences and the link URL are found because they are contiguous bytes.

Design (proposed): one native parser ast/ansi following the ECMA-48 / xterm grammar that splits a stream into visible text and control sequences (C0 and C1 controls, ESC two-byte, nF, CSI with parameters and private markers including mouse modes and SGR, OSC including 8 hyperlinks and titles, DCS, SOS, PM, APC, string terminators BEL and ST, 8-bit forms, truncated sequences), keeping for each visible byte its offset and line in the original file. Applies to any textual file that contains ESC or C1 codes, not only .ans.
Search modes: default matches the visible text and reports original line numbers; a flag selects the control codes (decoded, e.g. SGR 31, OSC 8 URL); a flag selects raw bytes. Overwrites by carriage return, backspace and cursor movement need a stated rule (first version: apply CR and BS on one line; no screen emulation).
Also: such files must never be classed as binary; structure and body show visible text.

## Acceptance checklist
- [x] A word with a control sequence between every letter is found by a default search, with the right line number
- [x] OSC 8 link text and link URL are each findable, text in the default mode and URL in the control-code mode
- [x] The control-code mode finds a sequence and does not match visible text
- [x] A raw mode still matches bytes as today
- [x] A scrollback with many sequences is not classed as binary
- [x] Truncated or malformed sequences never panic or swallow the rest of the file

## Approval log

- 2026-12-10T20:17:48+0100 — MANDATE issued by main-agent@tldr-code (min-approval-requirement: none). Pre-approved: issuer authority >= required approver. No approval request was sent.

## Measurements

- 2026-12-10: uncommitted-era build of 56115958 finds text in a .ans file with BEL, BS, SO/SI, CSI and 8-bit bytes; a .ans file containing one NUL byte is skipped as binary, so NUL in scrollback must be handled. The installed ~/.cargo/bin/tldr (Sep 24) searches 0 files for .ans.
- Precision: the NUL skip applies to a NUL in the first 64 KiB sample; the probe file was a few lines.
- Open before wiring: raw bytes 0x80-0x9F are read as C1 controls, so Windows-1252 text would be misread and bytes such as 0x9D can swallow the following text. A UTF-8 gate would also disable raw 8-bit controls. Proposed rule: honor raw C1 only in files that also contain an ESC byte, otherwise treat them as text; add a Windows-1252 test.
- Decision, replaces the ESC-byte rule above (it would still misread a coloured Windows-1252 capture): raw bytes 0x80-0x9F are plain text by default; 8-bit controls are parsed only with an explicit option. UTF-8 encoded C1 and ESC sequences are always parsed. The parser needs that switch, and a test mixing ESC colour codes with bytes 0x9B, 0x9E and 0x9F, before wiring.
Parser in the build at 36a079f6 (14 tests, clippy and fmt pass; ubs 0 critical, warnings waived on a sample). Decision: no C1 variant of has_ansi; search wiring must call parse_c1 directly when the 8-bit option is set and never gate it on has_ansi.
Open before search wiring (traced by review, not run): CSI erase and cursor moves do not change visible text, so 'Downloading 100%' CR ESC[K 'Done' reads 'Doneloading 100%' and a ESC[1C b reads 'ab'; handle CSI K, C and G with tests. Memory: about 25 bytes per input byte (units plus offset_map), so wiring must parse in line chunks or cap the file size.
CSI K, C and G handled (8b98f3c8, 11f37147; 27 tests). Still open before or with search wiring: cursor back (D), position (H) and screen erase (J) leave redrawn text wrong; ESC[1K and ESC[2K cost line length each (quadratic on crafted input); once the padding budget is spent, columns are joined with no space; memory limit as above.
2026-12-11 fc23fe9b: regex search matches visible text (text, log, extensionless, up to 8 MiB, ESC byte present). search_ansi_v1 5 passed. Open: control-code search mode; raw mode; ranked search still raw; previews of code-parsed shebang or .ans files stay raw; NUL-containing files unchanged; 8-bit option not wired.
2026-12-11 debug CLI on a real colored capture (script + git log color): search --regex finds text across codes at lines 2 and 3. No-final-newline, escape-only-line and CRLF cases pass. Next: apply visible text to ranked search at the shared read point (advisor), then one visible/controls/raw selector. Owed: warning when an ESC file is matched raw; memory about 25 bytes per input byte before any install.
2026-12-11 ranked and hybrid search use visible text (search_ansi_v1 11 passed, search_all_text_v1 14 passed per log). Open: control-code and raw selector; raw ESC in structure preview of a named extensionless file with --lang; -f text shows the file's first line, not the matched line, for a file-level card; MCP and old daemon memo paths not run.
2026-12-11 verified with the debug CLI: an ANSI capture holding one NUL byte gives 0 files (treated as binary); an 8480091-byte capture gives 0 results with no warning (over the 8 MiB limit, matched raw); -f text ranked card shows the first line of the preview window, not the matched line (enriched.rs:958). Both silent misses are open and must be fixed before this card closes. Memory of the parse in default ranked search is not measured.
2026-12-11 correction: a NUL capture named directly is also skipped, with a 'Skipped ... binary file' notice; a folder search showed no notice. The -f text first-line limit was seen only for a log's file-level card, not for code cards. An old running daemon can still return a memoized raw report.
2026-12-11 a1705bae: --ansi visible|codes|raw (codes and raw need --regex). Run with the debug CLI: link URL found in codes and raw, not visible; visible text not found in codes; oversize codes search prints a Skipped line. Open: NUL capture skipped; visible mode over 8 MiB matches raw with no warning; the oversize skip has no test.
2026-12-11 df62a648 adds the oversize codes-skip test. Owed after the current worker finishes: fix the 'one entry per line' comment in enriched.rs (codes mode keeps one per control); test escaping of file name, callers and warnings; run cargo fmt --check, clippy, search_ansi_v1 and search_all_text_v1.
2026-12-11 decision (main agent): a file with a scrollback name (text, log, extensionless, ans and the like) and ESC [ may hold up to 8 NUL bytes, or under 1 percent of the first 8 KiB read, and is still searched as text; one NUL in a very short capture is already over 1 percent. Check at hand-back: oversize note not counted in files_skipped (daemon, MCP); note missing in ranked search with a cached prebuilt index (CLI regex, ranked and hybrid searches all printed it, run 2026-12-11); a read-failed file must not get the note; new tests pass; fmt, clippy, three suites rerun after the last edit; report corrected.
2026-12-11 gaps listed in the worker report as of 05:39: daemon and MCP changes compiled only, never run; a NUL capture whose first ESC [ comes after 64 KiB is still skipped; a NUL capture can still fail the control-byte or UTF-8 binary rules; ranked search on a cached prebuilt index prints no oversize warning. Before committing: wait for the hand-back, rebuild, rerun the CLI probes (the earlier ones ran the 05:24 build and text.rs changed at 05:35), then run the daemon and MCP paths or report them as unrun.
2026-12-11 94c23b94 committed. Run on the rebuilt binaries: NUL capture found; regex, ranked and hybrid warn on an oversize capture; MCP tldr_search returns that warning with files_skipped 0. Confirmed: a NUL capture whose first ESC [ is past 64 KiB is still skipped, and a folder search says nothing. Decision (main agent): accept that limit for now, it stays open. Open: daemon handler never run; oversize note uses on-disk size while the parse uses decoded length, so a UTF-16 or lossily decoded file near 8 MiB can be warned wrongly or not warned; cached prebuilt index gives no note.
2026-12-11 the 'one entry per line' comment in enriched.rs is fixed in 4752b380; only its opening sentence was still loose.

## Acceptance verified 2026-12-12

All six acceptance boxes ticked on a run of tldr-core search_ansi_v1 (21 passed, log reports_dev/starve/test-ansi.log) and tldr-core lib ansi tests (37 passed, 2 ignored): split word at the original line in text, ranked and hybrid search; OSC 8 link text found in visible mode and the URL in codes mode only (ansi_modes_split_visible_text_from_control_sequences, body read); codes mode never matches visible text; raw mode matches raw lines; NUL captures are searched, a real binary log is still skipped; truncated CSI at line end does not swallow the next line. The card stays in dev: still open are daemon handler never run, a NUL capture whose first ESC [ is past 64 KiB, cursor D/H/J handling, quadratic ESC[1K/2K on crafted input, memory about 25 bytes per input byte.

## Erase budget 2026-12-12

Quadratic ESC[1K/2K fixed: erase_left budget (2 x input units + 1024) in crates/tldr-core/src/ast/ansi.rs. Measured before: crafted line of a followed by ESC[1K, 100 KB 0.09 CPU-s, 400 KB 1.3 CPU-s, 1.6 MB over 200 s wall (release c410858a). New test repeated_line_erases_stay_within_the_erase_budget fails with an unlimited budget (412 s) and passes with it; ansi lib tests 39 passed, search_ansi_v1 21 passed. Not rerun on the release binary or at 1.6 MB with the fix. Trade: once the budget is spent further erases are skipped, erased text stays visible.

## Cursor back 2026-12-12

ESC[nD (cursor back) handled in apply_csi: abc ESC[2D X reads aXc, stops at column 0, huge counts saturate; 2 new tests, ansi lib 41 passed (2 ignored), search_ansi_v1 21 passed. Cursor position H and screen erase J stay unhandled by design (no screen model); the card's first-version rule was one line, CR and BS only.

## Main agent decision 2026-12-13

The condition 'memory about 25 bytes per input byte before any install' is overridden for v0.4.1-fork.2. The 25 bytes per byte figure comes from reading the code and has not been measured; with the 8 MiB limit it gives about 200 MB at worst for one file. Related and unresolved (card 55TNC6W0): a debug-build ranked search of the whole repo, 3.2 GB of reports_dev included, hit a 900 s timeout, cause not isolated.
