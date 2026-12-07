# Tools Commands

Miscellaneous tools for development workflow integration.

## doctor

**Alias:** `doc`

**Purpose:** Check and install diagnostic tools for each language.

**Implementation:** `crates/tldr-cli/src/commands/doctor.rs`

**How it works:**
1. Detects installed tools per language
2. Reports missing tools
3. Optionally installs via `--install`

**Example:**
```bash
tldr doctor

# Install tools
tldr doctor --install python
tldr doctor --install rust
tldr doctor --install go
```

**Supported languages and tools** (type checker, linter — from `get_tool_info()` in the implementation):
- Python: pyright, ruff
- TypeScript: tsc
- JavaScript: eslint (linter only)
- Go: go, golangci-lint
- Rust: cargo, cargo-clippy
- Java: javac, checkstyle
- C: gcc, cppcheck
- C++: g++, cppcheck
- Ruby: rubocop
- PHP: phpstan
- Kotlin: kotlinc, ktlint
- Swift: swiftc, swiftlint
- C#: dotnet (type checker only)
- Scala: scalac (type checker only)
- Elixir: elixir, mix
- Lua: luacheck

`--install` auto-installs for a subset of languages (python, go, rust, ruby, kotlin, swift, lua); other languages only report install instructions.

---

## diagnostics

**Alias:** `diag`

**Purpose:** Run type checking and linting using external tools.

**Implementation:** `crates/tldr-cli/src/commands/diagnostics.rs`

**Example:**
```bash
tldr diagnostics src/

# Specific tools
tldr diagnostics src/ --tools pyright,ruff

# Skip type checking (linters only)
tldr diagnostics src/ --no-typecheck

# Skip linting (type checkers only)
tldr diagnostics src/ --no-lint

# Minimum severity (error|warning|info|hint; default hint)
tldr diagnostics src/ -s warning

# Ignore specific error codes
tldr diagnostics src/ --ignore E501,F401

# Fail on warnings, not just errors
tldr diagnostics src/ --strict

# Baseline workflow: show only new issues / save current results as baseline
tldr diagnostics src/ --baseline .tldr/diagnostics-baseline.json
tldr diagnostics src/ --save-baseline .tldr/diagnostics-baseline.json

# Extra output: github-actions (::error:: / ::warning:: commands) or sarif (SARIF 2.1.0)
tldr diagnostics src/ --output github-actions
tldr diagnostics src/ --output sarif --max-annotations 20
```

Other flags: `--project` (analyze the entire project, not just the given path), `--max-annotations <N>` (GitHub Actions annotation cap, default 50), `--timeout <SECONDS>` (per tool, default 60).

---

## fix

**Alias:** `fx`

**Purpose:** Diagnose and auto-fix errors from compiler/runtime output.

**Subcommands:**

### fix diagnose

Parse error output and produce a structured diagnosis with optional fix. `--source <SOURCE>` is **required** (the source file to analyze for tree-sitter based analysis); the error text itself is passed via `-e/--error`, `--error-file`, or `--stdin` — it is never a positional argument. The error text must be the **full compiler line**, for example tsc's `src/main.ts(3,10): error TS2339: Property 'foo' does not exist on type 'Bar'.`: a bare `TS2339: ...` is not parsed (exit 1, `Error: Could not parse or diagnose the error. The error format may not be supported yet.`). With the full line, `diagnose` reports `error_code`, `message`, `location` (`file`, `line`, `column`) and `confidence`.

```bash
# Inline error text (-e/--error; mutually exclusive with --error-file)
tldr fix diagnose --source src/main.ts -e "src/main.ts(3,10): error TS2339: Property 'foo' does not exist on type 'Bar'."

# Error text from a file
tldr fix diagnose --source src/main.ts --error-file build.log

# Error text from stdin (when neither --error nor --error-file is given)
cat build.log | tldr fix diagnose --source src/main.ts --stdin

# Enhance analysis with an API surface JSON (a file written by `tldr surface <dir> -f json`; e.g. TS2339 property suggestions)
tldr fix diagnose --source src/main.ts -e "src/main.ts(3,10): error TS2339: Property 'foo' does not exist on type 'Bar'." --api-surface surface.json
```

### fix apply

Apply fix edits to source code and write the patched result. `--source <SOURCE>` is **required**; the error text is passed via `-e/--error`, `--error-file`, or `--stdin` (same contract as `fix diagnose` — stdin carries error text, never a fixes JSON, and the error text must be the full compiler line, see `fix diagnose`). The patched source goes to **stdout** by default; write it with `-o/--output <FILE>` or `-i/--in-place`, and preview with `-d/--diff` (unified diff instead of the full patched source; with `-o` the diff goes to the file). Where no deterministic fix exists (for example a TS2339 diagnosis with `Low` confidence) it prints the diagnosis, then `Error: No deterministic fix available for this error. Escalate to a model.` and exits 1.

