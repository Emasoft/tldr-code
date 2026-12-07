# Call Graph Commands (Layer 2)

Layer 2 commands analyze relationships between functions across files.

## calls

**Alias:** `c`

**Purpose:** Build cross-file call graph.

**Implementation:** `crates/tldr-cli/src/commands/calls.rs`

```rust
// From calls.rs
pub fn run(&self, format: OutputFormat, quiet: bool) -> Result<()> {
    let graph = build_project_call_graph(
        &self.path,
        self.language,
        None,
        self.respect_ignore,
    )?;
}
```

**How it works:**
1. Walks directory finding all source files
2. Parses each file with tree-sitter
3. Extracts function definitions
4. Resolves import statements to file paths
5. Builds edges: caller → callee relationships

**Example:**
```bash
# Build call graph
tldr calls src/

# Respect .gitignore
tldr calls src/ --respect-ignore

# Limit edges (default 200). When more exist the output has "truncated": true, "total_edges" and "shown_edges"; `--max-items 0` returns no edges
tldr calls src/ --max-items 100
```

**Output structure** (`-f json`; paths are relative to `root`):
```json
{
  "root": "src",
  "language": "python",
  "nodes": [
    "auth.py:handle_request",
    "b.py:run"
  ],
  "edges": [
    {
      "src_file": "b.py",
      "src_func": "run",
      "dst_file": "auth.py",
      "dst_func": "handle_request",
      "call_type": "direct"
    }
  ],
  "truncated": false,
  "total_edges": 1,
  "shown_edges": 1,
  "files_skipped": 0,
  "warnings": []
}
```

---

## impact

**Alias:** `i`

**Purpose:** Analyze impact of changing a function — who calls it?

**Implementation:** `crates/tldr-cli/src/commands/impact.rs`

```rust
// From impact.rs
pub fn run(&self, format: OutputFormat, quiet: bool) -> Result<()> {
    let report = impact_analysis_with_ast_fallback(
        &self.path,
        &self.function,
        self.file.as_deref(),
        self.language,
        self.depth,
    )?;
}
```

**How it works:**
1. Takes function name + optional file filter
2. Builds reverse call graph (who → target)
3. Traverses up to `--depth` levels
4. Returns all functions that transitively call target

**Non-call reference sites (impact-reference-sites-v1):** the caller list
also includes sites that merely *reference* the function without calling
it (address-of, storage in a struct/table, callback registration). Such a
row is explicitly labeled `reference (not a call) at line N` — it is an
impact-relevant site, not a proven runtime caller.

**Example:**
```bash
# Who calls parse_config?
tldr impact parse_config src/

# With depth limit
tldr impact parse_config src/ -d 3

# Type-aware resolution
tldr impact process_data src/ --type-aware
```

---

## dead

**Alias:** `d`

**Purpose:** Find dead (unreachable) code.

**Implementation:** `crates/tldr-cli/src/commands/dead.rs`

```rust
// Two analysis modes (dead.rs:132-173)
if self.call_graph {
    // Mode 1: Call graph based (slower, more accurate)
    dead_code_analysis(&graph, &all_functions, entry_points)
} else {
    // Mode 2: Reference counting (faster, single-pass)
    dead_code_analysis_refcount(&all_functions, &merged_ref_counts, entry_points)
}
```

**How it works:**

1. **Reference counting mode (default):**
   - Counts identifier occurrences per file
   - Functions with count=1 (only self-reference) are dead
   - Fast: single pass through AST

2. **Call graph mode:**
   - Builds full call graph
   - Marks entry points (main, public API)
   - Traverses call graph to find unreachable
   - More accurate but slower

**Example:**
```bash
# Default (reference counting)
tldr dead src/

# Call graph mode
tldr dead src/ --call-graph

# Single file: the call graph is built over its parent folder, the report is
# scoped to that file
tldr dead src/lib.py --call-graph

# With custom entry points
tldr dead src/ -e main,api_v1,WebHandler

# Walk vendored/build dirs (node_modules, target, dist, ...) that are
# normally skipped
tldr dead src/ --no-default-ignore
```

**Output:**
```json
{
  "total_functions": 150,
  "total_dead": 12,
  "dead_percentage": 8.0,
  "by_file": {
    "src/utils.py": ["unused_helper", "old_format"]
  }
}
```

---

## hubs

**Purpose:** Detect hub functions using centrality analysis.

**Implementation:** `crates/tldr-cli/src/commands/hubs.rs`

**How it works:**
1. Builds call graph from all files
2. Computes centrality metrics:
   - **In-degree**: Many functions call this
   - **Out-degree**: This calls many functions
   - **PageRank**: Important in call graph
   - **Betweenness**: Bridge between modules
3. Returns top N hub functions

**Example:**
```bash
tldr hubs src/

# Algorithm selection
tldr hubs src/ --algorithm pagerank

# Top 20
tldr hubs src/ --top 20

# Only hubs scoring above a composite-score threshold (0.0-1.0)
tldr hubs src/ --threshold 0.6
```

---

## whatbreaks

**Alias:** `wb`

**Purpose:** Analyze what breaks if a target is changed.

