//! Code structure extraction (spec Section 2.1.2)
//!
//! Extracts functions, classes, methods, and imports from source files.

use std::collections::HashSet;
use std::path::Path;

use rayon::prelude::*;
use tree_sitter::{Node, Tree};

use crate::fs::tree::{collect_files, get_file_tree};
use crate::types::{
    CodeStructure, DefinitionInfo, FileStructure, IgnoreSpec, Language, MethodInfo,
};
use crate::TldrResult;

use super::extract::is_upper_case_name;

/// PERF-2: at or below this file count the fan-out overhead beats the
/// per-file parse savings — stay sequential (same threshold as
/// `search::enriched::enrich_and_deduplicate`).
const PARALLEL_MIN_FILES: usize = 4;

/// PERF-2: at or below this total corpus size (bytes) parsing is cheap
/// enough to stay sequential even above `PARALLEL_MIN_FILES` (a cheap
/// metadata sum taken before the fan-out).
const PARALLEL_MIN_TOTAL_BYTES: u64 = 1024 * 1024;

/// Extract code structure from all files in a directory.
///
/// # Arguments
/// * `root` - Root directory to scan
/// * `language` - Programming language to extract
/// * `max_results` - Maximum number of files (0 = unlimited)
/// * `ignore_spec` - Optional ignore patterns
///
/// # Edge Cases (per spec)
/// - Syntax error in file: Skip file, continue with others
/// - Binary file: Skip silently
/// - Encoding error: UTF-8 lossy fallback
/// - Empty file: Include with empty lists
pub fn get_code_structure(
    root: &Path,
    language: Language,
    max_results: usize,
    ignore_spec: Option<&IgnoreSpec>,
) -> TldrResult<CodeStructure> {
    // typescript-large-file-perf-v1: oversize files are surfaced as
    // a warning + a non-zero `files_skipped` counter on the result,
    // never a hard error. The single-file path returns an empty
    // `files` vec with `files_skipped = 1`; the dir-walk path
    // accumulates them as it iterates.
    let mut warnings: Vec<String> = Vec::new();
    let mut files_skipped: u32 = 0;

    // formats-extension-v1 (2025-09): `.jsonl`/`.ndjson` are streamed ONE
    // JSON document per row (bounded memory — see `ast::jsonl`), so a 2 GB
    // JSONL file is processed with the same peak RAM as a 2 KB one. The
    // structure shape is intentionally empty (JSON has no functions/classes)
    // and the row-health stats ride the additive `jsonl_stream` field.
    if root.is_file() && crate::ast::jsonl::is_jsonl_path(root) {
        let report = crate::ast::jsonl::stream_jsonl(root)?;
        let file_structure = crate::types::FileStructure {
            path: root.to_path_buf(),
            functions: Vec::new(),
            classes: Vec::new(),
            methods: Vec::new(),
            method_infos: Vec::new(),
            imports: Vec::new(),
            definitions: Vec::new(),
        };
        return Ok(CodeStructure {
            root: root.to_path_buf(),
            language: Some(Language::Json),
            files: vec![file_structure],
            files_skipped: 0,
            warnings: Vec::new(),
            jsonl_stream: Some(report.summary),
        });
    }

    // Log batch: `.log` files NEVER go through tree-sitter (no maintained
    // log grammar exists on crates.io — 404 audit), so the whole
    // parse-then-walk machinery is skipped via this early-return, exactly
    // like the JSONL one above. Entries come from the native, streaming
    // scanner in `ast::logs` and map onto `DefinitionInfo` with kind
    // `"entry"`.
    //
    // Why NOT `extract_elements`: that engine walks tree-sitter trees, and
    // Log has no tree — there is nothing for it to walk. `elements.rs` is
    // deliberately untouched (its language match falls through to its code
    // language arm); log entries are emitted here, from the scanner, in
    // source order. The size policy exempts `.log` the same way it exempts
    // `.jsonl` (see `fs::oversize::max_size_for`).
    if root.is_file() && crate::ast::logs::is_log_path(root) {
        let entries = crate::ast::logs::parse_log_file(root)?;
        let definitions = entries.into_iter().map(log_entry_definition).collect();
        let file_structure = crate::types::FileStructure {
            path: root.to_path_buf(),
            functions: Vec::new(),
            classes: Vec::new(),
            methods: Vec::new(),
            method_infos: Vec::new(),
            imports: Vec::new(),
            definitions,
        };
        return Ok(CodeStructure {
            root: root.to_path_buf(),
            language: Some(Language::Log),
            files: vec![file_structure],
            files_skipped: 0,
            warnings: Vec::new(),
            jsonl_stream: None,
        });
    }

    // Plain-text batch: `.txt`/`.text` files NEVER go through tree-sitter
    // (plain text has no syntax, so no grammar can exist — the Log
    // no-grammar precedent, d1992302). The whole parse-then-walk machinery
    // is skipped via this early-return, exactly like the JSONL and Log
    // returns above. Headings come from the heuristic TOC scanner in
    // `ast::toc` and map onto `DefinitionInfo` with kind `"heading"`.
    //
    // Why NOT `extract_elements`: that engine walks tree-sitter trees, and
    // Text has no tree — there is nothing for it to walk. `elements.rs` is
    // deliberately untouched; text headings are emitted here, from the
    // scanner, in source order. Unlike `.log`, `.txt` files keep the
    // STANDARD size policy (the TOC scan holds the whole source in memory —
    // the honest bound — so a giant text file is a skip-with-warning, not a
    // streaming case).
    //
    // extensionless-targets-v1: the predicate no longer keys on the `.txt`
    // path alone — a caller that has RESOLVED the language to Text (the
    // content sniffer's verdict for an extensionless file like `LICENSE`)
    // must take the same native-scanner path, or `tldr structure LICENSE`
    // would report `language: "text"` with zero definitions (the placeholder
    // tree walks to nothing). `.log`/jsonl keep their path-only predicates:
    // the sniffer can never produce Log (its ladder is shebang/xml/Text) and
    // `.jsonl` targets always arrive with their extension.
    //
    // dotfiles-v1: `.env`-family and ignore files are extensionless or
    // unknown-extension text, so they arrive HERE (sniffed/resolved Text) —
    // and their lines are `KEY=value` assignments and glob patterns, not
    // heading-shaped prose, so the TOC scanner's rules are meaningless for
    // them. The dedicated line scanners in `ast::dotfiles` run BEFORE the
    // TOC scan; any other text file keeps the TOC heuristic.
    //
    // sql-schema-scan-v1: `.sql`/`.ddl` join the same ladder (the no-grammar
    // precedent — crates.io publishes only tree-sitter-sql 0.0.2, dead since
    // 2021, so there is no grammar and no Language::Sql variant; the file
    // resolved here as Text through the unknown-extension rule). The native
    // schema-outline scanner in `ast::sqlscan` runs FIRST in this dispatch —
    // its `.sql` extension predicate cannot collide with the dotfile NAME
    // predicates below except for a pathological `.env.sql` hybrid, which
    // reads as a `.sql` document to every other tool and therefore scans as
    // SQL. Plain prose keeps the TOC heuristic.
    if root.is_file() && (crate::ast::toc::is_text_path(root) || language == Language::Text) {
        let source = crate::ast::toc::parse_text_file(root)?;
        let file_name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let definitions = if crate::ast::sqlscan::is_sql_path(root) {
            crate::ast::sqlscan::parse_sql_schema(&source)
        } else if crate::ast::dotfiles::is_env_path(&file_name) {
            crate::ast::dotfiles::parse_env_file(&source)
        } else if crate::ast::dotfiles::is_ignore_path(&file_name) {
            crate::ast::dotfiles::parse_ignore_file(&source)
        // an outline format that yields nothing stays empty: the heading fallback would print its comment lines, secrets included
        } else if let Some(defs) = crate::ast::outline::scan(root, &source) {
            defs
        } else {
            crate::ast::toc::scan_toc(&source)
        };
        let file_structure = crate::types::FileStructure {
            path: root.to_path_buf(),
            functions: Vec::new(),
            classes: Vec::new(),
            methods: Vec::new(),
            method_infos: Vec::new(),
            imports: Vec::new(),
            definitions,
        };
        return Ok(CodeStructure {
            root: root.to_path_buf(),
            language: Some(Language::Text),
            files: vec![file_structure],
            files_skipped: 0,
            warnings: Vec::new(),
            jsonl_stream: None,
        });
    }

    // CSV/TSV batch: `.csv`/`.tsv` files NEVER go through tree-sitter — the
    // only CSV grammar crate on crates.io (`tree-sitter-csv` 1.2.0) is
    // unbuildable (its `cc ~1.0.82` build-dep semver-conflicts with ts 0.25's
    // `cc ^1.2.10`, and its ts-0.20-era exports ship no bridge LanguageFns —
    // audit note in the root Cargo.toml), so the whole parse-then-walk
    // machinery is skipped via this early-return, exactly like the JSONL, Log
    // and Text returns above. The records come from the native, streaming RFC
    // 4180 scanner in `ast::csvscan` (delimiter `,` vs `\t` selected by the
    // extension), which — like `ast::toc`/`ast::sqlscan` — maps its own
    // `DefinitionInfo` rows: one `record` per record plus one `cell` per
    // field of EVERY record under the `CSV_MAX_CELLS` budget (the original
    // header-only cell surface was a documented residual; the deterministic
    // budget keeps a 100 MiB export from emitting millions of cells — full
    // naming/budget semantics in the `ast::csvscan` module docs). A budget
    // truncation surfaces ONE warning through the host `warnings` channel.
    //
    // Why NOT `extract_elements`: that engine walks tree-sitter trees, and
    // Csv/Tsv have no tree — there is nothing for it to walk. `elements.rs`
    // is deliberately untouched; records and cells are emitted here, from the
    // scanner, in source order. Like `.jsonl`/`.log` (and unlike `.txt`),
    // `.csv`/`.tsv` keep NO size cap: the scan streams with a 1 MB buffer
    // (bounded memory — the honest ceiling is the materialised
    // `Vec<CsvRecord>`, see `fs::oversize::max_size_for`).
    if root.is_file() && crate::ast::csvscan::delimiter_for(root).is_some() {
        let delimiter = crate::ast::csvscan::delimiter_for(root).unwrap_or(b',');
        let language = if crate::ast::csvscan::is_csv_path(root) {
            Language::Csv
        } else {
            Language::Tsv
        };
        let records = crate::ast::csvscan::parse_csv_file(root, delimiter)?;
        let (definitions, csv_warnings) =
            crate::ast::csvscan::csv_definitions(&records, crate::ast::csvscan::CSV_MAX_CELLS);
        let file_structure = crate::types::FileStructure {
            path: root.to_path_buf(),
            functions: Vec::new(),
            classes: Vec::new(),
            methods: Vec::new(),
            method_infos: Vec::new(),
            imports: Vec::new(),
            definitions,
        };
        return Ok(CodeStructure {
            root: root.to_path_buf(),
            language: Some(language),
            files: vec![file_structure],
            files_skipped: 0,
            warnings: csv_warnings,
            jsonl_stream: None,
        });
    }

    // OOXML containers (2026-xx): `.docx`/`.xlsx`/`.pptx` are ZIP packages,
    // not tree-sitter files — and deliberately NOT a `Language` variant (the
    // container-is-not-a-language decision is documented at the top of
    // `ast::ooxml`: the container's XML PARTS are the tree-sitter files, and
    // they parse as `Language::Xml` through the shared element walker). The
    // early return keys off the PATH predicate (`is_ooxml_path`), exactly
    // like the JSONL and Log returns above, so it fires before language
    // resolution matters. `Language::from_path` returns `None` for these
    // extensions today and is left untouched.
    //
    // `language: None` is the honest report: a `.json` IS a JSON document
    // (hence `Some(Json)` on that path), but a `.docx` is a PACKAGE, not a
    // document written in a language. Per-part skip warnings (one bloated
    // decompressed part never aborts the container) ride the standard
    // `warnings` channel; `files_skipped` is untouched on success.
    if root.is_file() && crate::ast::ooxml::is_ooxml_path(root) {
        return match crate::ast::ooxml::extract_ooxml(root) {
            Ok((definitions, part_warnings)) => Ok(CodeStructure {
                root: root.to_path_buf(),
                language: None,
                files: vec![FileStructure {
                    path: root.to_path_buf(),
                    functions: Vec::new(),
                    classes: Vec::new(),
                    methods: Vec::new(),
                    method_infos: Vec::new(),
                    imports: Vec::new(),
                    definitions,
                }],
                files_skipped: 0,
                warnings: part_warnings,
                jsonl_stream: None,
            }),
            // Container over the central size policy → the SAME structured
            // skip the single-file arm below produces for oversize source
            // files: re-stat for exact bytes (the error's pre-rounded MB
            // fields would render a KB-scale cap wrong) and emit the shared
            // warning format.
            Err(crate::error::TldrError::FileTooLarge { path, .. }) => {
                files_skipped += 1;
                let (size_bytes, max_bytes) = match crate::fs::oversize::check_size(&path) {
                    crate::fs::oversize::SizeCheck::Oversize {
                        size_bytes,
                        max_bytes,
                        ..
                    } => (size_bytes, max_bytes),
                    // Fallback: the file vanished between the failed
                    // extraction and the warning emission.
                    _ => (0, 0),
                };
                warnings.push(crate::fs::oversize::format_oversize_warning(
                    &path,
                    size_bytes,
                    max_bytes,
                    crate::fs::oversize::is_autogen_file(&path),
                ));
                Ok(CodeStructure {
                    root: root.to_path_buf(),
                    language: None,
                    files: Vec::new(),
                    files_skipped,
                    warnings,
                    jsonl_stream: None,
                })
            }
            // Not-a-zip / missing-main-part propagate as the structured
            // TldrErrors they already are (`ast::ooxml`).
            Err(e) => Err(e),
        };
    }

    // Handle single file case: extract structure directly
    if root.is_file() {
        let parent = root.parent().unwrap_or(root);
        // Single-file callers keep the global parser pool (PERF-2: the
        // thread-local cache only pays off under a multi-thread fan-out).
        match extract_file_structure(root, parent, language, false) {
            Ok((structure, file_warnings)) => {
                // Per-file warnings ride the report's `warnings` (VD-2:
                // embedded-document recursion issues surface here instead
                // of extracting in silence).
                return Ok(CodeStructure {
                    root: root.to_path_buf(),
                    language: Some(language),
                    files: vec![structure],
                    files_skipped: 0,
                    warnings: file_warnings,
                    jsonl_stream: None,
                });
            }
            Err(crate::error::TldrError::FileTooLarge {
                path,
                size_mb: _,
                max_mb: _,
            }) => {
                files_skipped += 1;
                // Re-stat the file so the warning uses the same
                // KB/MB-aware formatter as the rest of the policy
                // (`fs::oversize::format_oversize_warning`). The
                // `size_mb` / `max_mb` fields on `FileTooLarge` are
                // pre-rounded to MB and would render the 512 KB
                // cap as "1MB" — confusing for users.
                let (size_bytes, max_bytes) = match crate::fs::oversize::check_size(&path) {
                    crate::fs::oversize::SizeCheck::Oversize {
                        size_bytes,
                        max_bytes,
                        ..
                    } => (size_bytes, max_bytes),
                    // Fallback: file vanished between the
                    // failed parse and the warning emission.
                    // Use the rounded fields from the error.
                    _ => (0, 0),
                };
                warnings.push(crate::fs::oversize::format_oversize_warning(
                    &path,
                    size_bytes,
                    max_bytes,
                    crate::fs::oversize::is_autogen_file(&path),
                ));
                return Ok(CodeStructure {
                    root: root.to_path_buf(),
                    language: Some(language),
                    files: Vec::new(),
                    files_skipped,
                    warnings,
                    jsonl_stream: None,
                });
            }
            Err(crate::error::TldrError::EncodingError { path, detail }) => {
                // utf16-bom-detection: `from_utf8_lossy` never fails on
                // UTF-16 bytes - it silently yields replacement-character
                // garbage that parses to zero symbols. Skip with a named
                // warning instead of reporting a confidently wrong
                // "zero symbols" result.
                files_skipped += 1;
                warnings.push(crate::fs::skipped_file_warning(&path, detail));
                return Ok(CodeStructure {
                    root: root.to_path_buf(),
                    language: Some(language),
                    files: Vec::new(),
                    files_skipped,
                    warnings,
                    jsonl_stream: None,
                });
            }
            Err(e) => {
                return Err(e);
            }
        }
    }

    // Get file tree filtered by language extensions.
    //
    // language-coverage-fixes-v1 (P4.BUG-N1, P4.BUG-N5): use
    // `scan_extensions()` instead of `extensions()` so:
    //   - C++ scans include `.h` (`tinyxml2.h` next to `tinyxml2.cpp`).
    //   - JS/TS scans include the sibling family (`.tsx` files in mixed
    //     React/Node directories are no longer silently dropped).
    //
    // The downstream parser (`parse_with_path`) routes `.tsx`/`.jsx` to
    // the TSX grammar dialect and `.h` is parsed by the C++ grammar when
    // `language == Language::Cpp` (a strict superset of C decls).
    let extensions: HashSet<String> = language
        .scan_extensions()
        .iter()
        .map(|s| s.to_string())
        .collect();

    let tree = get_file_tree(root, Some(&extensions), true, ignore_spec)?;
    let files = collect_files(&tree, root);

    // PERF-2: parallel fan-out across all cores.
    //
    // The per-file work (read + tree-sitter parse + AST walks) dominates
    // this loop and is embarrassingly parallel. Rayon's `collect` on an
    // indexed parallel iterator preserves input order, so merging the
    // per-file results in `files` order reproduces the sequential output
    // byte-for-byte: `files[]`, `warnings[]` and `files_skipped` keep
    // their exact values and ordering. (`files` itself is already
    // deterministic — `fs::tree` sorts directory children before
    // `collect_files` walks it.)
    //
    // Parser access: the global pool holds its mutex across `set_language`
    // AND the whole `parse()` and `tree_sitter::Parser` is `!Send`, so
    // pool-based parsing would serialize every worker on one lock. The
    // parallel arm therefore parses through the per-thread parser cache
    // (`ast::parser::parse_file_with_lang_threadlocal`); the sequential
    // arm keeps the global pool (small directories, single-file callers).
    //
    // Threshold: sequential when the corpus is small — <= 4 files or
    // <= 1 MB total — where fan-out overhead exceeds the parse savings.
    let total_bytes: u64 = files
        .iter()
        .map(|f| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0))
        .sum();
    // max_results success-quota (FIX-1a): the fan-out deliberately has NO
    // leading `take`. The pre-parallel loop counted only SUCCESSFUL
    // extractions against the quota — a file that failed (oversize, wide
    // encoding, recoverable error) did NOT consume it and the next file
    // still got processed — so the quota can only be applied AFTER
    // extraction, in the ordered merge below. We therefore over-fetch:
    // every candidate is processed and the merge keeps the FIRST
    // `max_results` successful extractions. The trade-off is deliberate:
    // with `--max-results N` the fan-out does more work than the sequential
    // loop strictly needed (files past the quota point are extracted and
    // then dropped), but the quota semantics stay correct regardless of how
    // many leading files fail.
    let results: Vec<TldrResult<(FileStructure, Vec<String>)>> =
        if files.len() > PARALLEL_MIN_FILES && total_bytes > PARALLEL_MIN_TOTAL_BYTES {
            files
                .par_iter()
                .map(|file_path| extract_file_structure(file_path, root, language, true))
                .collect()
        } else {
            files
                .iter()
                .map(|file_path| extract_file_structure(file_path, root, language, false))
                .collect()
        };

    let mut file_structures = Vec::new();

    // Merge in input order. The quota counts SUCCESSFUL extractions only —
    // the same bookkeeping as the sequential loop this replaced: failures
    // BEFORE the quota point surface their skip warning / `files_skipped`
    // counter and leave the quota intact; once `max_results` successes are
    // kept, the remaining results (including everything the over-fetch
    // produced past the quota point) are dropped WITHOUT bookkeeping — the
    // sequential loop never processed past the quota point, so those files
    // contribute no warnings and no skip counts here either.
    for (file_path, result) in files.iter().zip(results) {
        // Apply max_results limit
        if max_results > 0 && file_structures.len() >= max_results {
            break;
        }

        // Try to extract structure, skip on error (per spec edge case handling)
        match result {
            Ok((structure, file_warnings)) => {
                file_structures.push(structure);
                // Per-file warnings (VD-2 embedded-document issues)
                // accumulate on the report like every other skip.
                warnings.extend(file_warnings);
            }
            Err(crate::error::TldrError::FileTooLarge {
                path,
                size_mb,
                max_mb,
            }) => {
                // typescript-large-file-perf-v1: structured skip
                // surfaced via `files_skipped` + `warnings`, mirrors
                // the M-X5/M-Y2 UTF-8-tolerance pattern.
                files_skipped += 1;
                warnings.push(format!(
                    "Skipped {}: {}MB exceeds {}MB cap for {}",
                    path.display(),
                    size_mb,
                    max_mb,
                    if crate::fs::oversize::is_autogen_file(&path) {
                        "auto-generated/minified files"
                    } else {
                        "source files"
                    }
                ));
            }
            Err(crate::error::TldrError::EncodingError { path, detail }) => {
                // utf16-bom-detection: same reasoning as the single-file
                // arm above - surface a named, structured warning
                // instead of an eprintln-only notice.
                files_skipped += 1;
                warnings.push(crate::fs::skipped_file_warning(&path, detail));
            }
            Err(e) => {
                // Log error but continue - recoverable errors per spec
                if e.is_recoverable() {
                    eprintln!("Warning: Skipping {} - {}", file_path.display(), e);
                } else {
                    return Err(e);
                }
            }
        }
    }

    // med-low-schema-cleanup-v1 (N7): when a directory walk yielded zero
    // source files, emit `language: null` and a warning instead of
    // silently defaulting to the requested language. This avoids the
    // misleading shape `{"language":"python","files":[]}` for an empty
    // directory: the user has no way to tell whether the directory is
    // genuinely empty or whether the autodetector picked the wrong
    // language. Mirrors the M-X5/M-Y2/M-Z8 warnings pattern.
    let (out_language, out_warnings) = if file_structures.is_empty() && files_skipped == 0 {
        let mut w = warnings.clone();
        w.push("No source files found in directory".to_string());
        (None, w)
    } else {
        (Some(language), warnings)
    };

    Ok(CodeStructure {
        root: root.to_path_buf(),
        language: out_language,
        files: file_structures,
        files_skipped,
        warnings: out_warnings,
        jsonl_stream: None,
    })
}

/// markup-node-tree-v1: narrow a structure report to its markup element tree
/// down to `max_depth` — keep every definition whose [`DefinitionInfo::depth`]
/// is `None` (no markup-nesting semantics: code-language symbols, inner-CSS
/// `selector`/`at-rule` rows, inner-JS `function`/`class` rows, `key`,
/// `section`, `document`, `entry`, `heading`, `record`, `cell`, sql kinds,
/// …) or whose depth is `Some(d)` with `d <= max_depth`.
///
/// Only the markup `element` rows carry `Some(depth)` (see `ast::elements`,
/// the Depth section), so in practice this trims the XML/HTML/SVG/OOXML
/// element tree: `--max-depth 0` keeps only root-level elements, `1` adds the
/// first nesting level, and so on. Applied AFTER extraction (the walkers stay
/// depth-agnostic), mutating in place; both the CLI's direct-compute path and
/// the daemon's structure handler call it so the two routes agree.
pub fn filter_structure_max_depth(structure: &mut CodeStructure, max_depth: u32) {
    for file in &mut structure.files {
        file.definitions.retain(|d| match d.depth {
            None => true,
            Some(depth) => depth <= max_depth,
        });
    }
}