```bash
# Patched source to stdout
tldr fix apply --source src/main.ts -e "src/main.ts(3,10): error TS2339: Property 'foo' does not exist on type 'Bar'."

# Error text from a file, patched in place
tldr fix apply --source src/main.ts --error-file build.log --in-place

# Preview as a unified diff
tldr fix apply --source src/main.ts --error-file build.log --diff

# Write the patched result to a different file
tldr fix apply --source src/main.ts --error-file build.log -o src/main.fixed.ts

# Enhanced analysis with an API surface JSON (e.g. TS2339 property suggestions)
tldr fix apply --source src/main.ts -e "src/main.ts(3,10): error TS2339: Property 'foo' does not exist on type 'Bar'." --api-surface surface.json
```

### fix check

Run test command, diagnose failures, apply fixes, and re-run in a loop. Requires `--file <FILE>` (the source file to fix; it has no short form, `-f` is the global `--format`) and `--test-cmd <TEST_CMD>` (the test command as a single quoted string); `--max-attempts` caps the loop (default: 5).

```bash
tldr fix check --file src/app.py --test-cmd "pytest tests/test_app.py"

# Cap the fix loop at 3 attempts
tldr fix check --file src/index.ts --test-cmd "npm test" --max-attempts 3
```

---

## bugbot

**Purpose:** Automated bug detection on code changes.

**Subcommands:**

### bugbot check

Run bugbot check on uncommitted changes (or against a base ref).

```bash
tldr bugbot check

# Staged files only
tldr bugbot check --staged

# Diff against a specific base ref (default: HEAD)
tldr bugbot check --base-ref origin/main

# Cap findings, don't fail the build, skip commodity tools
tldr bugbot check --max-findings 20 --no-fail --no-tools
```

Flags: `--base-ref <BASE_REF>` (default `HEAD`), `--staged`, `--max-findings <N>` (default 50, `0` = unlimited), `--no-fail`, `--no-tools` (disable L1 commodity tool analysis), `--tool-timeout <SECONDS>` (default 60). There is no `--uncommitted` flag.

**Ignored files:** the `.tldrignore` at the repository root applies to every changed file. When the project is a subfolder of the repository, the `.tldrignore` in that subfolder wins for the files under it, also with `!pattern`. No other `.tldrignore` is read.

**Checks performed:**
- Syntax errors introduced
- Type errors from changes
- API contract violations
- Known bug patterns

---

## diff

**Alias:** `df`

**Purpose:** AST-aware structural diff between two files.

**Implementation:** `crates/tldr-cli/src/commands/remaining/diff.rs`

**Granularity levels:**
- `token` (L1) — Token-level diff
- `expression` (L2) — Expression-level diff
- `statement` (L3) — Statement-level diff
- `function` (L4) — Function-level diff (default)
- `class` (L5) — Class-level diff
- `file` (L6) — File-level diff
- `module` (L7) — Module-level diff
- `architecture` (L8) — Architecture-level diff

**OCaml interface files (`.mli`):** at `function`, `statement` and `class` an `.mli` is compared declaration by declaration (`val`, `external`, `type`, `exception`, `module`, `module type`, `class`, `include`, `open`; names inside a module are `M.f`). Against its `.ml`, a `val` pairs with the `let` of its name and is reported as one `update`, a `let` without a `val` as a `delete`, and a `val` without a `let` as an `insert`. `token` and `expression` parse an `.mli` with the interface grammar.

