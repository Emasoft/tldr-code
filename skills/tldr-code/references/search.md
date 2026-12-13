# Search Commands

Search commands find code by content or semantic similarity.

## search

**Purpose:** Enriched search with function-level context cards (BM25 + structure + call graph).

**Implementation:** `crates/tldr-cli/src/commands/search.rs`

```rust
pub struct SmartSearchArgs {
    pub query: String,
    pub path: PathBuf,
    pub lang: Option<Language>, // -l/--lang, one language per run
    pub top_k: usize,
    pub no_callgraph: bool,
    pub regex: bool,
    pub hybrid: Option<String>,
    pub ansi: AnsiMode,
}
```

**How it works:**
1. **BM25 ranking**: tokenized relevance ranking over every non-binary file, or
   over the files of one language with `--lang`. A single FILE named as the path
   is searched in every mode whatever its extension: its language is `--lang`,
   else its extension, else its shebang, else plain text. A binary or unreadable
   one is reported in `warnings` and `files_skipped`, exit 0
2. **Structural context**: Enriches results with function signatures
3. **Call graph**: Adds callers/callees to result cards. The graph covers ONE
   language (`--lang`, else the one detected for the directory): only a
   non-`module` card whose file the call-graph scanner walks for that language
   gets callers/callees (the TypeScript graph covers `.js` files too); every
   other card gets none. The graph is built only when at least one card
   qualifies. `warnings` gets `callers and callees cover <language> only; <N>
   cards in other languages have none` when code cards in other languages were
   left out, and `call graph unavailable: <error>; callers and callees are not
   shown` when the build fails. A single-file PATH never builds a graph.
   `search_mode` has no `+callgraph` when no graph was built
4. **Regex mode** (`--regex`): the query is a regex. Without `--lang` a directory
   is searched across EVERY non-binary file whatever its extension, selected by
   content (hidden files and folders are skipped); a named single file is
   searched unless it is binary
5. **Hybrid mode** (`--hybrid PAT`): BM25 ranking, intersected with a regex.
   Without `--lang` it selects files the same way as regex mode

Searches skip hidden entries and build/vendor directories (`node_modules`,
`target`, ...); a `bin` directory is searched (Cargo `src/bin`).

**Flag-like queries:** the `<QUERY>` positional uses `allow_hyphen_values`,
so a hyphen-prefixed query is taken verbatim — `tldr search '--port' src/`
searches for the literal string `--port` instead of being rejected as an
unknown flag (issue #13). Registered flags (`-f`, `-k`, `-l`, `--regex`,
...) are still parsed as flags, not values, and the explicit escape form
`tldr search -f json -- '--port' src/` keeps working.

**Terminal captures** (`--ansi visible|codes|raw`): `visible` (default) matches the visible text, so an escape code between two letters does not hide a word; `codes` matches each decoded control sequence (`CSI 31m`, `OSC 8;;<url>`) at the line where it starts; `raw` matches the raw lines. `codes` and `raw` need `--regex`. Output escapes control characters as `\u{hex}`; a capture over 8 MiB is skipped in `codes` mode with a warning.

**Example:**
```bash
tldr search "parse config" src/

# Return top 5 (the default is 10)
tldr search "error handling" src/ -k 5

# No limit (-k 0): every card, and no match cap. Add --no-callgraph: over a
# large tree -k 0 is slow with the call graph on
tldr search "error handling" src/ -k 0 --no-callgraph

# Skip call graph (faster)
tldr search "validate" src/ --no-callgraph

# Regex mode: every non-binary file under src/ whatever its extension; the report
# lists the recognised languages in `languages_searched`. Without -k the
# list stops at 10 cards and says "showing N of M results"; for every match add
# `-k 0` (and `--no-callgraph`, which is faster on a large tree)
tldr search "get.*user" src/ --regex
tldr search "get.*user" src/ --regex -k 0 --no-callgraph

# Regex mode restricted to one language (repeat the command for another)
tldr search "get.*user" src/ --regex --lang python

# Hybrid: BM25 ranking with regex filtering
tldr search "handler" src/ --hybrid ".*_handler"

# Flag-like query taken verbatim
tldr search '--port' src/
```

**Output:** one report; `results` are cards (a function, method or class, or a
`module` card for a match outside any definition, e.g. in Markdown or JSON).
`total_results` always equals `results.len()`. Optional keys are omitted when
empty. Regex output (abridged, `-f json`):
```json
{
  "query": "NEEDLE-1",
  "results": [
    {
      "name": "handle",
      "kind": "function",
      "file": "a.py",
      "line_range": [1, 2],
      "signature": "def handle(x):",
      "callers": [],
      "callees": [],
      "score": 1.0,
      "matched_terms": [],
      "preview": "def handle(x):\n    return \"NEEDLE-1\"",
      "matches": [{ "line": 2, "text": "    return \"NEEDLE-1\"" }],
      "match_count": 1
    }
  ],
  "total_results": 1,
  "total_files_searched": 2,
  "search_mode": "regex+structure",
  "languages_searched": ["markdown", "python"],
  "total_matches": 1
}
```

- `matches` / `match_count` (regex, hybrid): the matching lines of the card
  (at most 20). `match_count` is the number of matching lines the card received
  before that cap, among the matches the search collected; it is not a total
  over the tree, because the collector stops at max(`--top-k` x 10, 200) matches
  (there is no such stop with `-k 0`).
