# AST Analysis Commands (Layer 1)

Layer 1 commands extract structure from source code using tree-sitter AST parsing.

## tree

**Alias:** `t`

**Purpose:** Show file tree structure of a directory.

**Implementation:** `crates/tldr-cli/src/commands/tree.rs`

```rust
// Key code path (tree.rs:36-90)
pub fn run(&self, format: OutputFormat, quiet: bool) -> Result<()> {
    let tree = get_file_tree(
        &self.path,
        extensions.as_ref(),
        !self.include_hidden,
        Some(&IgnoreSpec::default()),
    )?;
    // Output as JSON or formatted text
}
```

**How it works:**
1. Traverses directory with `WalkDir`
2. Respects `.gitignore` and `.tldrignore`
3. Filters by extension if `--ext` specified
4. Returns hierarchical `FileTree` structure

**Example:**
```bash
# Basic tree
tldr tree src/

# Python files only
tldr tree src/ -e .py

# Include hidden files
tldr tree src/ -H
```

**Output (text format):** directories are marked `[D]`, files `[F]`:
```
[D] src
|-- [F] auth.py
`-- [F] main.ts
```

---

## structure

**Alias:** `s`

**Purpose:** Extract code structure — functions, classes, imports.

**Implementation:** `crates/tldr-cli/src/commands/structure.rs`

```rust
// Key code path
pub fn run(&self, format: OutputFormat, quiet: bool) -> Result<()> {
    let structure = get_code_structure(
        &self.path,
        self.language,
        self.max_results,
    )?;
}
```

**How it works:**
1. Walks directory finding files matching language extensions
2. Parses each file with tree-sitter
3. Extracts per file: `classes`, `method_infos`, `imports` and `definitions` (functions, classes, methods, with line range and signature)
4. Returns the per-file structure; it carries no caller/callee relationships (use `calls`, `impact` or `explain` for those)

**Example:**
```bash
# Get structure
tldr structure src/

# Limit results
tldr structure src/ -m 50

# Text format for readability
tldr structure src/ -f text
```

**Markup depth filter:** `--max-depth N` keeps only markup element
definitions at nesting depth ≤ N (root-level elements are depth 0).
Markup-node-tree only (markup-node-tree-v1): it applies to formats that
carry element depths — XML/SVG/HTML/XHTML and OOXML parts. Definitions
without depth semantics (code symbols, inner-CSS/inner-JS rows,
json/yaml/toml keys, log/text/csv/sql rows) are never filtered. Unset =
no filtering (the full flat element list, JSON-complete).

**Output structure** (`-f json`; `path` is relative to `root`):
```json
{
  "root": "src",
  "language": "python",
  "files": [
    {
      "path": "auth.py",
      "classes": [],
      "method_infos": [],
      "imports": [],
      "definitions": [
        {
          "name": "handle_request",
          "kind": "function",
          "line_start": 1,
          "line_end": 3,
          "definition_line": 1,
          "signature": "def handle_request(data):"
        }
      ]
    }
  ]
}
```

`classes` lists class names and `method_infos[]` holds `name`, `signature`, `line` and `line_end` per method; classes and methods also appear in `definitions[]` with `kind` `"class"` / `"method"`. `imports[]` has the same shape as the output of `tldr imports`.

---

## extract

**Alias:** `e`

**Purpose:** Extract complete module info from a single file.

**Implementation:** `crates/tldr-core/src/ast/extract.rs`

```rust
// Core extraction (tldr-core)
pub fn extract_file(path: &Path, base_path: Option<&Path>) -> TldrResult<ModuleInfo> {
    let tree = parser.parse_file(path)?;
    extract_from_tree(&tree, source, lang, path, base_path)
}
```

**How it works:**
1. Parses single file with tree-sitter
2. Extracts full `ModuleInfo` including docstrings
3. Resolves intra-file call graph
4. Returns detailed metadata per function/class
5. Java, C# and Elixir list each method once, under its class in `classes[].methods`: Java `functions` is empty, an Elixir def inside a `defmodule` is not in `functions`, and a C# record keeps its methods in `functions`. A nested class, a C# nested type and an Elixir nested module are classes of their own. Other languages were not checked for this

**Example:**
```bash
# Extract single file
tldr extract src/main.py