/// Extract structure from a single file.
///
/// Returns the file's structure PLUS per-file warnings (empty in the common
/// case). The second channel exists for VD-2: embedded-document recursion
/// (foreignObject nesting beyond the depth cap, the virtual-document budget,
/// malformed nested content) must surface in the report's `warnings` instead
/// of being silent. Callers merge the vec into their `CodeStructure.warnings`.
fn extract_file_structure(
    path: &Path,
    root: &Path,
    language: Language,
    use_thread_local_parser: bool,
) -> TldrResult<(FileStructure, Vec<String>)> {
    // p19-secondary-fixes-v1 (BUG-P19-05 + BUG-P19-08): honor the caller-
    // supplied `language` over path-extension detection. Otherwise
    // `tldr structure tinyxml2.h --lang cpp` re-detects `.h` as C and the
    // resulting C-parsed tree misses all the C++ classes (the cpp class
    // extractor walks a tree built by the C grammar, which has different
    // node kinds — `class_specifier` is cpp-only, so the cpp extractor
    // returned ~0 classes).
    // PERF-2: `use_thread_local_parser` is set by the parallel fan-out —
    // the global pool's mutex is held across the whole `parse`, so under
    // rayon it would serialize every worker. Same pipeline, same output;
    // only the parser storage differs.
    let (tree, source, _) = if use_thread_local_parser {
        crate::ast::parser::parse_file_with_lang_threadlocal(path, Some(language))?
    } else {
        crate::ast::parser::parse_file_with_lang(path, Some(language))?
    };

    let relative_path = path.strip_prefix(root).unwrap_or(path).to_path_buf();

    // yaml parses like every other format now (V-YAML, 2026-09): ONE
    // whole-file parse through the vendored int32-row patched grammar
    // (`vendor/tree-sitter-yaml`), any size up to the tree-sitter u32
    // ceiling — the yaml-chunk-v1 splitter and the yaml-native-outline-v1
    // scanner this file used to route around the un-patched grammar's
    // row-32768 int16 overflow are deleted.

    // canonical-function-enumerator-v1: derive `functions` and `methods` from
    // the canonical `extract_file` enumerator so that
    // `sum(files[].functions) + sum(files[].methods)` agrees with
    // `health.summary.functions_analyzed` and `dead.total_functions` on the
    // same input. Class names still come from the legacy AST walk because
    // structure historically emits them as bare strings.
    let module_info =
        super::extract::extract_from_tree(&tree, &source, language, path, Some(root))?;
    let functions: Vec<String> = module_info
        .functions
        .iter()
        .map(|f| f.name.clone())
        .collect();
    let methods: Vec<String> = module_info
        .classes
        .iter()
        .flat_map(|c| c.methods.iter().map(|m| m.name.clone()))
        .collect();

    let classes = extract_classes(&tree, &source, language);
    // PERF-2: imports were extracted TWICE per file — once inside
    // `extract_from_tree` (ast/extract.rs runs the same
    // `extract_imports_from_tree(tree, source, language)` on the same
    // tree/source/language) and again here. The two calls returned the
    // identical `Vec<ImportInfo>`, so reuse the first result; the output
    // is unchanged, one full import walk per file is gone.
    let imports = module_info.imports;
    let mut definitions = extract_definitions(&tree, &source, language);
    // VD-2: the embedded-document recursion's warnings accumulate here and
    // ride the function's warning channel (empty in the common case).
    let mut file_warnings: Vec<String> = Vec::new();

    // element-extraction-v1 (Phase E): formats carry no function/class
    // symbols, so `extract_definitions` comes back EMPTY for JSON/YAML/TOML —
    // and for Bash it misses the one thing bash actually defines. Append the
    // element-level definitions (kind = key / section / document / function,
    // see `ast::elements` for the taxonomy) so structure, the daemon and every
    // downstream consumer receive them through the same `definitions` array.
    // The JSONL early-return above is untouched: streamed rows never reach
    // this path.
    //
    // Bash nuance: the language-agnostic `classify_definition_node` already
    // classifies bash `function_definition` nodes as function-like, so the
    // legacy walk emits them WITHOUT byte spans. The element engine is the
    // canonical emitter for format-tier languages, so drop those legacy
    // copies before appending the element versions (same kind/name/span,
    // plus byte_start/byte_end) — bash never appears twice.
    if language == Language::Bash {
        definitions.retain(|d| d.kind != "function");
    }
    // script-inner-js-v1: the host file's FILE NAME names the virtual
    // documents of embedded inline scripts (`page.html#script-1`) — see
    // `ast::elements`. A non-UTF-8 file name disables the extraction (a
    // nameless host cannot name a virtual document).
    // VD-2: the embedded-document recursion's warnings (foreignObject
    // nesting beyond the depth cap, the virtual-document budget, malformed
    // nested content) ride the file's warning channel onto
    // `CodeStructure.warnings`.
    let host_label = path.file_name().and_then(|n| n.to_str());
    let (element_defs, element_warnings) =
        super::elements::extract_elements_with_warnings(language, &tree, &source, host_label);
    definitions.extend(element_defs);
    file_warnings.extend(element_warnings);

    // schema-unification-v1 BUG-21: derive `method_infos` from `definitions`
    // (which already carry line + signature for kind="method" entries) so
    // overloaded methods with the same name remain distinguishable to JSON
    // consumers. Order is preserved from `definitions` (source order); we do
    // NOT attempt to align indices with the legacy `methods: Vec<String>`
    // field — they are independent views.
    let method_infos: Vec<MethodInfo> = definitions
        .iter()
        .filter(|d| d.kind == "method")
        .map(|d| MethodInfo {
            name: d.name.clone(),
            signature: d.signature.clone(),
            line: d.line_start,
            line_end: d.line_end,
        })
        .collect();

    Ok((
        FileStructure {
            path: relative_path,
            functions,
            classes,
            methods,
            method_infos,
            imports,
            definitions,
        },
        file_warnings,
    ))
}

/// Map a parsed [`crate::ast::logs::LogEntry`] onto the `DefinitionInfo`
/// channel so `tldr structure <file>.log` surfaces entries through the same
/// `files[0].definitions` array every other format uses (log batch).
///
/// - `kind` = `"entry"`.
/// - `name` = the normalized level (`error`/`warn`/`info`/`debug`), or
///   `"entry"` for level-less entries (leading garbage, timestamp-only
///   lines) — see `ast::logs` for the level map.
/// - line/byte spans come straight from the scanner (byte spans are exact,
///   CRLF handled there).
/// - `signature` = the raw timestamp text, or empty when the entry has none
///   — the closest thing a log line has to a signature.
/// - `definition_line` = the entry's first line.
fn log_entry_definition(entry: crate::ast::logs::LogEntry) -> DefinitionInfo {
    DefinitionInfo {
        name: entry.level.unwrap_or_else(|| "entry".to_string()),
        kind: "entry".to_string(),
        line_start: entry.line_start,
        line_end: entry.line_end,
        definition_line: Some(entry.line_start),
        byte_start: Some(entry.byte_start),
        byte_end: Some(entry.byte_end),
        signature: entry.timestamp.unwrap_or_default(),
        container: None,
        depth: None,
    }
}

/// Extract function names from a syntax tree
pub fn extract_functions(tree: &Tree, source: &str, language: Language) -> Vec<String> {
    let mut functions = Vec::new();
    let root = tree.root_node();

    match language {
        Language::Python => extract_python_functions(&root, source, &mut functions, false),
        Language::TypeScript | Language::JavaScript => {
            extract_ts_functions(&root, source, &mut functions, false)
        }
        Language::Go => extract_go_functions(&root, source, &mut functions),
        Language::Rust => extract_rust_functions(&root, source, &mut functions),
        Language::Java => extract_java_functions(&root, source, &mut functions, false),
        Language::C => extract_c_functions(&root, source, &mut functions),
        Language::Cpp => extract_cpp_functions(&root, source, &mut functions),
        Language::Ruby => extract_ruby_functions(&root, source, &mut functions, false),
        Language::Scala => extract_scala_functions(&root, source, &mut functions),
        Language::Kotlin => extract_kotlin_functions(&root, source, &mut functions, false),
        Language::Ocaml => extract_ocaml_functions(&root, source, &mut functions),
        Language::Php => extract_php_functions(&root, source, &mut functions, false),
        Language::Swift => extract_swift_functions(&root, source, &mut functions),
        Language::CSharp => {} // C# has no free functions
        Language::Elixir => extract_elixir_functions(&root, source, &mut functions),
        Language::Lua => extract_lua_functions(&root, source, &mut functions),
        Language::Luau => extract_luau_functions(&root, source, &mut functions),
        // Formats extension (2025-09): data/config/markup documents have no
        // source-code functions. Log files neither — log entries are NOT
        // functions; they surface as `kind: "entry"` definitions from the
        // `ast::logs` scanner via the `get_code_structure` early-return.
        // Markdown joins them (2026-09): headings/code blocks/tables are
        // elements, not functions. Text joins too (plain-text batch): TOC
        // headings are elements from the `ast::toc` scanner via its own
        // early-return. Csv/Tsv join too (CSV/TSV batch): records and
        // per-field cells (under the `ast::csvscan` cell budget) are
        // elements from the `ast::csvscan` scanner via its own early-return.
        Language::Json
        | Language::Yaml
        | Language::Toml
        | Language::Xml
        | Language::Html
        | Language::Css
        | Language::Bash
        | Language::Latex
        | Language::Log
        | Language::Markdown
        | Language::Text
        | Language::Csv
        | Language::Tsv => {}
    }

    functions
}

/// Extract class names from a syntax tree
pub fn extract_classes(tree: &Tree, source: &str, language: Language) -> Vec<String> {
    let mut classes = Vec::new();
    let root = tree.root_node();

    match language {
        Language::Python => extract_python_classes(&root, source, &mut classes),
        Language::TypeScript | Language::JavaScript => {
            extract_ts_classes(&root, source, &mut classes)
        }
        Language::Go => extract_go_structs(&root, source, &mut classes),
        Language::Rust => extract_rust_structs(&root, source, &mut classes),
        Language::Java => extract_java_classes(&root, source, &mut classes),
        Language::C => extract_c_structs(&root, source, &mut classes),
        Language::Cpp => extract_cpp_classes(&root, source, &mut classes),
        Language::Ruby => extract_ruby_classes(&root, source, &mut classes),
        Language::Scala => extract_scala_classes(&root, source, &mut classes),
        Language::Kotlin => extract_kotlin_classes(&root, source, &mut classes),
        Language::Php => extract_php_classes(&root, source, &mut classes),
        Language::Swift => extract_swift_classes(&root, source, &mut classes),
        Language::CSharp => extract_csharp_classes(&root, source, &mut classes),
        Language::Elixir => extract_elixir_classes(&root, source, &mut classes),
        Language::Lua => {}  // Lua has no native classes
        Language::Luau => {} // Luau has no native classes
        _ => {}
    }

    classes
}

/// Extract method names (methods inside classes) from a syntax tree
pub fn extract_methods(tree: &Tree, source: &str, language: Language) -> Vec<String> {
    let mut methods = Vec::new();
    let root = tree.root_node();

    match language {
        Language::Python => extract_python_functions(&root, source, &mut methods, true),
        Language::TypeScript | Language::JavaScript => {
            extract_ts_functions(&root, source, &mut methods, true)
        }
        Language::Go => {} // Go methods are extracted as functions with receivers
        Language::Rust => extract_rust_impl_methods(&root, source, &mut methods),
        Language::Java => extract_java_functions(&root, source, &mut methods, true),
        Language::C => {} // C has no methods
        Language::Cpp => extract_cpp_methods(&root, source, &mut methods),
        Language::Ruby => extract_ruby_functions(&root, source, &mut methods, true),
        Language::Scala => extract_scala_methods(&root, source, &mut methods),
        Language::Kotlin => extract_kotlin_functions(&root, source, &mut methods, true),
        Language::Php => extract_php_functions(&root, source, &mut methods, true),
        Language::Swift => extract_swift_methods(&root, source, &mut methods),
        Language::CSharp => extract_csharp_methods(&root, source, &mut methods),
        Language::Elixir => {} // Elixir has no methods (modules are not OOP classes)
        Language::Lua => {}    // Lua has no methods
        Language::Luau => {}   // Luau has no methods
        _ => {}
    }

    methods
}

// =============================================================================
// Python extraction
// =============================================================================

fn extract_python_functions(
    node: &Node,
    source: &str,
    functions: &mut Vec<String>,
    methods_only: bool,
) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_definition" => {
                // Check if inside a class
                let is_method = is_inside_class(&child);

                if methods_only == is_method {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            }
            "class_definition" => {
                // Recurse into class body for methods
                if let Some(body) = child.child_by_field_name("body") {
                    extract_python_functions(&body, source, functions, methods_only);
                }
            }
            _ => {
                // Recurse into other nodes
                extract_python_functions(&child, source, functions, methods_only);
            }
        }
    }
}

fn extract_python_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "class_definition" {
            if let Some(name_node) = child.child_by_field_name("name") {
                let name = get_node_text(&name_node, source);
                classes.push(name);
            }
        }
        extract_python_classes(&child, source, classes);
    }
}

// =============================================================================
// TypeScript/JavaScript extraction
// =============================================================================

fn extract_ts_functions(
    node: &Node,
    source: &str,
    functions: &mut Vec<String>,
    methods_only: bool,
) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_declaration"
            | "function"
            | "generator_function_declaration"
            | "generator_function" => {
                if !methods_only {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            }
            "function_expression" => {
                // Named function expression: const x = function name() {}
                // Use variable name if inside a variable_declarator, else the function's own name
                if !methods_only {
                    let mut extracted = false;
                    if let Some(parent) = child.parent() {
                        if parent.kind() == "variable_declarator" {
                            if let Some(name_node) = parent.child_by_field_name("name") {
                                let name = get_node_text(&name_node, source);
                                functions.push(name);
                                extracted = true;
                            }
                        }
                    }
                    if !extracted {
                        if let Some(name_node) = child.child_by_field_name("name") {
                            let name = get_node_text(&name_node, source);
                            functions.push(name);
                        }
                    }
                }
            }
            "method_definition" | "method_signature" | "abstract_method_signature" => {
                // VAL-001: `method_signature` covers interface methods and
                // abstract class signatures in some grammar versions;
                // `abstract_method_signature` covers `abstract foo(): void;`
                // inside `abstract class` bodies in tree-sitter-typescript.
                // Both expose the name via the "name" field (property_identifier).
                if methods_only {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            }
            "arrow_function" => {
                // Arrow functions assigned to variables
                if !methods_only {
                    if let Some(parent) = child.parent() {
                        if parent.kind() == "variable_declarator" {
                            if let Some(name_node) = parent.child_by_field_name("name") {
                                let name = get_node_text(&name_node, source);
                                functions.push(name);
                            }
                        }
                    }
                }
            }
            "class_declaration" | "class" => {
                // Recurse into class body for methods
                if let Some(body) = child.child_by_field_name("body") {
                    extract_ts_functions(&body, source, functions, methods_only);
                }
            }
            _ => {
                extract_ts_functions(&child, source, functions, methods_only);
            }
        }
    }
}

fn extract_ts_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "class_declaration" || child.kind() == "class" {
            if let Some(name_node) = child.child_by_field_name("name") {
                let name = get_node_text(&name_node, source);
                classes.push(name);
            }
        }
        extract_ts_classes(&child, source, classes);
    }
}

// =============================================================================
// Go extraction
// =============================================================================

fn extract_go_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "function_declaration" || child.kind() == "method_declaration" {
            if let Some(name_node) = child.child_by_field_name("name") {
                let name = get_node_text(&name_node, source);
                functions.push(name);
            }
        }
        extract_go_functions(&child, source, functions);
    }
}

/// Extract Go struct types as classes.
/// Go uses `type_declaration` containing `type_spec` with a `struct_type` body.
fn extract_go_structs(node: &Node, source: &str, structs: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "type_declaration" {
            // type_declaration contains one or more type_spec children
            let mut inner_cursor = child.walk();
            for inner in child.children(&mut inner_cursor) {
                if inner.kind() == "type_spec" {
                    // Check if it's a struct type (has struct_type child)
                    let mut has_struct = false;
                    let mut type_name = None;
                    let mut spec_cursor = inner.walk();
                    for spec_child in inner.children(&mut spec_cursor) {
                        if spec_child.kind() == "type_identifier" {
                            type_name = Some(get_node_text(&spec_child, source));
                        }
                        if spec_child.kind() == "struct_type"
                            || spec_child.kind() == "interface_type"
                        {
                            has_struct = true;
                        }
                    }
                    if has_struct {
                        if let Some(name) = type_name {
                            structs.push(name);
                        }
                    }
                }
            }
        }
        extract_go_structs(&child, source, structs);
    }
}

// =============================================================================
// Rust extraction
// =============================================================================

fn extract_rust_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "function_item" {
            // Only top-level functions (not inside impl blocks)
            if !is_inside_impl(&child) {
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = get_node_text(&name_node, source);
                    functions.push(name);
                }
            }
        }
        extract_rust_functions(&child, source, functions);
    }
}

fn extract_rust_structs(node: &Node, source: &str, structs: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "struct_item"
            || child.kind() == "enum_item"
            || child.kind() == "trait_item"
        {
            if let Some(name_node) = child.child_by_field_name("name") {
                let name = get_node_text(&name_node, source);
                structs.push(name);
            }
        }
        extract_rust_structs(&child, source, structs);
    }
}

fn extract_rust_impl_methods(node: &Node, source: &str, methods: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "impl_item" {
            // Get methods from impl block
            if let Some(body) = child.child_by_field_name("body") {
                let mut body_cursor = body.walk();
                for item in body.children(&mut body_cursor) {
                    if item.kind() == "function_item" {
                        if let Some(name_node) = item.child_by_field_name("name") {
                            let name = get_node_text(&name_node, source);
                            methods.push(name);
                        }
                    }
                }
            }
        } else if child.kind() == "trait_item" {
            // Get methods from trait definition (declaration_list body)
            let mut trait_cursor = child.walk();
            for trait_child in child.children(&mut trait_cursor) {
                if trait_child.kind() == "declaration_list" {
                    let mut body_cursor = trait_child.walk();
                    for item in trait_child.children(&mut body_cursor) {
                        if item.kind() == "function_item"
                            || item.kind() == "function_signature_item"
                        {
                            if let Some(name_node) = item.child_by_field_name("name") {
                                let name = get_node_text(&name_node, source);
                                methods.push(name);
                            }
                        }
                    }
                }
            }
        }
        extract_rust_impl_methods(&child, source, methods);
    }
}

// =============================================================================
// Java extraction
// =============================================================================

fn extract_java_functions(
    node: &Node,
    source: &str,
    functions: &mut Vec<String>,
    methods_only: bool,
) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "method_declaration" => {
                let is_in_class = is_inside_class(&child);
                if methods_only == is_in_class {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            }
            "constructor_declaration"
                // Constructors are always inside a class, so they are methods
                if methods_only => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            _ => {}
        }
        extract_java_functions(&child, source, functions, methods_only);
    }
}

fn extract_java_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "class_declaration" || child.kind() == "interface_declaration" {
            if let Some(name_node) = child.child_by_field_name("name") {
                let name = get_node_text(&name_node, source);
                classes.push(name);
            }
        }
        extract_java_classes(&child, source, classes);
    }
}

// =============================================================================
// C extraction
// =============================================================================

fn extract_c_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "function_definition" {
            // Get the declarator which contains the function name
            if let Some(declarator) = child.child_by_field_name("declarator") {
                if let Some(name) = extract_c_function_name(&declarator, source) {
                    functions.push(name);
                }
            }
        }
        extract_c_functions(&child, source, functions);
    }
}

/// Extract function name from a C declarator node
/// Handles: function_declarator, pointer_declarator wrapping function_declarator
fn extract_c_function_name(node: &Node, source: &str) -> Option<String> {
    match node.kind() {
        "function_declarator" => {
            // Direct function declarator - get the declarator field which is the identifier
            if let Some(declarator) = node.child_by_field_name("declarator") {
                if declarator.kind() == "identifier" {
                    return Some(get_node_text(&declarator, source));
                } else if declarator.kind() == "parenthesized_declarator" {
                    // Handle (*func_ptr)(args) style
                    return extract_c_function_name(&declarator, source);
                }
            }
        }
        "pointer_declarator" => {
            // int *foo() - recurse into the declarator
            if let Some(declarator) = node.child_by_field_name("declarator") {
                return extract_c_function_name(&declarator, source);
            }
        }
        "identifier" => {
            return Some(get_node_text(node, source));
        }
        _ => {
            // Try children
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if let Some(name) = extract_c_function_name(&child, source) {
                    return Some(name);
                }
            }
        }
    }
    None
}

fn extract_c_structs(node: &Node, source: &str, structs: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "struct_specifier" | "enum_specifier" => {
                // Named struct/enum: struct Foo { ... }
                // Require a body field so we don't emit bare parameter type
                // references (`void foo(struct Bar *b)`) or forward
                // declarations (`struct Bar;`) as struct definitions.
                if child.child_by_field_name("body").is_some() {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        structs.push(name);
                    }
                }
            }
            "type_definition" => {
                // typedef struct { ... } Name;
                // The type_definition contains a struct_specifier (anonymous) and a type_identifier
                let mut has_struct_or_enum = false;
                let mut typedef_name = None;
                let mut inner_cursor = child.walk();
                for inner in child.children(&mut inner_cursor) {
                    // Only count as a new struct/enum definition when the
                    // inner specifier actually has a body. `typedef struct
                    // Existing OtherName;` references an existing type and
                    // must not register `OtherName` as a new struct.
                    if (inner.kind() == "struct_specifier" || inner.kind() == "enum_specifier")
                        && inner.child_by_field_name("body").is_some()
                    {
                        has_struct_or_enum = true;
                    }
                    if inner.kind() == "type_identifier" {
                        typedef_name = Some(get_node_text(&inner, source));
                    }
                }
                if has_struct_or_enum {
                    if let Some(name) = typedef_name {
                        structs.push(name);
                    }
                }
            }
            _ => {}
        }
        extract_c_structs(&child, source, structs);
    }
}

// =============================================================================
// C++ extraction
// =============================================================================

fn extract_cpp_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "function_definition" {
            // Only count as free function if NOT inside a class/struct body AND not an
            // out-of-line member definition (`void Foo::bar() {}` sits at namespace/
            // global scope syntactically, so `is_inside_cpp_class` alone missed it and
            // it was misclassified as a free function `bar`).
            if !is_inside_cpp_class(&child) {
                if let Some(declarator) = child.child_by_field_name("declarator") {
                    if !has_qualified_scope(&declarator) {
                        if let Some(name) = extract_cpp_function_name(&declarator, source) {
                            functions.push(name);
                        }
                    }
                }
            }
        }
        extract_cpp_functions(&child, source, functions);
    }
}

/// Extract function name from a C++ declarator node
/// Handles: function_declarator, qualified_identifier, reference_declarator
fn extract_cpp_function_name(node: &Node, source: &str) -> Option<String> {
    match node.kind() {
        "function_declarator" => {
            if let Some(declarator) = node.child_by_field_name("declarator") {
                return extract_cpp_function_name(&declarator, source);
            }
        }
        "qualified_identifier" | "scoped_identifier" => {
            // namespace::function - get the name part
            if let Some(name) = node.child_by_field_name("name") {
                return Some(get_node_text(&name, source));
            }
            // Fallback: get full qualified name
            return Some(get_node_text(node, source));
        }
        "pointer_declarator" | "reference_declarator" => {
            if let Some(declarator) = node.child_by_field_name("declarator") {
                return extract_cpp_function_name(&declarator, source);
            }
        }
        "identifier" | "field_identifier" | "destructor_name" => {
            return Some(get_node_text(node, source));
        }
        "operator_name" => {
            // operator+ etc.
            return Some(get_node_text(node, source));
        }
        _ => {
            // Try children
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if let Some(name) = extract_cpp_function_name(&child, source) {
                    return Some(name);
                }
            }
        }
    }
    None
}