- `languages_searched` (`--regex` on a directory without `--lang` only; also
  present when nothing matched): the languages and formats of the files actually
  searched and read. Text mode prints it as a `languages searched:` line under
  the header.
- `warnings` / `files_skipped` (regex, hybrid): one `Skipped <path>: <reason>`
  line per file that could not be read (capped at 50) and the true total. The
  skipped files are not in `total_files_searched`.
- `total_matches` (present whenever there are results) / `truncated` (omitted when
  false): `total_matches` is the number of cards found before the `--top-k` cut;
  `truncated` is true when the answer is not everything that matches, because the
  cards were cut at `--top-k` or a collection cap (below) stopped the search
  early. Text mode then prints `showing N of M results (raise -k, or -k 0 for
  all)` under the header. Nothing is printed when nothing was cut by `--top-k`
  or a cap, and the exit code stays 0.
- `total_matches_is_lower_bound` (omitted when false): true only when a
  collection cap stopped the search early, so `total_matches` is "at least" that
  many (text mode: `showing N of at least M results`). Without it,
  `total_matches` is exact.
- Match cap: the regex collector stops at max(`--top-k` x 10, 200) matches, in
  path order; BM25 and `--hybrid` stop at max(`--top-k` x 5, 50) match windows.
  When the regex collector stops before the last file, `warnings` gets one extra
  line (`Search stopped at its match limit ...: N more file(s) were not
  searched`, not counted in `files_skipped`), and `total_files_searched` and
  `languages_searched` cover only the files reached. Text mode prints that line
  under `Warnings:` (it is not a skipped file). Raise `--top-k` to search
  further, or use `-k 0`. Applies with and without `--lang`.
- `-k 0` means no limit, in every mode (BM25, `--regex`, `--hybrid` and the
  literal fallback), and lifts the match caps above. With more than 1000
  results it prints one note on stderr (not with `--quiet`, and not when
  `TLDR_QUIET` is set, which `-f json`, `compact` and `sarif` do). A `-k 0` run is computed by the
  CLI itself, never by a running daemon. Over a large tree `-k 0` is slow with the call
  graph on because `search` builds ONE whole-project call graph (it is not that every
  card is enriched one by one); the default search pays the same cost: add `--no-callgraph`.

---

## semantic

**Alias:** `sem`

**Purpose:** Semantic code search using natural language.

**Feature gate:** requires the `semantic` cargo feature
(`cargo build --features semantic`) — it is **NOT** in the default build.
On a default binary the subcommand is unrecognized
(`error: unrecognized subcommand 'semantic'`), as are `similar` and
`embed`.

**Implementation:** `crates/tldr-cli/src/commands/semantic.rs`

```rust
pub struct SemanticArgs {
    pub query: String,
    pub path: PathBuf,
    pub top: usize,
    pub threshold: f32,
    pub model: String,
    pub lang: Option<Language>,
    pub no_cache: bool,
}
```

**How it works:**
1. Embeds query using FastEmbed model (arctic-s/m/l)
2. Embeds code chunks (function-level granularity)
3. Computes cosine similarity
4. Returns top N semantically similar results

**Example:**
```bash
tldr semantic "how is user authentication handled" src/

# Custom threshold
tldr semantic "session management" src/ -t 0.7

# Top 5
tldr semantic "database queries" src/ -n 5

# Different model
tldr semantic "caching" src/ -m arctic-l
```

---

## similar

**Alias:** `sim`

**Purpose:** Find similar code fragments to a given file/function.

**Feature gate:** requires the `semantic` cargo feature
(`cargo build --features semantic`) — it is **NOT** in the default build.
On a default binary the subcommand is unrecognized
(`error: unrecognized subcommand 'similar'`), as are `semantic` and
`embed`.

**Implementation:** `crates/tldr-cli/src/commands/similar.rs`

**How it works:**
1. Embeds target function/file
2. Compares against all functions in scope
3. Returns ranked list of similar code

**Example:**
```bash
tldr similar src/utils.py

# Specific function
tldr similar src/utils.py -F process_data

# Different search path
tldr similar src/utils.py -p src/

# No cache
tldr similar src/utils.py --no-cache
```

---

## context

**Purpose:** Build LLM-ready context from entry point.

**Implementation:** `crates/tldr-cli/src/commands/context.rs`

```rust
pub struct ContextArgs {
    pub entry: String,
    pub project: PathBuf,
    pub depth: usize,
    pub include_docstrings: bool,
    pub file: Option<String>,
}
```

**How it works:**
1. Starts from entry function
2. Recursively collects:
   - Function signature
   - Docstring
   - Local context (variables, helpers)
   - Called functions (up to depth N)
3. Formats for LLM consumption (token-efficient)

**Project root:** prefer the positional `<PATH>` argument (mirrors sibling
path-taking commands like `impact`, `whatbreaks`). `-p/--project` is a
**deprecated** back-compat alias; when both are given the positional takes
precedence.

**Example:**
```bash
tldr context main src/

# Deeper context
tldr context main src/ -d 5

# Include docstrings
tldr context main src/ --include-docstrings

# Specific file disambiguation
tldr context render src/ --file src/renderer.py
```

**Output:**
```
=== Function: main ===
def main() -> None:
    processes user input

=== Callee: parse_input (line 10) ===
def parse_input(data: str) -> dict:
    validates and parses input

=== Callee: process (line 25) ===
def process(config: dict) -> None:
    ...
```