**Implementation:** `crates/tldr-cli/src/commands/whatbreaks.rs`

**Usage:** `tldr whatbreaks <TARGET> [PATH]`

**How it works:**
1. Accepts target (function, file, or module); a document file (for example
   Markdown) is a valid file target
2. Auto-detects target type (`-t/--type function|file|module` overrides)
3. Runs appropriate analysis:
   - Function → impact analysis
   - File → importers + change-impact (reported as skipped for a document
     file, which has no call graph). For TypeScript, JavaScript and Python files,
     each relative import is resolved to the file it names, dynamic `import("./x")`
     included. Other TypeScript and JavaScript imports are resolved through
     `tsconfig.json`/`jsconfig.json` (`baseUrl`, `paths`, relative `extends`) and through the
     names of packages inside the analyzed folder (`exports`, else `module`/`main`). Not found:
     package-style `extends`, `exports` arrays and conditions other than
     `import`/`require`/`default`/`types`, package.json `imports`, and importers outside the
     analyzed folder: with PATH omitted the root is the file's nearest marker, so pass PATH (for
     example `.` at the workspace root) to search the other packages of a monorepo.
     For a Rust file, an importer is the file that declares it (`mod x;`) or a file whose `use` or
     inline path resolves to it (`crate::`, `self::`, `super::`, or the library name). `crate::`
     means the importer's own crate, so a same-named module of another crate is not counted. Not
     found: `#[path]` modules, `[lib]`/`[[bin]]` `path` keys, 2015-edition relative `use`, paths
     inside macro arguments, and items re-exported through another module
   - Module → importers

**Which folder is analyzed (PATH):**
- PATH omitted, file target inside the current directory: the file's project
  root (nearest ancestor with a project marker such as `Cargo.toml`,
  `package.json`, `.git`), else the current directory.
- PATH omitted, file target outside the current directory: the file's own
  project root, else its folder. One `note:` line on stderr names the root
  (silent under `-q` and for json/compact output); the analyzed root is also
  reported in the JSON `path` field and on the `Project root:` line of the text
  report, so a script reading JSON can see which root was chosen.
- PATH given: the file target must lie inside it. A file outside PATH is a
  usage error: exit code 2, message on stderr, nothing on stdout. Pass a PATH
  that contains the file, or omit PATH. An explicit `.` counts as given.
  A relative file target is the one under the current directory if it exists, else the
  one under PATH; if both exist and differ, a `note:` line on stderr says which was used.
  A PATH that contains the file's nearest marker folder is the scanned root:
  `tldr whatbreaks packages/core/src/x.ts .` searches every package of the workspace for
  importers; change-impact still covers the file's own package, named in its `root` field
  (except a PATH that is the filesystem root, the home folder or a system temp folder: the
  marker folder then stays the root). Otherwise the nearest marker folder is the scanned
  root, so importers outside PATH are still found. Without `--quick`, a file in a large package
  can take minutes.
- Refused roots, for any target: when the FINAL scan root (the current
  directory, the file's folder or a marker folder) is the filesystem root, the
  home folder or a system temp folder (`/tmp`, `/private/tmp`, `/var/tmp`,
  the temp dir), the command exits 2 with nothing on stdout. Their subfolders
  are fine, and so is an explicit PATH that itself names that folder. When a
  marker caused it, the message names the marker folder (a PATH below it does
  not help).
- Function and module targets, and `--type function|module`, always walk PATH
  (default: the current directory).

**Flags:** `-t/--type`, `-d/--depth` (caller traversal depth, default 3),
`--quick` (skip the change-impact analysis), `-l/--lang`.

**Example:**
```bash
# A file target: the file's project root is scanned (slow in a large repository)
tldr whatbreaks src/utils.py

# File outside the current directory: its own project root is analyzed
tldr whatbreaks /path/to/other/src/utils.py

# Force function type, search under src/
tldr whatbreaks process_data -t function src/

# Skip the change-impact analysis
tldr whatbreaks src/utils.py --quick

# Exit 2: the file is not inside PATH
tldr whatbreaks /path/to/other/src/utils.py ./here
```

---

## references

**Alias:** `refs`

**Purpose:** Find all references to a symbol.

**How it works:**
1. Builds cross-file reference index
2. Searches for identifier occurrences
3. Filters by reference kind

**Flags:**
- `--include-definition` — include the definition location in the results
- `-t, --kinds <KINDS>` — filter by reference kinds (comma-separated:
  `call,read,write,import,type`)
- `-s, --scope <SCOPE>` — search scope: `local`, `file`, or `workspace`
  (default: `workspace`)
- `-n, --limit <LIMIT>` — maximum number of results (default: **20**)
- `--min-confidence <0.0-1.0>` — references below this confidence are
  filtered out (default: 0.0 = keep everything)
- `-C, --context-lines <N>` — **advertised but not implemented**: the flag
  is accepted (default 0) and documented as "not implemented yet"; setting
  it has no effect on the output

**Example:**
```bash
tldr references my_function src/ -t call,read

# Bounded result set with a confidence floor
tldr references my_function src/ -n 50 --min-confidence 0.5
```
