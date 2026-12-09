//! Find importers of a module (spec Section 2.2.4)
//!
//! Find all files that import a given module.
//!
//! # Features
//! - Captures line numbers
//! - Captures import statement text
//! - Supports both import and from-import styles
//! - Works with Python, TypeScript, Go

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::analysis::doc_impact::is_doc_language;
use crate::ast::imports::get_imports_with_dynamic_threadlocal;
use crate::fs::sniff::sniff_extensionless_files;
use crate::fs::tree::{collect_files, get_file_tree, DEFAULT_SKIP_DIRS};
use crate::types::{IgnoreSpec, ImportInfo, ImporterInfo, ImportersReport, Language};
use crate::TldrResult;
use rayon::prelude::*;

mod rust_use;
mod ts_alias;

/// PERF-2: below this many files the parallel fan-out costs more than it
/// saves; keep the sequential scan (same convention as deps.rs /
/// arch_rules.rs / references.rs).
const PARALLEL_MIN_FILES: usize = 4;

/// Every extension of the TypeScript / JavaScript family, for a FILE-target
/// walk (`.mts` / `.cts` have no `Language::from_extension` entry).
const TS_FAMILY_EXTENSIONS: [&str; 8] =
    [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"];

/// The language a TypeScript / JavaScript family file is parsed with: its own
/// by extension, else the query language.
fn ts_family_language(path: &Path, fallback: Language) -> Language {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("ts" | "tsx" | "mts" | "cts") => Language::TypeScript,
        Some("js" | "jsx" | "mjs" | "cjs") => Language::JavaScript,
        _ => fallback,
    }
}

/// Find all files that import a given module.
///
/// extensionless-targets-v1: when `language` is a document language (the
/// path-matching arm of `module_matches`), the extension walk is followed by
/// a bounded probe of the tree's EXTENSIONLESS files — `fs::sniff::
/// sniff_extensionless_files` (≤4 KiB read per file) — and files that sniff
/// to a language join the scan with their SNIFFED language (Text/Bash carry
/// the same path-matching semantics, so a sniffed `.bashrc` sourcing
/// `./lib/env.sh` is found by a `--lang text` query for `lib/env.sh`).
/// Code-language walks are unchanged.
///
/// # Arguments
/// * `root` - Project root directory
/// * `module` - Module name to search for
/// * `language` - Programming language
///
/// # Returns
/// * `Ok(ImportersReport)` - List of files importing the module
pub fn find_importers(
    root: &Path,
    module: &str,
    language: Language,
) -> TldrResult<ImportersReport> {
    find_importers_impl(root, module, language, None)
}

/// Shared walk of [`find_importers`] and [`find_importers_of_file`].
fn find_importers_impl(
    root: &Path,
    module: &str,
    language: Language,
    file_target: Option<&FileTarget>,
) -> TldrResult<ImportersReport> {
    // whatbreaks-misses (TRDD-N0U5G9BD): a FILE target in the TypeScript /
    // JavaScript family is imported by files of every extension of the family
    // (`.js` importing a `.ts` file, `.mts`, `.cts`, ...), each parsed with
    // its own language. `find_importers` (no file target) is unchanged.
    let ts_family =
        file_target.is_some() && matches!(language, Language::TypeScript | Language::JavaScript);
    let extensions: HashSet<String> = if ts_family {
        TS_FAMILY_EXTENSIONS.iter().map(|s| s.to_string()).collect()
    } else {
        language
            .extensions()
            .iter()
            .map(|s| s.to_string())
            .collect()
    };

    let tree = get_file_tree(root, Some(&extensions), true, Some(&IgnoreSpec::default()))?;
    // (file, language-to-parse-it-with): extension-walk files keep the query
    // language (the extension filter selected them for it) except the
    // TypeScript / JavaScript family, which takes the file's own; sniffed
    // extensionless files carry their sniffed language.
    let mut files: Vec<(PathBuf, Language)> = collect_files(&tree, root)
        .into_iter()
        .map(|p| {
            let file_lang = if ts_family {
                ts_family_language(&p, language)
            } else {
                language
            };
            (p, file_lang)
        })
        .collect();

    // extensionless-targets-v1: doc-language arms only — see fn docs.
    if is_doc_language(language) {
        files.extend(sniff_extensionless_files(
            root,
            Some(&IgnoreSpec::default()),
        ));
    }

    // whatbreaks-rust-v1 (TRDD-PVG9CZPB): the tree walk skips every folder
    // named `bin` (a build-output name), which is also where Cargo keeps the
    // extra binaries of a crate (`src/bin/*.rs`). A Rust FILE target adds
    // those crate roots, and only those.
    if file_target.is_some() && language == Language::Rust {
        files.extend(
            rust_bin_files(root)
                .into_iter()
                .map(|file| (file, Language::Rust)),
        );
    }

    // PERF-2: the per-file work (tree-sitter parse for import extraction
    // plus the matching line scan) dominates this loop. Fan it out across
    // rayon workers and merge the per-file results back in input order:
    // `par_iter().map().collect()` yields items in input order, so
    // `importers` keeps the exact walk order of the sequential scan, and
    // the first non-recoverable error in input order is exactly the one
    // the old sequential fail-fast returned first (files are independent,
    // so the merged report is identical to the sequential one).
    //
    // Parser access goes through the per-thread parser cache
    // (`get_imports_threadlocal`): the global pool's mutex is held across
    // the whole `parse`, so pool-based parsing would serialize every
    // worker.
    let per_file: Vec<TldrResult<Option<ImporterInfo>>> = if files.len() > PARALLEL_MIN_FILES {
        // TRDD-8C9BR81A: rayon workers do not inherit the request walk scope
        // (see `walker::WalkScope`), and the `ts_alias` package walk runs in
        // them; enter the caller scope per item so a folder it cannot open is
        // named in this request (daemon, MCP), not dropped.
        let scope = crate::walker::WalkScope::current();
        files
            .par_iter()
            .map(|(file_path, file_lang)| {
                let _scope = scope.as_ref().map(crate::walker::WalkScope::enter);
                find_import_in_file(file_path, module, *file_lang, file_target)
            })
            .collect()
    } else {
        files
            .iter()
            .map(|(file_path, file_lang)| {
                find_import_in_file(file_path, module, *file_lang, file_target)
            })
            .collect()
    };

    let mut importers = Vec::new();

    for result in per_file {
        match result {
            Ok(Some(info)) => importers.push(info),
            Ok(None) => {}
            Err(e) => {
                // why: non-recoverable errors used to fall through with no
                // action, silently swallowed just like recoverable ones,
                // violating fail-fast (same bug already fixed in
                // arch_rules.rs::build_import_graph and extractor.rs).
                if e.is_recoverable() {
                    // Skip files with parse errors
                    continue;
                }
                return Err(e);
            }
        }
    }

    let total = importers.len();
    Ok(ImportersReport {
        module: module.to_string(),
        importers,
        total,
    })
}