/// True when a function's declarator resolves to a `Scope::name` qualified/scoped
/// identifier — the syntax used by out-of-line member function definitions
/// (`void Foo::bar() {}`), which are methods of `Foo`, not free functions.
fn has_qualified_scope(node: &Node) -> bool {
    match node.kind() {
        "qualified_identifier" | "scoped_identifier" => true,
        "function_declarator" | "pointer_declarator" | "reference_declarator" => node
            .child_by_field_name("declarator")
            .is_some_and(|d| has_qualified_scope(&d)),
        _ => false,
    }
}

fn extract_cpp_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            // p19-secondary-fixes-v1 (BUG-P19-05): the `structure` cpp
            // extractor previously emitted `enum_specifier` as a class. Fix
            // is enum-vs-class separation. Enums are now captured in
            // `extract_c_structs` (which is also used for cpp file-level
            // structs/enums). Only emit real classes/structs here.
            "class_specifier" | "struct_specifier" => {
                // Prefer the grammar's `name` field; fall back to the first
                // `type_identifier` child (tree-sitter-cpp does NOT always
                // expose `name` as a field on `class_specifier`).
                if let Some(name) = extract_cpp_class_name(&child, source) {
                    classes.push(name);
                    // Recurse INTO the body to pick up nested classes.
                    if let Some(body) = child.child_by_field_name("body") {
                        extract_cpp_classes(&body, source, classes);
                    }
                    continue;
                }
            }
            // p19-secondary-fixes-v1 (BUG-P19-05 + BUG-P19-08): tree-sitter-cpp
            // misparses `class MACRO Name { ... };` as a `function_definition`
            // whose `type` field is a `class_specifier` for `class MACRO`
            // and whose `declarator` is the real class name. Recover that
            // here so the dominant style in tinyxml2.h / Boost / Folly
            // surfaces real classes in `structure` output (the `interface`
            // command already handles this via the inheritance extractor —
            // BUG-P19-08 is the resulting class-count drift between the
            // two pipelines).
            "function_definition" | "declaration" => {
                if let Some(name) = extract_cpp_macro_misparse_class_name(&child, source) {
                    classes.push(name);
                    // p19-secondary-fixes-v1 (BUG-P19-05): recurse into the
                    // misparsed body so inner classes (e.g. `class DynArray`
                    // nested under tinyxml2's `class TINYXML2_LIB StrPair`)
                    // are emitted too. Use the function_definition's body
                    // (compound_statement) or the child class_specifier's
                    // body, whichever is present.
                    if let Some(body) = child.child_by_field_name("body") {
                        extract_cpp_classes(&body, source, classes);
                    } else {
                        // Fallback: scan children for a `compound_statement`.
                        let mut bcursor = child.walk();
                        for c in child.children(&mut bcursor) {
                            if c.kind() == "compound_statement"
                                || c.kind() == "field_declaration_list"
                            {
                                extract_cpp_classes(&c, source, classes);
                                break;
                            }
                        }
                    }
                    continue;
                }
            }
            _ => {}
        }
        extract_cpp_classes(&child, source, classes);
    }
}

/// Pull the class name from a `class_specifier` / `struct_specifier` node.
/// Falls back to the first `type_identifier` child if `name` field is
/// missing (the canonical tree-sitter-cpp shape varies by grammar
/// version).
fn extract_cpp_class_name(node: &Node, source: &str) -> Option<String> {
    if let Some(name_node) = node.child_by_field_name("name") {
        let name = get_node_text(&name_node, source);
        if !name.is_empty() {
            return Some(name);
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "type_identifier" {
            let name = get_node_text(&child, source);
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

/// Recover the real class name from the tree-sitter-cpp misparse of
/// `class MACRO Name [final] [: public Base, ...] { ... };` as
/// `function_definition` / `declaration`. Returns `None` for real function
/// definitions / variable declarations.
///
/// cpp-export-macro-class-name-v2: delegates to the helper shared with
/// `tldr inheritance`, `extract` and `interface`, so `structure` names these
/// classes the same way (the private copy took the `declarator` blindly, which
/// is the LAST base for `class EXP A final : public B`, and treated
/// `struct stat st;` as a class `st`).
fn extract_cpp_macro_misparse_class_name(node: &Node, source: &str) -> Option<String> {
    crate::inheritance::cpp::macro_prefixed_class_name(node, source)
}

/// True when an ancestor of `node` is the misparse of a C++ export-macro class.
///
/// cpp-structure-labels-v1 (TRDD-IR5UHAFK): gates the `declaration`-shaped inline method
/// so the same shape anywhere else is never taken for a method.
fn has_cpp_macro_misparse_ancestor(node: &Node, source: &str) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if matches!(parent.kind(), "function_definition" | "declaration")
            && extract_cpp_macro_misparse_class_name(&parent, source).is_some()
        {
            return true;
        }
        current = parent.parent();
    }
    false
}

/// Extract C++ methods: function_definition nodes inside class/struct bodies.
/// Only counts methods with actual bodies (function_definition), not forward
/// declarations or `= default`/`= delete` stubs.
fn extract_cpp_methods(node: &Node, source: &str, methods: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "class_specifier" | "struct_specifier" => {
                // Look inside the class/struct body (field_declaration_list)
                if let Some(body) = child.child_by_field_name("body") {
                    let mut body_cursor = body.walk();
                    for body_child in body.children(&mut body_cursor) {
                        if body_child.kind() == "function_definition" {
                            // Skip `= default` and `= delete` methods (no real body)
                            if cpp_has_default_or_delete(&body_child) {
                                continue;
                            }
                            // Inline method definition with body: void greet() { ... }
                            if let Some(declarator) = body_child.child_by_field_name("declarator") {
                                if let Some(name) = extract_cpp_function_name(&declarator, source) {
                                    methods.push(name);
                                }
                            }
                        }
                    }
                }
            }
            // why: `extract_cpp_functions` keeps out-of-line member definitions
            // (`void Foo::bar() {}`) out of `functions` via `has_qualified_scope`.
            // Without this arm they were reported nowhere, so a `.cpp` holding only
            // member implementations showed 0 functions and 0 methods.
            "function_definition" if !is_inside_cpp_class(&child) => {
                if let Some(declarator) = child.child_by_field_name("declarator") {
                    if has_qualified_scope(&declarator) {
                        if let Some(name) = extract_cpp_function_name(&declarator, source) {
                            methods.push(name);
                        }
                    }
                }
            }
            _ => {}
        }
        extract_cpp_methods(&child, source, methods);
    }
}

/// Check if a C++ function_definition has `= default` or `= delete` (no real body)
fn cpp_has_default_or_delete(node: &Node) -> bool {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "default_method_clause" || child.kind() == "delete_method_clause" {
            return true;
        }
    }
    false
}

/// Check if a C++ node is inside a class or struct specifier body
fn is_inside_cpp_class(node: &Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "class_specifier" | "struct_specifier" => return true,
            "field_declaration_list" => {
                // field_declaration_list is the body of a class/struct
                if let Some(grandparent) = parent.parent() {
                    if matches!(grandparent.kind(), "class_specifier" | "struct_specifier") {
                        return true;
                    }
                }
            }
            "translation_unit" => return false, // Top-level
            _ => {}
        }
        current = parent.parent();
    }
    false
}

// =============================================================================
// Ruby extraction
// =============================================================================

/// Extract Ruby functions/methods from AST
/// Ruby uses `method` nodes for both top-level functions and class methods.
/// `methods_only` = false: top-level methods only
/// `methods_only` = true: methods inside classes/modules only
fn extract_ruby_functions(
    node: &Node,
    source: &str,
    functions: &mut Vec<String>,
    methods_only: bool,
) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "method" => {
                // Check if this method is inside a class or module
                let is_method = is_inside_ruby_class_or_module(&child);

                if methods_only == is_method {
                    // Get the method name from the identifier child
                    let mut method_cursor = child.walk();
                    for method_child in child.children(&mut method_cursor) {
                        if method_child.kind() == "identifier" {
                            let name = get_node_text(&method_child, source);
                            functions.push(name);
                            break;
                        }
                    }
                }
            }
            "singleton_method" => {
                // def self.method_name or def object.method_name
                // These are class methods (module functions)
                if methods_only {
                    let mut method_cursor = child.walk();
                    for method_child in child.children(&mut method_cursor) {
                        // The name is the second identifier (after "self" or object)
                        if method_child.kind() == "identifier" {
                            let name = get_node_text(&method_child, source);
                            // Skip "self" - we want the method name
                            if name != "self" {
                                functions.push(name);
                                break;
                            }
                        }
                    }
                }
            }
            "class" | "module" => {
                // Recurse into class/module body for methods.
                // In Ruby's tree-sitter grammar, `child_by_field_name("body")`
                // returns the `body_statement` node. We must use only ONE
                // recursion path to avoid double-counting methods.
                let body_found = child.child_by_field_name("body");
                if let Some(body) = body_found {
                    extract_ruby_functions(&body, source, functions, methods_only);
                } else {
                    // Fallback: iterate children for body_statement
                    let mut class_cursor = child.walk();
                    for class_child in child.children(&mut class_cursor) {
                        if class_child.kind() == "body_statement" {
                            extract_ruby_functions(&class_child, source, functions, methods_only);
                        }
                    }
                }
            }
            _ => {
                // Recurse into other nodes
                extract_ruby_functions(&child, source, functions, methods_only);
            }
        }
    }
}

/// Extract Ruby class and module names
fn extract_ruby_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "class" | "module" => {
                // Get the class/module name from the constant child
                let mut class_cursor = child.walk();
                for class_child in child.children(&mut class_cursor) {
                    if class_child.kind() == "constant" || class_child.kind() == "scope_resolution"
                    {
                        let name = get_node_text(&class_child, source);
                        classes.push(name);
                        break;
                    }
                }
            }
            _ => {}
        }
        // Recurse to find nested classes/modules
        extract_ruby_classes(&child, source, classes);
    }
}

/// Check if a Ruby node is inside a class or module definition
fn is_inside_ruby_class_or_module(node: &Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "class" | "module" | "body_statement" => {
                // body_statement alone isn't enough - check if its parent is class/module
                if parent.kind() == "body_statement" {
                    if let Some(grandparent) = parent.parent() {
                        if grandparent.kind() == "class" || grandparent.kind() == "module" {
                            return true;
                        }
                    }
                } else {
                    return true;
                }
            }
            "program" => return false, // Top-level
            _ => {}
        }
        current = parent.parent();
    }
    false
}

// =============================================================================
// Scala extraction
// =============================================================================

/// Extract Scala top-level functions (def inside object, or standalone)
/// Scala uses: function_definition for def foo(...) = ...
fn extract_scala_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_definition" => {
                // Only top-level functions (in objects or at package level)
                // Skip methods inside class/trait definitions
                if !is_inside_scala_class_or_trait(&child) {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            }
            "object_definition" => {
                // Recurse into object body for functions
                if let Some(body) = child.child_by_field_name("body") {
                    extract_scala_functions(&body, source, functions);
                }
            }
            "template_body" => {
                // Recurse into template body
                extract_scala_functions(&child, source, functions);
            }
            _ => {
                // Recurse into other nodes
                extract_scala_functions(&child, source, functions);
            }
        }
    }
}

/// Extract Scala class and trait names (not objects -- objects are singletons, not classes)
fn extract_scala_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "class_definition" | "trait_definition" => {
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = get_node_text(&name_node, source);
                    classes.push(name);
                }
            }
            _ => {}
        }
        // Recurse to find nested classes
        extract_scala_classes(&child, source, classes);
    }
}

/// Extract Scala methods (functions inside class/trait)
fn extract_scala_methods(node: &Node, source: &str, methods: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_definition" => {
                // Only methods inside class/trait definitions
                if is_inside_scala_class_or_trait(&child) {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        methods.push(name);
                    }
                }
            }
            "class_definition" | "trait_definition" => {
                // Recurse into class/trait body for methods
                if let Some(body) = child.child_by_field_name("body") {
                    extract_scala_methods(&body, source, methods);
                }
            }
            "template_body" => {
                // Recurse into template body
                extract_scala_methods(&child, source, methods);
            }
            _ => {
                // Recurse into other nodes
                extract_scala_methods(&child, source, methods);
            }
        }
    }
}

/// Check if a Scala node is inside a class or trait definition (but not object)
fn is_inside_scala_class_or_trait(node: &Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "class_definition" | "trait_definition" => return true,
            "object_definition" => return false, // Object methods are considered functions
            "compilation_unit" => return false,  // Top-level
            _ => {}
        }
        current = parent.parent();
    }
    false
}

// =============================================================================
// Kotlin extraction
// =============================================================================

/// Extract Kotlin functions/methods from AST
/// Kotlin uses `function_declaration` for both top-level functions and class methods.
/// `methods_only` = false: top-level functions only (not inside class/object/interface)
/// `methods_only` = true: methods inside class/object/interface only
fn extract_kotlin_functions(
    node: &Node,
    source: &str,
    functions: &mut Vec<String>,
    methods_only: bool,
) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_declaration" => {
                // Check if inside a class, object, or interface
                let is_method = is_inside_kotlin_class_or_object(&child);

                if methods_only == is_method {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            }
            "class_declaration" | "object_declaration" | "companion_object" => {
                // Recurse into class/object/companion body for methods
                let mut class_cursor = child.walk();
                for class_child in child.children(&mut class_cursor) {
                    if class_child.kind() == "class_body" {
                        extract_kotlin_functions(&class_child, source, functions, methods_only);
                    }
                }
            }
            _ => {
                extract_kotlin_functions(&child, source, functions, methods_only);
            }
        }
    }
}

/// Extract Kotlin class, object, and interface names
fn extract_kotlin_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "class_declaration" | "object_declaration" => {
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = get_node_text(&name_node, source);
                    classes.push(name);
                }
            }
            _ => {}
        }
        extract_kotlin_classes(&child, source, classes);
    }
}

/// Check if a Kotlin node is inside a class, object, or interface definition
fn is_inside_kotlin_class_or_object(node: &Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "class_declaration" | "object_declaration" | "companion_object" => return true,
            "class_body" => {
                // class_body is a container -- check if its parent is a class-like node
                if let Some(grandparent) = parent.parent() {
                    if matches!(
                        grandparent.kind(),
                        "class_declaration" | "object_declaration" | "companion_object"
                    ) {
                        return true;
                    }
                }
            }
            "source_file" => return false, // Top-level
            _ => {}
        }
        current = parent.parent();
    }
    false
}

// =============================================================================
// OCaml extraction
// =============================================================================

/// Extract OCaml function names from AST.
/// OCaml functions are `value_definition` nodes containing `let_binding` children
/// that have `parameter` children (distinguishing functions from value bindings).
/// The function name is in the `pattern` field of the `let_binding`.
fn extract_ocaml_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        if child.kind() == "value_definition" {
            let mut inner_cursor = child.walk();
            for inner in child.children(&mut inner_cursor) {
                if inner.kind() == "let_binding" {
                    // Only extract if it has parameters (i.e., is a function, not a value binding)
                    if ocaml_binding_has_params_simple(&inner) {
                        if let Some(pattern_node) = inner.child_by_field_name("pattern") {
                            let name = get_node_text(&pattern_node, source);
                            // Skip anonymous bindings like `let () = ...`
                            if name != "()" && !name.is_empty() {
                                functions.push(name);
                            }
                        }
                    }
                }
            }
        }
        extract_ocaml_functions(&child, source, functions);
    }
}

/// Check if an OCaml let_binding has parameter children (i.e., is a function definition).
fn ocaml_binding_has_params_simple(node: &Node) -> bool {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "parameter" {
            return true;
        }
    }
    false
}

// =============================================================================
// PHP extraction
// =============================================================================

/// Extract PHP functions/methods from AST
/// PHP uses `function_definition` for standalone functions and `method_declaration` for class methods.
/// `methods_only` = false: top-level functions only
/// `methods_only` = true: methods inside classes only
fn extract_php_functions(
    node: &Node,
    source: &str,
    functions: &mut Vec<String>,
    methods_only: bool,
) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_definition" => {
                // Standalone function: function hello() {}
                // Check if inside a class
                let is_method = is_inside_php_class(&child);

                if methods_only == is_method {
                    // Get the function name
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            }
            "method_declaration" => {
                // Class method: public function greet() {}
                if methods_only {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        functions.push(name);
                    }
                }
            }
            "class_declaration" | "interface_declaration" | "trait_declaration" => {
                // Recurse into class/interface/trait body for methods.
                // In PHP's tree-sitter grammar, the body field IS the declaration_list.
                // Only recurse via one path to avoid double-counting.
                if let Some(body) = child.child_by_field_name("body") {
                    extract_php_functions(&body, source, functions, methods_only);
                } else {
                    // Fallback: look for declaration_list directly
                    let mut class_cursor = child.walk();
                    for class_child in child.children(&mut class_cursor) {
                        if class_child.kind() == "declaration_list" {
                            extract_php_functions(&class_child, source, functions, methods_only);
                        }
                    }
                }
            }
            _ => {
                // Recurse into other nodes
                extract_php_functions(&child, source, functions, methods_only);
            }
        }
    }
}

/// Extract PHP class, interface, and trait names
fn extract_php_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();

    for child in node.children(&mut cursor) {
        match child.kind() {
            "class_declaration" | "interface_declaration" | "trait_declaration" => {
                // Get the class/interface/trait name
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = get_node_text(&name_node, source);
                    classes.push(name);
                }
            }
            _ => {}
        }
        // Recurse to find nested classes (though PHP doesn't support truly nested classes,
        // we still recurse for completeness)
        extract_php_classes(&child, source, classes);
    }
}

/// Check if a PHP node is inside a class, interface, or trait definition
fn is_inside_php_class(node: &Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "class_declaration"
            | "interface_declaration"
            | "trait_declaration"
            | "declaration_list" => {
                // declaration_list alone isn't enough - check if its parent is a class type
                if parent.kind() == "declaration_list" {
                    if let Some(grandparent) = parent.parent() {
                        if matches!(
                            grandparent.kind(),
                            "class_declaration" | "interface_declaration" | "trait_declaration"
                        ) {
                            return true;
                        }
                    }
                } else {
                    return true;
                }
            }
            "program" => return false, // Top-level
            _ => {}
        }
        current = parent.parent();
    }
    false
}

// =============================================================================
// Swift extraction (stubs - pending full implementation)
// =============================================================================

fn extract_swift_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "function_declaration" && !is_inside_class(&child) {
            if let Some(name_node) = child.child_by_field_name("name") {
                let name = get_node_text(&name_node, source);
                functions.push(name);
            }
        }
        extract_swift_functions(&child, source, functions);
    }
}

fn extract_swift_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "class_declaration" || child.kind() == "protocol_declaration" {
            if let Some(name_node) = child.child_by_field_name("name") {
                let name = get_node_text(&name_node, source);
                classes.push(name);
            }
        }
        extract_swift_classes(&child, source, classes);
    }
}

fn extract_swift_methods(node: &Node, source: &str, methods: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_declaration" => {
                if is_inside_class(&child) {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = get_node_text(&name_node, source);
                        methods.push(name);
                    }
                }
            }
            "init_declaration"
                // Swift init() constructors inside classes
                if is_inside_class(&child) => {
                    methods.push("init".to_string());
                }
            _ => {}
        }
        extract_swift_methods(&child, source, methods);
    }
}

// =============================================================================
// C# extraction (stubs - pending full implementation)
// =============================================================================

fn extract_csharp_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "class_declaration" | "interface_declaration" | "struct_declaration" => {
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = get_node_text(&name_node, source);
                    classes.push(name);
                }
            }
            _ => {}
        }
        extract_csharp_classes(&child, source, classes);
    }
}

fn extract_csharp_methods(node: &Node, source: &str, methods: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "method_declaration" => {
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = get_node_text(&name_node, source);
                    methods.push(name);
                }
            }
            "constructor_declaration" => {
                // C# constructors: public Animal(string name) { }
                // The constructor name is an identifier child (same as the class name)
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = get_node_text(&name_node, source);
                    methods.push(name);
                } else {
                    // Fallback: find the first identifier child
                    let mut inner_cursor = child.walk();
                    for inner in child.children(&mut inner_cursor) {
                        if inner.kind() == "identifier" {
                            let name = get_node_text(&inner, source);
                            methods.push(name);
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
        extract_csharp_methods(&child, source, methods);
    }
}

// =============================================================================
// Elixir extraction (stubs - pending full implementation)
// =============================================================================

fn extract_elixir_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "call" {
            // def/defp in Elixir are calls
            let mut inner_cursor = child.walk();
            for inner in child.children(&mut inner_cursor) {
                if inner.kind() == "identifier" {
                    let text = get_node_text(&inner, source);
                    if text == "def" || text == "defp" {
                        // Next sibling should be the function call with name
                        if let Some(args) = inner.next_sibling() {
                            if args.kind() == "arguments" || args.kind() == "call" {
                                if let Some(name_node) = args.child(0) {
                                    if name_node.kind() == "identifier"
                                        || name_node.kind() == "call"
                                    {
                                        let fname = if name_node.kind() == "call" {
                                            if let Some(n) = name_node.child(0) {
                                                get_node_text(&n, source)
                                            } else {
                                                get_node_text(&name_node, source)
                                            }
                                        } else {
                                            get_node_text(&name_node, source)
                                        };
                                        if !functions.contains(&fname) {
                                            functions.push(fname);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        extract_elixir_functions(&child, source, functions);
    }
}

fn extract_elixir_classes(node: &Node, source: &str, classes: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "call" {
            let mut inner_cursor = child.walk();
            for inner in child.children(&mut inner_cursor) {
                if inner.kind() == "identifier" {
                    let text = get_node_text(&inner, source);
                    if text == "defmodule" {
                        if let Some(args) = inner.next_sibling() {
                            if let Some(name_node) = args.child(0) {
                                let name = get_node_text(&name_node, source);
                                classes.push(name);
                            }
                        }
                    }
                }
            }
        }
        extract_elixir_classes(&child, source, classes);
    }
}

// =============================================================================
// Lua extraction (stubs - pending full implementation)
// =============================================================================

fn extract_lua_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_declaration" => {
                // Handles: function foo(), local function foo(),
                //          function Table.method(), function Table:method()
                if let Some(name) = extract_lua_function_name(&child, source) {
                    functions.push(name);
                }
                // Don't recurse into function_declaration children (no nested functions to find)
                continue;
            }
            "variable_declaration" => {
                // Handles: local foo = function() end
                // Structure: variable_declaration > [local] assignment_statement >
                //   variable_list > identifier + expression_list > function_definition
                extract_lua_variable_function(&child, source, functions);
                // Don't recurse -- we already looked inside via extract_lua_variable_function
                continue;
            }
            "assignment_statement" => {
                // Handles: foo = function() end (without local, at top level)
                extract_lua_assignment_function(&child, source, functions);
                continue;
            }
            _ => {}
        }
        extract_lua_functions(&child, source, functions);
    }
}

/// Extract function name from a Lua function_declaration node.
/// Handles: identifier (simple name), dot_index_expression (Table.method),
/// method_index_expression (Table:method)
fn extract_lua_function_name(node: &Node, source: &str) -> Option<String> {
    // Try field name first
    if let Some(name_node) = node.child_by_field_name("name") {
        let name = get_node_text(&name_node, source);
        return Some(name);
    }
    // Fallback: iterate children for identifier/dot_index_expression/method_index_expression
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "identifier" => {
                let name = get_node_text(&child, source);
                // Skip keywords
                if name != "function" && name != "local" && name != "end" {
                    return Some(name);
                }
            }
            "dot_index_expression" | "method_index_expression" => {
                // Table.method or Table:method -- extract the last identifier (method name)
                if let Some(field) = child.child_by_field_name("field") {
                    return Some(get_node_text(&field, source));
                }
                // Fallback: get the last identifier child
                let mut inner_cursor = child.walk();
                let mut last_ident = None;
                for inner in child.children(&mut inner_cursor) {
                    if inner.kind() == "identifier" {
                        last_ident = Some(get_node_text(&inner, source));
                    }
                }
                return last_ident;
            }
            _ => {}
        }
    }
    None
}

/// Extract function from a variable_declaration like: local foo = function() end
fn extract_lua_variable_function(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "assignment_statement" {
            extract_lua_assignment_function(&child, source, functions);
        }
    }
}