# Text output
tldr extract src/main.py -f text
```

---

## imports

**Purpose:** Parse import statements from a file.

**Implementation:** `crates/tldr-core/src/ast/imports.rs`

```rust
// Import parsing
pub fn get_imports(file_path: &Path, language: Language) -> TldrResult<Vec<ImportInfo>>
```

**How it works:**
1. Parses file and extracts `import`/`from ... import` statements
2. Returns one entry per statement with `module`, `names` (from-imports only), `is_from` and, when the statement renames it, `alias`. There is no `line` or `level` field, and no standard-library/third-party/local category; a relative import keeps its leading dots in `module` (`.`, `.pkg.mod`).

**Output shape:** by default a canonical envelope object
`{file, language, imports}`. `--legacy-array` emits the legacy bare-array
JSON shape (`[ImportInfo, ...]`) instead, for backward compatibility with
consumers that hard-coded `jq '.[]'` over the top level. New code should
consume the envelope shape.

**Example:**
```bash
tldr imports src/main.py
```

**Output:**
```json
{
  "file": "src/main.py",
  "language": "python",
  "imports": [
    {
      "module": ".pkg.mod",
      "names": ["a"],
      "is_from": true,
      "alias": "b"
    },
    {
      "module": "os.path",
      "is_from": false,
      "alias": "p"
    }
  ]
}
```

---

## importers

**Purpose:** Find files that import a given module.

**Implementation:** Uses call graph analysis to find importers.

**How it works:**
1. Scans all files for imports matching target module
2. Returns list of importing files

**Result cap:** `-m/--limit <LIMIT>` — maximum number of importing files
to show (default **50**, `0` = unlimited).

**Example:**
```bash
tldr importers os src/
tldr importers mymodule src/

# Show all importers, not just the first 50
tldr importers mymodule src/ -m 0
```

---

## logs

**Purpose:** Filter and list log entries from a log file.

**Implementation:** native, streaming log-entry scanner (`ast::logs`) —
`.log` files never parse through tree-sitter (no grammar exists); entries
are heuristically delimited by timestamps / level tokens.

**How it works:**
1. Streams the file through the native log-entry scanner
2. Prints the entries matching **all** supplied filters
3. Entries whose timestamp is missing or year-less are excluded and
   counted as unfilterable

**Filters:**
- `--from <TS>` — inclusive lower bound on the entry timestamp
  (e.g. `2026-09-14`, `2026-09-14T08:00:00Z`, `2026-09-14 08:00:00`)
- `--to <TS>` — inclusive upper bound (same forms as `--from`)
- `--level <LEVEL>` — exact normalized level, case-insensitive
  (fatal/critical/emerg/alert/panic → error-family; warn/warning → warn;
  info/notice/information → info; debug/trace/fine/finer/finest → debug)
- `--grep <PAT>` — case-sensitive substring filter on the entry's raw
  source text

**Example:**
```bash
# All entries
tldr logs app.log

# Time window + level
tldr logs app.log --from 2026-09-14 --to 2026-09-15 --level error

# Substring filter
tldr logs app.log --grep "connection refused"
```

---

## definition

**Alias:** `def`

**Purpose:** Go-to-definition — find where a symbol is defined.

**Implementation:** Uses AST analysis to resolve symbol definitions.

**How it works:**
1. Accepts file+line+column or --symbol flag
2. Traverses AST to find matching definition
3. JavaScript/TypeScript: follows relative imports and `export ... from` chains, with or without a project root, to functions, classes, types and top-level `const`/`let`/`var` bindings. Python: follows relative imports without a root
4. Uses the project root: `--project`, else the nearest folder above the file with a project marker (`.git`, `Cargo.toml`, `package.json`, ...). Python resolves imports through it and never walks it; JavaScript/TypeScript walk it if step 3 finds nothing; the other languages walk it if the file does not define the name. An auto-detected root that is `/`, the home folder or a system temp folder is not used, and a not-found error then says so
5. `--workspace=false` without `--project` stays in the file: no import is followed

The position form (`FILE LINE COLUMN`) on a name imported from outside the project (for example an npm package) answers with only the import line: `"import_only": true` and its source in `symbol.module`. The `--symbol` form on the same name exits 20 (not found), as does any symbol that is not found.

A line outside the file (0 or past the last line) or a column past the end of its line is an error: exit 1, nothing on stdout, and stderr names the position asked for and the file's line count (or the line's length in bytes). A position inside the file that lands on no identifier also exits 1.

**Example:**
```bash
# By position
tldr definition src/main.py 10 5

# By symbol name: --symbol needs --file; keep --project to a small folder
# (--symbol alone, or --symbol with only --project, is a usage error)
tldr definition --symbol process_data --file src/main.py --project src/

# Fallback: every reference, definition first
tldr references process_data src/
```

---

## references

**Alias:** `refs`

**Purpose:** Find all references to a symbol.

**How it works:**
1. Builds cross-file reference map
2. Searches for identifier matches
3. Filters by reference kind (call, read, write, import, type)

**Flags:** `-t/--kinds <LIST>` (comma-separated: `call,read,write,import,type`), `-s/--scope local|file|workspace` (default `workspace`), `-n/--limit <N>` (default 20; the header and JSON `total_references` still count them all, text mode prints `showing N of M`), `--include-definition`, `--min-confidence <0.0-1.0>` (default 0.0), `-C/--context-lines <N>` (not implemented yet).

**Output (JSON):** `symbol`, `definition`, `definitions[]` (`file`, `line`, `column`, `kind`, `signature`), `references[]` (`file`, `line`, `column`, `end_column`, `kind`, `context`, `confidence`) and `total_references`.

**Example:**
```bash
tldr references process_data src/

# Filter by kind
tldr references process_data src/ -t call,write
```