/// Find the files that import the FILE `target_file`.
///
/// whatbreaks-importers-v1 (TRDD-E5HGBZN4). For TypeScript, JavaScript and
/// Python a RELATIVE import (`./lib`, `../lib`, `from .lib import x`,
/// `from . import lib`) is resolved against the IMPORTING file's folder and
/// counted only when it lands on `target_file`; matching its spelling against
/// the root-relative dotted `module` name (what [`find_importers`] does) can
/// neither find `./lib` for `src.lib` nor tell two same-named files apart.
///
/// Non-relative TypeScript / JavaScript imports that a tsconfig `baseUrl` /
/// `paths` alias or a workspace package name (package.json `name` inside the
/// root; `exports`, else `module` / `main`) resolves to an existing file are
/// decided the same way: counted only when that file is the target, never by
/// name (whatbreaks-aliases-v1, TRDD-EC868AMY; see `ts_alias` for the rules and
/// what stays unsupported). Any other non-relative import still goes through
/// `module_matches` with `module`, and every other language is exactly
/// [`find_importers`].
///
/// Resolution is lexical (the file system is probed only to confirm a file or
/// folder index): the root and the target are canonicalized once, so `/tmp`
/// versus `/private/tmp` or a symlinked folder cannot make the two spellings
/// disagree.
pub fn find_importers_of_file(
    root: &Path,
    target_file: &Path,
    module: &str,
    language: Language,
) -> TldrResult<ImportersReport> {
    if !matches!(
        language,
        Language::TypeScript | Language::JavaScript | Language::Python | Language::Rust
    ) {
        return find_importers(root, module, language);
    }
    let file_target = FileTarget::new(root, target_file, module, language);
    find_importers_impl(root, module, language, Some(&file_target))
}

/// The target FILE of a [`find_importers_of_file`] query, in absolute
/// canonical form, plus what is needed to bring walked files to that form.
struct FileTarget {
    /// The root exactly as the walk joined it onto every file path.
    root_raw: PathBuf,
    /// Canonical absolute form of the root.
    root_canon: PathBuf,
    /// Accepted absolute spellings of the target (canonical; and, for a
    /// symlinked file, its canonical parent plus its own name).
    targets: Vec<PathBuf>,
    /// Python src layout: the module name without its leading `src.`.
    alt_module: Option<String>,
    /// tsconfig path aliases and workspace packages (TypeScript / JavaScript
    /// non-relative imports); shared by the rayon workers, reads each config
    /// once.
    ts: ts_alias::TsResolver,
    /// Rust module layout and Cargo crates (Rust targets); shared by the rayon
    /// workers.
    rust: rust_use::RustScan,
}

/// Absolute form of `p` without touching the file system beyond the cwd.
fn absolute_path(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    }
}