/// Extract function from an assignment_statement if RHS is function_definition
fn extract_lua_assignment_function(node: &Node, source: &str, functions: &mut Vec<String>) {
    // Check if the expression_list contains a function_definition
    let mut has_function_def = false;
    let mut inner_cursor = node.walk();
    for inner in node.children(&mut inner_cursor) {
        if inner.kind() == "expression_list" {
            let mut expr_cursor = inner.walk();
            for expr in inner.children(&mut expr_cursor) {
                if expr.kind() == "function_definition" {
                    has_function_def = true;
                    break;
                }
            }
        }
    }
    if !has_function_def {
        return;
    }
    // Get the variable name from variable_list
    let mut inner_cursor2 = node.walk();
    for inner in node.children(&mut inner_cursor2) {
        if inner.kind() == "variable_list" {
            if let Some(name_node) = inner.child(0) {
                if name_node.kind() == "identifier" {
                    functions.push(get_node_text(&name_node, source));
                    return;
                }
            }
        }
    }
}

// =============================================================================
// Luau extraction (stubs - pending full implementation)
// =============================================================================

fn extract_luau_functions(node: &Node, source: &str, functions: &mut Vec<String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "function_declaration" | "local_function" => {
                if let Some(name_node) = child.child_by_field_name("name") {
                    let name = get_node_text(&name_node, source);
                    functions.push(name);
                }
            }
            _ => {}
        }
        extract_luau_functions(&child, source, functions);
    }
}

// =============================================================================
// Definition extraction (DefinitionInfo population)
// =============================================================================

/// Extract all definitions (functions, classes, structs, methods) from a syntax tree
/// as `DefinitionInfo` entries with line ranges and signatures.
///
/// This walks the tree-sitter AST recursively and classifies nodes as function-like
/// or class-like, mirroring the logic in `search/enriched.rs::classify_node`.
fn extract_definitions(tree: &Tree, source: &str, language: Language) -> Vec<DefinitionInfo> {
    extract_definition_entries(tree, source, language)
        .into_iter()
        .map(|entry| entry.info)
        .collect()
}

/// A canonical [`DefinitionInfo`] paired with the tree-sitter node it was
/// extracted from.
///
/// The unified definition walk (`collect_definition_entries`) is the single
/// source of truth for WHAT is defined in a file — it recurses through every
/// wrapper (TS/JS `export_statement`, OCaml/Scala package/module nesting,
/// Ruby nested classes, C/C++ ERROR misparse wrappers) and classifies each
/// node via `classify_definition_node`. Consumers that need
/// language-specific enrichment beyond the `DefinitionInfo` fields (doc
/// strings, per-class method lists, visibility modifiers, …) borrow the node
/// to run their own extractors against the SAME definition set, instead of
/// keeping a second, weaker walker alive (tldr-cli `interface` did exactly
/// that and dropped export-wrapped / nested classes — issue #78).
pub struct DefinitionEntry<'tree> {
    /// The canonical definition record (name, kind, spans, signature).
    pub info: DefinitionInfo,
    /// The tree-sitter node the record was extracted from.
    pub node: Node<'tree>,
}

/// Run the unified definition walk over a pre-parsed tree, returning each
/// definition paired with its node.
///
/// Single-file, in-memory entry point over the exact machinery
/// [`get_code_structure`] uses (same walk, same classification, same
/// region semantics) — see [`DefinitionEntry`] for why the node rides along.
pub fn extract_definition_entries<'tree>(
    tree: &'tree Tree,
    source: &str,
    language: Language,
) -> Vec<DefinitionEntry<'tree>> {
    let mut entries: Vec<DefinitionEntry> = Vec::new();
    let mut claimed: HashSet<usize> = HashSet::new();
    collect_definition_entries(
        tree.root_node(),
        source,
        language,
        &mut entries,
        &mut claimed,
    );
    // One numbering implementation for `kind == "call"` names: apply it to
    // the infos and copy back (zip is order-stable and only names move).
    let mut infos: Vec<DefinitionInfo> = entries.iter().map(|e| e.info.clone()).collect();
    disambiguate_call_names(&mut infos);
    for (entry, info) in entries.iter_mut().zip(infos) {
        entry.info = info;
    }
    entries
}

/// Make `kind: "call"` names unique within a file by appending `#2`, `#3`, … in source order.
///
/// Necessary because a name derived from a callee is not unique by construction: one line of real
/// code, `Promise.race([closed.then(() => true), sleep(5000).then(() => false)])`, yields two
/// distinct `then` regions. Anything that looks a definition up BY NAME — `fastedit edit --replace`
/// resolves first-match-wins with no ambiguity check — would silently edit the wrong one.
///
/// Scoped to `"call"` entries ON PURPOSE, and this is what keeps the two collectors in agreement:
/// `ast::extractor` and `search::enriched` emit DIFFERENT non-call sets (only the former has
/// `method_signature`, constants, fields), so numbering over all kinds would drift between the
/// cached and uncached search paths. Over the call subset alone, both see the same sequence.
pub(crate) fn disambiguate_call_names(definitions: &mut [DefinitionInfo]) {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for def in definitions.iter_mut().filter(|d| d.kind == "call") {
        let count = seen.entry(def.name.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            def.name = format!("{}#{}", def.name, count);
        }
    }
}

/// Recursively collect definition entries from a tree-sitter AST.
fn collect_definition_entries<'tree>(
    node: Node<'tree>,
    source: &str,
    language: Language,
    entries: &mut Vec<DefinitionEntry<'tree>>,
    // cpp-structure-labels-v1: node ids of top-level C++ functions that are later
    // members of a misparsed export-macro class (labelled `method`).
    claimed: &mut HashSet<usize>,
) {
    let kind = node.kind();

    // Elixir: def/defp/defmodule are macro calls parsed as "call" nodes.
    // Handle them specially before the generic path.
    if language == Language::Elixir && kind == "call" {
        if let Some(def_info) = try_elixir_call_definition(node, source) {
            entries.push(DefinitionEntry {
                info: def_info,
                node,
            });
        }
    }

    // anonymous-callback-definitions-v1: an anonymous callable passed to a call
    // (`suiteSetup(async function () {…})`, `it "x" do … end`, `http.HandleFunc("/", func(){…})`)
    // owns a real, multi-line region of the file — but it has no `name` field, so
    // `get_definition_node_name` returns None below and the generic path DROPS it after having
    // already classified it as a function. That hole hides every test body in mocha/jest/RSpec/
    // ExUnit, every route handler, and every trailing-lambda DSL block from `structure`, which is
    // what an agent reads to decide which lines to open. Named from the enclosing call so the
    // region is addressable; see `try_callback_call_definition`.
    if let Some(def_info) = try_callback_call_definition(node, source, language) {
        entries.push(DefinitionEntry {
            info: def_info,
            node,
        });
    }

    // Constants: detect const/static/UPPER_CASE assignments across languages.
    // cross-cutting-and-clear-fix-bugs-v1 (P18.Pattern-B): track whether
    // this node was already emitted as a constant. If so, suppress the
    // field emission below — Java's `private static final String FOO = ...;`
    // is BOTH a constant (by `static final` + UPPER_CASE) AND a field
    // (by structural class-scope position), and the previous code emitted
    // it twice with different `kind` values.
    let mut emitted_as_constant = false;
    if let Some(const_def) = try_constant_definition(node, source, language) {
        entries.push(DefinitionEntry {
            info: const_def,
            node,
        });
        emitted_as_constant = true;
    }

    // cpp-export-macro-class-name-v2 (WHY): tree-sitter-cpp misparses
    // `class MACRO Name : public Base {..};` as a function_definition (or, with
    // several bases, a declaration) whose `type` is the bodyless `class MACRO`
    // specifier. Left alone, `definitions[]` listed the real class as a
    // `function` and the export macro as a `class`. The misparse node is the
    // class (named by the shared inheritance helper, the same one `classes[]`,
    // `extract`, `interface` and `inheritance` use) and its `class MACRO`
    // specifier is not a definition.
    let cpp_macro_class: Option<String> =
        if language == Language::Cpp && matches!(kind, "function_definition" | "declaration") {
            extract_cpp_macro_misparse_class_name(&node, source)
        } else {
            None
        };
    let is_cpp_macro_specifier = language == Language::Cpp
        && matches!(kind, "class_specifier" | "struct_specifier")
        && node.parent().is_some_and(|p| {
            matches!(p.kind(), "function_definition" | "declaration")
                && p.child_by_field_name("type")
                    .is_some_and(|t| t.id() == node.id())
                && extract_cpp_macro_misparse_class_name(&p, source).is_some()
        });
    let (mut is_func, mut is_class) = classify_definition_node(kind, language);
    if cpp_macro_class.is_some() {
        is_func = false;
        is_class = true;
    }
    if is_cpp_macro_specifier {
        is_func = false;
        is_class = false;
    }
    // cpp-structure-labels-v1 (TRDD-IR5UHAFK) WHY: in `class API W : public B { public:
    // void Run() {..} void Stop() {..} };` tree-sitter reads `Run` (the first member with a
    // body after an access label) as a `declaration` with an `initializer_list` body, so it
    // got no definition at all, and the first `}` closes the misparse so `Stop` and later
    // members become top-level `function_definition`s labelled `function`. Both use the
    // call-graph matchers for the same shapes; nothing else in a file is taken in.
    use crate::callgraph::languages::cpp::CppHandler;
    let cpp_misparse_method: Option<String> =
        if language == Language::Cpp && kind == "declaration" && cpp_macro_class.is_none() {
            CppHandler::misparse_inline_method(&node, source.as_bytes())
                .map(|(name, _body)| name)
                .filter(|_| has_cpp_macro_misparse_ancestor(&node, source))
        } else {
            None
        };
    if cpp_misparse_method.is_some() {
        is_func = true;
    }
    if cpp_macro_class.is_some() {
        for member in CppHandler::macro_class_later_members(&node, source.as_bytes()) {
            claimed.insert(member.id());
        }
    }

    // VAL-001: In C, `struct_specifier` / `enum_specifier` without a `body`
    // field is a bare type reference (parameter type like `struct sockaddr *a`,
    // forward declaration, or sizeof expression) — NOT a definition. Guard
    // here rather than in classify_definition_node because classify takes a
    // `&str` kind without access to node fields.
    let is_bodyless_c_specifier = is_class
        && matches!(kind, "struct_specifier" | "enum_specifier")
        && node.child_by_field_name("body").is_none();

    if (is_func || is_class) && !is_bodyless_c_specifier {
        if let Some(name) = cpp_macro_class
            .clone()
            .or_else(|| cpp_misparse_method.clone())
            .or_else(|| get_definition_node_name(node, source, language))
        {
            // symbol-fidelity-v1: `line_start` is the first line of the
            // symbol's ATTACHED trivia region (decorators/attributes/contiguous
            // doc comments — wrapper climb + strict no-blank-line sibling
            // walk), not the bare declaration row.
            let (start_row, end_row) = compute_region_span(node, source, language);
            let line_start = start_row as u32 + 1; // 1-indexed
            let line_end = end_row as u32 + 1;

            // definition_line (additive): the declaration-keyword line BEFORE
            // trivia extension — the attribution line (issue #81).
            let definition_line = declaration_start_row(node) as u32 + 1;

            // Extract signature: skip doc comments/attributes, use actual def line
            let signature = extract_def_signature(node, source);

            let entry_kind = if cpp_macro_class.is_some() {
                // cpp-export-macro-class-name-v2: the misparse node itself is not a
                // `*_specifier`; its `type` field says class or struct.
                if node
                    .child_by_field_name("type")
                    .is_some_and(|t| t.kind() == "struct_specifier")
                {
                    "struct"
                } else {
                    "class"
                }
            } else if is_class {
                match kind {
                    "struct_item" | "struct_definition" | "struct_specifier" => "struct",
                    "enum_item" => "enum",
                    "trait_item" => "trait",
                    "interface_declaration" => "interface",
                    "module" => "module",
                    _ => "class",
                }
            } else {
                // Check if inside a class/impl => method
                // cpp-structure-labels-v1: `claimed` holds the later members of a
                // misparsed macro class, hoisted to top level (see that block above).
                if is_inside_class_or_impl(&node, source, language) || claimed.contains(&node.id())
                {
                    "method"
                } else if is_go_method_with_receiver(&node, language) {
                    // cross-language-extraction-v2 P2.BUG-1: Go methods are
                    // declared with a receiver (`func (r *T) Foo()`), not
                    // lexically inside a class/struct body. Detect via the
                    // tree-sitter `method_declaration` node kind which is only
                    // emitted when a receiver is present (regular functions
                    // emit `function_declaration`).
                    "method"
                } else {
                    "function"
                }
            };

            entries.push(DefinitionEntry {
                info: DefinitionInfo {
                    name,
                    kind: entry_kind.to_string(),
                    line_start,
                    line_end,
                    definition_line: Some(definition_line),
                    // element-extraction-v1: byte spans are format-element-only
                    // for now (`ast::elements`); code languages keep None.
                    byte_start: None,
                    byte_end: None,
                    signature,
                    container: None,
                    depth: None,
                },
                node,
            });
        }
    }

    // VAL-004: Class-scope field/property declarations emit with kind="field".
    // cross-cutting-and-clear-fix-bugs-v1 (P18.Pattern-B): skip if the
    // same node was already emitted as a constant (Java
    // `private static final FOO = ...`).
    if !emitted_as_constant {
        if let Some(field_defs) = try_field_definition(node, source, language) {
            for field_def in field_defs {
                entries.push(DefinitionEntry {
                    info: field_def,
                    node,
                });
            }
        }
    }

    // Recurse into children
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_definition_entries(child, source, language, entries, claimed);
    }
}

/// Try to classify a tree-sitter node as a constant definition.
///
/// Returns `Some(DefinitionInfo)` with `kind: "constant"` if the node represents a
/// module-level constant. Uses explicit `const`/`static`/`final` keywords for languages
/// that have them, and UPPER_CASE naming convention for Python/JS/TS/Ruby/C/C++.
fn try_constant_definition(node: Node, source: &str, language: Language) -> Option<DefinitionInfo> {
    let kind = node.kind();

    match language {
        Language::Python => {
            // UPPER_CASE = value (at module level: expression_statement → assignment)
            if kind != "expression_statement" {
                return None;
            }
            let inner = node.child(0)?;
            if inner.kind() != "assignment" {
                return None;
            }
            let left = inner.child_by_field_name("left")?;
            if left.kind() != "identifier" {
                return None;
            }
            let name = get_node_text(&left, source);
            if !is_upper_case_name(&name) {
                return None;
            }
            Some(make_constant_def(node, name, source))
        }

        Language::Rust => {
            // const_item: `const NAME: Type = value;`
            // static_item: `static NAME: Type = value;`
            if kind != "const_item" && kind != "static_item" {
                return None;
            }
            let name = node
                .child_by_field_name("name")
                .map(|n| get_node_text(&n, source))?;
            Some(make_constant_def(node, name, source))
        }

        Language::Go => {
            // const_spec inside const_declaration (individual constant in a group)
            if kind != "const_spec" {
                return None;
            }
            let name = node
                .child_by_field_name("name")
                .map(|n| get_node_text(&n, source))?;
            Some(make_constant_def(node, name, source))
        }

        Language::TypeScript | Language::JavaScript => {
            // `const UPPER_CASE = ...` (also found inside `export const ...` via recursion)
            if kind != "lexical_declaration" {
                return None;
            }
            let decl_text = get_node_text(&node, source);
            if !decl_text.starts_with("const ") {
                return None;
            }
            let mut cursor = node.walk();
            let declarator = node
                .children(&mut cursor)
                .find(|c| c.kind() == "variable_declarator")?;
            let name = declarator
                .child_by_field_name("name")
                .map(|n| get_node_text(&n, source))?;
            if !is_upper_case_name(&name) {
                return None;
            }
            Some(make_constant_def(node, name, source))
        }

        Language::C | Language::Cpp => {
            match kind {
                "preproc_def" => {
                    // #define UPPER_CASE value
                    let mut cursor = node.walk();
                    let ident = node
                        .children(&mut cursor)
                        .find(|c| c.kind() == "identifier")?;
                    let name = get_node_text(&ident, source);
                    if !is_upper_case_name(&name) {
                        return None;
                    }
                    Some(make_constant_def(node, name, source))
                }
                "declaration" => {
                    // const/constexpr TYPE UPPER_CASE = value;
                    let mut cursor = node.walk();
                    let has_const = node.children(&mut cursor).any(|c| {
                        if c.kind() != "type_qualifier" {
                            return false;
                        }
                        let text = get_node_text(&c, source);
                        text == "const" || (language == Language::Cpp && text == "constexpr")
                    });
                    if !has_const {
                        return None;
                    }
                    let mut cursor2 = node.walk();
                    let init_decl = node
                        .children(&mut cursor2)
                        .find(|c| c.kind() == "init_declarator")?;
                    let decl = init_decl.child_by_field_name("declarator")?;
                    let name = get_node_text(&decl, source);
                    if !is_upper_case_name(&name) {
                        return None;
                    }
                    Some(make_constant_def(node, name, source))
                }
                _ => None,
            }
        }

        Language::Ruby => {
            // CONSTANT = value (LHS is a `constant` node in tree-sitter-ruby)
            if kind != "assignment" {
                return None;
            }
            let mut cursor = node.walk();
            let const_node = node
                .children(&mut cursor)
                .find(|c| c.kind() == "constant")?;
            let name = get_node_text(&const_node, source);
            Some(make_constant_def(node, name, source))
        }

        Language::Java => {
            // static final fields: `public static final TYPE NAME = value;`
            if kind != "field_declaration" {
                return None;
            }
            let mut cursor = node.walk();
            let modifiers = node
                .children(&mut cursor)
                .find(|c| c.kind() == "modifiers")?;
            let mod_text = get_node_text(&modifiers, source);
            if !mod_text.contains("static") || !mod_text.contains("final") {
                return None;
            }
            let mut cursor2 = node.walk();
            let declarator = node
                .children(&mut cursor2)
                .find(|c| c.kind() == "variable_declarator")?;
            let name = declarator
                .child_by_field_name("name")
                .map(|n| get_node_text(&n, source))?;
            Some(make_constant_def(node, name, source))
        }

        Language::Kotlin => {
            // top-level val/const val declarations
            // tree-sitter-kotlin-ng: property_declaration
            if kind != "property_declaration" {
                return None;
            }
            let text = get_node_text(&node, source);
            if !text.starts_with("val ") && !text.starts_with("const val ") {
                return None;
            }
            // Only UPPER_CASE or const val
            let mut cursor = node.walk();
            let var_decl = node
                .children(&mut cursor)
                .find(|c| c.kind() == "variable_declaration")?;
            let name_node = if let Some(n) = var_decl.child_by_field_name("name") {
                Some(n)
            } else {
                let mut vc = var_decl.walk();
                let found = var_decl
                    .children(&mut vc)
                    .find(|c| c.kind() == "simple_identifier" || c.kind() == "identifier");
                found
            };
            let name = name_node.map(|n| get_node_text(&n, source))?;
            if !text.starts_with("const val ") && !is_upper_case_name(&name) {
                return None;
            }
            Some(make_constant_def(node, name, source))
        }

        Language::Swift => {
            // `let` declarations at module level
            if kind != "property_declaration" {
                return None;
            }
            // VAL-004: class-scope `let`/`var` are fields, not module
            // constants — skip to avoid emitting duplicate definitions.
            if let Some(parent) = node.parent() {
                if matches!(
                    parent.kind(),
                    "class_body" | "enum_body" | "protocol_body" | "struct_body"
                ) {
                    return None;
                }
            }
            let text = get_node_text(&node, source);
            if !text.starts_with("let ") {
                return None;
            }
            let name_node = if let Some(n) = node.child_by_field_name("name") {
                Some(n)
            } else {
                let mut cursor = node.walk();
                let found = node.children(&mut cursor).find(|c| {
                    c.kind() == "pattern"
                        || c.kind() == "simple_identifier"
                        || c.kind() == "identifier"
                });
                found
            };
            let name_node = name_node?;
            let name = get_node_text(&name_node, source);
            // Skip if name looks like a destructuring pattern
            if name.contains('(') || name.contains('{') {
                return None;
            }
            Some(make_constant_def(node, name, source))
        }

        Language::CSharp => {
            // const fields: `public const TYPE NAME = value;`
            if kind != "field_declaration" {
                return None;
            }
            let mut cursor = node.walk();
            let has_const = node
                .children(&mut cursor)
                .any(|c| c.kind() == "modifier" && get_node_text(&c, source) == "const");
            if !has_const {
                return None;
            }
            let mut cursor2 = node.walk();
            let var_decl = node
                .children(&mut cursor2)
                .find(|c| c.kind() == "variable_declaration")?;
            let mut cursor3 = var_decl.walk();
            let declarator = var_decl
                .children(&mut cursor3)
                .find(|c| c.kind() == "variable_declarator")?;
            let name = declarator
                .child_by_field_name("name")
                .or_else(|| declarator.child(0))
                .map(|n| get_node_text(&n, source))?;
            Some(make_constant_def(node, name, source))
        }

        Language::Scala => {
            // val UPPER_CASE = value
            if kind != "val_definition" {
                return None;
            }
            let name_node = if let Some(n) = node.child_by_field_name("pattern") {
                Some(n)
            } else {
                let mut cursor = node.walk();
                let found = node
                    .children(&mut cursor)
                    .find(|c| c.kind() == "identifier");
                found
            };
            let name_node = name_node?;
            let name = get_node_text(&name_node, source);
            if !is_upper_case_name(&name) {
                return None;
            }
            Some(make_constant_def(node, name, source))
        }

        Language::Php => {
            // const NAME = value; or define('NAME', value);
            if kind != "const_declaration" {
                return None;
            }
            let mut cursor = node.walk();
            let element = node
                .children(&mut cursor)
                .find(|c| c.kind() == "const_element")?;
            let name = element
                .child_by_field_name("name")
                .or_else(|| element.child(0))
                .map(|n| get_node_text(&n, source))?;
            Some(make_constant_def(node, name, source))
        }

        Language::Elixir => {
            // @module_attribute: `@attr value`
            if kind != "unary_operator" {
                return None;
            }
            let text = get_node_text(&node, source);
            if !text.starts_with('@') {
                return None;
            }
            let mut cursor = node.walk();
            let ident = node
                .children(&mut cursor)
                .find(|c| c.kind() == "identifier")?;
            let name = format!("@{}", get_node_text(&ident, source));
            // Skip common non-constant attributes
            if name == "@doc" || name == "@moduledoc" || name == "@spec" || name == "@type" {
                return None;
            }
            Some(make_constant_def(node, name, source))
        }

        Language::Lua | Language::Luau | Language::Ocaml => None,
        // Formats extension: no constants in data/config/markup documents;
        // log entries carry no constants either; markdown documents
        // neither; plain text neither; CSV/TSV records neither.
        Language::Json
        | Language::Yaml
        | Language::Toml
        | Language::Xml
        | Language::Html
        | Language::Css
        | Language::Bash
        | Language::Latex
        | Language::Log
        | Language::Markdown
        | Language::Text
        | Language::Csv
        | Language::Tsv => None,
    }
}

/// Build a `DefinitionInfo` with `kind: "constant"` from a node and its name.
/// Uses the full node span for `line_start`/`line_end` and the first line for `signature`.
fn make_constant_def(node: Node, name: String, source: &str) -> DefinitionInfo {
    let line_start = node.start_position().row as u32 + 1;
    let line_end = node.end_position().row as u32 + 1;
    let sig_start = node.start_byte();
    let signature = source[sig_start..]
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    DefinitionInfo {
        name,
        kind: "constant".to_string(),
        line_start,
        line_end,
        // Constants carry no attached-trivia extension, so the declaration
        // line equals the (unextended) span start.
        definition_line: Some(line_start),
        byte_start: None,
        byte_end: None,
        signature,
        container: None,
        depth: None,
    }
}