**`identical`:** without `--semantic-only`, `identical` is `true` only when the two
files have equal bytes. When the chosen granularity finds no change but the bytes
differ (Markdown, JSON or YAML text, or a top-level constant, import or comment
outside any function), a fallback is reported instead: the JSON report gets
`fallback_granularity` (the text report a `Granularity used:` line) while
`granularity` keeps the value you asked for. The fallback is `"line"` (one change
per differing line range, with the old and new text and start lines) for data,
markup and text formats (Markdown, JSON, YAML, TOML, XML, HTML, CSS, LaTeX, plain text, CSV,
TSV, logs, ...) and
for any file pair where either file is over 64 KB or more than 100 lines changed, and `"token"` (the token-level
diff) for smaller code files with fewer changes. If that finds nothing (also at `-g token` and
`-g expression`), the line comparison runs when the words differ; only when just
whitespace or line endings differ is one `format` change reported, with
`fallback_granularity: "bytes"`. `--semantic-only` keeps differences in comments,
blank lines or trailing whitespace only reported as identical (indentation and
in-line spacing count as content). The directory forms (`-g class|file|module|architecture`)
compare in two steps: (1) the chosen level; (2) the remaining files by path, size and bytes
(non-source files at `class`, `file` and `module`, every file at `architecture`). When (1) finds
no change, the differences of (2) are listed (`fallback_granularity: "files"`, one entry per
added, removed or changed file). When (1) finds a change, the report lists only that level's
changes and counts the files of (2) that differ: `unlisted_changed_files` in JSON (absent when 0)
and the line `Other files differ but are not listed: N` in text. A file that cannot be read
counts as differing. `architecture` compares layers first: each top-level directory is
classified into a layer (`api`, `core`, `utility`, `middleware`, `service`, `test`, `config`,
`data`, `entry` or `other`, by its name, else by its import flow); an added or removed
directory, or a directory that moved to another layer, is reported in `arch_changes`, and the
files are listed only when there is none. `identical: false` with an empty `arch_changes`
and `fallback_granularity: "files"` therefore means a file differs inside an unchanged
layout. A file directly in the root folder belongs to no layer.

Version-control data and tool caches (`.git`, `.hg`, `.svn`, `.jj`,
`.tldr`, `__pycache__`, `.DS_Store`) are ignored. Every other folder is read
once. A link to a folder is followed only when that folder lies outside the compared one (or in
ignored data), is not above it, and has not been read yet. Any other folder link, and a broken symlink, is one entry
compared by where it points, so a link on one side and a real copy of the folder on the other
side differ. When files fall back differently, `fallback_granularity` lists each value used, for
example `line,token`.

**Example:**
```bash
tldr diff src/v1/utils.py src/v2/utils.py

# Expression-level diff
tldr diff src/v1/main.py src/v2/main.py -g expression

# Exclude formatting-only changes
tldr diff src/v1/main.py src/v2/main.py --semantic-only
```

---

## surface

**Alias:** `surf`

**Purpose:** Extract machine-readable API surface for a library/package.

**Example:**
```bash
tldr surface requests

# Lookup specific API
tldr surface requests --lookup requests.Session

# Include private APIs
tldr surface mylib --include-private

# Cap the number of APIs extracted (default: unlimited)
tldr surface requests --limit 50

# Rust crate resolution via a specific manifest
tldr surface . --manifest-path crates/mylib/Cargo.toml
```

Folder links: `surface` reads every folder once. It follows a link to a folder only when the target lies outside the walked folder, not above it, and was not read yet, so a link to the folder itself or to a parent no longer repeats the API. A link to a folder inside the walked one is not entered again, and files reached through a followed link are named through the link path.

---

## deps

**Alias:** `dep`

**Purpose:** Analyze module dependencies.

**Example:**
```bash
tldr deps src/

# Include external deps
tldr deps src/ --include-external

# Show cycles only
tldr deps src/ --show-cycles

# Cap reported cycle length (default 10)
tldr deps src/ --max-cycle-length 5

# Collapse files into package-level nodes
tldr deps src/ --collapse-packages

# Limit depth
tldr deps src/ -d 3
```

---

## change-impact

**Alias:** `ci`

**Purpose:** Find tests affected by code changes.

**Example:**
```bash
tldr change-impact src/

# Explicit changed files
tldr change-impact src/ -F src/main.py,src/utils.py

# Base branch
tldr change-impact src/ -b origin/main

# Staged only (pre-commit) / all uncommitted changes
tldr change-impact src/ --staged
tldr change-impact src/ --uncommitted

# Bound call-graph traversal (default 10) and include the import graph
tldr change-impact src/ -d 5 --include-imports

# Custom test-file globs (comma-separated)
tldr change-impact src/ --test-patterns "tests/**/*_test.py,tests/**/test_*.py"

# pytest format
tldr change-impact src/ --runner pytest-k

# Jest format
tldr change-impact src/ --runner jest
```

---

## todo

**Purpose:** Aggregate improvement suggestions.

**Aggregates from:**
- `dead` — Dead code
- `complexity` — High complexity functions
- `cohesion` — Low cohesion classes
- `similar` — Similar code fragments

**Example:**
```bash
tldr todo src/

# Quick mode
tldr todo src/ --quick

# Cap displayed items (default 20; 0 = show all)
tldr todo src/ --max-items 50

# Specific detail
tldr todo src/ --detail dead_code
```