/// Drop `.` components and fold `..` against the preceding component,
/// purely lexically.
fn normalize_lexical(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `.rs` files under every `src/bin` folder below `root`, skipping the
/// default build and vendor folders (see `DEFAULT_SKIP_DIRS`) and hidden
/// folders; symlinked folders are not followed. The ignore spec of the main
/// walk (`IgnoreSpec`) is NOT applied: an ignored file under `src/bin` can be
/// reported as an importer of a Rust file target.
fn rust_bin_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let in_src = dir.file_name().is_some_and(|name| name == "src");
        // TRDD-8C9BR81A: an unreadable folder is recorded, not skipped in silence.
        let Some(entries) = crate::walker::read_dir_or_record(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !kind.is_dir() || name.starts_with('.') {
                continue;
            }
            if name == "bin" && in_src {
                collect_rs_files(&entry.path(), &mut out);
            } else if !DEFAULT_SKIP_DIRS.contains(&&*name) {
                pending.push(entry.path());
            }
        }
    }
    out
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    // TRDD-8C9BR81A: name an unreadable folder in the walk record instead of
    // dropping it, so the importer list is not silently short.
    let Some(entries) = crate::walker::read_dir_or_record(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            collect_rs_files(&path, out);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// `base` with `suffix` appended to its last component (`lib` + `.ts`).
fn with_suffix(base: &Path, suffix: &str) -> PathBuf {
    let mut s = base.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// Extensions a TypeScript / JavaScript import may omit.
const TS_IMPORT_EXTENSIONS: [&str; 9] = [
    ".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mjs", ".cjs", ".mts", ".cts",
];

/// A `.js`-style specifier naming the TypeScript source that compiles to it.
const TS_JS_SPECIFIER_SOURCES: [(&str, &[&str]); 4] = [
    (".js", &[".ts", ".tsx", ".d.ts"]),
    (".jsx", &[".tsx"]),
    (".mjs", &[".mts"]),
    (".cjs", &[".cts"]),
];

impl FileTarget {
    fn new(root: &Path, target_file: &Path, module: &str, language: Language) -> Self {
        let root_canon = absolute_path(root)
            .canonicalize()
            .unwrap_or_else(|_| normalize_lexical(&absolute_path(root)));
        let target_abs = absolute_path(target_file);
        let mut targets = Vec::new();
        if let Ok(canon) = target_abs.canonicalize() {
            targets.push(canon);
        }
        // A symlinked FILE keeps its own name under its canonical folder.
        if let (Some(parent), Some(name)) = (target_abs.parent(), target_abs.file_name()) {
            let spelled = parent
                .canonicalize()
                .map(|p| p.join(name))
                .unwrap_or_else(|_| normalize_lexical(&target_abs));
            if !targets.contains(&spelled) {
                targets.push(spelled);
            }
        }
        // whatbreaks-misses (TRDD-N0U5G9BD): a Python src layout (marker above
        // `src`, `src` not a package) is imported as `pkg.lib`, not
        // `src.pkg.lib`, so the module name without its leading `src.` also
        // names the target. A `src/__init__.py` makes `src` a real package
        // and the prefix stays.
        let alt_module = module
            .strip_prefix("src.")
            .filter(|rest| {
                language == Language::Python
                    && !rest.is_empty()
                    && !root_canon.join("src").join("__init__.py").is_file()
            })
            .map(str::to_string);
        // whatbreaks-aliases-v1 (TRDD-EC868AMY): lazy, nothing is read until a
        // non-relative TypeScript / JavaScript import is looked up.
        let ts = ts_alias::TsResolver::new(root_canon.clone());
        // whatbreaks-rust-v1 (TRDD-PVG9CZPB): lazy too (Cargo.toml and module
        // files are looked at while a Rust importer is scanned).
        let rust = rust_use::RustScan::new(targets.first().map(PathBuf::as_path));
        Self {
            root_raw: root.to_path_buf(),
            root_canon,
            targets,
            alt_module,
            ts,
            rust,
        }
    }

    /// Absolute canonical-root-based folder of a walked file.
    fn importer_dir(&self, file_path: &Path) -> PathBuf {
        let abs = match file_path.strip_prefix(&self.root_raw) {
            Ok(rel) => self.root_canon.join(rel),
            Err(_) => absolute_path(file_path),
        };
        abs.parent().map(Path::to_path_buf).unwrap_or(abs)
    }

    fn is_target(&self, candidate: &Path) -> bool {
        self.targets.iter().any(|t| t == candidate)
    }

    /// whatbreaks-rust-v1 (TRDD-PVG9CZPB): the first import of the target in
    /// the Rust file `file_path`, decided by module layout.
    fn rust_importer(&self, file_path: &Path) -> TldrResult<Option<ImporterInfo>> {
        let Some(name) = file_path.file_name() else {
            return Ok(None);
        };
        let absolute = self.importer_dir(file_path).join(name);
        self.rust
            .scan_file(file_path, &absolute, &|candidate| self.is_target(candidate))
    }

    /// whatbreaks-aliases-v1 (TRDD-EC868AMY): `Some(true/false)` when a
    /// NON-relative TypeScript / JavaScript `import` resolves, through a
    /// tsconfig alias or a workspace package, to an existing file: whether
    /// one of the files it resolves to is the target (an import that lands on
    /// another file is `Some(false)`, so the name match never counts it).
    /// `None` when nothing resolves, which keeps the module-name match.
    fn alias_import_hit(
        &self,
        file_path: &Path,
        import: &ImportInfo,
        language: Language,
    ) -> Option<bool> {
        if !matches!(language, Language::TypeScript | Language::JavaScript) {
            return None;
        }
        let spec = import.module.replace('\\', "/");
        let found = self.ts.resolve(&self.importer_dir(file_path), &spec);
        if found.is_empty() {
            return None;
        }
        Some(found.iter().any(|file| {
            self.is_target(file)
                || file
                    .canonicalize()
                    .is_ok_and(|canon| self.is_target(&canon))
        }))
    }

    /// `Some(true/false)` when `import` is RELATIVE for `language`: whether
    /// it resolves to the target. `None` for a non-relative import (and for
    /// languages without relative-import resolution), which keeps the
    /// module-name match.
    fn relative_import_hit(
        &self,
        file_path: &Path,
        import: &ImportInfo,
        language: Language,
    ) -> Option<bool> {
        match language {
            Language::TypeScript | Language::JavaScript => {
                let spec = import.module.replace('\\', "/");
                let relative = spec == "."
                    || spec == ".."
                    || spec.starts_with("./")
                    || spec.starts_with("../");
                relative.then(|| self.ts_resolves(&self.importer_dir(file_path), &spec))
            }
            Language::Python => import
                .module
                .starts_with('.')
                .then(|| self.python_resolves(&self.importer_dir(file_path), import)),
            _ => None,
        }
    }

    /// TypeScript / JavaScript relative specifier: exact path, omitted
    /// extension, `.js` specifier naming the `.ts` source, or a folder whose
    /// index file is the target.
    fn ts_resolves(&self, importer_dir: &Path, spec: &str) -> bool {
        let joined = normalize_lexical(&importer_dir.join(spec));
        let index_hit = TS_IMPORT_EXTENSIONS
            .iter()
            .any(|ext| self.is_target(&joined.join(format!("index{ext}"))));
        // `.`, `..`, `./` and `../dir/` name a FOLDER: only its index file
        // counts, never a sibling file that shares the folder's name.
        if matches!(spec.rsplit('/').next(), Some("" | "." | "..")) {
            return index_hit;
        }
        if self.is_target(&joined) {
            return true;
        }
        if TS_IMPORT_EXTENSIONS
            .iter()
            .any(|ext| self.is_target(&with_suffix(&joined, ext)))
        {
            return true;
        }
        if let Some(name) = joined.file_name().and_then(|n| n.to_str()) {
            for (from, tos) in TS_JS_SPECIFIER_SOURCES {
                if let Some(stem) = name.strip_suffix(from) {
                    let stem_path = joined.with_file_name(stem);
                    if tos
                        .iter()
                        .any(|to| self.is_target(&with_suffix(&stem_path, to)))
                    {
                        return true;
                    }
                }
            }
        }
        // `./dir` -> `./dir/index.<ext>`, unless a sibling `dir.<ext>` file
        // exists: module resolution tries the file first.
        index_hit
            && !TS_IMPORT_EXTENSIONS
                .iter()
                .any(|ext| with_suffix(&joined, ext).is_file())
    }

    /// Python relative import: `from .m import x` -> `m.py` or
    /// `m/__init__.py`; `from . import m` / `from .p import m` -> the
    /// submodule `m` of the package folder.
    fn python_resolves(&self, importer_dir: &Path, import: &ImportInfo) -> bool {
        let dots = import.module.chars().take_while(|c| *c == '.').count();
        let rest = &import.module[dots..];
        let mut base = importer_dir.to_path_buf();
        for _ in 1..dots {
            if !base.pop() {
                return false;
            }
        }
        let package = if rest.is_empty() {
            base
        } else {
            base.join(rest.replace('.', "/"))
        };
        let module_hit = |module_path: &Path| {
            self.is_target(&with_suffix(module_path, ".py"))
                || self.is_target(&module_path.join("__init__.py"))
        };
        if !rest.is_empty() && module_hit(&package) {
            return true;
        }
        // whatbreaks-misses (TRDD-N0U5G9BD): `from . import x` where `x` is
        // not a submodule file of the package is a name defined in (or
        // re-exported by) the package itself: it imports `__init__.py`.
        // `from . import *` is such a name too.
        if rest.is_empty()
            && self.is_target(&package.join("__init__.py"))
            && import.names.iter().any(|n| {
                let name_path = package.join(n);
                !(with_suffix(&name_path, ".py").is_file()
                    || name_path.join("__init__.py").is_file())
            })
        {
            return true;
        }
        import
            .names
            .iter()
            .filter(|n| n.as_str() != "*")
            .any(|n| module_hit(&package.join(n)))
    }
}

/// The text to look for when reporting the line of a RELATIVE import: the
/// module itself, except Python `from . import x`, whose module `.` alone
/// would match any `from` line.
fn relative_import_line_query(import: &ImportInfo, language: Language) -> String {
    if language == Language::Python && import.module.chars().all(|c| c == '.') {
        format!("{} import", import.module)
    } else {
        import.module.clone()
    }
}

/// Check if a file imports the specified module
fn find_import_in_file(
    file_path: &Path,
    target_module: &str,
    language: Language,
    file_target: Option<&FileTarget>,
) -> TldrResult<Option<ImporterInfo>> {
    // whatbreaks-rust-v1 (TRDD-PVG9CZPB): a Rust FILE target is matched by
    // module layout (`use` paths, `mod x;`), never by name; see `rust_use`.
    if language == Language::Rust {
        if let Some(ft) = file_target {
            return ft.rust_importer(file_path);
        }
    }
    // PERF-2: parse through the per-thread parser cache — the parallel
    // fan-out above shares this body, and the global pool's mutex (held
    // across the whole `parse`) would serialize every rayon worker.
    // whatbreaks-misses (TRDD-N0U5G9BD): TypeScript / JavaScript files also
    // report their dynamic `import("./m")` calls; other languages are exactly
    // `get_imports_threadlocal`.
    let imports = get_imports_with_dynamic_threadlocal(file_path, language)?;

    for import in &imports {
        // whatbreaks-importers-v1 (TRDD-E5HGBZN4): for a FILE target, a RELATIVE
        // import (`./lib`, `from .lib import x`) is decided by resolving it
        // against this file's folder and comparing with the target file; it is
        // never matched by name, so a same-named module in another folder is
        // not counted. Non-relative imports fall through to the module match.
        if let Some(ft) = file_target {
            if let Some(hit) = ft.relative_import_hit(file_path, import, language) {
                if !hit {
                    continue;
                }
                let content = std::fs::read_to_string(file_path)?;
                let lines: Vec<&str> = content.lines().collect();
                let query = relative_import_line_query(import, language);
                let (line_number, import_statement) =
                    find_import_line(&lines, &query, import.is_from, language);
                return Ok(Some(ImporterInfo {
                    file: file_path.to_path_buf(),
                    line: line_number,
                    import_statement,
                }));
            }
        }
        // whatbreaks-aliases-v1 (TRDD-EC868AMY): a NON-relative TypeScript /
        // JavaScript import that a tsconfig alias or a workspace package
        // resolves to an existing file is decided by that file, not by name:
        // landing on another file is not an import of the target. Anything
        // that does not resolve falls through to the module match below.
        if let Some(ft) = file_target {
            if let Some(hit) = ft.alias_import_hit(file_path, import, language) {
                if !hit {
                    continue;
                }
                let content = std::fs::read_to_string(file_path)?;
                let lines: Vec<&str> = content.lines().collect();
                let (line_number, import_statement) =
                    find_import_line(&lines, &import.module, import.is_from, language);
                return Ok(Some(ImporterInfo {
                    file: file_path.to_path_buf(),
                    line: line_number,
                    import_statement,
                }));
            }
        }
        // whatbreaks-misses (TRDD-N0U5G9BD): Python src layout, see
        // `FileTarget::alt_module`.
        let alt_hit = file_target
            .and_then(|ft| ft.alt_module.as_deref())
            .is_some_and(|alt| module_matches(&import.module, alt, language));
        if alt_hit || module_matches(&import.module, target_module, language) {
            // Read file to get the import statement text
            let content = std::fs::read_to_string(file_path)?;
            let lines: Vec<&str> = content.lines().collect();

            // Find the line containing this import
            let (line_number, import_statement) =
                find_import_line(&lines, &import.module, import.is_from, language);

            return Ok(Some(ImporterInfo {
                file: file_path.to_path_buf(),
                line: line_number,
                import_statement,
            }));
        }

        // Also check if target is one of the imported names
        if import.is_from {
            // from X import target_module
            if import.names.iter().any(|n| n == target_module) {
                let content = std::fs::read_to_string(file_path)?;
                let lines: Vec<&str> = content.lines().collect();
                let (line_number, import_statement) =
                    find_import_line(&lines, &import.module, true, language);

                return Ok(Some(ImporterInfo {
                    file: file_path.to_path_buf(),
                    line: line_number,
                    import_statement,
                }));
            }
        }
    }

    Ok(None)
}

/// Check if a module name matches the target
fn module_matches(import_module: &str, target: &str, language: Language) -> bool {
    match language {
        Language::Python => {
            // Exact match
            if import_module == target {
                return true;
            }
            // Submodule match: services.auth matches services
            if import_module.starts_with(&format!("{}.", target)) {
                return true;
            }
            // Target is submodule: services matches services.auth
            if target.starts_with(&format!("{}.", import_module)) {
                return true;
            }
            // Handle relative imports
            let cleaned_import = import_module.trim_start_matches('.');
            let cleaned_target = target.trim_start_matches('.');
            cleaned_import == cleaned_target
        }
        Language::TypeScript | Language::JavaScript => {
            // Normalize paths
            let normalized_import = import_module.replace('\\', "/");
            let normalized_target = target.replace('\\', "/");

            if normalized_import == normalized_target {
                return true;
            }
            // Handle ./relative paths
            let import_clean = normalized_import.trim_start_matches("./");
            let target_clean = normalized_target.trim_start_matches("./");
            import_clean == target_clean
        }
        Language::Go => {
            // Package path matching
            import_module == target || import_module.ends_with(&format!("/{}", target))
        }
        // issue #79 (cluster CL-9): Php / Ruby / Lua / Luau imports are
        // PATH-shaped (`use App\Models\User;`, `require '../models/user'`,
        // `require("./nested/module")`) but had no dedicated arm, so they
        // fell through to the exact-string-equality `_` fallback and every
        // basename / suffix / relative-path query returned 0 importers.
        // Match them with the same normalization class the sibling
        // path-shaped arms use (Go's `/{}` suffix rule, the Java/Scala
        // last-segment rule, the TS `./` trim): separator normalization,
        // exact, segment-bounded path-suffix, and single-segment basename —
        // never substring equality.
        Language::Php | Language::Ruby | Language::Lua | Language::Luau => {
            path_module_matches(import_module, target)
        }
        // language-specific-bugs-v1 (P14.AGG14-11): Scala uses the same
        // dotted-FQCN syntax as Java (`import cats.effect.IO`) plus a
        // family of brace-, wildcard-, and rename-based selectors. The
        // exact-match-only fallback meant a query for the package
        // `cats.effect` against a file that imports
        // `cats.effect.kernel.Async` returned 0 hits, even though the
        // file is unambiguously inside the `cats.effect` subtree.
        // Mirror Python's submodule-bidirectional rule so subpath
        // queries succeed in both directions:
        //   target = "cats.effect"            matches "cats.effect.kernel.Async"
        //   target = "cats.effect.kernel.Async" matches "cats.effect"
        //   target = "cats.effect.IO"         matches "cats.effect.IO"
        //
        // residual-bugs-v1 (P15.AGG15-3): callers also pass a bare class
        // name without the FQN package (`tldr importers Owner ...` for
        // spring-petclinic). The previous prefix-only rules failed
        // because `Owner` neither equals nor is a strict prefix/suffix
        // of `org.springframework.samples.petclinic.owner.Owner`. Add
        // a final last-segment match so a class-name query resolves
        // every FQN whose terminal segment matches. This mirrors Go's
        // `ends_with("/{}")` rule but for dotted package paths. Only
        // applied when the target itself is a single segment (no dot)
        // — an FQN target falls through the prefix rules above.
        //
        // non-judgment-call-bugs-v1 (P17.AGG17-1): the reverse-prefix
        // rule (`target.starts_with("{}.", import_module)`) was too
        // aggressive when `import_module` is a single top-level segment.
        // For example, `import cats._` extracts as module=`cats`; an
        // `importers cats.effect.IO` query would then match because
        // `cats.effect.IO` starts with `cats.`. But Scala wildcard
        // imports are *not* transitive — `import cats._` only exposes
        // `cats`'s direct members, not `cats.effect.IO`. Restrict the
        // reverse-prefix rule to multi-segment `import_module` values
        // (`cats.effect`, `cats.effect.kernel`, …) which represent
        // genuine sub-package imports. Top-level wildcards still match
        // exact target queries via the `import_module == target` rule.
        Language::Scala | Language::Kotlin | Language::Java => {
            if import_module == target {
                return true;
            }
            if import_module.starts_with(&format!("{}.", target)) {
                return true;
            }
            if import_module.contains('.') && target.starts_with(&format!("{}.", import_module)) {
                return true;
            }
            if !target.contains('.') && import_module.ends_with(&format!(".{}", target)) {
                return true;
            }
            false
        }
        // doclinks-v1: document languages (markdown/html/xml hyperlinks,
        // css/latex loaded elements, and the config batch — json/yaml
        // `$ref`/`extends` keys, toml path-shaped string values, bash
        // `source`/`.` loads; plain-text batch: the `.txt` URL/path prose
        // scan) reference each other by PATH — delegate to the doc matcher.
        // Path normalization is identical for all ten.
        Language::Markdown
        | Language::Html
        | Language::Xml
        | Language::Css
        | Language::Latex
        | Language::Json
        | Language::Yaml
        | Language::Toml
        | Language::Bash
        | Language::Text => {
            if doc_module_matches(import_module, target) {
                return true;
            }
            // LaTeX resolves `\input{name}` / `\include{name}` /
            // `\usepackage{pkg}` to `name.tex` / `pkg.sty` when the braced
            // target has no extension — extraction keeps the target RAW (no
            // `.tex` appended, see `ast::doclinks::extract_latex_links`), so
            // this resolution rule lives HERE: a query for the real file
            // (`chapters/ch1.tex`) must also match the bare braced target
            // (`chapters/ch1`). The suffix rule of `doc_module_matches` then
            // still applies to the extended form.
            if language == Language::Latex && !import_module.contains('.') {
                for ext in [".tex", ".sty", ".cls"] {
                    if doc_module_matches(&format!("{import_module}{ext}"), target) {
                        return true;
                    }
                }
            }
            false
        }
        _ => import_module == target,
    }
}

/// issue #79 (cluster CL-9): path-shaped module matching for Php, Ruby and
/// Lua/Luau.
///
/// Accepts when the imported module and the query name the same target under
/// any of the spellings those languages legitimately produce:
///
/// 1. **exact** after separator/prefix normalization (`json` vs `json`,
///    `App\Models\User` vs `App/Models/User`),
/// 2. **path-suffix**, segment-bounded: `../models/user` matches
///    `models/user`, `app/config/helpers.php` matches `config/helpers.php`
///    — the Go `/{}` rule; `ab` never matches `b` and `els/user` never
///    matches `models/user` because boundaries are `/` segments,
/// 3. **basename**: a single-segment query matches the import's last
///    segment (`App\Models\User` matches `User`) — the same last-segment
///    class the Java/Scala arm and `doc_module_matches` use.
///
/// Substring matching is deliberately impossible: multi-segment targets go
/// through rule 2 only, single-segment targets through rules 1 and 3 only.
fn path_module_matches(import_module: &str, target: &str) -> bool {
    // PHP namespaces are backslash-separated; every other path separator is
    // a forward slash. Normalize both sides to slashes so a
    // `Models\User`-style query and a `Models/User`-style query agree.
    let import_norm = import_module.replace('\\', "/");
    let target_norm = target.replace('\\', "/");
    // `./`-prefixed requires/imports name the same target as the bare path;
    // a leading `/` on a normalized import is a stray PHP `\` root.
    let import_norm = import_norm.trim_start_matches("./").trim_start_matches('/');
    let target_norm = target_norm.trim_start_matches("./");

    if import_norm.is_empty() || target_norm.is_empty() {
        return false;
    }

    if import_norm == target_norm {
        return true;
    }

    if import_norm.ends_with(&format!("/{}", target_norm)) {
        return true;
    }

    if !target_norm.contains('/') {
        return import_norm.rsplit('/').next() == Some(target_norm);
    }

    false
}

/// doclinks-v1: normalize a document link target / importers query for path
/// comparison. Strips a trailing `#fragment` / `?query`, repeated leading
/// `./`, and a trailing `/`.
fn normalize_doc_path(path: &str) -> &str {
    let mut p = path;
    if let Some(pos) = p.find(['#', '?']) {
        p = &p[..pos];
    }
    while let Some(stripped) = p.strip_prefix("./") {
        p = stripped;
    }
    p.trim_end_matches('/')
}

/// Check if a document module (a link target path) matches the query.
///
/// doclinks-v1: document languages reference each other by PATH, not dotted
/// module. Both sides are normalized (`normalize_doc_path`) then accepted on
/// exact equality OR path-suffix — `docs/a/b.md` links match a query for
/// `a/b.md` because document links resolve relative to the linking file's
/// directory, so a user querying from any directory depth still finds the
/// linker. The suffix rule is skipped when either side is an external URL
/// (`://`), so `importers b.md` matches `docs/b.md` but never
/// `https://cdn.example.com/b.md`.
fn doc_module_matches(import_module: &str, target: &str) -> bool {
    let import_norm = normalize_doc_path(import_module);
    let target_norm = normalize_doc_path(target);
    if import_norm.is_empty() || target_norm.is_empty() {
        return false;
    }
    if import_norm == target_norm {
        return true;
    }
    if !import_norm.contains("://")
        && !target_norm.contains("://")
        && import_norm.ends_with(&format!("/{}", target_norm))
    {
        return true;
    }
    false
}

/// Find the line number and text of an import statement
fn find_import_line(
    lines: &[&str],
    module: &str,
    is_from: bool,
    language: Language,
) -> (u32, String) {
    // whatbreaks-misses (TRDD-N0U5G9BD): TS/JS first look for the module as a
    // WHOLE quoted specifier, so `./lib` is not taken from an earlier
    // `./lib2` line; the substring scan below stays as the fallback.
    if matches!(language, Language::TypeScript | Language::JavaScript) {
        let quoted: Vec<String> = ["\"", "'", "`"]
            .iter()
            .map(|q| format!("{q}{module}{q}"))
            .collect();
        for (i, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            if quoted.iter().any(|q| trimmed.contains(q.as_str()))
                && (trimmed.contains("import")
                    || trimmed.contains("require")
                    || trimmed.contains("export")
                    || trimmed.contains("from"))
            {
                return (i as u32 + 1, trimmed.to_string());
            }
        }
    }
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();

        match language {
            Language::Python => {
                if is_from {
                    if trimmed.starts_with("from ") && trimmed.contains(module) {
                        return (i as u32 + 1, trimmed.to_string());
                    }
                } else if trimmed.starts_with("import ") && trimmed.contains(module) {
                    return (i as u32 + 1, trimmed.to_string());
                }
            }
            Language::TypeScript | Language::JavaScript => {
                // whatbreaks-misses (TRDD-N0U5G9BD): a re-export is
                // `export { a } from "./m"` / `export * from "./m"`, and a
                // multi-line one puts the module on a `} from "./m";` line,
                // so `import`/`require` alone fell through to the invented
                // `import ./m` at line 1. A dynamic `import("./m")` already
                // contains `import`.
                if trimmed.contains(module)
                    && (trimmed.contains("import")
                        || trimmed.contains("require")
                        || trimmed.contains("export")
                        || trimmed.contains("from"))
                {
                    return (i as u32 + 1, trimmed.to_string());
                }
            }
            Language::Go => {
                if trimmed.contains("import") && trimmed.contains(module) {
                    return (i as u32 + 1, trimmed.to_string());
                }
            }
            // non-judgment-call-bugs-v1 (P17.AGG17-1): for Scala / Kotlin
            // / Java / Rust, lines starting with `package` (Scala/Kotlin/
            // Java) or `mod`/`pub mod` (Rust) are *declarations*, not
            // imports. Previously this branch returned the first line
            // whose substring matched `module`, which falsely surfaced
            // package-declaration lines (`package cats.effect.kernel`)
            // as the import statement when an unrelated wildcard import
            // matched the query. Require the line to look like an
            // import statement (`import …` / `use …`) before reporting it.
            Language::Scala | Language::Kotlin | Language::Java => {
                if (trimmed.starts_with("import ") || trimmed.starts_with("import\t"))
                    && trimmed.contains(module)
                {
                    return (i as u32 + 1, trimmed.to_string());
                }
                // cross-cutting-and-clear-fix-bugs-v1 (P18.B8): Scala
                // brace-list imports look like
                //   `import cats.effect.tracing.{Tracing, TracingEvent}`
                // — the literal `module` string ("cats.effect.tracing.Tracing")
                // is NOT a substring. The pre-fix code fell through to
                // the (1, "import {module}") synthetic fallback, so all
                // brace-imported symbols pinned to line 1. Recognise the
                // pattern: when the trimmed line is an `import` statement
                // whose prefix matches the module's qualifier and whose
                // brace-list contains the module's last segment, return
                // the actual line number.
                if matches!(language, Language::Scala)
                    && (trimmed.starts_with("import ") || trimmed.starts_with("import\t"))
                {
                    if let Some(last_dot) = module.rfind('.') {
                        let prefix = &module[..last_dot];
                        let last_seg = &module[last_dot + 1..];
                        // Single-line brace: `import a.b.{X, Y}`
                        if trimmed.contains(prefix) && trimmed.contains('{') {
                            // Multi-line brace: line ends with `{` but no `}` —
                            // accumulate until matching `}`.
                            let has_close = trimmed.contains('}');
                            let inside_text: String = if has_close {
                                let brace_open = trimmed.find('{').unwrap_or(0);
                                let after = &trimmed[brace_open + 1..];
                                let inside_end = after.find('}').unwrap_or(after.len());
                                after[..inside_end].to_string()
                            } else {
                                let mut acc = String::new();
                                let brace_open = trimmed.find('{').unwrap_or(0);
                                acc.push_str(&trimmed[brace_open + 1..]);
                                acc.push(' ');
                                let mut k = i + 1;
                                while k < lines.len() {
                                    let l = lines[k].trim();
                                    if let Some(close) = l.find('}') {
                                        acc.push_str(&l[..close]);
                                        break;
                                    }
                                    acc.push_str(l);
                                    acc.push(' ');
                                    k += 1;
                                }
                                acc
                            };
                            for raw_sym in inside_text.split(',') {
                                let raw = raw_sym.trim();
                                // Handle rename: `X => Y` — keep lhs.
                                let lhs = raw.split("=>").next().unwrap_or(raw).trim();
                                if lhs == last_seg {
                                    return (i as u32 + 1, trimmed.to_string());
                                }
                            }
                        }
                    }
                }
            }
            Language::Rust => {
                if (trimmed.starts_with("use ") || trimmed.starts_with("pub use "))
                    && trimmed.contains(module)
                {
                    return (i as u32 + 1, trimmed.to_string());
                }
            }
            _ => {
                if trimmed.contains(module) {
                    return (i as u32 + 1, trimmed.to_string());
                }
            }
        }
    }

    // Fallback
    (1, format!("import {}", module))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TRDD-8C9BR81A: a folder set to mode 000 for a test, put back to 755 on
    /// drop (also on a panic) so the temp dir can be removed.
    #[cfg(unix)]
    struct Locked8c9(PathBuf);

    #[cfg(unix)]
    impl Locked8c9 {
        fn new(dir: PathBuf) -> Option<Self> {
            use std::os::unix::fs::PermissionsExt;
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
            let locked = Locked8c9(dir);
            // Skipped on purpose: when the folder stays readable (root) the test cannot prove anything.
            if std::fs::read_dir(&locked.0).is_ok() {
                eprintln!("skipping: mode-000 folder is still readable (running as root?)");
                return None;
            }
            Some(locked)
        }
    }

    #[cfg(unix)]
    impl Drop for Locked8c9 {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    #[cfg(unix)]
    fn names_8c9(issues: &[crate::walker::WalkIssue], name: &str) -> bool {
        issues
            .iter()
            .any(|issue| issue.path.as_ref().is_some_and(|p| p.ends_with(name)))
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_8c9_rust_bin_files_names_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let Some(_locked) = Locked8c9::new(tmp.path().join("locked")) else {
            return;
        };
        let scope = crate::walker::WalkScope::new();
        {
            let _guard = scope.enter();
            rust_bin_files(tmp.path());
        }
        let issues = scope.take();
        assert!(names_8c9(&issues, "locked"));
        let named = issues
            .iter()
            .filter(|issue| issue.path.as_ref().is_some_and(|p| p.ends_with("locked")))
            .count();
        assert_eq!(named, 1, "one locked folder must be named once");
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_8c9_collect_rs_files_names_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let Some(_locked) = Locked8c9::new(bin.join("locked")) else {
            return;
        };
        let scope = crate::walker::WalkScope::new();
        let mut out = Vec::new();
        {
            let _guard = scope.enter();
            collect_rs_files(&bin, &mut out);
        }
        let issues = scope.take();
        assert!(names_8c9(&issues, "locked"));
        let named = issues
            .iter()
            .filter(|issue| issue.path.as_ref().is_some_and(|p| p.ends_with("locked")))
            .count();
        assert_eq!(named, 1, "one locked folder must be named once");
    }

    /// The package walk of `ts_alias` runs inside the rayon fan-out of
    /// `find_importers_impl` (more than PARALLEL_MIN_FILES files), so the
    /// request scope must reach the workers. `.locked` is hidden: the main
    /// tree walk skips it, only the package walk reads it.
    #[cfg(unix)]
    #[test]
    fn unreadable_8c9_ts_package_walk_names_the_folder_from_workers() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("lib.ts"), "export const x = 1;\n").unwrap();
        for i in 0..(PARALLEL_MIN_FILES + 2) {
            std::fs::write(
                tmp.path().join(format!("a{i}.ts")),
                "import { x } from \"somepkg\";\n",
            )
            .unwrap();
        }
        let Some(_locked) = Locked8c9::new(tmp.path().join(".locked")) else {
            return;
        };
        let scope = crate::walker::WalkScope::new();
        {
            let _guard = scope.enter();
            find_importers_of_file(
                tmp.path(),
                &tmp.path().join("lib.ts"),
                "lib",
                Language::TypeScript,
            )
            .unwrap();
        }
        assert!(names_8c9(&scope.take(), ".locked"));
    }

    #[test]
    fn test_module_matches_python() {
        // Exact match
        assert!(module_matches(
            "services.auth",
            "services.auth",
            Language::Python
        ));

        // Submodule match
        assert!(module_matches(
            "services.auth",
            "services",
            Language::Python
        ));

        // No match
        assert!(!module_matches("utils", "services", Language::Python));

        // Relative import
        assert!(module_matches(".auth", "auth", Language::Python));
    }

    #[test]
    fn test_module_matches_typescript() {
        assert!(module_matches("./utils", "./utils", Language::TypeScript));
        assert!(module_matches("./utils", "utils", Language::TypeScript));
        assert!(module_matches("utils", "./utils", Language::TypeScript));
    }

    // =========================================================================
    // issue #79 (cluster CL-9): Php / Ruby / Lua / Luau imports are
    // PATH-shaped, not dotted-module-shaped, but they fell through to the
    // exact-string-equality `_` fallback arm — so `use App\Models\User;`
    // never matched a basename target, `require_relative '../models/user'`
    // never matched `models/user`, and `require("./nested/module")` never
    // matched `nested/module`.
    // =========================================================================

    #[test]
    fn test_module_matches_php_path_shapes() {
        // FQCN import vs exact query — already worked pre-fix.
        assert!(module_matches(
            "App\\Models\\User",
            "App\\Models\\User",
            Language::Php
        ));
        // Basename target: `tldr importers User --lang php` (the issue repro).
        assert!(module_matches("App\\Models\\User", "User", Language::Php));
        // Path-suffix target; backslash namespaces normalize to slashes.
        assert!(module_matches(
            "App\\Models\\User",
            "Models\\User",
            Language::Php
        ));
        assert!(module_matches(
            "App\\Models\\User",
            "Models/User",
            Language::Php
        ));
        // require/include file paths keep matching.
        assert!(module_matches(
            "config/helpers.php",
            "helpers.php",
            Language::Php
        ));
        // Segment equality only — never substrings or sibling prefixes.
        assert!(!module_matches("App\\Models\\User", "ser", Language::Php));
        assert!(!module_matches(
            "App\\Models\\User",
            "App\\Models\\Post",
            Language::Php
        ));
        assert!(!module_matches(
            "App\\Models\\UserRepository",
            "User",
            Language::Php
        ));
    }

    #[test]
    fn test_module_matches_ruby_path_shapes() {
        // Gem-style requires keep matching exactly.
        assert!(module_matches("json", "json", Language::Ruby));
        // `./`-prefixed requires name the same target as the bare path.
        assert!(module_matches("./helper", "helper", Language::Ruby));
        assert!(module_matches("./lib/util", "lib/util", Language::Ruby));
        // `require_relative` from a sibling directory (the issue repro):
        // `../models/user` must match both the path-suffix and basename
        // queries.
        assert!(module_matches(
            "../models/user",
            "models/user",
            Language::Ruby
        ));
        assert!(module_matches("../models/user", "user", Language::Ruby));
        // Segment equality only — never substrings or sibling prefixes.
        assert!(!module_matches("models/user", "ser", Language::Ruby));
        assert!(!module_matches("models/user", "els/user", Language::Ruby));
    }

    #[test]
    fn test_module_matches_lua_luau_path_shapes() {
        // Relative `require("./nested/module")` must match the bare path
        // (the issue repro) and its basename.
        assert!(module_matches(
            "./nested/module",
            "nested/module",
            Language::Luau
        ));
        assert!(module_matches("nested/module", "module", Language::Luau));
        // Bare module-name requires keep matching exactly.
        assert!(module_matches("socket", "socket", Language::Lua));
        // Segment equality only — never substrings or sibling prefixes.
        assert!(!module_matches("nested/module", "modul", Language::Luau));
        assert!(!module_matches(
            "nested/module",
            "ed/module",
            Language::Luau
        ));
    }

    // =========================================================================
    // doclinks-v1: document languages match by PATH
    // =========================================================================

    #[test]
    fn test_doc_module_matches_exact() {
        assert!(module_matches("a.md", "a.md", Language::Markdown));
        assert!(module_matches("./a.md", "a.md", Language::Markdown));
        assert!(module_matches("a.md#frag", "a.md", Language::Markdown));
        assert!(module_matches("docs/a.md?x=1", "docs/a.md", Language::Html));
        assert!(module_matches("a.xsl", "a.xsl", Language::Xml));
        // Css/Latex arms are wired ahead of the next batch.
        assert!(module_matches("a.css", "a.css", Language::Css));
        assert!(module_matches("a.tex", "a.tex", Language::Latex));
    }

    #[test]
    fn test_doc_module_matches_path_suffix() {
        assert!(module_matches("docs/a/b.md", "a/b.md", Language::Markdown));
        assert!(module_matches("sub/b.md", "b.md", Language::Markdown));
        // Sibling-prefix must NOT match: ab.md is not b.md.
        assert!(!module_matches("ab.md", "b.md", Language::Markdown));
    }

    #[test]
    fn test_doc_module_matches_external_urls_never_match_local() {
        assert!(!module_matches(
            "https://cdn.example.com/b.md",
            "b.md",
            Language::Markdown
        ));
        assert!(module_matches(
            "https://cdn.example.com/b.md",
            "https://cdn.example.com/b.md",
            Language::Markdown
        ));
    }

    #[test]
    fn test_doc_module_matches_empty_after_normalization() {
        assert!(!module_matches("#frag", "#frag", Language::Markdown));
        assert!(!module_matches("", "", Language::Markdown));
    }

    #[test]
    fn test_normalize_doc_path() {
        assert_eq!(normalize_doc_path("./a/b.md"), "a/b.md");
        assert_eq!(normalize_doc_path("././a.md"), "a.md");
        assert_eq!(normalize_doc_path("a.md#frag"), "a.md");
        assert_eq!(normalize_doc_path("a.md?q=1"), "a.md");
        assert_eq!(normalize_doc_path("dir/"), "dir");
        assert_eq!(normalize_doc_path("a.md"), "a.md");
    }

    // extensionless-targets-v1: a sniffed extensionless file joins the
    // importers scan on a doc-language query — a hidden `.bashrc` sourcing
    // `./lib/env.sh` is found by a Text query for `lib/env.sh`, with the
    // sniffed Bash language supplying the `source` edge.
    #[test]
    fn find_importers_probes_sniffed_extensionless_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".bashrc"),
            "#!/bin/bash\nsource ./lib/env.sh\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("lib")).unwrap();
        std::fs::write(dir.path().join("lib/env.sh"), "export TLDR_EDITOR=vim\n").unwrap();

        let report = find_importers(dir.path(), "lib/env.sh", Language::Text).unwrap();
        assert_eq!(report.total, 1, "the sniffed .bashrc must be an importer");
        assert!(report.importers[0].file.ends_with(".bashrc"));
        assert!(report.importers[0].import_statement.contains("source"));
    }

    // =========================================================================
    // issue #79 (cluster CL-9) end-to-end: one fixture per affected language,
    // exercised through `find_importers` the way the CLI drives it.
    // =========================================================================

    /// PHP: `use App\Models\User;` in a controller must be found when the
    /// query is the basename `User` (PSR-4 `app/Models/User.php` layout).
    #[test]
    fn find_importers_matches_php_fqcn_basename_target() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("app/Models")).unwrap();
        std::fs::create_dir_all(dir.path().join("app/Http")).unwrap();
        std::fs::write(
            dir.path().join("app/Models/User.php"),
            "<?php\n\nnamespace App\\Models;\n\nclass User\n{\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("app/Http/UserController.php"),
            "<?php\n\nnamespace App\\Http;\n\nuse App\\Models\\User;\n\nclass UserController\n{\n}\n",
        )
        .unwrap();

        let report = find_importers(dir.path(), "User", Language::Php).unwrap();
        assert_eq!(
            report.total, 1,
            "BUG (issue #79): the FQCN `use App\\Models\\User` must match the \
             basename target `User`, got {:?}",
            report.importers
        );
        assert!(report.importers[0].file.ends_with("UserController.php"));
        assert!(report.importers[0]
            .import_statement
            .contains("App\\Models\\User"));

        // The path-suffix spelling resolves to the same importer.
        let suffix_report = find_importers(dir.path(), "Models/User", Language::Php).unwrap();
        assert_eq!(suffix_report.total, 1);
    }

    /// Ruby: `require_relative '../models/user'` from a sibling directory
    /// must be found by both the path-suffix and the basename query.
    #[test]
    fn find_importers_matches_ruby_require_relative() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("app/models")).unwrap();
        std::fs::create_dir_all(dir.path().join("app/controllers")).unwrap();
        std::fs::write(dir.path().join("app/models/user.rb"), "class User\nend\n").unwrap();
        std::fs::write(
            dir.path().join("app/controllers/users_controller.rb"),
            "require_relative '../models/user'\n\nclass UsersController\nend\n",
        )
        .unwrap();

        let report = find_importers(dir.path(), "models/user", Language::Ruby).unwrap();
        assert_eq!(
            report.total, 1,
            "BUG (issue #79): require_relative '../models/user' must match the \
             `models/user` query, got {:?}",
            report.importers
        );
        assert!(report.importers[0].file.ends_with("users_controller.rb"));

        let basename_report = find_importers(dir.path(), "user", Language::Ruby).unwrap();
        assert_eq!(
            basename_report.total, 1,
            "BUG (issue #79): require_relative basename query `user` must match, \
             got {:?}",
            basename_report.importers
        );
    }

    /// Luau: a relative `require("./nested/module")` must match the bare
    /// `nested/module` query.
    #[test]
    fn find_importers_matches_luau_relative_require() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/nested")).unwrap();
        std::fs::write(
            dir.path().join("src/nested/module.luau"),
            "local M = {}\nreturn M\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("src/main.luau"),
            "local module = require(\"./nested/module\")\n\nreturn module\n",
        )
        .unwrap();

        let report = find_importers(dir.path(), "nested/module", Language::Luau).unwrap();
        assert_eq!(
            report.total, 1,
            "BUG (issue #79): require(\"./nested/module\") must match the \
             `nested/module` query, got {:?}",
            report.importers
        );
        assert!(report.importers[0].file.ends_with("main.luau"));
    }

    #[test]
    fn test_find_import_line() {
        let lines = vec![
            "\"\"\"Module docstring\"\"\"",
            "",
            "from typing import List",
            "from services.auth import authenticate",
            "",
            "def main():",
            "    pass",
        ];

        let (line, stmt) = find_import_line(&lines, "services.auth", true, Language::Python);
        assert_eq!(line, 4);
        assert!(stmt.contains("services.auth"));
    }

    /// TRDD-N0U5G9BD item 1: re-exports (also through `tldr importers`) are
    /// reported at their own line, including a multi-line `} from "./lib"`.
    #[test]
    fn test_find_import_line_ts_reexports() {
        let lines = vec![
            "import { a } from \"./other\";",
            "const z = 1;",
            "export { b } from \"./lib\";",
            "export * from \"./lib2\";",
            "export {",
            "  c,",
            "} from \"./multi\";",
        ];
        assert_eq!(
            find_import_line(&lines, "./lib", true, Language::TypeScript),
            (3, "export { b } from \"./lib\";".to_string())
        );
        assert_eq!(
            find_import_line(&lines, "./lib2", true, Language::JavaScript),
            (4, "export * from \"./lib2\";".to_string())
        );
        assert_eq!(
            find_import_line(&lines, "./multi", true, Language::TypeScript),
            (7, "} from \"./multi\";".to_string())
        );
    }

    /// A specifier that is a prefix of an earlier one (`./lib` after `./lib2`)
    /// is matched as the whole quoted specifier.
    #[test]
    fn test_find_import_line_ts_prefix_sharing_specifiers() {
        let lines = vec![
            "import { a } from \"./lib2\";",
            "export * from './lib2/x';",
            "export { b } from \"./lib\";",
        ];
        assert_eq!(
            find_import_line(&lines, "./lib", true, Language::TypeScript),
            (3, "export { b } from \"./lib\";".to_string())
        );
    }
}