/// VAL-004: Try to classify a tree-sitter node as a class-scope field /
/// property declaration. Returns one `DefinitionInfo` per declared name so
/// that a single Java statement like `int x, y;` emits two field entries.
///
/// Only emits when the node is a direct child of a class-like body (class,
/// interface, enum, struct, protocol, actor body depending on language).
/// Top-level Kotlin `val/var` parses as `property_declaration` too but must
/// NOT be emitted — the parent check prevents that.
fn try_field_definition(
    node: Node,
    source: &str,
    language: Language,
) -> Option<Vec<DefinitionInfo>> {
    let kind = node.kind();

    // Per-language kind gating.
    let kind_matches = match language {
        Language::Java => matches!(kind, "field_declaration"),
        Language::Kotlin => matches!(kind, "property_declaration"),
        Language::Swift => matches!(kind, "property_declaration"),
        Language::TypeScript | Language::JavaScript => {
            matches!(kind, "public_field_definition" | "field_definition")
        }
        _ => false,
    };
    if !kind_matches {
        return None;
    }

    // Must sit directly inside a class-like body. This excludes top-level
    // declarations (e.g. Kotlin `val topLevelX = 1` under `source_file`).
    let parent = node.parent()?;
    let parent_kind = parent.kind();
    let parent_is_class_body = matches!(
        parent_kind,
        "class_body"           // Java, Kotlin, TS, Swift
            | "interface_body" // Java
            | "enum_body"      // Java / Swift
            | "annotation_type_body" // Java
            | "protocol_body"  // Swift
            | "struct_body" // (reserved)
    );
    if !parent_is_class_body {
        return None;
    }

    // Extract names.
    let mut defs: Vec<DefinitionInfo> = Vec::new();
    let line_start = node.start_position().row as u32 + 1;
    let line_end = node.end_position().row as u32 + 1;
    // Fields carry no attached-trivia extension, so the declaration line
    // equals the (unextended) span start.
    let definition_line = line_start;
    let signature = extract_def_signature(node, source);

    match language {
        Language::Java => {
            // field_declaration → variable_declarator+ → identifier ("name" field)
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "variable_declarator" {
                    let name_opt = child
                        .child_by_field_name("name")
                        .and_then(|n| n.utf8_text(source.as_bytes()).ok().map(|s| s.to_string()))
                        .or_else(|| {
                            let mut c2 = child.walk();
                            for inner in child.children(&mut c2) {
                                if inner.kind() == "identifier" {
                                    return inner
                                        .utf8_text(source.as_bytes())
                                        .ok()
                                        .map(|s| s.to_string());
                                }
                            }
                            None
                        });
                    if let Some(name) = name_opt {
                        defs.push(DefinitionInfo {
                            name,
                            kind: "field".to_string(),
                            line_start,
                            line_end,
                            definition_line: Some(definition_line),
                            byte_start: None,
                            byte_end: None,
                            signature: signature.clone(),
                            container: None,
                            depth: None,
                        });
                    }
                }
            }
        }
        Language::Kotlin => {
            // property_declaration → variable_declaration → identifier
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "variable_declaration" {
                    let mut c2 = child.walk();
                    for inner in child.children(&mut c2) {
                        if inner.kind() == "identifier" {
                            if let Ok(name) = inner.utf8_text(source.as_bytes()) {
                                defs.push(DefinitionInfo {
                                    name: name.to_string(),
                                    kind: "field".to_string(),
                                    line_start,
                                    line_end,
                                    definition_line: Some(definition_line),
                                    byte_start: None,
                                    byte_end: None,
                                    signature: signature.clone(),
                                    container: None,
                                    depth: None,
                                });
                            }
                            break;
                        }
                    }
                }
            }
        }
        Language::Swift => {
            // property_declaration → pattern → simple_identifier
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "pattern" {
                    let mut c2 = child.walk();
                    for inner in child.children(&mut c2) {
                        if inner.kind() == "simple_identifier" {
                            if let Ok(name) = inner.utf8_text(source.as_bytes()) {
                                defs.push(DefinitionInfo {
                                    name: name.to_string(),
                                    kind: "field".to_string(),
                                    line_start,
                                    line_end,
                                    definition_line: Some(definition_line),
                                    byte_start: None,
                                    byte_end: None,
                                    signature: signature.clone(),
                                    container: None,
                                    depth: None,
                                });
                            }
                            break;
                        }
                    }
                }
            }
        }
        Language::TypeScript | Language::JavaScript => {
            // public_field_definition / field_definition: property_identifier
            // is either the "name" field or an inline child.
            let name_opt = node
                .child_by_field_name("name")
                .and_then(|n| n.utf8_text(source.as_bytes()).ok().map(|s| s.to_string()))
                .or_else(|| {
                    let mut cursor = node.walk();
                    for child in node.children(&mut cursor) {
                        if child.kind() == "property_identifier"
                            || child.kind() == "private_property_identifier"
                        {
                            return child
                                .utf8_text(source.as_bytes())
                                .ok()
                                .map(|s| s.to_string());
                        }
                    }
                    None
                });
            if let Some(name) = name_opt {
                defs.push(DefinitionInfo {
                    name,
                    kind: "field".to_string(),
                    line_start,
                    line_end,
                    definition_line: Some(definition_line),
                    byte_start: None,
                    byte_end: None,
                    signature,
                    container: None,
                    depth: None,
                });
            }
        }
        _ => {}
    }

    if defs.is_empty() {
        None
    } else {
        Some(defs)
    }
}

/// Node kinds that are an ANONYMOUS callable in this language — a function literal with no name of
/// its own. Every entry was read off the grammar at its pinned version with a throwaway probe
/// harness, not recalled: the same concept is `do_block` in Ruby, `func_literal` in Go,
/// `lambda_literal` in Kotlin, and plain `function_definition` in Lua (where anonymous and named
/// share one kind). The harness lived at `crates/tldr-core/tests/anon_callback_kinds_probe.rs`
/// and was removed once these tables were filled; `git log` recovers it if a grammar bump makes
/// a kind stale and the names have to be re-read rather than guessed.
///
/// C is deliberately absent — it has no lambda form, so there is nothing to name.
fn anonymous_callable_kinds(language: Language) -> &'static [&'static str] {
    match language {
        Language::JavaScript | Language::TypeScript => &["arrow_function", "function_expression"],
        Language::Python => &["lambda"],
        Language::Ruby | Language::Elixir => &["do_block"],
        Language::Go => &["func_literal"],
        Language::Rust => &["closure_expression"],
        Language::Java | Language::Scala => &["lambda_expression"],
        Language::CSharp => &["lambda_expression", "anonymous_method_expression"],
        Language::Cpp => &["lambda_expression"],
        Language::Kotlin => &["lambda_literal", "anonymous_function"],
        Language::Swift => &["lambda_literal"],
        Language::Php => &["anonymous_function", "arrow_function"],
        Language::Lua | Language::Luau => &["function_definition"],
        Language::Ocaml => &["fun_expression"],
        Language::C => &[],
        // Formats extension: no lambdas in data/config/markup documents;
        // log entries are not lambdas; markdown documents neither; plain
        // text neither; CSV/TSV records neither.
        Language::Json
        | Language::Yaml
        | Language::Toml
        | Language::Xml
        | Language::Html
        | Language::Css
        | Language::Bash
        | Language::Latex
        | Language::Log
        | Language::Markdown
        | Language::Text
        | Language::Csv
        | Language::Tsv => &[],
    }
}

/// Node kinds that are a CALL in this language. The anonymous callable is an argument (or a
/// trailing block) of one of these; the call is what gives it a name.
fn call_like_kinds(language: Language) -> &'static [&'static str] {
    match language {
        Language::Python | Language::Ruby | Language::Elixir => &["call"],
        Language::Java => &["method_invocation"],
        Language::CSharp => &["invocation_expression"],
        Language::Php => &[
            "function_call_expression",
            "member_call_expression",
            "scoped_call_expression",
        ],
        Language::Lua | Language::Luau => &["function_call"],
        Language::Ocaml => &["application_expression"],
        _ => &["call_expression"],
    }
}

/// How far up to look for the enclosing call. Measured: the distance is 1 in Ruby and Elixir (the
/// `do_block` hangs directly off the `call`) and 3 in C# and PHP
/// (`argument` < `argument_list` < `invocation_expression`). Bounded so a callable that is NOT an
/// argument — a closure stored in a variable, a `let f = fun x -> …` — never gets attributed to
/// some unrelated call further up the tree.
const MAX_CALL_ANCESTOR_DEPTH: usize = 3;

/// The text naming what is being called: `suiteSetup`, `it`, `http.HandleFunc`.
fn callee_text<'a>(call: Node<'a>, source: &'a str, language: Language) -> Option<&'a str> {
    let calls = call_like_kinds(language);
    let mut callee = call
        .child_by_field_name("function")
        .or_else(|| call.child_by_field_name("name"))
        .or_else(|| call.child(0))?;
    // Kotlin parses a trailing lambda as a call ON a call: `describe("x") { … }` is
    // `call_expression(call_expression(describe, ("x")), call_suffix(lambda))`, so the callee slot
    // holds the parenthesised inner call and its text is `describe("x")`. Peel until the slot holds
    // a name; the discarded argument text is the title's job, not the callee's.
    while calls.contains(&callee.kind()) {
        callee = callee
            .child_by_field_name("function")
            .or_else(|| callee.child(0))?;
    }
    // Ruby has no single callee node: `RSpec.describe` is a `receiver` field and a `method` field
    // side by side, and `child(0)` is only the receiver — which would name every
    // `RSpec.describe … do` block `RSpec`. Span from the call start to the end of `method`.
    // Language-guarded: another grammar growing a `method` field on its call node must not
    // silently widen every callee to the whole call prefix.
    let ruby_method = (language == Language::Ruby)
        .then(|| call.child_by_field_name("method"))
        .flatten();
    let (start, end) = match ruby_method {
        Some(method) => (call.start_byte(), method.end_byte()),
        None => (callee.start_byte(), callee.end_byte()),
    };
    let text = source.get(start..end)?;
    // A multi-line or absurdly long callee is a chained expression, not a name worth showing.
    if text.is_empty() || text.contains('\n') || text.len() > 80 {
        return None;
    }
    Some(text)
}

/// Turn a call's first string-literal argument into a name-safe slug: `test('a title')` →
/// `a-title`. This is what makes two `test(…)` blocks in one file distinguishable, and it is
/// STABLE — unlike an ordinal, it survives inserting a sibling above.
fn title_slug(call: Node, callable: Node, source: &str, calls: &[&str]) -> Option<String> {
    // Found by POSITION, not by container kind. Every grammar nests the argument differently
    // (`arguments`, `argument_list`, `value_arguments`, `keyword_argument`, `argument`), and
    // Swift's trailing-closure form `describe("a thing") { … }` puts the string in a `call_suffix`
    // that is a SIBLING of the one holding the closure — so any container-matching rule is one
    // grammar away from being wrong. What is true everywhere: the title sits inside the call and
    // BEFORE the callable starts.
    //
    // One exclusion: a call nested deeper than a direct child belongs to the CALLEE chain —
    // `fetch("url").then(r => …)` has the string inside `fetch(…)`, under the member expression —
    // and would title the `then` region with another call's argument. A direct-child call is
    // kept because that is where Kotlin puts the arguments of a trailing-lambda call
    // (`describe("x") { … }` = `call(call(describe, ("x")), lambda)`).
    fn first_string_before<'a>(
        node: Node<'a>,
        limit: tree_sitter::Point,
        source: &'a str,
        calls: &[&str],
        depth: usize,
    ) -> Option<&'a str> {
        if node.start_position() >= limit || depth > 4 {
            return None;
        }
        // depth 1 IS "direct child of root"; anything call-like deeper is the callee chain.
        if depth > 1 && calls.contains(&node.kind()) {
            return None;
        }
        if matches!(
            node.kind(),
            "string"
                | "string_literal"
                | "interpreted_string_literal"
                | "raw_string_literal"
                | "template_string"
                | "line_string_literal"
                | "encapsed_string"
        ) {
            return node.utf8_text(source.as_bytes()).ok();
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if let Some(hit) = first_string_before(child, limit, source, calls, depth + 1) {
                return Some(hit);
            }
        }
        None
    }

    let raw = first_string_before(call, callable.start_position(), source, calls, 0)?;
    let normalized: String = raw
        .trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    // Truncate on a WORD boundary. A hard 40-char cut produces names like
    // `test:gen-ai-choice-arriving-after-its-span-in`, whose tail reads as a typo and can collide
    // with a differently-truncated sibling.
    let mut slug = String::new();
    for part in normalized.split('-').filter(|p| !p.is_empty()) {
        if slug.is_empty() {
            // why: a single word longer than the 40-char cap (e.g. one long
            // literal with no spaces) previously bypassed the cap entirely,
            // since the length check below only runs once `slug` is
            // non-empty. Truncate it directly so the cap always holds.
            let take = part.len().min(40);
            slug.push_str(&part[..take]);
            if part.len() > 40 {
                break;
            }
            continue;
        }
        if slug.len() + 1 + part.len() > 40 {
            break;
        }
        slug.push('-');
        slug.push_str(part);
    }
    if slug.is_empty() {
        None
    } else {
        Some(slug)
    }
}

/// True when `callable` is the first anonymous callable that belongs to `call` in source order.
/// Callables under a NESTED call belong to that call and are skipped, so `foo(bar(() => 1), () =>
/// {…})` still counts the outer arrow as foo's first.
fn is_first_callable_of(call: Node, callable: Node, calls: &[&str], callables: &[&str]) -> bool {
    fn walk(node: Node, target: Node, calls: &[&str], callables: &[&str]) -> Option<bool> {
        if node == target {
            return Some(true);
        }
        if callables.contains(&node.kind()) {
            return Some(false);
        }
        if node.start_position() > target.start_position() {
            return None;
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if calls.contains(&child.kind()) {
                continue;
            }
            if let Some(found) = walk(child, target, calls, callables) {
                return Some(found);
            }
        }
        None
    }
    walk(call, callable, calls, callables).unwrap_or(false)
}

/// Name an anonymous callable from the call that receives it.
///
/// Returns None for anything that is not an anonymous callable sitting inside a call — so a named
/// function, a closure bound to a variable (already named by `get_definition_node_name` via its
/// `variable_declarator`), and a bare block all fall through to the generic path untouched.
///
/// The emitted `name` is deliberately DOT-FREE: `fastedit edit --replace <name>` splits a name on
/// its first dot to mean `Class.method`, so `http.HandleFunc` as a name would be unresolvable. The
/// last segment is used (`HandleFunc`) and the full callee text is preserved in `signature`, which
/// is what `fastedit read` displays.
pub(crate) fn try_callback_call_definition(
    node: Node,
    source: &str,
    language: Language,
) -> Option<DefinitionInfo> {
    if !anonymous_callable_kinds(language).contains(&node.kind()) {
        return None;
    }
    // A callable bound to a name is not anonymous — leave it to the generic path, which names it
    // from the declarator and would otherwise emit it twice under two different kinds.
    if let Some(parent) = node.parent() {
        if matches!(
            parent.kind(),
            "variable_declarator" | "let_binding" | "assignment" | "assignment_expression" | "pair"
        ) {
            return None;
        }
    }

    // Walk up to the enclosing call. The intermediate nodes differ per grammar (`arguments`,
    // `argument_list`, `argument`, `annotated_lambda`, `call_suffix`, `keyword_argument`,
    // `parenthesized_expression`), so match on the destination instead of enumerating the path.
    //
    // Whichever comes FIRST decides, and that ordering is the whole subtlety:
    //   • a CALL first  ⇒ this callable is that call's argument. Emit — even when the call is
    //     itself nested inside another callback, which is exactly `describe do … it do … end end`
    //     and the single most useful case in any test file.
    //   • a CALLABLE first ⇒ this node is nested inside another callable with no call between
    //     them, which is how tree-sitter-python represents `key=lambda a: a.b` (a `lambda` holding
    //     a second `lambda`). Both would resolve to the same call and emit one region twice.
    let calls = call_like_kinds(language);
    let callables = anonymous_callable_kinds(language);
    let mut call = node.parent();
    let mut depth = 0;
    while let Some(candidate) = call {
        if calls.contains(&candidate.kind()) {
            break;
        }
        if callables.contains(&candidate.kind()) {
            return None;
        }
        if depth >= MAX_CALL_ANCESTOR_DEPTH {
            return None;
        }
        depth += 1;
        call = candidate.parent();
    }
    let call = call?;

    // One region per call, owned by its FIRST callable. `promise.then(() => ok, () => fail)` and
    // `run(() => "setup", () => { … })` hand two callables to one call; each would otherwise emit
    // the same range under a different name (the second even titled by a string inside the
    // first). The later ones are still inside the region the first maps.
    if !is_first_callable_of(call, node, calls, callables) {
        return None;
    }

    let callee = callee_text(call, source, language)?;
    // Dot-free, per the fastedit resolver contract above. Ruby/Elixir `Mod.fun` and JS
    // `http.HandleFunc` both reduce to their last segment.
    let base = callee.rsplit(['.', ':']).next().unwrap_or(callee).trim();
    if base.is_empty() || !base.chars().next()?.is_alphabetic() {
        return None;
    }
    // Elixir's `do … end` is not only for callbacks: `def`, `defmodule`, `if`, `case`, `for` are
    // all `call` nodes with a `do_block`. The def-family is already emitted by
    // `try_elixir_call_definition` (a second row named `def` would shadow it), and a control form
    // is not a callback anyone opens by name. ponytail: prefix match on `def` also catches a user
    // macro named `default_… do`; list it explicitly if that ever matters.
    if language == Language::Elixir
        && (base.starts_with("def")
            || matches!(
                base,
                "if" | "unless" | "case" | "cond" | "for" | "with" | "receive" | "try" | "quote"
            ))
    {
        return None;
    }
    let name = match title_slug(call, node, source, calls) {
        Some(slug) => format!("{base}:{slug}"),
        None => base.to_string(),
    };

    // The range spans the WHOLE call, matching the Elixir precedent below: that is the unit a
    // reader wants to open and the unit an editor must replace to keep the source parseable —
    // replacing only the callable body would leave a dangling `suiteSetup(` and `)`.
    Some(DefinitionInfo {
        name,
        kind: "call".to_string(),
        line_start: call.start_position().row as u32 + 1,
        line_end: call.end_position().row as u32 + 1,
        // Callback calls carry no attached-trivia extension.
        definition_line: Some(call.start_position().row as u32 + 1),
        byte_start: None,
        byte_end: None,
        signature: format!("{callee}(…)"),
        container: None,
        depth: None,
    })
}

/// Try to extract a definition from an Elixir `call` node.
/// In Elixir, `def`/`defp`/`defmodule` are macro calls that tree-sitter parses as `call` nodes.
fn try_elixir_call_definition(node: Node, source: &str) -> Option<DefinitionInfo> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() != "identifier" {
            continue;
        }
        let keyword = child.utf8_text(source.as_bytes()).ok()?;
        let args = child.next_sibling()?;

        match keyword {
            "def" | "defp" => {
                let first_arg = args.child(0)?;
                let name = if first_arg.kind() == "call" {
                    // def process(data) → call node wrapping name + args
                    first_arg.child(0)?.utf8_text(source.as_bytes()).ok()?
                } else {
                    first_arg.utf8_text(source.as_bytes()).ok()?
                };
                // symbol-fidelity-v1: the elixir region includes attached
                // trivia — a contiguous `comment` sibling or a contiguous
                // `@doc "…"` call sibling above the def call. This path only
                // runs for `Language::Elixir` (dispatch in
                // `collect_definition_entries`), so the language is fixed.
                let (start_row, end_row) = compute_region_span(node, source, Language::Elixir);
                let line_start = start_row as u32 + 1;
                let line_end = end_row as u32 + 1;
                let signature = extract_def_signature(node, source);
                // elixir-method-infos-v1: def/defp inside a `defmodule … do … end`
                // block are emitted with kind="method" so the `method_infos` view
                // (filtered by kind=="method") is populated for Elixir, mirroring
                // how Ruby methods inside `module`/`class` blocks are classified.
                // Top-level def/defp (rare but legal in scripts) remain "function".
                let kind_str = if is_inside_elixir_defmodule(&node, source) {
                    "method"
                } else {
                    "function"
                };
                return Some(DefinitionInfo {
                    name: name.to_string(),
                    kind: kind_str.to_string(),
                    line_start,
                    line_end,
                    // The def call node starts at the `def` keyword itself —
                    // no modifiers — so pre-extension == the raw call row.
                    definition_line: Some(node.start_position().row as u32 + 1),
                    byte_start: None,
                    byte_end: None,
                    signature,
                    container: None,
                    depth: None,
                });
            }
            "defmodule" => {
                let first_arg = args.child(0)?;
                let name = first_arg.utf8_text(source.as_bytes()).ok()?;
                // symbol-fidelity-v1: same attached-trivia rule as def/defp
                // (`@moduledoc "…"` / contiguous comment above the defmodule
                // call belong to the module region).
                let (start_row, end_row) = compute_region_span(node, source, Language::Elixir);
                let line_start = start_row as u32 + 1;
                let line_end = end_row as u32 + 1;
                let signature = extract_def_signature(node, source);
                return Some(DefinitionInfo {
                    name: name.to_string(),
                    kind: "module".to_string(),
                    line_start,
                    line_end,
                    definition_line: Some(node.start_position().row as u32 + 1),
                    byte_start: None,
                    byte_end: None,
                    signature,
                    container: None,
                    depth: None,
                });
            }
            _ => {}
        }
    }
    None
}

/// elixir-method-infos-v1: Returns true if `node` (an Elixir def/defp `call`
/// node) has an ancestor `call` whose first identifier child is `defmodule`.
/// Walks parents only — does not recurse into siblings — so cost is O(depth).
fn is_inside_elixir_defmodule(node: &Node, source: &str) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.kind() == "call" {
            let mut cursor = parent.walk();
            for child in parent.children(&mut cursor) {
                if child.kind() == "identifier" {
                    if let Ok(text) = child.utf8_text(source.as_bytes()) {
                        if text == "defmodule" {
                            return true;
                        }
                    }
                    // Only the first identifier child is the keyword; stop.
                    break;
                }
            }
        }
        current = parent.parent();
    }
    false
}

/// Classify a tree-sitter node kind as function-like or class-like.
/// Mirrors `search/enriched.rs::classify_node`.
pub(crate) fn classify_definition_node(kind: &str, _language: Language) -> (bool, bool) {
    let is_func = matches!(
        kind,
        "function_definition"
            | "function_declaration"
            | "function_item"     // Rust
            | "method_definition"
            | "method_signature"           // TS: interface methods & abstract class signature (VAL-001)
            | "abstract_method_signature"  // TS: `abstract foo(): void;` inside abstract class (VAL-001)
            | "method_declaration"
            | "method"            // Ruby
            | "singleton_method"  // Ruby class methods
            | "arrow_function"
            | "function_expression"
            | "function"           // JS/TS
            | "func_literal"       // Go
            | "function_type"
            | "value_definition"   // OCaml top-level let binding (functions and values)
            | "init_declaration"   // Swift init constructor (VAL-002)
            | "constructor_declaration" // Java / C# constructor (VAL-003)
    );

    let is_class = matches!(
        kind,
        "class_definition"
            | "class_declaration"
            | "abstract_class_declaration"  // TS: `abstract class Foo {}` (VAL-001)
            | "class_specifier"   // C++
            | "class"             // Ruby
            | "module"            // Ruby
            | "struct_item"        // Rust
            | "struct_definition"  // C/C++
            | "struct_specifier"   // C
            | "enum_item"          // Rust
            | "trait_item"         // Rust
            | "type_spec"          // Go struct
            | "interface_declaration"
            | "type_definition"    // OCaml type definition
            | "module_definition"  // OCaml module definition
            | "companion_object" // Kotlin companion object (name: "Companion" by convention)
    );

    (is_func, is_class)
}

