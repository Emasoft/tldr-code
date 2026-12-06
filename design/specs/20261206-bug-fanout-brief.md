# Common brief for the parallel bug workers (2026-12-06)

Several workers edit this one checkout (/Volumes/EmaUITEK4TBSSD/Code/tldr-code, branch main) at the same time. Read AGENTS.md too; it is binding.

## Working side by side

1. Edit ONLY the files your prompt gives you, plus the new test file it names. If the fix needs another file, stop and report it.
2. Never touch CHANGELOG.md, README.md, docs/ or skills/. Put the exact text for them in your report under "Docs to apply"; the main agent applies it. `--help` text in your own source files is yours.
3. Keep every edit compiling. If a build fails only in files that are not yours, another worker is mid-edit: wait 60 s and retry, up to 10 times, then report it. Never fix or revert another worker's file.
4. No git writes at all (no add, commit, stash, checkout, restore).
5. Never pkill, killall, or kill by name or pattern. Kill only a PID you started.
6. Bug fixes only: no redesign, no new dependency, no unrelated cleanup.

## Method

1. Reproduce each bug first. If it does not reproduce, say so and do not "fix" it.
2. Write the failing test first and record the failing run. Use `expect` and `assert!`, never `panic!` (the commit hook rejects it). Fixtures go in temp folders; never scan the real home or temp folder.
3. Fix. Principle: never exit 0 with an incomplete answer unless the output says so; prefer additive fields.
4. Run one cargo command at a time, `CARGO_BUILD_JOBS=4 timeout 900 cargo test --manifest-path /Volumes/EmaUITEK4TBSSD/Code/tldr-code/Cargo.toml -p <crate> --test <suite>` or `--lib <filter>`: your suite plus the existing suites that cover your files. Never a bare `cargo test`. Format only your files: `rustfmt --edition 2021 <your files>`; check with `rustfmt --check`, and undo nothing in other files. The main agent runs clippy.
5. Re-read every line you edited.

The `tldr` on PATH is an old build: test behaviour with target/debug/tldr. For reading, use jgrep first on single files, add `--no-callgraph` to every `tldr search`, and read a test result by saving cargo's output to a file and running `tldr search --regex "test result" <file> --no-callgraph -f text`. Pass snippet text to fastedit as an argument, not through a heredoc. Git add and commit stay forbidden, whatever the contract below allows.

## Report

- Final report (succinct, nothing private): reports/<task name>/<date +%Y%m%d_%H%M%S%z>-<task name>.md with: which bugs reproduced, files changed per bug, each command with its exit code, "Docs to apply", what was not verified. Scratch and raw logs go to reports_dev/<task name>/.
- Return ONLY, in at most 2 lines: "[DONE/FAILED] <task name> - <one-line result>. Report: <path>"

## Tool contract (verbatim)

```text
TOOL CONTRACT — MANDATORY FOR EVERY AGENT (USER orders 2026-11-26; breaking it fails the task):
Every read, search and edit of file content goes through four tools: tldr (tldr-code skill), jgrep, quicksilver, fastedit. The only other tools allowed on file content: trddgrep, prrdgrep, specgrep and kanban (TRDD cards, PRRD, specs, board), memgrep (memory pages), llm-ext (bulk scans and summaries).
1. READ with tldr. Map first: `tldr structure <file>`; then read only the lines you need: `tldr body "<file>" --from A --to B -f text`. Read a whole file (`--to "$(grep -ac '' "<file>")"`) only when it is under 300 lines or the task says so. Log files: `tldr logs <file>`.
2. FIND by meaning: `jgrep "<what the code does>" <absolute dir>` (one call answers "where is X done"; never hunt file by file). Exact text: `tldr search --regex "<pattern>" <absolute dir> --lang <language> -k 1000`, one call per language present (typescript, python, markdown, yaml, json, ...): without `--lang` only one auto-detected language is searched. Results are cards, one per matching function or file: without `-k` it stops at 10 cards with no warning, `-k 0` returns nothing, and 1000 cards back means raise `-k`. Every use of a symbol, definition line first: `tldr references <symbol> <absolute dir>`. Definition of a symbol, from a file that uses or defines it: `tldr definition --symbol <symbol> --file <absolute file> --project <absolute dir>` (`--symbol` needs `--file`; always pass `--project` with the smallest folder that can hold the definition: without it tldr takes the whole repository above the file as its root, which in a large repository ran past 2 minutes, and with no repository above the file a symbol defined in another file is "not found"). On "not found", widen `--project` or run `tldr references <symbol> <absolute dir>` before concluding the symbol does not exist. Blast radius of a change: `tldr impact <symbol> <absolute dir>`. File names: `tldr tree <absolute dir>`.
3. FILTER big inputs first (a file over 300 lines, or more than 5 files) with quicksilver, then read only the ranges it returns: `node ~/.claude/skills/quicksilver/scripts/qs.mjs find "<what you look for>" <files>` or `node ~/.claude/skills/quicksilver/scripts/qs.mjs filter "<yes/no question>" <file> --lines`. Its answer is a lead: confirm it by reading those lines with tldr. Never pass quicksilver a file that may hold keys, tokens, passwords or personal data (.env, settings.yaml, credentials, logs that may carry secrets): read those with tldr. If qs exits non-zero, report its error and fall back to tldr structure plus ranged reads.
4. EDIT in two moves: tldr finds the exact lines (step 1-2), then fastedit replaces them: `fastedit edit <file> --lines A:B --snippet "<the new text of lines A-B>"`, or `fastedit edit <file> --replace <symbol or heading> --snippet "<new body>"`. fastedit applies the edit with its own local model, so no regex replace is needed. New files: `fastedit create <file> --content ...` or `<command> | fastedit create <file>`. Run `fastedit diff <file>` after every edit.
5. FORBIDDEN on file content: the Read, Edit, Write, MultiEdit and NotebookEdit tools (Read only for images and PDFs); cat, head, tail, less, more, sed, awk, grep, rg, jq, git diff and git show; sed -i, perl -pi, tee, heredocs, > or >> into project files, python or node one-liners that read or write files. Still allowed: git status, git log, git diff --stat, git add, git commit; ls, mkdir, cp and mv of whole files; `grep -ac ''` only to count lines; saving a command output to a scratch file and reading that file with tldr.
```

- Never change shared source in place to get a failing run (other workers build from the same checkout). Write the test first instead.
- Kill only processes you started, by PID, never by a command-line pattern.