// =============================================================================
// Symbol region spans (symbol-fidelity-v1)
// =============================================================================
//
// `DefinitionInfo::line_start` is the first line of the symbol's ATTACHED
// TRIVIA region: decorators/attributes/annotations plus an
// immediately-contiguous comment block above. Detached trivia (a blank line
// between the trivia and the definition) must NOT be absorbed. Two grammar
// shapes are handled:
//
//   1. WRAPPER nodes that own the trivia (climbed to the wrapper):
//      - python-0.23.6 `decorated_definition` (field `definition`) wraps
//        decorator+`function_definition`/`class_definition`;
//      - typescript-0.23.2 (also used for JavaScript — parser.rs routes
//        `Language::JavaScript` to `LANGUAGE_TYPESCRIPT`)
//        `export_statement = SEQ(REPEAT(decorator), 'export', declaration…)`:
//        decorators written ABOVE `export` are INSIDE the wrapper.
//   2. SIBLING trivia (contiguous previous-sibling walk): rust-0.23.3
//      `attribute_item` + doc `line_comment` are siblings of `function_item`;
//      ts/js class-body method `decorator`s are previous siblings of
//      `method_definition` (`class_body` member = SEQ(repeat(decorator),
//      method_definition…)); c/cpp/lua/luau/elixir/ocaml/go/ruby comments and
//      elixir `@doc …` calls are siblings.

/// Wrapper kinds that own the trivia ABOVE their declaration child, per
/// language. The climb only happens when the definition node is the wrapper's
/// declaration-field child, so a wrapper that does not wrap exactly one
/// declaration (e.g. `export { a, b }` re-exports, which have no `declaration`
/// field) is never climbed.
fn wrapper_span_applies(child: Node, parent: Node, language: Language) -> bool {
    match language {
        // tree-sitter-python 0.23.6 node-types.json: `decorated_definition`
        // (fields: definition) — `decorator` named children + the wrapped
        // definition. Precedent for the unwrap: tldr-cli contracts/specs.rs
        // (`decorated_definition` → `child_by_field_name("definition")`).
        Language::Python => {
            parent.kind() == "decorated_definition"
                && parent
                    .child_by_field_name("definition")
                    .is_some_and(|d| d.id() == child.id())
        }
        // tree-sitter-typescript 0.23.2 node-types.json (JavaScript uses the
        // same grammar): `export_statement` (fields: decorator, declaration) —
        // the single `declaration`-field child is the wrapped declaration, so
        // being that child IS "wraps exactly one declaration".
        Language::TypeScript | Language::JavaScript => {
            parent.kind() == "export_statement"
                && parent
                    .child_by_field_name("declaration")
                    .is_some_and(|d| d.id() == child.id())
        }
        _ => false,
    }
}

/// Per-language attached-trivia SIBLING kinds (node-types.json verified; see
/// the block comment above and the grammar facts in
/// `tests/symbol_fidelity_v1.rs`):
/// - rust-0.23.3: `attribute_item`, `line_comment`, `block_comment`
/// - typescript/javascript-0.23.2: `decorator`, `comment`, `line_comment`,
///   `block_comment`, `jsx_comment`
/// - java/kotlin-ng/swift/c-sharp/php/scala: comments only — annotations live
///   INSIDE the declaration node (java `modifiers`, kotlin `modifiers`, swift
///   `attribute`, c-sharp/php `attribute_list`, scala `annotation`), so they
///   need no sibling walk
/// - c/cpp-0.23.4, lua-0.2.0, luau-1.2.0, go-0.23.4, ruby-0.23.1,
///   ocaml-0.24.2: `comment`
/// - elixir-0.3.4: `comment` plus the `@doc "…"` special case in
///   [`sibling_is_attached_trivia`]
/// - python-0.23.6: `comment` (decorators are never siblings — they live in
///   the `decorated_definition` wrapper)
fn is_attached_trivia_kind(kind: &str, language: Language) -> bool {
    match language {
        Language::Rust => matches!(kind, "attribute_item" | "line_comment" | "block_comment"),
        Language::TypeScript | Language::JavaScript => matches!(
            kind,
            "decorator" | "comment" | "line_comment" | "block_comment" | "jsx_comment"
        ),
        Language::Java
        | Language::Kotlin
        | Language::Swift
        | Language::CSharp
        | Language::Php
        | Language::Scala => {
            matches!(
                kind,
                "comment" | "line_comment" | "block_comment" | "multiline_comment"
            )
        }
        Language::C
        | Language::Cpp
        | Language::Lua
        | Language::Luau
        | Language::Go
        | Language::Ruby
        | Language::Ocaml
        | Language::Elixir
        | Language::Python => matches!(kind, "comment"),
        _ => false,
    }
}

/// Elixir special case: documentation attributes (`@doc "…"`, `@spec …`,
/// `@impl true`, `@moduledoc …`) are the sibling trivia of `def`/`defp`
/// calls. Empirically (tree-sitter-elixir 0.3.4, verified against the parsed
/// tree) `@doc "…"` parses as a `unary_operator` node — an anonymous `@`
/// token plus a `call` child. A bare `call` sibling whose `target` text
/// starts with `@` is accepted too, for grammars that fold the `@` into the
/// target identifier.
fn sibling_is_attached_trivia(sibling: Node, source: &str, language: Language) -> bool {
    if is_attached_trivia_kind(sibling.kind(), language) {
        return true;
    }
    if language == Language::Elixir {
        if sibling.kind() == "unary_operator" {
            if let Some(first) = sibling.child(0) {
                if first.kind() == "@" {
                    return true;
                }
            }
        } else if sibling.kind() == "call" {
            if let Some(target) = sibling.child_by_field_name("target") {
                if let Ok(text) = target.utf8_text(source.as_bytes()) {
                    if text.starts_with('@') {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Compute the symbol's region span `(start_row, end_row)` — 0-indexed tree
/// rows, `end_row` inclusive — whose 1-indexed form becomes
/// `line_start`/`line_end`.
///
/// Mechanism (see the block comment above):
///   (a) climb to the per-language wrapper node that owns the trivia,
///   (b) walk contiguous previous siblings whose kind is attached trivia AND
///       which end on the line immediately above the current start
///       (`sibling.end_row + 1 == current_start_row`) — a blank line stops
///       the walk, so DETACHED comments stay excluded.
///
/// `source` is needed only for the elixir `@doc` target-text check.
pub(crate) fn compute_region_span(node: Node, source: &str, language: Language) -> (usize, usize) {
    // (a) Wrapper climb.
    let mut current = node;
    while let Some(parent) = current.parent() {
        if wrapper_span_applies(current, parent, language) {
            current = parent;
        } else {
            break;
        }
    }

    let end_row = current.end_position().row;
    let mut start_row = current.start_position().row;

    // (b) Contiguous previous-sibling attached-trivia walk. Strict contiguity:
    // the sibling must visually END on the row directly above the current
    // start, so a blank line between trivia and definition stops the walk.
    while let Some(sibling) = current.prev_sibling() {
        if !sibling_is_attached_trivia(sibling, source, language) {
            break;
        }
        // Visual end row: some grammars keep the trailing newline INSIDE the
        // trivia token — rust-0.23.3 `line_comment`'s `doc_comment` child ends
        // one row PAST the line the `///` comment visually occupies — so a
        // sibling whose text ends with '\n' visually ends on `end_row - 1`.
        let bytes = source.as_bytes();
        let ends_with_newline = sibling.end_byte() > 0 && bytes[sibling.end_byte() - 1] == b'\n';
        let visual_end_row = if ends_with_newline {
            sibling.end_position().row - 1
        } else {
            sibling.end_position().row
        };
        if visual_end_row + 1 != start_row {
            break;
        }
        start_row = sibling.start_position().row;
        current = sibling;
    }

    (start_row, end_row)
}

/// Annotation/attribute/modifier node kinds that can OPEN a declaration node
/// and make its raw `start_position()` land on an annotation line instead of
/// the declaration line:
/// - java-0.23.5 / kotlin-ng-1.1.0 / scala-0.24.0 `modifiers` (annotations
///   live inside),
/// - scala `annotation`, java `marker_annotation`,
/// - swift-0.7.1 `attribute` (inside `_bodyless_function_declaration`'s
///   optional `modifiers`),
/// - c-sharp-0.23.1 / php-0.23.11 `attribute_list`,
/// - typescript-0.23.2 `decorator` (field child of `class_declaration`).
const LEADING_ANNOTATION_KINDS: &[&str] = &[
    "modifiers",
    "annotation",
    "marker_annotation",
    "attribute",
    "attribute_list",
    "decorator",
];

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

/// Extract the name from a function/class definition node.
/// Mirrors `search/enriched.rs::get_definition_name`.
pub(crate) fn get_definition_node_name(
    node: Node,
    source: &str,
    language: Language,
) -> Option<String> {
    // Swift `init_declaration` has no `name` field — the node starts with the
    // literal token `init`. Mirror `extract_swift_methods` which also emits
    // the literal string "init".
    if node.kind() == "init_declaration" {
        return Some("init".to_string());
    }

    // Most languages use a "name" field
    if let Some(name_node) = node.child_by_field_name("name") {
        let text = name_node.utf8_text(source.as_bytes()).ok()?;
        return Some(text.to_string());
    }

    // Java `constructor_declaration` may not expose a `name` field in all
    // grammar versions — fall back to the first identifier child (same
    // fallback as `extract_csharp_methods`).
    if node.kind() == "constructor_declaration" {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() == "identifier" {
                let text = child.utf8_text(source.as_bytes()).ok()?;
                return Some(text.to_string());
            }
        }
    }

    // C/C++ function_definition uses "declarator" instead of "name"
    if node.kind() == "function_definition" {
        if let Some(declarator) = node.child_by_field_name("declarator") {
            return extract_name_from_declarator(declarator, source);
        }
    }

    // For arrow functions assigned to variables, check parent
    if node.kind() == "arrow_function" || node.kind() == "function_expression" {
        if let Some(parent) = node.parent() {
            if parent.kind() == "variable_declarator" {
                if let Some(name_node) = parent.child_by_field_name("name") {
                    let text = name_node.utf8_text(source.as_bytes()).ok()?;
                    return Some(text.to_string());
                }
            }
        }
    }

    // OCaml: value_definition contains a let_binding child with a "pattern" field.
    // The pattern field holds the function/value name (e.g. `let top_level x = ...`
    // has pattern="top_level"). Skip anonymous bindings:
    //   - `let () = ...` (unit pattern, used for top-level imperative blocks)
    //   - `let _ = ...` (wildcard pattern, used to discard expression results
    //     inside function bodies — these are NOT named definitions, and they
    //     surface as duplicate "_" entries when a function body uses
    //     `let _ = expr in ...` chains. VAL-018: filter at extraction time
    //     so structure/diff/callgraph all see consistent function names).
    if node.kind() == "value_definition" {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() == "let_binding" {
                if let Some(pattern_node) = child.child_by_field_name("pattern") {
                    let text = pattern_node.utf8_text(source.as_bytes()).ok()?;
                    if text != "()" && text != "_" && !text.is_empty() {
                        return Some(text.to_string());
                    }
                }
            }
        }
        return None;
    }

    // exposed-bugs-v1 (TRDD-1VQ21MO3): OCaml `module Make (V : S) = struct .. end`
    // is a `module_definition` and `type t = { .. }` a `type_definition`. Neither has
    // a `name` field, so both were classified as classes by
    // `classify_definition_node` and then DROPPED here for want of a name: `structure`
    // and `interface` listed no module or type of an `.ml` file (the naming code in
    // tldr-cli `interface.rs` was never reached). The module name is the first
    // `module_name` of the inner `module_binding`; the type name the first
    // `type_constructor` of the `type_binding`.
    // Restricted to OCaml so C/C++ `type_definition` (typedef) naming cannot change.
    if language == Language::Ocaml
        && (node.kind() == "module_definition" || node.kind() == "type_definition")
    {
        let wanted: &[&str] = if node.kind() == "module_definition" {
            &["module_name"]
        } else {
            &["type_constructor", "type_constructor_path"]
        };
        let binding_kind = if node.kind() == "module_definition" {
            "module_binding"
        } else {
            "type_binding"
        };
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() != binding_kind {
                continue;
            }
            let mut bind_cursor = child.walk();
            for bind_child in child.children(&mut bind_cursor) {
                if wanted.contains(&bind_child.kind()) {
                    return bind_child
                        .utf8_text(source.as_bytes())
                        .ok()
                        .map(|t| t.to_string());
                }
            }
        }
    }

    // Kotlin: companion_object has no identifier child; use "Companion" by convention.
    if node.kind() == "companion_object" {
        return Some("Companion".to_string());
    }

    None
}

/// Extract a function name from a C/C++ declarator chain.
/// Handles function_declarator, pointer_declarator, reference_declarator, etc.
fn extract_name_from_declarator(node: Node, source: &str) -> Option<String> {
    match node.kind() {
        "identifier" | "field_identifier" | "destructor_name" => Some(get_node_text(&node, source)),
        "function_declarator" | "pointer_declarator" | "reference_declarator" => {
            let inner = node.child_by_field_name("declarator")?;
            extract_name_from_declarator(inner, source)
        }
        "qualified_identifier" | "scoped_identifier" => {
            if let Some(name) = node.child_by_field_name("name") {
                return Some(get_node_text(&name, source));
            }
            Some(get_node_text(&node, source))
        }
        _ => {
            // Fallback: try children
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if let Some(name) = extract_name_from_declarator(child, source) {
                    return Some(name);
                }
            }
            None
        }
    }
}

/// Check if a node is a Go method declaration (a function with a receiver).
///
/// In tree-sitter-go, `method_declaration` is emitted only when a receiver is
/// present (`func (r *Receiver) Foo()`); plain `func Foo()` emits
/// `function_declaration`. Go methods are NOT lexically nested inside a
/// struct body, so `is_inside_class_or_impl` returns false for them — this
/// helper covers the gap so they are classified as `kind: "method"` and surface
/// in `FileStructure::method_infos`.
///
/// Closes cross-language-extraction-v2 P2.BUG-1 (Go side).
fn is_go_method_with_receiver(node: &Node, language: Language) -> bool {
    matches!(language, Language::Go) && node.kind() == "method_declaration"
}

/// Check if a node is inside a class/struct body or impl block.
///
/// The `language` parameter is used to disambiguate node kinds that are shared
/// across tree-sitter grammars but have different semantics. For example,
/// `"module"` is the root node in tree-sitter-python (not a class scope) but
/// represents a Ruby module definition (a class scope) in tree-sitter-ruby.
fn is_inside_class_or_impl(node: &Node, source: &str, language: Language) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        let kind = parent.kind();
        // "module" is a class-scope node in Ruby but the root node in Python.
        // Only treat it as a class scope when the language is Ruby.
        let module_is_class = !matches!(language, Language::Python);
        if matches!(
            kind,
            "class_definition"
                | "class_declaration"
                | "abstract_class_declaration"  // TS (VAL-001)
                | "class_specifier"   // C++
                // cpp-structure-labels-v1: C++ `struct_specifier` is checked below.
                | "class"             // Ruby
                | "class_body"
                | "impl_item"
                | "struct_item"
                | "trait_item"
                | "interface_declaration"  // TS/Java/C# (VAL-001)
                | "interface_body"         // TS body wrapper (VAL-001)
                | "companion_object"  // Kotlin
                | "object_declaration" // Kotlin
        ) || (kind == "module" && module_is_class)
        // Ruby module
        // cpp-structure-labels-v1 (TRDD-IR5UHAFK) WHY: an inline method of a plain C++
        // `struct` was labelled `function` while the same member of a `class` gave
        // `method`. Gated on C++ so C (and any other grammar with `struct_specifier`)
        // keeps its old output.
            || (kind == "struct_specifier" && language == Language::Cpp)
        {
            return true;
        }
        // cpp-export-macro-members-v1 (TRDD-EVR9DZBA) WHY: a misparsed
        // `class MACRO Name {..};` is a `function_definition` / `declaration` whose
        // body holds the inline methods; its `class_specifier` is the bodyless
        // `class MACRO` child, never an ancestor, so those methods were labelled
        // `function` where the same plain class gives `method`.
        if language == Language::Cpp
            && matches!(kind, "function_definition" | "declaration")
            && extract_cpp_macro_misparse_class_name(&parent, source).is_some()
        {
            return true;
        }
        current = parent.parent();
    }
    false
}

/// Extract the actual definition signature from a tree-sitter node,
/// skipping doc comments, attributes, and decorators.
/// Mirrors `search/enriched.rs::extract_definition_signature`.
///
/// symbol-fidelity-v1: the signature is the CLEAN keyword view — it starts
/// with the definition keyword where the language has one and never carries
/// decorators/attributes/annotations (no leading `@`, `#[`, `[`, `///`, `/*`).
/// For java/kotlin/scala the leading `modifiers` child holds both plain
/// modifier tokens (public/static/…) and nested annotations: the signature
/// starts at the first NON-annotation child inside it (plain tokens are
/// kept); when the node holds only annotations it is skipped entirely.
fn extract_def_signature(node: Node, source: &str) -> String {
    // Strategy: find the first child node that isn't a comment or attribute,
    // then use its start position as the beginning of the actual definition.
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let ckind = child.kind();
        // Skip doc comments and attributes/decorators/annotations
        if SIGNATURE_NOISE_KINDS.contains(&ckind) {
            continue;
        }
        if ckind == "modifiers" {
            // java/kotlin/scala `modifiers`: keep plain modifier tokens, drop
            // nested annotations.
            match first_non_annotation_child(child) {
                Some(inner) => {
                    let sig = signature_line_at(inner.start_byte(), source);
                    if !sig.is_empty() {
                        return sig;
                    }
                    continue;
                }
                // Only annotations inside → the signature starts at the next
                // sibling.
                None => continue,
            }
        }
        // Found the first non-comment child -- extract its line as signature
        let sig = signature_line_at(child.start_byte(), source);
        if !sig.is_empty() {
            return sig;
        }
    }

    // Fallback: find the first non-comment line in the node's text
    let node_text = &source[node.start_byte()..node.end_byte()];
    for line in node_text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("///")
            && !trimmed.starts_with("//!")
            && !trimmed.starts_with("//")
            && !trimmed.starts_with("/*")
            && !trimmed.starts_with("*")
            && !trimmed.starts_with("#[")
            && !trimmed.starts_with("@")
            && !trimmed.starts_with("#")
        {
            return trimmed.to_string();
        }
    }

    // Last resort: use the first line
    source[node.start_byte()..]
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Kinds that never start the clean signature view: doc comments plus
/// decorator/attribute/annotation nodes (tree-sitter node kinds across the
/// supported grammars).
const SIGNATURE_NOISE_KINDS: &[&str] = &[
    "line_comment",
    "block_comment",
    "multiline_comment",
    "comment",
    "attribute_item",    // Rust #[...]
    "attribute",         // Swift @objc, inside attribute_list
    "attribute_list",    // C# / PHP [Fact] / #[Attribute]
    "annotation",        // Scala
    "marker_annotation", // Java
    "decorator",         // Python @decorator, TS/JS
    "decorator_list",    // Python
];

/// First child of a `modifiers` node that is not an annotation/attribute —
/// the plain modifier tokens (`public`, `static`, `override`, …) are anonymous
/// keyword children. Returns `None` when the node holds only annotations.
fn first_non_annotation_child(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if SIGNATURE_NOISE_KINDS.contains(&child.kind()) {
            continue;
        }
        return Some(child);
    }
    None
}

/// The single source line starting at `start_byte`, trimmed.
fn signature_line_at(start_byte: usize, source: &str) -> String {
    source[start_byte..]
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

// =============================================================================
// Helper functions
// =============================================================================

/// Get text content of a node
fn get_node_text(node: &Node, source: &str) -> String {
    source[node.byte_range()].to_string()
}

/// Check if a node is inside a class definition
fn is_inside_class(node: &Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            // why: Java interfaces, enums and records own their methods exactly
            // like classes do (Java has no free functions at all). Without these
            // kinds an interface's abstract method walked past this check and
            // `extract_functions` reported it as a top-level function.
            "class_definition"
            | "class_declaration"
            | "class"
            | "class_body"
            | "interface_declaration"
            | "interface_body"
            | "enum_declaration"
            | "enum_body"
            | "record_declaration" => return true,
            _ => current = parent.parent(),
        }
    }
    false
}

/// Check if a node is inside an impl block or trait definition (Rust)
fn is_inside_impl(node: &Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.kind() == "impl_item" || parent.kind() == "trait_item" {
            return true;
        }
        current = parent.parent();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::parser::parse;

    #[test]
    fn test_extract_python_functions() {
        let source = r#"
def foo():
    pass

def bar(x):
    return x

class MyClass:
    def method(self):
        pass
"#;
        let tree = parse(source, Language::Python).unwrap();
        let functions = extract_functions(&tree, source, Language::Python);

        assert!(functions.contains(&"foo".to_string()));
        assert!(functions.contains(&"bar".to_string()));
        // method should not be in functions (it's a method)
        assert!(!functions.contains(&"method".to_string()));
    }

    #[test]
    fn test_extract_python_classes() {
        let source = r#"
class MyClass:
    pass

class AnotherClass:
    def method(self):
        pass
"#;
        let tree = parse(source, Language::Python).unwrap();
        let classes = extract_classes(&tree, source, Language::Python);

        assert!(classes.contains(&"MyClass".to_string()));
        assert!(classes.contains(&"AnotherClass".to_string()));
    }

    #[test]
    fn test_extract_python_methods() {
        let source = r#"
class MyClass:
    def method1(self):
        pass

    def method2(self, x):
        return x
"#;
        let tree = parse(source, Language::Python).unwrap();
        let methods = extract_methods(&tree, source, Language::Python);

        assert!(methods.contains(&"method1".to_string()));
        assert!(methods.contains(&"method2".to_string()));
    }

    #[test]
    fn test_extract_typescript_functions() {
        let source = r#"
function foo() {}

const bar = () => {};

class MyClass {
    method() {}
}
"#;
        let tree = parse(source, Language::TypeScript).unwrap();
        let functions = extract_functions(&tree, source, Language::TypeScript);

        assert!(functions.contains(&"foo".to_string()));
        // Arrow function detection depends on variable declarator
    }

    #[test]
    fn test_extract_go_functions() {
        let source = r#"
package main

func foo() {}

func (r *Receiver) bar() {}
"#;
        let tree = parse(source, Language::Go).unwrap();
        let functions = extract_functions(&tree, source, Language::Go);

        assert!(functions.contains(&"foo".to_string()));
        assert!(functions.contains(&"bar".to_string()));
    }

    #[test]
    fn test_extract_c_functions() {
        let source = r#"
void hello(void) {
}

int main(int argc, char** argv) {
    return 0;
}

static void helper(int x) {
}
"#;
        let tree = parse(source, Language::C).unwrap();
        let functions = extract_functions(&tree, source, Language::C);

        assert!(
            functions.contains(&"hello".to_string()),
            "Should find hello function"
        );
        assert!(
            functions.contains(&"main".to_string()),
            "Should find main function"
        );
        assert!(
            functions.contains(&"helper".to_string()),
            "Should find helper function"
        );
    }

    #[test]
    fn test_extract_c_structs() {
        let source = r#"
struct Point {
    int x;
    int y;
};

enum Color {
    RED,
    GREEN,
    BLUE
};
"#;
        let tree = parse(source, Language::C).unwrap();
        let classes = extract_classes(&tree, source, Language::C);

        assert!(
            classes.contains(&"Point".to_string()),
            "Should find Point struct"
        );
        assert!(
            classes.contains(&"Color".to_string()),
            "Should find Color enum"
        );
    }

    #[test]
    fn test_extract_c_structs_requires_body_val_001() {
        // VAL-001: extract_c_structs must only emit struct/enum specifiers
        // that have a `body` field. Bare parameter type references
        // (`struct Bar *b`), forward declarations (`struct Bar;`), and
        // typedef aliases of existing structs must NOT be emitted.
        let source = r#"
struct Foo { int x; };
void use_bar(struct Bar *b);
struct Forward;
typedef struct { int y; } Anon;
typedef struct Existing OtherName;
enum E { A };
enum F;
void use_enum(enum G *e);
"#;
        let tree = parse(source, Language::C).unwrap();
        let classes = extract_classes(&tree, source, Language::C);

        let expected: std::collections::HashSet<String> =
            ["Foo", "Anon", "E"].iter().map(|s| s.to_string()).collect();
        let got: std::collections::HashSet<String> = classes.iter().cloned().collect();

        assert_eq!(
            got, expected,
            "VAL-001: extract_c_structs must only emit bodied struct/enum \
             definitions. Expected {:?}, got {:?}",
            expected, got
        );

        // Explicit negative assertions for clarity.
        for forbidden in ["Bar", "Forward", "Existing", "OtherName", "F", "G"] {
            assert!(
                !classes.contains(&forbidden.to_string()),
                "VAL-001: must NOT emit `{}` (no body / alias / param type), \
                 got classes = {:?}",
                forbidden,
                classes
            );
        }
    }

    #[test]
    fn test_extract_cpp_functions() {
        let source = r#"
void hello() {
}

int main() {
    return 0;
}

namespace greeting {
    void greet(const std::string& name) {
    }
}
"#;
        let tree = parse(source, Language::Cpp).unwrap();
        let functions = extract_functions(&tree, source, Language::Cpp);

        assert!(
            functions.contains(&"hello".to_string()),
            "Should find hello function"
        );
        assert!(
            functions.contains(&"main".to_string()),
            "Should find main function"
        );
        // Namespace functions should also be found
        assert!(
            functions.contains(&"greet".to_string()),
            "Should find greet function"
        );
    }

    #[test]
    fn test_extract_cpp_out_of_line_method_definition_in_methods() {
        // Catches a pre-fix bug: a `.cpp` file holding ONLY an out-of-line
        // member implementation (`void Foo::bar() {}`, no class/struct body
        // anywhere in this translation unit) reported it as neither a
        // function nor a method -- `has_qualified_scope` excluded it from
        // `extract_cpp_functions`, and `extract_cpp_methods` only looked
        // INSIDE class bodies, so it was invisible to both extractors.
        let source = r#"
void Foo::bar() {
}
"#;
        let tree = parse(source, Language::Cpp).unwrap();
        let methods = extract_methods(&tree, source, Language::Cpp);
        assert!(
            methods.contains(&"bar".to_string()),
            "out-of-line `Foo::bar` definition should be reported in methods, got {:?}",
            methods
        );
    }

    #[test]
    fn test_extract_cpp_classes() {
        let source = r#"
class Greeter {
public:
    void greet();
};

struct Point {
    int x, y;
};
"#;
        let tree = parse(source, Language::Cpp).unwrap();
        let classes = extract_classes(&tree, source, Language::Cpp);

        assert!(
            classes.contains(&"Greeter".to_string()),
            "Should find Greeter class"
        );
        assert!(
            classes.contains(&"Point".to_string()),
            "Should find Point struct"
        );
    }

    #[test]
    fn test_extract_ruby_functions() {
        let source = r##"
def top_level_function
  puts "I'm a function"
end

def another_function(x)
  x * 2
end

class MyClass
  def method_in_class
    puts "method"
  end
end
"##;
        let tree = parse(source, Language::Ruby).unwrap();
        let functions = extract_functions(&tree, source, Language::Ruby);

        assert!(
            functions.contains(&"top_level_function".to_string()),
            "Should find top_level_function"
        );
        assert!(
            functions.contains(&"another_function".to_string()),
            "Should find another_function"
        );
        // Method inside class should NOT be in functions
        assert!(
            !functions.contains(&"method_in_class".to_string()),
            "Should not find method_in_class in functions"
        );
    }

    #[test]
    fn test_extract_ruby_methods() {
        let source = r##"
def top_level_function
  puts "I'm a function"
end

class MyClass
  def initialize(name)
    @name = name
  end

  def greet
    puts "Hello"
  end
end

module MyModule
  def module_method
    puts "module method"
  end
end
"##;
        let tree = parse(source, Language::Ruby).unwrap();
        let methods = extract_methods(&tree, source, Language::Ruby);

        // Methods inside class should be found
        assert!(
            methods.contains(&"initialize".to_string()),
            "Should find initialize method"
        );
        assert!(
            methods.contains(&"greet".to_string()),
            "Should find greet method"
        );
        assert!(
            methods.contains(&"module_method".to_string()),
            "Should find module_method"
        );
        // Top-level function should NOT be in methods
        assert!(
            !methods.contains(&"top_level_function".to_string()),
            "Should not find top_level_function in methods"
        );
    }

    #[test]
    fn test_extract_ruby_classes() {
        let source = r##"
class MyClass
  def initialize
  end
end

class AnotherClass < BaseClass
  def method
  end
end

module MyModule
  class NestedClass
  end
end
"##;
        let tree = parse(source, Language::Ruby).unwrap();
        let classes = extract_classes(&tree, source, Language::Ruby);

        assert!(
            classes.contains(&"MyClass".to_string()),
            "Should find MyClass"
        );
        assert!(
            classes.contains(&"AnotherClass".to_string()),
            "Should find AnotherClass"
        );
        assert!(
            classes.contains(&"MyModule".to_string()),
            "Should find MyModule"
        );
        assert!(
            classes.contains(&"NestedClass".to_string()),
            "Should find NestedClass"
        );
    }

    #[test]
    fn test_extract_kotlin_functions() {
        let source = r#"
fun topLevel() {
    println("hello")
}

fun anotherTopLevel(x: Int): Int {
    return x * 2
}

class MyClass {
    fun classMethod() {}
}
"#;
        let tree = parse(source, Language::Kotlin).unwrap();
        let functions = extract_functions(&tree, source, Language::Kotlin);

        assert!(
            functions.contains(&"topLevel".to_string()),
            "Should find topLevel function"
        );
        assert!(
            functions.contains(&"anotherTopLevel".to_string()),
            "Should find anotherTopLevel function"
        );
        // Methods inside classes should NOT be in top-level functions
        assert!(
            !functions.contains(&"classMethod".to_string()),
            "Should not find classMethod in functions"
        );
    }

    #[test]
    fn test_extract_kotlin_methods() {
        let source = r#"
fun topLevel() {}

class MyClass {
    fun method1() {}
    fun method2(x: Int): String { return x.toString() }
}

object Singleton {
    fun singletonMethod() {}
}
"#;
        let tree = parse(source, Language::Kotlin).unwrap();
        let methods = extract_methods(&tree, source, Language::Kotlin);

        assert!(
            methods.contains(&"method1".to_string()),
            "Should find method1"
        );
        assert!(
            methods.contains(&"method2".to_string()),
            "Should find method2"
        );
        // Top-level functions should NOT be in methods
        assert!(
            !methods.contains(&"topLevel".to_string()),
            "Should not find topLevel in methods"
        );
    }

    #[test]
    fn test_extract_kotlin_classes() {
        let source = r#"
class HttpClient(val engine: Engine) {
    fun config() {}
}

object Singleton {
    fun method() {}
}

interface MyInterface {
    fun abstractMethod()
}
"#;
        let tree = parse(source, Language::Kotlin).unwrap();
        let classes = extract_classes(&tree, source, Language::Kotlin);

        assert!(
            classes.contains(&"HttpClient".to_string()),
            "Should find HttpClient class"
        );
        assert!(
            classes.contains(&"Singleton".to_string()),
            "Should find Singleton object"
        );
        assert!(
            classes.contains(&"MyInterface".to_string()),
            "Should find MyInterface interface"
        );
    }

    #[test]
    fn test_extract_ocaml_functions() {
        let source = r#"
let greet name =
  Printf.printf "Hello, %s!\n" name

let add x y = x + y

let value = 42

let rec factorial n =
  if n <= 1 then 1
  else n * factorial (n - 1)

let () = greet "world"
"#;
        let tree = parse(source, Language::Ocaml).unwrap();
        let functions = extract_functions(&tree, source, Language::Ocaml);

        assert!(
            functions.contains(&"greet".to_string()),
            "Should find greet function"
        );
        assert!(
            functions.contains(&"add".to_string()),
            "Should find add function"
        );
        assert!(
            functions.contains(&"factorial".to_string()),
            "Should find factorial function"
        );
        // 'value' has no parameters, it is a value binding not a function
        assert!(
            !functions.contains(&"value".to_string()),
            "Should not find value binding as function"
        );
        // let () = ... is not a named function
        assert!(
            !functions.contains(&"()".to_string()),
            "Should not find anonymous let () binding"
        );
    }

    // =========================================================================
    // Rust extraction tests -- traits, impl blocks, and struct/enum
    // =========================================================================

    #[test]
    fn test_extract_rust_classes_includes_traits() {
        let source = r#"
pub struct Config {
    pub name: String,
}

pub enum Color {
    Red,
    Green,
    Blue,
}

pub trait Serialize {
    fn serialize(&self) -> String;
}

trait Deserialize {
    fn deserialize(input: &str) -> Self;
}
"#;
        let tree = parse(source, Language::Rust).unwrap();
        let classes = extract_classes(&tree, source, Language::Rust);

        assert!(
            classes.contains(&"Config".to_string()),
            "Should find Config struct"
        );
        assert!(
            classes.contains(&"Color".to_string()),
            "Should find Color enum"
        );
        assert!(
            classes.contains(&"Serialize".to_string()),
            "Should find Serialize trait"
        );
        assert!(
            classes.contains(&"Deserialize".to_string()),
            "Should find Deserialize trait"
        );
    }

    #[test]
    fn test_extract_rust_functions_excludes_trait_methods() {
        let source = r#"
pub fn top_level() -> bool {
    true
}

pub trait Visitor {
    fn visit_bool(&self, v: bool) {}
    fn visit_i32(&self, v: i32) {}
}

impl Config {
    pub fn new() -> Self {
        Config {}
    }
}
"#;
        let tree = parse(source, Language::Rust).unwrap();
        let functions = extract_functions(&tree, source, Language::Rust);

        assert!(
            functions.contains(&"top_level".to_string()),
            "Should find top_level function"
        );
        // Trait methods should NOT appear as top-level functions
        assert!(
            !functions.contains(&"visit_bool".to_string()),
            "Trait method visit_bool should not be a top-level function"
        );
        assert!(
            !functions.contains(&"visit_i32".to_string()),
            "Trait method visit_i32 should not be a top-level function"
        );
        // impl methods should NOT appear as top-level functions
        assert!(
            !functions.contains(&"new".to_string()),
            "Impl method new should not be a top-level function"
        );
    }

    #[test]
    fn test_extract_rust_methods_includes_trait_methods() {
        let source = r#"
pub trait Visitor {
    fn visit_bool(&self, v: bool) {}
    fn visit_i32(&self, v: i32) {}
}

impl Config {
    pub fn new() -> Self {
        Config {}
    }
    pub fn name(&self) -> &str {
        &self.name
    }
}

fn top_level() {}
"#;
        let tree = parse(source, Language::Rust).unwrap();
        let methods = extract_methods(&tree, source, Language::Rust);

        // Trait default methods should be in methods
        assert!(
            methods.contains(&"visit_bool".to_string()),
            "Should find visit_bool trait method"
        );
        assert!(
            methods.contains(&"visit_i32".to_string()),
            "Should find visit_i32 trait method"
        );
        // Impl methods should be in methods
        assert!(
            methods.contains(&"new".to_string()),
            "Should find new impl method"
        );
        assert!(
            methods.contains(&"name".to_string()),
            "Should find name impl method"
        );
        // Top-level functions should NOT be in methods
        assert!(
            !methods.contains(&"top_level".to_string()),
            "top_level should not be in methods"
        );
    }

    // =========================================================================
    // Fixture-based extraction accuracy tests (18 languages)
    // =========================================================================
    //
    // Each test reads a fixture file, parses it, and asserts the expected
    // counts for functions, classes, and methods. These document the current
    // extraction coverage and identify gaps for unimplemented languages.

    /// Helper: run all three extractors on a source string for a given language
    /// and return (functions, classes, methods) counts.
    fn extract_counts(source: &str, lang: Language) -> (usize, usize, usize) {
        let tree = parse(source, lang).expect("parsing should succeed");
        let functions = extract_functions(&tree, source, lang);
        let classes = extract_classes(&tree, source, lang);
        let methods = extract_methods(&tree, source, lang);
        (functions.len(), classes.len(), methods.len())
    }

    #[test]
    fn test_extractor_python() {
        let source = include_str!("../../tests/fixtures/extractor/test_python.py");
        let (f, c, m) = extract_counts(source, Language::Python);
        assert_eq!(f, 3, "Python: expected 3 functions, got {}", f);
        assert_eq!(c, 2, "Python: expected 2 classes, got {}", c);
        assert_eq!(m, 5, "Python: expected 5 methods, got {}", m);
    }

    #[test]
    fn test_extractor_go() {
        let source = include_str!("../../tests/fixtures/extractor/test_go.go");
        let (f, c, m) = extract_counts(source, Language::Go);
        assert_eq!(f, 4, "Go: expected 4 functions, got {}", f);
        assert_eq!(c, 2, "Go: expected 2 structs, got {}", c);
        assert_eq!(m, 0, "Go: expected 0 methods, got {}", m);
    }

    #[test]
    fn test_extractor_rust() {
        let source = include_str!("../../tests/fixtures/extractor/test_rust.rs");
        let (f, c, m) = extract_counts(source, Language::Rust);
        assert_eq!(f, 3, "Rust: expected 3 functions, got {}", f);
        assert_eq!(c, 2, "Rust: expected 2 structs, got {}", c);
        assert_eq!(m, 4, "Rust: expected 4 methods, got {}", m);
    }

    #[test]
    fn test_extractor_java() {
        let source = include_str!("../../tests/fixtures/extractor/test_java.java");
        let (f, c, m) = extract_counts(source, Language::Java);
        assert_eq!(f, 0, "Java: expected 0 functions, got {}", f);
        assert_eq!(c, 3, "Java: expected 3 classes, got {}", c);
        assert_eq!(m, 6, "Java: expected 6 methods, got {}", m);
    }

    #[test]
    fn test_extractor_c() {
        let source = include_str!("../../tests/fixtures/extractor/test_c.c");
        let (f, c, m) = extract_counts(source, Language::C);
        assert_eq!(f, 4, "C: expected 4 functions, got {}", f);
        assert_eq!(c, 2, "C: expected 2 structs, got {}", c);
        assert_eq!(m, 0, "C: expected 0 methods, got {}", m);
    }

    #[test]
    fn test_extractor_cpp() {
        let source = include_str!("../../tests/fixtures/extractor/test_cpp.cpp");
        let (f, c, m) = extract_counts(source, Language::Cpp);
        assert_eq!(f, 2, "C++: expected 2 functions, got {}", f);
        assert_eq!(c, 2, "C++: expected 2 classes, got {}", c);
        assert_eq!(m, 5, "C++: expected 5 methods, got {}", m);
    }

    #[test]
    fn test_extractor_typescript() {
        let source = include_str!("../../tests/fixtures/extractor/test_typescript.ts");
        let (f, c, m) = extract_counts(source, Language::TypeScript);
        assert_eq!(f, 3, "TypeScript: expected 3 functions, got {}", f);
        assert_eq!(c, 2, "TypeScript: expected 2 classes, got {}", c);
        assert_eq!(m, 4, "TypeScript: expected 4 methods, got {}", m);
    }

    #[test]
    fn test_extractor_javascript() {
        let source = include_str!("../../tests/fixtures/extractor/test_javascript.js");
        // Note: JS uses the TypeScript parser in this crate
        let (f, c, m) = extract_counts(source, Language::JavaScript);
        assert_eq!(f, 5, "JavaScript: expected 5 functions, got {}", f);
        assert_eq!(c, 2, "JavaScript: expected 2 classes, got {}", c);
        assert_eq!(m, 4, "JavaScript: expected 4 methods, got {}", m);
    }

    #[test]
    fn test_extractor_ruby() {
        let source = include_str!("../../tests/fixtures/extractor/test_ruby.rb");
        let (f, c, m) = extract_counts(source, Language::Ruby);
        assert_eq!(f, 2, "Ruby: expected 2 functions, got {}", f);
        assert_eq!(c, 2, "Ruby: expected 2 classes, got {}", c);
        assert_eq!(m, 5, "Ruby: expected 5 methods, got {}", m);
    }

    #[test]
    fn test_extractor_php() {
        let source = include_str!("../../tests/fixtures/extractor/test_php.php");
        let (f, c, m) = extract_counts(source, Language::Php);
        assert_eq!(f, 2, "PHP: expected 2 functions, got {}", f);
        assert_eq!(c, 2, "PHP: expected 2 classes, got {}", c);
        assert_eq!(m, 5, "PHP: expected 5 methods, got {}", m);
    }

    #[test]
    fn test_extractor_kotlin() {
        let source = include_str!("../../tests/fixtures/extractor/test_kotlin.kt");
        let (f, c, m) = extract_counts(source, Language::Kotlin);
        assert_eq!(f, 2, "Kotlin: expected 2 functions, got {}", f);
        assert_eq!(c, 2, "Kotlin: expected 2 classes, got {}", c);
        assert_eq!(m, 5, "Kotlin: expected 5 methods, got {}", m);
    }

    #[test]
    fn test_extractor_swift() {
        let source = include_str!("../../tests/fixtures/extractor/test_swift.swift");
        let (f, c, m) = extract_counts(source, Language::Swift);
        assert_eq!(f, 3, "Swift: expected 3 functions, got {}", f);
        assert_eq!(c, 2, "Swift: expected 2 classes, got {}", c);
        assert_eq!(m, 5, "Swift: expected 5 methods, got {}", m);
    }

    #[test]
    fn test_extractor_csharp() {
        let source = include_str!("../../tests/fixtures/extractor/test_csharp.cs");
        let (f, c, m) = extract_counts(source, Language::CSharp);
        assert_eq!(f, 0, "C#: expected 0 functions, got {}", f);
        assert_eq!(c, 3, "C#: expected 3 classes, got {}", c);
        assert_eq!(
            m, 7,
            "C#: expected 7 methods (including constructors), got {}",
            m
        );
    }

    #[test]
    fn test_extractor_scala() {
        let source = include_str!("../../tests/fixtures/extractor/test_scala.scala");
        let (f, c, m) = extract_counts(source, Language::Scala);
        assert_eq!(f, 2, "Scala: expected 2 functions, got {}", f);
        assert_eq!(c, 2, "Scala: expected 2 classes, got {}", c);
        assert_eq!(m, 4, "Scala: expected 4 methods, got {}", m);
    }

    #[test]
    fn test_extractor_ocaml() {
        let source = include_str!("../../tests/fixtures/extractor/test_ocaml.ml");
        let (f, c, m) = extract_counts(source, Language::Ocaml);
        assert_eq!(f, 3, "OCaml: expected 3 functions, got {}", f);
        assert_eq!(c, 0, "OCaml: expected 0 classes, got {}", c);
        assert_eq!(m, 0, "OCaml: expected 0 methods, got {}", m);
    }

    #[test]
    fn test_extractor_elixir() {
        let source = include_str!("../../tests/fixtures/extractor/test_elixir.ex");
        let (f, c, m) = extract_counts(source, Language::Elixir);
        assert_eq!(f, 3, "Elixir: expected 3 functions, got {}", f);
        assert_eq!(c, 1, "Elixir: expected 1 class (module), got {}", c);
        assert_eq!(m, 0, "Elixir: expected 0 methods, got {}", m);
    }

    #[test]
    fn test_extractor_lua() {
        let source = include_str!("../../tests/fixtures/extractor/test_lua.lua");
        let (f, c, m) = extract_counts(source, Language::Lua);
        assert_eq!(f, 5, "Lua: expected 5 functions, got {}", f);
        assert_eq!(c, 0, "Lua: expected 0 classes, got {}", c);
        assert_eq!(m, 0, "Lua: expected 0 methods, got {}", m);
    }

    #[test]
    fn test_extractor_luau() {
        let source = include_str!("../../tests/fixtures/extractor/test_luau.luau");
        let (f, c, m) = extract_counts(source, Language::Luau);
        assert_eq!(f, 3, "Luau: expected 3 functions, got {}", f);
        assert_eq!(c, 0, "Luau: expected 0 classes, got {}", c);
        assert_eq!(m, 0, "Luau: expected 0 methods, got {}", m);
    }

    // ── constant definitions ──────────────────────────────────────────────

    fn get_constants(source: &str, language: Language) -> Vec<DefinitionInfo> {
        let tree = parse(source, language).unwrap();
        let defs = extract_definitions(&tree, source, language);
        defs.into_iter().filter(|d| d.kind == "constant").collect()
    }

    #[test]
    fn test_python_constant_definitions() {
        let source = "MAX_RETRIES = 3\n\nEXTERNAL_FUNCTIONS = {\n    \"foo\": bar,\n    \"baz\": qux,\n}\n\nlower_case = 42\n";
        let consts = get_constants(source, Language::Python);
        assert_eq!(consts.len(), 2);
        assert_eq!(consts[0].name, "MAX_RETRIES");
        assert_eq!(consts[0].line_start, 1);
        assert_eq!(consts[0].line_end, 1);
        assert_eq!(consts[0].signature, "MAX_RETRIES = 3");
        assert_eq!(consts[1].name, "EXTERNAL_FUNCTIONS");
        assert_eq!(consts[1].line_start, 3);
        assert_eq!(consts[1].line_end, 6);
        assert_eq!(consts[1].signature, "EXTERNAL_FUNCTIONS = {");
    }

    #[test]
    fn test_rust_constant_definitions() {
        let source =
            "const MAX_SIZE: usize = 100;\npub static GLOBAL: &str = \"hello\";\nlet x = 5;\n";
        let consts = get_constants(source, Language::Rust);
        assert_eq!(consts.len(), 2);
        assert_eq!(consts[0].name, "MAX_SIZE");
        assert_eq!(consts[0].kind, "constant");
        assert_eq!(consts[1].name, "GLOBAL");
    }

    #[test]
    fn test_go_constant_definitions() {
        let source = "package main\n\nconst MaxRetries = 3\n\nconst (\n\tA = 1\n\tB = 2\n)\n";
        let consts = get_constants(source, Language::Go);
        assert_eq!(consts.len(), 3);
        let names: Vec<&str> = consts.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"MaxRetries"));
        assert!(names.contains(&"A"));
        assert!(names.contains(&"B"));
    }

    #[test]
    fn test_typescript_constant_definitions() {
        let source = "const MAX_RETRIES = 3;\nexport const API_URL = \"https://example.com\";\nconst lower = 42;\n";
        let consts = get_constants(source, Language::TypeScript);
        assert_eq!(consts.len(), 2);
        assert_eq!(consts[0].name, "MAX_RETRIES");
        assert_eq!(consts[1].name, "API_URL");
    }

    #[test]
    fn test_javascript_multiline_constant() {
        let source = "const EXTERNAL_FUNCTIONS = {\n  foo: 1,\n  bar: 2,\n};\n";
        let consts = get_constants(source, Language::JavaScript);
        assert_eq!(consts.len(), 1);
        assert_eq!(consts[0].name, "EXTERNAL_FUNCTIONS");
        assert_eq!(consts[0].line_start, 1);
        assert_eq!(consts[0].line_end, 4);
        assert_eq!(consts[0].signature, "const EXTERNAL_FUNCTIONS = {");
    }

    #[test]
    fn test_c_constant_definitions() {
        let source = "#define MAX_SIZE 100\nconst int BUFFER_LEN = 256;\nint x = 5;\n";
        let consts = get_constants(source, Language::C);
        assert_eq!(consts.len(), 2);
        assert_eq!(consts[0].name, "MAX_SIZE");
        assert_eq!(consts[1].name, "BUFFER_LEN");
    }

    #[test]
    fn test_java_constant_definitions() {
        let source = "class Config {\n    public static final int MAX_RETRIES = 3;\n    public static final String API_URL = \"https://example.com\";\n    private int x = 5;\n}\n";
        let consts = get_constants(source, Language::Java);
        assert_eq!(consts.len(), 2);
        assert_eq!(consts[0].name, "MAX_RETRIES");
        assert_eq!(consts[1].name, "API_URL");
    }

    #[test]
    fn test_ruby_constant_definitions() {
        let source = "MAX_RETRIES = 3\nAPI_URL = \"https://example.com\"\nlower = 42\n";
        let consts = get_constants(source, Language::Ruby);
        assert_eq!(consts.len(), 2);
        assert_eq!(consts[0].name, "MAX_RETRIES");
        assert_eq!(consts[1].name, "API_URL");
    }

    // ── Bug fix: Python top-level def must be "function" not "method" ─────

    #[test]
    fn test_python_toplevel_function_kind_is_function() {
        let source = r#"
def top_level():
    pass

class MyClass:
    def method(self):
        pass
"#;
        let tree = parse(source, Language::Python).unwrap();
        let defs = extract_definitions(&tree, source, Language::Python);
        let top_level = defs.iter().find(|d| d.name == "top_level");
        assert!(top_level.is_some(), "top_level definition not found");
        assert_eq!(
            top_level.unwrap().kind,
            "function",
            "top-level Python def must have kind 'function', not 'method'"
        );
        let method = defs.iter().find(|d| d.name == "method");
        assert!(method.is_some(), "method definition not found");
        assert_eq!(
            method.unwrap().kind,
            "method",
            "Python def inside class must have kind 'method'"
        );
    }

    // ── Bug fix: OCaml definitions array must be populated ────────────────

    #[test]
    fn test_ocaml_definitions_non_empty() {
        let source = r#"
let top_level x = x * 2

let another_func x y = x + y

let rec factorial n =
  if n <= 1 then 1
  else n * factorial (n - 1)

let () =
  let result = factorial 5 in
  Printf.printf "%d\n" result
"#;
        let tree = parse(source, Language::Ocaml).unwrap();
        let defs = extract_definitions(&tree, source, Language::Ocaml);
        assert!(
            !defs.is_empty(),
            "OCaml definitions array must be non-empty; got 0"
        );
        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        assert!(
            names.contains(&"top_level"),
            "OCaml: expected 'top_level' in definitions, got {:?}",
            names
        );
        assert!(
            names.contains(&"another_func"),
            "OCaml: expected 'another_func' in definitions, got {:?}",
            names
        );
        assert!(
            names.contains(&"factorial"),
            "OCaml: expected 'factorial' in definitions, got {:?}",
            names
        );
        // Anonymous entry-point let () = ... must not appear
        assert!(
            !names.contains(&"()"),
            "OCaml: '()' binding must not appear in definitions"
        );
    }

    // ── Bug fix: Kotlin companion object must produce a named definition ──

    #[test]
    fn test_kotlin_companion_object_definition() {
        let source = r#"
class Animal(val name: String) {
    fun speak(): String = "..."

    companion object {
        fun create(name: String): Animal = Animal(name)
    }
}
"#;
        let tree = parse(source, Language::Kotlin).unwrap();
        let defs = extract_definitions(&tree, source, Language::Kotlin);
        let companion = defs.iter().find(|d| d.name == "Companion");
        assert!(
            companion.is_some(),
            "Kotlin: companion object must produce a 'Companion' definition; definitions: {:?}",
            defs.iter().map(|d| (&d.name, &d.kind)).collect::<Vec<_>>()
        );
        assert_eq!(
            companion.unwrap().kind,
            "class",
            "Kotlin companion object kind must be 'class'"
        );
    }

    // ── Bug fix: C struct_specifier without body must not enter definitions ──

    #[test]
    fn test_c_struct_ref_not_emitted_as_definition_val_001() {
        // VAL-001: In C, `struct sockaddr *addr` in a parameter list parses as a
        // `struct_specifier` with a `name` field but NO `body`. It is a type
        // reference, not a definition, and must not appear in definitions[].
        let source = r#"
int open_connection(struct sockaddr *addr, struct sockaddr_in *sin) {
    return 0;
}
"#;
        let tree = parse(source, Language::C).unwrap();
        let defs = extract_definitions(&tree, source, Language::C);
        let names: Vec<String> = defs.iter().map(|d| d.name.clone()).collect();

        assert!(
            names.contains(&"open_connection".to_string()),
            "VAL-001: open_connection must be in definitions; got {:?}",
            names
        );
        assert!(
            !names.contains(&"sockaddr".to_string()),
            "VAL-001: bare struct_specifier `struct sockaddr` (no body) \
             must NOT appear in definitions; got {:?}",
            names
        );
        assert!(
            !names.contains(&"sockaddr_in".to_string()),
            "VAL-001: bare struct_specifier `struct sockaddr_in` (no body) \
             must NOT appear in definitions; got {:?}",
            names
        );
    }

    // ── Bug fix: Swift init_declaration must appear in definitions as method ──

    #[test]
    fn test_swift_init_emitted_as_method_definition_val_002() {
        // VAL-002: Swift `init` inside a class must appear in definitions[]
        // with kind="method". `extract_swift_methods` already handles this for
        // the methods[] array; definitions[] must be consistent.
        let source = r#"
class Foo {
    var x: Int = 0
    init(x: Int) { self.x = x }
    func bar() {}
}
"#;
        let tree = parse(source, Language::Swift).unwrap();
        let defs = extract_definitions(&tree, source, Language::Swift);
        let named: Vec<(String, String)> = defs
            .iter()
            .map(|d| (d.name.clone(), d.kind.clone()))
            .collect();

        let init = defs.iter().find(|d| d.name == "init");
        assert!(
            init.is_some(),
            "VAL-002: Swift init must be in definitions; got {:?}",
            named
        );
        assert_eq!(
            init.unwrap().kind,
            "method",
            "VAL-002: Swift init inside class must have kind='method'; got {:?}",
            named
        );
    }

    // ── Bug fix: Java constructor_declaration must appear as method ─────

    #[test]
    fn test_java_constructor_emitted_as_method_definition_val_003() {
        // VAL-003: Java `public Store()` constructor must appear in
        // definitions[] with kind="method" (mirroring C# / existing methods).
        let source = r#"
public class Store {
    public Store() {}
    public void get() {}
}
"#;
        let tree = parse(source, Language::Java).unwrap();
        let defs = extract_definitions(&tree, source, Language::Java);
        let named: Vec<(String, String)> = defs
            .iter()
            .map(|d| (d.name.clone(), d.kind.clone()))
            .collect();

        let ctor = defs
            .iter()
            .find(|d| d.name == "Store" && d.kind == "method");
        assert!(
            ctor.is_some(),
            "VAL-003: Java constructor `Store` must be in definitions with \
             kind='method'; got {:?}",
            named
        );
        // Regular method still present
        assert!(
            defs.iter().any(|d| d.name == "get" && d.kind == "method"),
            "VAL-003: Java method `get` must remain in definitions; got {:?}",
            named
        );
    }

    // ── Bug fix: Class-scope fields must appear in definitions as kind=field ──

    #[test]
    fn test_class_fields_emitted_as_definitions_val_004() {
        // VAL-004: Class-scope field/property declarations must appear in
        // definitions[] with kind="field". Covers Java, Kotlin, Swift, TS.
        //
        // Guard: Kotlin top-level `val/var` parses as property_declaration
        // too, but must NOT be emitted as a field because it is not inside a
        // class_body.

        // Java
        {
            let source = r#"
public class Store {
    private int count = 0;
    public String name;
    int x, y;
    public void get() {}
}
"#;
            let tree = parse(source, Language::Java).unwrap();
            let defs = extract_definitions(&tree, source, Language::Java);
            let fields: Vec<String> = defs
                .iter()
                .filter(|d| d.kind == "field")
                .map(|d| d.name.clone())
                .collect();
            for expected in ["count", "name", "x", "y"] {
                assert!(
                    fields.contains(&expected.to_string()),
                    "VAL-004 (Java): field `{}` must appear in definitions; \
                     got fields={:?}, all defs={:?}",
                    expected,
                    fields,
                    defs.iter().map(|d| (&d.name, &d.kind)).collect::<Vec<_>>()
                );
            }
        }

        // Kotlin: class-scope val/var must be fields; top-level must NOT.
        {
            let source = r#"
class Foo {
    val x: Int = 0
    var y: String = "hi"
    fun bar() {}
}

val topLevelX = 1
"#;
            let tree = parse(source, Language::Kotlin).unwrap();
            let defs = extract_definitions(&tree, source, Language::Kotlin);
            let fields: Vec<String> = defs
                .iter()
                .filter(|d| d.kind == "field")
                .map(|d| d.name.clone())
                .collect();
            assert!(
                fields.contains(&"x".to_string()),
                "VAL-004 (Kotlin): class-scope `val x` must be a field; \
                 got fields={:?}",
                fields
            );
            assert!(
                fields.contains(&"y".to_string()),
                "VAL-004 (Kotlin): class-scope `var y` must be a field; \
                 got fields={:?}",
                fields
            );
            assert!(
                !fields.contains(&"topLevelX".to_string()),
                "VAL-004 (Kotlin): top-level `val topLevelX` must NOT be a \
                 field (only class-scope properties are fields); got \
                 fields={:?}",
                fields
            );
        }

        // Swift
        {
            let source = r#"
class Foo {
    var x: Int = 0
    let y: String = "hi"
    func bar() {}
}
"#;
            let tree = parse(source, Language::Swift).unwrap();
            let defs = extract_definitions(&tree, source, Language::Swift);
            let fields: Vec<String> = defs
                .iter()
                .filter(|d| d.kind == "field")
                .map(|d| d.name.clone())
                .collect();
            for expected in ["x", "y"] {
                assert!(
                    fields.contains(&expected.to_string()),
                    "VAL-004 (Swift): class-scope property `{}` must be a \
                     field; got fields={:?}",
                    expected,
                    fields
                );
            }
        }

        // TypeScript
        {
            let source = r#"
class Foo {
    public count: number = 0;
    name: string = "hi";
    bar() {}
}
"#;
            let tree = parse(source, Language::TypeScript).unwrap();
            let defs = extract_definitions(&tree, source, Language::TypeScript);
            let fields: Vec<String> = defs
                .iter()
                .filter(|d| d.kind == "field")
                .map(|d| d.name.clone())
                .collect();
            for expected in ["count", "name"] {
                assert!(
                    fields.contains(&expected.to_string()),
                    "VAL-004 (TypeScript): class field `{}` must be in \
                     definitions; got fields={:?}",
                    expected,
                    fields
                );
            }
        }
    }

    /// VAL-001: TypeScript signature-only methods (abstract class methods
    /// and interface methods) must appear in both `definitions[]` (kind=method)
    /// and `methods[]`. Previously `classify_definition_node` only matched
    /// `method_definition`, so `method_signature` / `abstract_method_signature`
    /// nodes were silently dropped.
    #[test]
    fn test_typescript_abstract_and_interface_methods_emitted_val_001() {
        let source = r#"
export abstract class Repo<T> {
  abstract save(item: T): Promise<void>;
  find(id: string): T | null { return null; }
}
interface IFace {
  greet(name: string): void;
  defaulted(): number;
}
"#;
        let tree = parse(source, Language::TypeScript).unwrap();

        // === definitions[] assertions ===
        let defs = extract_definitions(&tree, source, Language::TypeScript);
        let by_name: std::collections::BTreeMap<String, String> = defs
            .iter()
            .map(|d| (d.name.clone(), d.kind.clone()))
            .collect();

        assert_eq!(
            by_name.get("Repo").map(String::as_str),
            Some("class"),
            "VAL-001: `Repo` must be kind=class; got defs={:?}",
            defs
        );
        assert_eq!(
            by_name.get("IFace").map(String::as_str),
            Some("interface"),
            "VAL-001: `IFace` must be kind=interface; got defs={:?}",
            defs
        );
        for expected in ["save", "find", "greet", "defaulted"] {
            assert_eq!(
                by_name.get(expected).map(String::as_str),
                Some("method"),
                "VAL-001: `{}` must appear in definitions with kind=method; got defs={:?}",
                expected,
                defs
            );
        }

        // === methods[] assertions ===
        let methods = extract_methods(&tree, source, Language::TypeScript);
        for expected in ["save", "find", "greet", "defaulted"] {
            assert!(
                methods.contains(&expected.to_string()),
                "VAL-001: `{}` must appear in methods[]; got methods={:?}",
                expected,
                methods
            );
        }
    }

    // =========================================================================
    // anonymous-callback-definitions-v1
    // =========================================================================

    /// Every `kind == "call"` definition, as `(name, line_start, line_end)`.
    fn call_defs(source: &str, lang: Language) -> Vec<(String, u32, u32)> {
        let tree = parse(source, lang).expect("parse");
        extract_definitions(&tree, source, lang)
            .into_iter()
            .filter(|d| d.kind == "call")
            .map(|d| (d.name, d.line_start, d.line_end))
            .collect()
    }

    #[test]
    fn test_anon_callback_named_from_its_call_js() {
        // The motivating case: mocha's setup hook. Before this, the whole block was invisible —
        // classified as a function, then dropped for having no name.
        let source = "suiteSetup(async function () {\n  const a = 1;\n  return a;\n});\n";
        let defs = call_defs(source, Language::JavaScript);
        assert_eq!(
            defs,
            vec![("suiteSetup".to_string(), 1, 4)],
            "the call's FULL range must be mapped (the unit a reader opens and an editor replaces)"
        );
    }

    #[test]
    fn test_anon_callback_title_slug_disambiguates_siblings() {
        // Two `test(…)` calls: the callee alone would name both identically, and a name-keyed
        // consumer (fastedit edit --replace) resolves first-match-wins — it would edit the
        // wrong one.
        let source =
            "test('first case', () => {\n  a();\n});\ntest('second case', () => {\n  b();\n});\n";
        let defs = call_defs(source, Language::TypeScript);
        assert_eq!(
            defs,
            vec![
                ("test:first-case".to_string(), 1, 3),
                ("test:second-case".to_string(), 4, 6),
            ],
            "titles make sibling calls distinguishable AND stable against inserting a sibling"
        );
    }

    #[test]
    fn test_anon_callback_member_callee_is_dot_free() {
        // `fastedit edit --replace` splits a name on its FIRST dot to mean Class.method, so a name
        // like `http.HandleFunc` could never resolve. Last segment only; full text in signature.
        let source = "func main() {\n\thttp.HandleFunc(\"/api\", func(w int, r int) {\n\t\tprintln(w)\n\t})\n}\n";
        let tree = parse(source, Language::Go).unwrap();
        let def = extract_definitions(&tree, source, Language::Go)
            .into_iter()
            .find(|d| d.kind == "call")
            .expect("Go func_literal argument must be mapped");
        assert!(
            !def.name.contains('.'),
            "name must be dot-free, got {}",
            def.name
        );
        assert!(def.name.starts_with("HandleFunc"), "got {}", def.name);
        assert!(
            def.signature.contains("http.HandleFunc"),
            "the full callee belongs in signature, got {}",
            def.signature
        );
    }

    #[test]
    fn test_anon_callback_collisions_get_stable_ordinals() {
        // Real code from this project's own test suite: two DIFFERENT `.then(…)` calls on one
        // line. Same derived name, same range — only an ordinal separates them.
        let source =
            "const r = Promise.race([closed.then(() => true), sleep(5).then(() => false)]);\n";
        let names: Vec<String> = call_defs(source, Language::TypeScript)
            .into_iter()
            .map(|(n, _, _)| n)
            .collect();
        assert_eq!(
            names,
            vec!["then".to_string(), "then#2".to_string()],
            "same-named calls must be separable; numbering follows source order"
        );
    }

    #[test]
    fn test_anon_callback_emitted_once_per_call_not_per_nested_callable() {
        // tree-sitter-python nests a `lambda` inside the `lambda` node. Emitting per callable
        // would produce the same call twice, with the same name and range.
        let source = "sorted(items, key=lambda a:\n    a.b\n)\n";
        let defs = call_defs(source, Language::Python);
        assert_eq!(defs.len(), 1, "one call ⇒ one definition, got {defs:?}");
        assert_eq!(defs[0].0, "sorted");
    }

    #[test]
    fn test_anon_callback_ruby_block_and_nesting() {
        // RSpec is the same shape as mocha, via `do … end`. Nested blocks must BOTH appear:
        // the outer describe is the region you read, the inner it is the region you edit.
        let source =
            "describe 'a widget' do\n  it 'works' do\n    expect(1).to eq(1)\n  end\nend\n";
        let defs = call_defs(source, Language::Ruby);
        assert_eq!(
            defs,
            vec![
                ("describe:a-widget".to_string(), 1, 5),
                ("it:works".to_string(), 2, 4),
            ],
            "nested callback regions are strictly contained, and both are mapped"
        );
    }

    #[test]
    fn test_named_callable_is_left_to_the_generic_path() {
        // A closure bound to a name is NOT anonymous — the generic path already names it from the
        // declarator. Emitting it here too would double-count it under two different kinds.
        let source = "const handler = () => {\n  return 1;\n};\n";
        assert!(
            call_defs(source, Language::TypeScript).is_empty(),
            "a variable-bound arrow must not be re-emitted as a call"
        );
    }

    #[test]
    fn test_c_has_no_anonymous_callable_form() {
        // Not an oversight — C has no lambda, so there is nothing to name. Asserted so a future
        // table edit cannot quietly start inventing entries for it.
        let source = "int main(void) {\n  return 0;\n}\n";
        assert!(call_defs(source, Language::C).is_empty());
    }

    #[test]
    fn test_anon_callback_ruby_receiver_call_is_named_from_method() {
        // `RSpec.describe` is receiver + method fields with no single callee node; child(0) is the
        // receiver alone, which used to name every top-level RSpec block `RSpec`.
        let source =
            "RSpec.describe 'Widget' do\n  it 'works' do\n    expect(1).to eq(1)\n  end\nend\n";
        let defs = call_defs(source, Language::Ruby);
        assert_eq!(
            defs,
            vec![
                ("describe:widget".to_string(), 1, 5),
                ("it:works".to_string(), 2, 4),
            ]
        );
    }

    #[test]
    fn test_anon_callback_kotlin_trailing_lambda_callee_is_bare_name() {
        // Kotlin nests the parenthesised call INSIDE the trailing-lambda call, so the callee slot
        // reads `describe("a thing")` unless peeled. The title still comes from that inner call.
        let source = "fun main() {\n  describe(\"a thing\") {\n    println(1)\n  }\n}\n";
        let defs = call_defs(source, Language::Kotlin);
        assert_eq!(defs, vec![("describe:a-thing".to_string(), 2, 4)]);
    }

    #[test]
    fn test_anon_callback_one_region_per_call_with_two_callables() {
        // Two callables handed to one call: the first owns the region. The second used to emit
        // the same range again, titled by the string inside the first callable.
        let source = "run(() => \"inner\", () => {\n  b();\n});\n";
        let defs = call_defs(source, Language::JavaScript);
        assert_eq!(defs, vec![("run".to_string(), 1, 3)]);
    }

    #[test]
    fn test_anon_callback_title_ignores_the_callee_chain() {
        // `fetch("url").then(cb)`: the string belongs to `fetch`, not to the `then` region.
        let source = "fetch(\"url\").then((r) => {\n  a(r);\n});\n";
        let defs = call_defs(source, Language::TypeScript);
        assert_eq!(defs, vec![("then".to_string(), 1, 3)]);
    }

    #[test]
    fn test_anon_callback_elixir_def_and_control_forms_are_not_callbacks() {
        // `def`/`defmodule`/`if` are `call` + `do_block` too. The def-family is already a
        // definition (a `def` row beside `bar` shadows it); `if` is not something anyone opens.
        let source = "defmodule Foo do\n  def bar(x) do\n    if x do\n      :ok\n    end\n  end\n\n  test \"a title\" do\n    assert 1 == 1\n  end\nend\n";
        let defs = call_defs(source, Language::Elixir);
        assert_eq!(defs, vec![("test:a-title".to_string(), 8, 10)]);
    }

    #[test]
    fn test_anon_callback_php_double_quoted_title() {
        // PHP's double-quoted literal is `encapsed_string`, a different kind from `string`.
        let source = "<?php\ntest(\"double quoted\", function () {\n    return 1;\n});\n";
        let defs = call_defs(source, Language::Php);
        assert_eq!(defs, vec![("test:double-quoted".to_string(), 2, 4)]);
    }

    // ---------------------------------------------------------------------
    // FIX-1a (F1): the `max_results` quota counts SUCCESSFUL extractions
    // only — a file that fails (oversize, wide encoding) does NOT consume
    // it, and the next file is still processed. The pre-parallel loop did
    // this; the parallel fan-out port broke it by taking the quota up
    // front (`files.iter().take(max_results)`), so with a failing FIRST
    // file and `--max-results 1` the report came back EMPTY: the quota was
    // spent on the failure. These pins exercise the ordered merge through
    // the public `get_code_structure` on a directory whose FIRST file
    // fails the size policy.
    //
    // Fixture: a sparse (never-read) oversize `.d.ts` sorts FIRST
    // (`aaa…`), so the fan-out's first candidate fails with
    // `FileTooLarge`; 4 healthy `.ts` files follow and 5 files > 4
    // (`PARALLEL_MIN_FILES`) + a >1 MB total puts the fan-out on the
    // PARALLEL arm — where the regression lived. Sparse via
    // `File::set_len` (the `fs::oversize` boundary-test trick): the size
    // policy only stats the file, extraction never opens it.
    // ---------------------------------------------------------------------
    #[test]
    fn max_results_quota_ignores_failing_files_and_keeps_processing() {
        use std::fs::File;
        use std::io::Write;
        use tempfile::tempdir;

        let dir = tempdir().unwrap();
        // FIRST candidate: oversize auto-generated file (cap + 1 byte, sparse).
        let huge = dir.path().join("aaa.generated.d.ts");
        let mut f = File::create(&huge).unwrap();
        writeln!(f, "export declare const seed: string;").unwrap();
        f.set_len(crate::fs::oversize::MAX_AUTOGEN_FILE_SIZE_BYTES + 1)
            .unwrap();
        drop(f);
        // 4 healthy files — also pushes the corpus onto the parallel arm.
        for (i, name) in ["bbb.ts", "ccc.ts", "ddd.ts", "eee.ts"].iter().enumerate() {
            std::fs::write(
                dir.path().join(name),
                format!("export function fn{i}(): number {{ return {i}; }}\n"),
            )
            .unwrap();
        }

        // Quota 1: the oversize FIRST file must NOT consume the quota —
        // bbb.ts is extracted, the skip is still surfaced.
        let structure = get_code_structure(dir.path(), Language::TypeScript, 1, None).unwrap();
        assert_eq!(
            structure.files.len(),
            1,
            "quota 1 with a failing first file must still yield ONE successful extraction \
             (files: {:?})",
            structure
                .files
                .iter()
                .map(|f| f.path.clone())
                .collect::<Vec<_>>()
        );
        assert!(
            structure.files[0].path.ends_with("bbb.ts"),
            "the quota must land on the first SUCCESSFUL file, got {:?}",
            structure.files[0].path
        );
        assert_eq!(structure.files_skipped, 1, "the oversize skip is surfaced");
        assert!(
            structure
                .warnings
                .iter()
                .any(|w| w.contains("aaa.generated.d.ts")),
            "the oversize warning must survive the merge: {:?}",
            structure.warnings
        );

        // Quota 2: two successes — the failure consumed neither.
        let structure = get_code_structure(dir.path(), Language::TypeScript, 2, None).unwrap();
        let got: Vec<String> = structure
            .files
            .iter()
            .map(|f| f.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(got, vec!["bbb.ts", "ccc.ts"]);
        assert_eq!(structure.files_skipped, 1);

        // Unlimited: everything (the failure never blocked the rest).
        let structure = get_code_structure(dir.path(), Language::TypeScript, 0, None).unwrap();
        assert_eq!(structure.files.len(), 4);
        assert_eq!(structure.files_skipped, 1);
    }
}
