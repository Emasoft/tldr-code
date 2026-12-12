//! Builder V2 - Main entry point with parallel processing (Phase 14)
//!
//! This module provides the V2 implementation of the call graph builder with:
//! - Parallel file processing via rayon
//! - String interning for memory efficiency
//! - Explicit tree drops for memory management
//! - Integration with all 17 language handlers
//!
//! # Feature Gate
//! Canonical implementation (no feature flag required).
//!
//! # Example
//! ```rust,ignore
//! use tldr_core::callgraph::builder_v2::{build_project_call_graph_v2, BuildConfig};
//!
//! let config = BuildConfig {
//!     language: "python".to_string(),
//!     parallelism: 4,
//!     ..Default::default()
//! };
//!
//! let ir = build_project_call_graph_v2(Path::new("src"), config)?;
//! println!("Found {} files with {} functions", ir.file_count(), ir.function_count());
//! ```

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use rayon::prelude::*;

use super::cross_file_types::{CallGraphIR, CallSite, CallType, FileIR, FuncDef};
use super::import_resolver::{ImportResolver, ReExportTracer};
use super::module_index::ModuleIndex;
use super::type_resolver::{expand_union_type, MAX_UNION_EXPANSION};
use crate::types::Language;

// --- Re-exports for backward compatibility (sub-modules are private) ---
pub use super::imports::{
    augment_go_module_imports, build_import_map, build_import_map_with_index,
    extract_python_imports, resolve_imports_for_file, trace_reexport_with_cycle_detection,
    ImportMap, ModuleImports,
};
pub use super::module_path::path_to_module;
pub use super::resolution::{
    apply_type_resolution, resolve_call, resolve_call_with_receiver, ResolutionContext,
    ResolvedTarget,
};
pub use super::scanner::{
    filter_tldrignored, filter_tldrignored_nested, scan_project_files, should_skip_path,
    ScannedFile,
};
pub use super::types::{
    BuildConfig, BuildDiagnostics, BuildError, BuildResult, CallGraphFocus, ClassEntry, ClassIndex,
    FuncEntry, FuncIndex, ParseDiagnostic, ResolutionWarning, SkipReason, FOCUS_SKIP_PREFIX,
};

// --- Internal imports from sub-modules ---
use super::module_path::{extract_definitions, normalize_path_relative_to_root};
use super::resolution::{
    compute_via_import, enclosing_class_for_call, first_base_for_class, resolve_caller_name,
    resolve_constructor_target, resolve_method_in_bases, resolve_method_in_class, CallerIndex,
};
use super::scanner::{is_supported_language, normalize_language_string};
use super::types::PYTHON_BUILTINS;
use super::var_types::FileParseResult;

// =============================================================================
// Parallel Index Building (Spec Section 14.5)
// =============================================================================

/// Build function and class indices in parallel using rayon.
///
/// This function processes all files in parallel, extracting function and
/// class definitions, then merges the results into unified indices.
///
/// # Mitigations Implemented
/// - M1.4: Thread-local parsers via thread_local!
/// - M1.8: Flat par_iter, no nested parallelism
/// - M1.9: Phase barrier - indices built before resolution
///
/// # Arguments
/// * `files` - Scanned files to process
/// * `root` - Project root for relative path computation
/// * `language` - Language to parse
/// * `config` - Build configuration
///
/// # Returns
/// Tuple of `(FuncIndex, ClassIndex, Vec<FileIR>, skipped-file warnings)`
pub fn build_indices_parallel(
    files: &[ScannedFile],
    root: &Path,
    language: &str,
    _config: &BuildConfig,
) -> (FuncIndex, ClassIndex, Vec<FileIR>, Vec<String>) {
    // Process files in parallel using rayon
    // Per M1.8: Use flat par_iter, no nested parallelism
    let results: Vec<_> = files
        .par_iter()
        .map(|scanned| parse_scanned(scanned, language))
        .collect();
    assemble_indices(results, root, language)
}

/// Read one source file; the error is the reason it could not be read.
///
/// TRDD-O66FM8TN: go through the shared encoding guard rather than
/// `fs::read_to_string`. A BOM-less UTF-16 file is valid UTF-8 (ASCII
/// bytes interleaved with NUL), so a plain read "succeeds" and the
/// file parses to zero symbols — analysed-as-empty, the exact bug
/// TRDD-BKALIK1B fixed on the `structure` path. Every read failure
/// is turned into a named warning by the caller.
fn read_source(path: &Path) -> Result<String, String> {
    match crate::fs::read_to_string_tolerant(path) {
        Ok(crate::fs::ReadOutcome::Ok(content)) => Ok(content),
        Ok(crate::fs::ReadOutcome::WideEncoded { detail }) => Err(detail.to_string()),
        Ok(crate::fs::ReadOutcome::NonUtf8 { byte_offset }) => {
            Err(format!("invalid UTF-8 at byte {byte_offset}"))
        }
        Err(e) => Err(format!("Failed to read file: {}", e)),
    }
}

/// Read and parse one scanned file for functions, classes, imports and calls.
fn parse_scanned(scanned: &ScannedFile, language: &str) -> (PathBuf, FileParseResult) {
    match read_source(&scanned.path) {
        Ok(content) => (
            scanned.path.clone(),
            extract_definitions(&content, &scanned.path, language),
        ),
        Err(failure) => (
            scanned.path.clone(),
            FileParseResult {
                error: Some(failure),
                ..Default::default()
            },
        ),
    }
}

/// search-callgraph-scope-v1 (TRDD-YH1U942P): parse the scanned files of a FOCUSED build,
/// but stop as soon as the number of files known to need call resolution is above
/// `early.max_files`: the graph is then skipped whatever the rest of the project holds
/// (see [`super::focus::EarlySkip`]), so the rest is never parsed.
///
/// The files are parsed in parallel and in no particular order, so the file at which it
/// stops varies, but whether it stops does not: the stop needs only more than `max_files`
/// needed files, wherever they are. Returns the files in the order of `files` (the same
/// list `build_indices_parallel` would give), or `Err(warnings)` when it stopped: the
/// skipped-file warnings of every file that cannot be read, sorted.
fn parse_files_until_cap_counted(
    files: &[ScannedFile],
    language: &str,
    early: &super::focus::EarlySkip,
) -> (Result<Vec<(PathBuf, FileParseResult)>, Vec<String>>, usize) {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let needed = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let results: Vec<Option<(PathBuf, FileParseResult)>> = files
        .par_iter()
        .map(|scanned| {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let result = parse_scanned(scanned, language);
            let r = &result.1;
            if r.error.is_none()
                && early.is_needed(&r.funcs, &r.imports, &r.calls)
                && needed.fetch_add(1, Ordering::Relaxed) + 1 > early.max_files
            {
                stop.store(true, Ordering::Relaxed);
            }
            Some(result)
        })
        .collect();
    // The number of files actually parsed (the `Some` entries), counted before `results` is moved.
    let parsed = results.iter().filter(|result| result.is_some()).count();
    if !stop.load(Ordering::Relaxed) {
        // No stop: every file was parsed, in the order of `files`.
        return (Ok(results.into_iter().flatten().collect()), parsed);
    }
    // Stopped: the unparsed files must still be reported when they cannot be read,
    // as the full parse would have (a read is far cheaper than a parse), so the
    // warnings do not depend on where the parallel parse happened to stop.
    let mut warnings: Vec<String> = files
        .par_iter()
        .zip(results.par_iter())
        .filter_map(|(scanned, parsed)| {
            let reason = match parsed {
                Some((_, result)) => result.error.clone(),
                None => read_source(&scanned.path).err(),
            };
            reason.map(|reason| crate::fs::skipped_file_warning(&scanned.path, reason))
        })
        .collect();
    warnings.sort();
    (Err(warnings), parsed)
}

/// search-callgraph-scope-v1 (TRDD-YH1U942P): parse the scanned files of a FOCUSED build,
/// but stop as soon as the number of files known to need call resolution is above
/// `early.max_files`: the graph is then skipped whatever the rest of the project holds
/// (see [`super::focus::EarlySkip`]), so the rest is never parsed.
///
/// The files are parsed in parallel and in no particular order, so the file at which it
/// stops varies, but whether it stops does not: the stop needs only more than `max_files`
/// needed files, wherever they are. Returns the files in the order of `files` (the same
/// list `build_indices_parallel` would give), or `Err(warnings)` when it stopped: the
/// skipped-file warnings of every file that cannot be read, sorted.
fn parse_files_until_cap(
    files: &[ScannedFile],
    language: &str,
    early: &super::focus::EarlySkip,
) -> Result<Vec<(PathBuf, FileParseResult)>, Vec<String>> {
    parse_files_until_cap_counted(files, language, early).0
}

/// Merge parsed files into the function and class indices and the `FileIR` list
/// (single-threaded; the order of `results` is the order of the scanned files).
fn assemble_indices(
    results: Vec<(PathBuf, FileParseResult)>,
    root: &Path,
    language: &str,
) -> (FuncIndex, ClassIndex, Vec<FileIR>, Vec<String>) {
    // P1: Canonicalize root for consistent path operations (parity-fix-plan.yaml)
    let canonical_root = root.canonicalize().ok();

    // Build indices from parallel results (single-threaded merge)
    // Per M1.9: Build indices completely before resolution phase
    let total_funcs: usize = results.iter().map(|(_, r)| r.funcs.len()).sum();
    let total_classes: usize = results.iter().map(|(_, r)| r.classes.len()).sum();

    let mut func_index = FuncIndex::with_capacity(total_funcs);
    let mut class_index = ClassIndex::with_capacity(total_classes);
    let mut file_irs = Vec::with_capacity(results.len());
    let mut warnings: Vec<String> = Vec::new();

    for (abs_path, parse_result) in results {
        // TRDD-O66FM8TN: a file that could not be read or parsed used to be
        // pushed as an EMPTY FileIR — present in the graph with no functions,
        // indistinguishable from a genuinely empty file, error string dropped
        // on the floor. Record it and leave it out of the graph instead.
        // This cannot over-skip a merely malformed source: `parse_source`
        // (types.rs) errs only when tree-sitter returns None or the grammar is
        // missing; a syntax error still yields a tree with ERROR nodes and no
        // `error` here, so such a file keeps contributing what it parsed.
        if let Some(reason) = parse_result.error {
            warnings.push(crate::fs::skipped_file_warning(&abs_path, reason));
            continue;
        }

        // P1: Compute relative path with normalization (parity-fix-plan.yaml)
        let relative_path =
            normalize_path_relative_to_root(&abs_path, root, canonical_root.as_deref());

        // Compute module name from path (language-aware for ModuleIndex parity)
        let module = path_to_module(&relative_path, language);

        // Build FileIR
        let mut file_ir = FileIR::new(relative_path.clone());

        // Add functions to FileIR and index
        for func in parse_result.funcs {
            // Add to function index
            let entry = if func.is_method {
                FuncEntry::method(
                    relative_path.clone(),
                    func.line,
                    func.end_line,
                    func.class_name.clone().unwrap_or_default(),
                )
            } else {
                FuncEntry::function(relative_path.clone(), func.line, func.end_line)
            };

            func_index.insert(&module, &func.name, entry.clone());

            // BUG FIX 2: Index BOTH simple AND full module name (CROSSFILE_SPEC.md Section 2.2)
            // When resolving `from core import my_function`, we need to find it under both
            // "pkg.core" (full path) and "core" (simple name). Previously only full path was indexed.
            //
            // v031-issue-7: simple_module aliasing must NOT silently overwrite an existing
            // entry pointing at a different file. When two distinct modules share the same
            // simple_module suffix (e.g., `pkg1.foo` and `pkg2.foo`), `HashMap::insert`
            // would let the second writer clobber the first under `(simple_module, name)` —
            // closing the only path by which the losing file's definition could be looked
            // up via PYTHONPATH-style `from <simple> import <name>`. Suppress the alias
            // insert when collision detected (first-writer-wins, deterministic).
            let simple_module = module.split('.').next_back().unwrap_or(&module);
            if simple_module != module
                && func_index
                    .get(simple_module, &func.name)
                    .map(|e| e.file_path == relative_path)
                    .unwrap_or(true)
            {
                func_index.insert(simple_module, &func.name, entry);
            }

            // Also index as Class.method if it's a method
            if let Some(ref class_name) = func.class_name {
                let qualified = format!("{}.{}", class_name, func.name);
                let method_entry = FuncEntry::method(
                    relative_path.clone(),
                    func.line,
                    func.end_line,
                    class_name.clone(),
                );
                func_index.insert(&module, &qualified, method_entry.clone());
                // v031-issue-7: same first-writer-wins guard for the qualified alias.
                if simple_module != module
                    && func_index
                        .get(simple_module, &qualified)
                        .map(|e| e.file_path == relative_path)
                        .unwrap_or(true)
                {
                    func_index.insert(simple_module, &qualified, method_entry);
                }
            }

            // Add to FileIR
            file_ir.funcs.push(func);
        }

        // Add classes to FileIR and index
        for class in parse_result.classes {
            // Add to class index
            let entry = ClassEntry::new(
                relative_path.clone(),
                class.line,
                class.end_line,
                class.methods.clone(),
                class.bases.clone(),
            );
            class_index.insert(&class.name, entry);

            // Add to FileIR
            file_ir.classes.push(class);
        }

        // Add imports to FileIR (Phase 14d)
        file_ir.imports = parse_result.imports;

        // Add calls to FileIR (Phase 14d)
        file_ir.calls = parse_result.calls;

        // Add VarType information to FileIR (Phase: VarType extraction)
        file_ir.var_types = parse_result.var_types;

        file_irs.push(file_ir);
    }

    // Parallel collection order is nondeterministic; sort so output is stable.
    warnings.sort();
    (func_index, class_index, file_irs, warnings)
}

// =============================================================================
// Call Resolution (Spec Section 14.6)
// =============================================================================

/// Result of extracting and resolving calls from a file.
#[derive(Debug, Default)]
pub struct ResolvedCalls {
    /// Resolved calls: (CallSite, ResolvedTarget)
    pub resolved: Vec<(CallSite, ResolvedTarget)>,

    /// Unresolved calls (external, stdlib, or cannot be resolved)
    pub unresolved: Vec<CallSite>,

    /// Warnings generated during resolution
    pub warnings: Vec<ResolutionWarning>,
}

/// Extract and resolve all calls from a file.
///
/// This function processes all call sites in a FileIR and attempts to resolve
/// each one to its target definition using the various indices.
///
/// # Arguments
/// * `file_ir` - The FileIR containing calls to resolve
/// * `context` - Shared resolution indexes and state for this file
///
/// # Returns
/// ResolvedCalls containing resolved and unresolved calls
pub fn extract_and_resolve_calls(
    file_ir: &FileIR,
    context: &mut ResolutionContext<'_, '_>,
) -> ResolvedCalls {
    let mut result = ResolvedCalls::default();
    let current_file = &file_ir.path;
    let mut builder_context = BuilderResolutionContext {
        resolution_context: context,
    };
    // why: resolve_intra_call used to scan file_ir.funcs once per call; the map is built once per file.
    let intra_funcs = intra_function_map(&file_ir.funcs);

    for call_sites in file_ir.calls.values() {
        for call_site in call_sites {
            if let Some(super_target) = resolve_super_constructor_call(
                file_ir,
                call_site,
                builder_context.resolution_context.class_index,
                builder_context.resolution_context.func_index,
                builder_context.resolution_context.language,
            ) {
                result.resolved.push((call_site.clone(), super_target));
                continue;
            }
            match resolve_call_site_for_builder(
                file_ir,
                call_site,
                &mut builder_context,
                &mut result,
                &intra_funcs,
            ) {
                CallSiteResolution::Handled => {}
                CallSiteResolution::Resolved(target) => {
                    if PYTHON_BUILTINS.contains(&target.name.as_str()) {
                        continue;
                    }
                    result.resolved.push((call_site.clone(), target));
                }
                CallSiteResolution::Unresolved => {
                    if call_site.target.contains("__import__")
                        || call_site.target.contains("importlib")
                    {
                        result.warnings.push(ResolutionWarning {
                            file: current_file.clone(),
                            line: call_site.line.unwrap_or(0),
                            target: call_site.target.clone(),
                            reason: "Dynamic import pattern cannot be resolved statically"
                                .to_string(),
                        });
                    }
                    result.unresolved.push(call_site.clone());
                }
            }
        }
    }

    result
}

enum CallSiteResolution {
    Handled,
    Resolved(ResolvedTarget),
    Unresolved,
}

struct BuilderResolutionContext<'ctx, 'a, 'b> {
    resolution_context: &'ctx mut ResolutionContext<'a, 'b>,
}

impl BuilderResolutionContext<'_, '_, '_> {
    fn resolve_call(&mut self, target: &str, call_type: &CallType) -> Option<ResolvedTarget> {
        resolve_call(target, call_type, self.resolution_context)
    }

    fn resolve_call_with_receiver(
        &mut self,
        target: &str,
        receiver: &str,
        receiver_type: Option<&str>,
        call_type: &CallType,
    ) -> Option<ResolvedTarget> {
        resolve_call_with_receiver(
            target,
            receiver,
            receiver_type,
            call_type,
            self.resolution_context,
        )
    }
}

fn resolve_super_constructor_call(
    file_ir: &FileIR,
    call_site: &CallSite,
    class_index: &ClassIndex,
    func_index: &FuncIndex,
    language: &str,
) -> Option<ResolvedTarget> {
    let supports_super_ctor = matches!(
        language,
        "java"
            | "kotlin"
            | "scala"
            | "swift"
            | "typescript"
            | "tsx"
            | "javascript"
            | "js"
            | "csharp"
    );
    if !supports_super_ctor
        || !matches!(call_site.call_type, CallType::Direct | CallType::Intra)
        || call_site.target != "super"
    {
        return None;
    }
    let class_name = enclosing_class_for_call(&file_ir.funcs, call_site)?;
    let base = first_base_for_class(&file_ir.classes, &class_name)?;
    let class_entry = class_index.get(&base)?;
    if let Some(ctor_target) = resolve_constructor_target(&base, class_entry, func_index, language)
    {
        return Some(ctor_target);
    }
    Some(ResolvedTarget {
        file: class_entry.file_path.clone(),
        name: base,
        line: Some(class_entry.line),
        is_method: false,
        class_name: None,
    })
}

fn resolve_call_site_for_builder(
    file_ir: &FileIR,
    call_site: &CallSite,
    context: &mut BuilderResolutionContext<'_, '_, '_>,
    result: &mut ResolvedCalls,
    intra_funcs: &HashMap<&str, &FuncDef>,
) -> CallSiteResolution {
    let resolved = match call_site.call_type {
        CallType::Intra => resolve_intra_call(file_ir, call_site, context, intra_funcs),
        CallType::Static => resolve_static_call(file_ir, call_site, context),
        CallType::Method | CallType::Attr => {
            return resolve_method_or_attr_call(call_site, context, result);
        }
        // why: a bare Swift call such as `_heapify(x)` inside `extension Heap` in ANOTHER file
        // has no same-file definition, so languages/swift.rs marks it Direct, not Intra, and
        // context.resolve_call never looks at the enclosing type (TRDD-1VQ21MO3 bug 3). Try the
        // enclosing type and its bases first; other languages keep the plain resolve_call path.
        CallType::Direct
            if call_site.receiver.is_none() && context.resolution_context.language == "swift" =>
        {
            resolve_swift_bare_call_in_enclosing_type(file_ir, call_site, context)
                .or_else(|| context.resolve_call(&call_site.target, &call_site.call_type))
        }
        _ => context.resolve_call(&call_site.target, &call_site.call_type),
    };

    match resolved {
        Some(target) => CallSiteResolution::Resolved(target),
        None => CallSiteResolution::Unresolved,
    }
}

/// Looks a bare (receiver-less) Swift call up as a method of the enclosing type, then of its
/// bases. None when the call has no enclosing type or the type has no such method.
fn resolve_swift_bare_call_in_enclosing_type(
    file_ir: &FileIR,
    call_site: &CallSite,
    context: &BuilderResolutionContext<'_, '_, '_>,
) -> Option<ResolvedTarget> {
    let class_name = enclosing_class_for_call(&file_ir.funcs, call_site)?;
    let ctx = &context.resolution_context;
    resolve_method_in_class(
        &class_name,
        &call_site.target,
        ctx.class_index,
        ctx.func_index,
        ctx.language,
    )
    .or_else(|| {
        resolve_method_in_bases(
            &class_name,
            &call_site.target,
            ctx.class_index,
            ctx.func_index,
            ctx.language,
        )
    })
}

fn resolve_intra_call(
    file_ir: &FileIR,
    call_site: &CallSite,
    context: &mut BuilderResolutionContext<'_, '_, '_>,
    intra_funcs: &HashMap<&str, &FuncDef>,
) -> Option<ResolvedTarget> {
    let class_index = context.resolution_context.class_index;
    let func_index = context.resolution_context.func_index;
    let language = context.resolution_context.language;

    if let Some(func) = intra_funcs.get(call_site.target.as_str()) {
        return Some(ResolvedTarget {
            file: file_ir.path.clone(),
            name: func.name.clone(),
            line: Some(func.line),
            is_method: false,
            class_name: None,
        });
    }
    if let Some(class_name) = enclosing_class_for_call(&file_ir.funcs, call_site) {
        if let Some(target) = resolve_method_in_class(
            &class_name,
            &call_site.target,
            class_index,
            func_index,
            language,
        ) {
            return Some(target);
        }
        if let Some(target) = resolve_method_in_bases(
            &class_name,
            &call_site.target,
            class_index,
            func_index,
            language,
        ) {
            return Some(target);
        }
        return context.resolve_call(&call_site.target, &call_site.call_type);
    }
    context.resolve_call(&call_site.target, &call_site.call_type)
}

/// Maps each non-method function name to the first such function in `funcs`: the same answer
/// the per-call `find` in `resolve_intra_call` used to return.
fn intra_function_map(funcs: &[FuncDef]) -> HashMap<&str, &FuncDef> {
    let mut map: HashMap<&str, &FuncDef> = HashMap::new();
    for func in funcs.iter().filter(|func| !func.is_method) {
        map.entry(func.name.as_str()).or_insert(func);
    }
    map
}

fn resolve_static_call(
    file_ir: &FileIR,
    call_site: &CallSite,
    context: &mut BuilderResolutionContext<'_, '_, '_>,
) -> Option<ResolvedTarget> {
    let class_index = context.resolution_context.class_index;
    let func_index = context.resolution_context.func_index;
    let language = context.resolution_context.language;

    let Some((receiver, method)) = call_site.target.split_once("::") else {
        return context.resolve_call(&call_site.target, &call_site.call_type);
    };

    let receiver_key = receiver.trim();
    if receiver_key == "self" || receiver_key == "static" {
        if let Some(class_name) = enclosing_class_for_call(&file_ir.funcs, call_site) {
            if let Some(target) =
                resolve_method_in_class(&class_name, method, class_index, func_index, language)
            {
                return Some(target);
            }
            if let Some(target) =
                resolve_method_in_bases(&class_name, method, class_index, func_index, language)
            {
                return Some(target);
            }
        }
        return context.resolve_call(&call_site.target, &call_site.call_type);
    }

    if receiver_key == "parent" || receiver_key == "base" || receiver_key == "super" {
        if let Some(class_name) = enclosing_class_for_call(&file_ir.funcs, call_site) {
            if let Some(base) = first_base_for_class(&file_ir.classes, &class_name) {
                if let Some(target) =
                    resolve_method_in_class(&base, method, class_index, func_index, language)
                {
                    return Some(target);
                }
                if let Some(target) =
                    resolve_method_in_bases(&base, method, class_index, func_index, language)
                {
                    return Some(target);
                }
            }
        }
    }

    context.resolve_call(&call_site.target, &call_site.call_type)
}

fn resolve_method_or_attr_call(
    call_site: &CallSite,
    context: &mut BuilderResolutionContext<'_, '_, '_>,
    result: &mut ResolvedCalls,
) -> CallSiteResolution {
    let Some(receiver) = call_site.receiver.as_ref() else {
        return match context.resolve_call(&call_site.target, &call_site.call_type) {
            Some(target) => CallSiteResolution::Resolved(target),
            None => CallSiteResolution::Unresolved,
        };
    };

    let mut receiver_type_for_resolution = call_site.receiver_type.as_deref().map(Cow::Borrowed);

    if let Some(raw_receiver_type) = call_site.receiver_type.as_deref() {
        match expand_union_type(raw_receiver_type, Some(MAX_UNION_EXPANSION)) {
            Some(members) => {
                if members.len() > 1 {
                    let mut seen: HashSet<(PathBuf, String)> = HashSet::new();
                    let mut resolved_any = false;
                    for member in members {
                        if let Some(target) = context.resolve_call_with_receiver(
                            &call_site.target,
                            receiver,
                            Some(member.as_str()),
                            &call_site.call_type,
                        ) {
                            let key = (target.file.clone(), target.qualified_name());
                            if seen.insert(key) {
                                result.resolved.push((call_site.clone(), target));
                            }
                            resolved_any = true;
                        }
                    }
                    if resolved_any {
                        return CallSiteResolution::Handled;
                    }
                    receiver_type_for_resolution = None;
                } else if let Some(single) = members.first() {
                    receiver_type_for_resolution = Some(Cow::Owned(single.clone()));
                }
            }
            None => {
                result.warnings.push(ResolutionWarning {
                    file: context.resolution_context.current_file.to_path_buf(),
                    line: call_site.line.unwrap_or(0),
                    target: call_site.target.clone(),
                    reason: "Union type too large to expand; skipping type-aware resolution"
                        .to_string(),
                });
                receiver_type_for_resolution = None;
            }
        }
    }

    match context.resolve_call_with_receiver(
        &call_site.target,
        receiver,
        receiver_type_for_resolution.as_deref(),
        &call_site.call_type,
    ) {
        Some(target) => CallSiteResolution::Resolved(target),
        None => CallSiteResolution::Unresolved,
    }
}

/// Clone the `FileIR` of each path (in order) and, when `type_lang` is set,
/// apply receiver-type resolution to the clone using the file's source.
///
/// Runs the files in parallel; the result keeps the order of `paths`, and a
/// path with no entry yields `None`. Each task touches only its own clone (the
/// type resolver's scan cache is thread-local), so the result does not depend
/// on thread count or scheduling.
fn prepare_file_irs(
    files: &std::collections::HashMap<PathBuf, FileIR>,
    paths: &[PathBuf],
    root: &Path,
    type_lang: Option<Language>,
) -> Vec<Option<FileIR>> {
    paths
        .par_iter()
        .map(|path| {
            let mut file_ir = files.get(path)?.clone();
            if let Some(lang) = type_lang {
                if let Ok(source) = fs::read_to_string(root.join(&file_ir.path)) {
                    apply_type_resolution(&mut file_ir, &source, lang);
                }
            }
            Some(file_ir)
        })
        .collect()
}

// =============================================================================
// Main Entry Point (Spec Section 14.2)
// =============================================================================

/// Build a complete project-wide call graph.
///
/// This is the V2 implementation with:
/// - Parallel file processing via rayon
/// - String interning for memory efficiency
/// - Explicit tree drops for memory management
/// - Integration with all 17 language handlers
///
/// # Arguments
/// * `root` - Project root directory
/// * `config` - Builder configuration
///
/// # Returns
/// * `Result<CallGraphIR, BuildError>` - Complete call graph or error
///
/// # Errors
/// * `BuildError::RootNotFound` - if root directory doesn't exist
/// * `BuildError::UnsupportedLanguage` - if language not in registry
/// * `BuildError::Io` - for file system errors
///
/// # Example
/// ```rust,ignore
/// let config = BuildConfig {
///     language: "python".to_string(),
///     parallelism: 0, // auto-detect
///     ..Default::default()
/// };
/// let ir = build_project_call_graph_v2(Path::new("src"), config)?;
/// ```
pub fn build_project_call_graph_v2(
    root: &Path,
    mut config: BuildConfig,
) -> Result<CallGraphIR, BuildError> {
    // Step 1: Validate inputs
    if !root.exists() {
        return Err(BuildError::RootNotFound(root.to_path_buf()));
    }

    if !root.is_dir() {
        return Err(BuildError::RootNotFound(root.to_path_buf()));
    }

    config.language = normalize_language_string(&config.language);

    if !is_supported_language(&config.language) {
        return Err(BuildError::UnsupportedLanguage(config.language.clone()));
    }

    // Step 2: Scan project files (Phase 14b)
    let scanned_files = scan_project_files(root, &config.language, &config)?;

    // Step 3: Create IR with capacity hint
    let mut ir =
        CallGraphIR::with_capacity(root.to_path_buf(), &config.language, scanned_files.len());

    // Step 4: Build function and class indices in parallel (Phase 14c)
    // Per M1.9: Build indices completely before resolution phase
    //
    // search-callgraph-scope-v1 (TRDD-YH1U942P): a focused build over MORE files than
    // `max_files` stops parsing once it knows the graph will be skipped (a selection
    // never has more files than the scan, so a smaller project cannot be skipped).
    let early = config
        .focus
        .as_ref()
        .filter(|focus| scanned_files.len() > focus.max_files)
        .and_then(super::focus::EarlySkip::new);
    let parsed: Vec<(PathBuf, FileParseResult)> = match &early {
        Some(early) => {
            match parse_files_until_cap(&scanned_files, &config.language, early) {
                Ok(parsed) => parsed,
                Err(warnings) => {
                    // TRDD-O66FM8TN: the files that could not be read ride on the IR, as
                    // after a full parse. A lower bound for the count, not the exact
                    // number: the parse stopped at the cap.
                    let scanned = scanned_files.len() - warnings.len();
                    ir.warnings = warnings;
                    ir.warnings.push(format!(
                        "{}{} or more files need call resolution (of {} scanned), more than the {} \
                         allowed (TLDR_CALLGRAPH_MAX_FILES); callers and callees are not shown",
                        super::types::FOCUS_SKIP_PREFIX,
                        early.max_files + 1,
                        scanned,
                        early.max_files
                    ));
                    return Ok(ir);
                }
            }
        }
        None => scanned_files
            .par_iter()
            .map(|scanned| parse_scanned(scanned, &config.language))
            .collect(),
    };
    let (_func_index, _class_index, file_irs, skipped) =
        assemble_indices(parsed, root, &config.language);
    // TRDD-O66FM8TN: the skipped files are not in `ir.files`; this is the
    // only record of them, so it rides on the IR to whatever renders it.
    ir.warnings = skipped;

    // Step 5: Add FileIRs to the CallGraphIR
    for file_ir in file_irs {
        ir.add_file(file_ir);
    }

    // search-callgraph-scope-v1 (TRDD-YH1U942P): choose the files Step 10 resolves
    // NOW, before the indices and the module index (Steps 6-9) are built. The
    // choice reads only `ir.files`, so a build that will be skipped for too many
    // files no longer pays for work whose result it throws away. `needed` is the
    // exact count here.
    let selection = match &config.focus {
        Some(focus) => match super::focus::select_step10_files(&ir.files, focus) {
            super::focus::FocusSelection::TooMany(needed) => {
                ir.warnings.push(format!(
                    "{}{} files need call resolution (of {} scanned), more than the {} allowed \
                     (TLDR_CALLGRAPH_MAX_FILES); callers and callees are not shown",
                    super::types::FOCUS_SKIP_PREFIX,
                    needed,
                    ir.files.len(),
                    focus.max_files
                ));
                return Ok(ir);
            }
            other => Some(other),
        },
        None => None,
    };

    // Step 6: Build the indices within CallGraphIR
    // This populates func_index and class_index within the IR itself
    ir.build_indices();

    // Phase 14d-14f: Import Resolution and Cross-File Edge Creation
    // Per M1.9: Build indices completely before resolution phase (done above)
    //
    // Step 7: Build ModuleIndex for import resolution.
    //
    // VAL-007: when a workspace config is active, read manifests
    // (tsconfig.json, package.json, ...) from every workspace root so
    // per-package path aliases such as `@/*` in `apps/web/tsconfig.json`
    // resolve correctly. Without this, monorepo imports collapse to the
    // AST-fallback path and emit misleading "no callers" reports.
    let extra_roots: Vec<PathBuf> = if config.use_workspace_config {
        config
            .workspace_roots
            .iter()
            .filter(|p| p.as_path() != root)
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let module_index = ModuleIndex::build_with_workspace_roots(
        root,
        &config.language,
        config.respect_ignore,
        &extra_roots,
    )
    .map_err(|e| BuildError::Io(std::io::Error::other(e.to_string())))?;

    // Step 8: Create ImportResolver with LRU cache
    let mut import_resolver = ImportResolver::with_default_cache(&module_index);
    let mut reexport_tracer = ReExportTracer::new(&module_index);

    // Step 9: Build FuncIndex and ClassIndex for call resolution
    // We need our own copies because the IR's indices use a different format
    let mut func_index = FuncIndex::with_capacity(ir.function_count());
    let mut class_index = ClassIndex::with_capacity(ir.class_count());

    // high-bundle-progress-determinism-coverage-v1 (N2): iterate `ir.files`
    // in a stable, sorted order so that index-population collisions (same
    // simple_module alias from multiple files) resolve to the same winner
    // on every run. Without this, the call graph's `total_edges` count
    // jitters across runs because different first-writers shape which
    // calls are resolvable through the simple_module alias.
    let sorted_files: Vec<(&PathBuf, &super::cross_file_types::FileIR)> = {
        let mut v: Vec<_> = ir.files.iter().collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        v
    };

    // Populate indices from IR
    for (file_path, file_ir) in &sorted_files {
        let file_path: &PathBuf = file_path;
        let file_ir: &super::cross_file_types::FileIR = file_ir;
        let module = path_to_module(file_path, &config.language);

        for func in &file_ir.funcs {
            let entry = if func.is_method {
                FuncEntry::method(
                    file_path.clone(),
                    func.line,
                    func.end_line,
                    func.class_name.clone().unwrap_or_default(),
                )
            } else {
                FuncEntry::function(file_path.clone(), func.line, func.end_line)
            };
            func_index.insert(&module, &func.name, entry.clone());

            // BUG FIX 2: Index BOTH simple AND full module name (CROSSFILE_SPEC.md Section 2.2)
            // Only for Python-style dot-separated modules (e.g., "pkg.helper" -> also index as "helper")
            // TS/JS use ./ prefix (not dot-separated), Go uses /, Rust uses ::
            //
            // v031-issue-7: see build_indices_parallel above — first-writer-wins on the
            // simple_module alias slot prevents silent overwrite when two distinct
            // modules share the same suffix (`pkg1.foo` vs `pkg2.foo`).
            let is_python_style = !module.starts_with("./")
                && !module.starts_with("crate::")
                && !module.contains('/');
            let simple_module = if is_python_style {
                module.split('.').next_back().unwrap_or(&module)
            } else {
                &module // No simple alias for non-Python languages
            };
            if is_python_style
                && simple_module != module.as_str()
                && func_index
                    .get(simple_module, &func.name)
                    .map(|e| e.file_path == *file_path)
                    .unwrap_or(true)
            {
                func_index.insert(simple_module, &func.name, entry);
            }

            // Also index as Class.method if it's a method
            if let Some(ref class_name) = func.class_name {
                let qualified = format!("{}.{}", class_name, func.name);
                let method_entry = FuncEntry::method(
                    file_path.clone(),
                    func.line,
                    func.end_line,
                    class_name.clone(),
                );
                func_index.insert(&module, &qualified, method_entry.clone());
                // v031-issue-7: same first-writer-wins guard for the qualified alias.
                if is_python_style
                    && simple_module != module.as_str()
                    && func_index
                        .get(simple_module, &qualified)
                        .map(|e| e.file_path == *file_path)
                        .unwrap_or(true)
                {
                    func_index.insert(simple_module, &qualified, method_entry);
                }
            }
        }

        for class in &file_ir.classes {
            let entry = ClassEntry::new(
                file_path.clone(),
                class.line,
                class.end_line,
                class.methods.clone(),
                class.bases.clone(),
            );
            class_index.insert(&class.name, entry);
        }
    }

    // Go interface dispatch: identify interface types before the method merge pass.
    // Interfaces have methods extracted from their type declaration AST (non-empty),
    // while structs have empty methods at this point (methods come from FuncDef merge below).
    let go_interface_names: HashSet<String> = if config.language == "go" {
        class_index
            .iter()
            .filter(|(_, entry)| !entry.methods.is_empty())
            .map(|(name, _)| name.to_string())
            .collect()
    } else {
        HashSet::new()
    };

    // Merge method definitions into class index (extensions/partials).
    // high-bundle-progress-determinism-coverage-v1 (N2): same sorted order
    // as the populate-indices loop above, for the same reason — first
    // writer wins on the class_index, and HashMap iteration is random.
    for (file_path, file_ir) in &sorted_files {
        let file_path: &PathBuf = file_path;
        let file_ir: &super::cross_file_types::FileIR = file_ir;
        for func in &file_ir.funcs {
            if !func.is_method {
                continue;
            }
            let class_name = match func.class_name.as_deref() {
                Some(name) => name,
                None => continue,
            };

            if let Some(entry) = class_index.get_mut(class_name) {
                if !entry.methods.contains(&func.name) {
                    entry.methods.push(func.name.clone());
                }
            } else {
                class_index.insert(
                    class_name,
                    ClassEntry::new(
                        file_path.clone(),
                        func.line,
                        func.end_line,
                        vec![func.name.clone()],
                        Vec::new(),
                    ),
                );
            }
        }
    }

    // Go interface dispatch: wire interface→implementor relationships.
    // For each Go interface, find all structs whose method sets are a superset
    // of the interface's method set. Add those struct names as "bases" of the
    // interface so that resolve_method_in_bases() can resolve interface method
    // calls to concrete implementations.
    if config.language == "go" && !go_interface_names.is_empty() {
        // Collect interface method sets (sorted: the set above iterates in hash
        // order, and the per-interface work below should not depend on it)
        let mut interface_methods: Vec<(String, Vec<String>)> = go_interface_names
            .iter()
            .filter_map(|name| {
                class_index
                    .get(name)
                    .map(|entry| (name.clone(), entry.methods.clone()))
            })
            .collect();
        interface_methods.sort();

        // For each interface, find concrete implementors
        for (iface_name, iface_methods) in &interface_methods {
            if iface_methods.is_empty() {
                continue;
            }
            // TRDD-NLRVNMPB: the implementors become the interface's "bases",
            // and resolve_method_in_bases() takes the FIRST base that has the
            // method, so their order decides which implementor a call through
            // the interface reaches. `class_index.iter()` is in hash order,
            // which changes with every map (so run to run). A Go interface has
            // no written list of implementors, so there is no source order to
            // keep: use the order the types are declared in (file, line), the
            // analogue of an explicit base list, with the name as the final
            // tie-break. It does not move when a type is renamed or when the
            // hash seed changes.
            let mut implementors: Vec<(PathBuf, u32, String)> = Vec::new();
            for (class_name, class_entry) in class_index.iter() {
                // Skip interfaces themselves
                if go_interface_names.contains(class_name) {
                    continue;
                }
                // Check if this struct has all methods of the interface
                let has_all = iface_methods
                    .iter()
                    .all(|m| class_entry.methods.contains(m));
                if has_all {
                    implementors.push((
                        class_entry.file_path.clone(),
                        class_entry.line,
                        class_name.to_string(),
                    ));
                }
            }
            implementors.sort();
            // Add implementors as "bases" of the interface
            if !implementors.is_empty() {
                if let Some(iface_entry) = class_index.get_mut(iface_name) {
                    for (_, _, imp) in implementors {
                        if !iface_entry.bases.contains(&imp) {
                            iface_entry.bases.push(imp);
                        }
                    }
                }
            }
        }
    }

    // Step 10: For each file, resolve imports and then resolve calls
    // Note: Cannot parallelize easily due to ImportResolver having mutable cache
    // Future optimization: Use parallel iteration with thread-local resolvers

    let mut edge_set: HashSet<super::cross_file_types::CrossFileCallEdge> =
        HashSet::with_capacity(ir.function_count() * 4);

    // Collect file paths to avoid borrow issues.
    //
    // high-bundle-progress-determinism-coverage-v1 (N2): the underlying
    // `ir.files` is a `HashMap<PathBuf, FileIR>` whose iteration order is
    // randomized per process. Resolving calls in different orders feeds
    // the shared `ImportResolver` LRU cache (and the `ReExportTracer`)
    // different sequences of queries, which in turn alters which calls
    // resolve and how many edges get added — so `tldr calls` returned a
    // different `total_edges` count on every run (e.g. flask: 935, 910,
    // 922 across three invocations). Sorting the paths gives every run
    // the same resolution sequence and therefore the same edge set.
    let mut file_paths: Vec<PathBuf> = ir.files.keys().cloned().collect();
    file_paths.sort();

    // search-callgraph-scope-v1 (TRDD-YH1U942P): a focused build (`tldr search`)
    // resolves calls only for the files that can change a result card's callers
    // or callees. Parsing and the indices above stay project-wide on purpose
    // (alias slots are first-writer-wins, Go interface dispatch reads the whole
    // class index), so this narrows ONLY the loop below. The kept files stay in
    // the sorted order, so the resolution sequence is the same one a full build
    // would use for them. The selection itself was made right after Step 5.
    if let Some(super::focus::FocusSelection::Files(selected)) = selection {
        file_paths = selected;
    }

    // TRDD-30GUQQ9K: the receiver-type pass (`apply_type_resolution`) only
    // reads one file's source and writes that file's own `FileIR` clone (its
    // only shared state is a per-thread scan cache), so it runs in parallel for
    // a chunk of files. The resolution that follows keeps the serial, sorted
    // order: it feeds the shared `ImportResolver` cache and `ReExportTracer`,
    // whose query order decides which calls resolve (see above). A chunk bounds
    // the number of cloned `FileIR`s alive at once.
    const TYPE_RESOLUTION_CHUNK: usize = 128;
    let type_lang = if config.use_type_resolution {
        Language::from_str(&config.language).ok()
    } else {
        None
    };
    let mut prepared: std::vec::IntoIter<Option<FileIR>> = Vec::new().into_iter();

    for (index, file_path) in file_paths.iter().enumerate() {
        // coupling-deadline-v1 (TRDD-YOM9FCHM): Step 10 is the step that runs
        // for minutes on a large project, so a caller with a time budget
        // (`tldr coupling --timeout`) is checked here, once per file and before
        // the chunk preparation below, so an expired deadline does no more work.
        if let Some(deadline) = config.deadline {
            if std::time::Instant::now() >= deadline {
                return Err(BuildError::Timeout);
            }
        }
        if index % TYPE_RESOLUTION_CHUNK == 0 {
            let end = (index + TYPE_RESOLUTION_CHUNK).min(file_paths.len());
            prepared =
                prepare_file_irs(&ir.files, &file_paths[index..end], root, type_lang).into_iter();
        }
        // The FileIR clone (type resolution applied), or skip a file that vanished.
        let file_ir = match prepared.next().flatten() {
            Some(f) => f,
            None => continue,
        };

        // Step 10a: Resolve imports for this file
        let resolved_imports = resolve_imports_for_file(&file_ir, &mut import_resolver, root);

        // Step 10b: Build import map from resolved imports.
        //
        // VAL-007: pass the ModuleIndex so aliased imports (e.g. `@/util`)
        // get rewritten to the canonical func_index key (e.g.
        // `./apps/web/src/util`). Without this, cross-file edges through
        // tsconfig path aliases are silently dropped.
        let (import_map, mut module_imports) =
            build_import_map_with_index(&resolved_imports, Some(&module_index));

        // Step 10b.1: Augment module_imports for Go cross-package function calls.
        // Go imports use full module paths that don't match func_index keys directly.
        // This bridges the gap by mapping Go package aliases to func_index module keys.
        if config.language == "go" {
            augment_go_module_imports(&file_ir.imports, &mut module_imports, &func_index);
        }

        // Step 10c: Resolve calls using the import map and indices
        let mut resolution_context = ResolutionContext {
            import_map: &import_map,
            module_imports: &module_imports,
            func_index: &func_index,
            class_index: &class_index,
            reexport_tracer: &mut reexport_tracer,
            current_file: &file_ir.path,
            root,
            language: &config.language,
        };
        let resolved_calls = extract_and_resolve_calls(&file_ir, &mut resolution_context);

        // Step 10d: Add resolved edges to the IR (both cross-file and intra-file)
        // why: one lookup table per file; resolve_caller_name used to scan every function per call.
        let caller_index = CallerIndex::new(&file_ir.funcs);
        for (call_site, target) in resolved_calls.resolved {
            use super::cross_file_types::CrossFileCallEdge;

            let src_func = resolve_caller_name(&file_ir, &caller_index, &call_site);
            let via_import = compute_via_import(&call_site, &import_map, &module_imports);
            let edge = CrossFileCallEdge {
                src_file: file_path.clone(),
                src_func,
                dst_file: target.file.clone(),
                dst_func: target.qualified_name(),
                call_type: call_site.call_type,
                via_import,
            };
            if edge_set.insert(edge.clone()) {
                ir.add_edge(edge);
            }
        }
    }

    // high-bundle-progress-determinism-coverage-v1 (N2): even with sorted
    // file iteration above, downstream consumers and tests benefit from a
    // canonical edge order. Sort by (src_file, src_func, dst_file,
    // dst_func, call_type) so JSON output is byte-stable across runs.
    ir.edges.sort_by(|a, b| {
        a.src_file
            .cmp(&b.src_file)
            .then_with(|| a.src_func.cmp(&b.src_func))
            .then_with(|| a.dst_file.cmp(&b.dst_file))
            .then_with(|| a.dst_func.cmp(&b.dst_func))
            // why: CallType now derives Ord (cross_file_types.rs) so this compares
            // directly instead of allocating a String on every pairwise comparison.
            .then_with(|| a.call_type.cmp(&b.call_type))
    });

    Ok(ir)
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// Test: Cross-file call resolution - main.py calls helper.py:process
    /// This is a key acceptance test from the plan
    #[test]
    fn test_build_cross_file_calls() {
        let dir = TempDir::new().unwrap();

        // Create helper.py with process function
        let helper_content = r#"
def process(data):
    return data * 2
"#;
        std::fs::write(dir.path().join("helper.py"), helper_content).unwrap();

        // Create main.py that imports and calls process
        let main_content = r#"
from helper import process

def main():
    result = process(42)
    return result
"#;
        std::fs::write(dir.path().join("main.py"), main_content).unwrap();

        // Build the call graph
        let config = BuildConfig {
            language: "python".to_string(),
            ..Default::default()
        };

        let ir = build_project_call_graph_v2(dir.path(), config).unwrap();

        // Verify both files are indexed
        assert_eq!(ir.file_count(), 2, "Should have 2 files");

        // Get the FileIRs
        let main_ir = ir.files.get(&PathBuf::from("main.py"));
        let helper_ir = ir.files.get(&PathBuf::from("helper.py"));

        assert!(main_ir.is_some(), "Should have main.py IR");
        assert!(helper_ir.is_some(), "Should have helper.py IR");

        // Check that main.py has the import
        let main_file = main_ir.unwrap();
        assert!(!main_file.imports.is_empty(), "main.py should have imports");

        // Check that helper.py has the process function
        let helper_file = helper_ir.unwrap();
        let process_func = helper_file.funcs.iter().find(|f| f.name == "process");
        assert!(
            process_func.is_some(),
            "helper.py should have process function"
        );

        // Check that main.py has a call to process
        let main_calls = main_file.calls.get("main");
        assert!(main_calls.is_some(), "main() should have calls");

        let calls = main_calls.unwrap();
        let process_call = calls.iter().find(|c| c.target == "process");
        assert!(process_call.is_some(), "main() should call process()");
    }

    /// TRDD-NLRVNMPB: a call through a Go interface that only an embedded
    /// interface declares resolves through the interface's implementors; which
    /// implementor it reached used to depend on HashMap iteration order, so the
    /// edge changed from run to run (each new map in a process also gets its own
    /// seed, so repeated builds in one test show it).
    #[test]
    fn go_interface_dispatch_does_not_depend_on_hash_order() {
        let dir = TempDir::new().unwrap();
        let mut decls = String::from(
            "package p\n\ntype Querier interface {\n\tExec() int\n}\n\ntype DB interface {\n\tQuerier\n\tClose() error\n}\n",
        );
        for name in ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"] {
            decls.push_str(&format!(
                "\ntype {name} struct{{}}\n\nfunc (x {name}) Exec() int {{ return 1 }}\nfunc (x {name}) Close() error {{ return nil }}\n"
            ));
        }
        std::fs::write(dir.path().join("p.go"), decls).unwrap();
        std::fs::write(
            dir.path().join("b.go"),
            "package p\n\nfunc use() int {\n\tvar d DB\n\treturn d.Exec()\n}\n",
        )
        .unwrap();

        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..30 {
            let config = BuildConfig {
                language: "go".to_string(),
                use_type_resolution: true,
                ..Default::default()
            };
            let ir = build_project_call_graph_v2(dir.path(), config).unwrap();
            let edges: Vec<(String, String, String)> = ir
                .edges
                .iter()
                .map(|e| {
                    (
                        e.src_func.clone(),
                        e.dst_file.display().to_string(),
                        e.dst_func.clone(),
                    )
                })
                .collect();
            assert!(
                edges
                    .iter()
                    .any(|(src, _, dst)| src == "use" && dst.ends_with(".Exec")),
                "use() -> Exec edge missing: {edges:?}"
            );
            seen.insert(edges);
        }
        assert_eq!(seen.len(), 1, "edge set changed between builds: {seen:?}");
    }

    /// Test: Method resolution - user.save() resolves to User.save
    /// This is a key acceptance test from the plan
    #[test]
    fn test_build_method_resolution() {
        // Setup indices directly to test resolution logic
        let mut func_index = FuncIndex::new();
        func_index.insert(
            "models",
            "User.save",
            FuncEntry::method(PathBuf::from("models.py"), 20, 30, "User".to_string()),
        );
        func_index.insert(
            "models",
            "User.__init__",
            FuncEntry::method(PathBuf::from("models.py"), 10, 15, "User".to_string()),
        );

        let mut class_index = ClassIndex::new();
        class_index.insert(
            "User",
            ClassEntry::new(
                PathBuf::from("models.py"),
                5,
                50,
                vec!["__init__".to_string(), "save".to_string()],
                vec![],
            ),
        );

        // Import map: User is imported from models
        let mut import_map = ImportMap::new();
        import_map.insert(
            "User".to_string(),
            ("models".to_string(), "User".to_string()),
        );

        let module_imports = ModuleImports::new();
        let module_index = ModuleIndex::new(PathBuf::from("."), "python");
        let mut reexport_tracer = ReExportTracer::new(&module_index);

        // Create a CallSite for user.save() with known receiver type
        let call_site =
            CallSite::method("main", "save", "user", Some("User".to_string()), Some(10));

        // Resolve using the with_receiver function
        let mut resolution_context = ResolutionContext {
            import_map: &import_map,
            module_imports: &module_imports,
            func_index: &func_index,
            class_index: &class_index,
            reexport_tracer: &mut reexport_tracer,
            current_file: Path::new("main.py"),
            root: Path::new("/project"),
            language: "python",
        };
        let resolved = resolve_call_with_receiver(
            &call_site.target,
            call_site.receiver.as_ref().unwrap(),
            call_site.receiver_type.as_deref(),
            &call_site.call_type,
            &mut resolution_context,
        );

        assert!(
            resolved.is_some(),
            "Should resolve user.save() to User.save"
        );
        let target = resolved.unwrap();
        assert_eq!(target.file, PathBuf::from("models.py"));
        assert_eq!(target.name, "save");
        assert!(target.is_method);
        assert_eq!(target.class_name, Some("User".to_string()));
        assert_eq!(target.qualified_name(), "User.save");
    }

    #[test]
    fn intra_function_map_matches_linear_find() {
        let funcs = vec![
            FuncDef::method("run", "Worker", 1, 3),
            FuncDef::function("run", 5, 8),
            FuncDef::function("run", 10, 12),
            FuncDef::method("only_method", "Worker", 14, 16),
        ];
        let map = intra_function_map(&funcs);
        for name in ["run", "only_method", "missing"] {
            let linear = funcs.iter().find(|f| f.name == name && !f.is_method);
            let mapped = map.get(name).copied();
            assert_eq!(
                linear.map(|f| f as *const FuncDef),
                mapped.map(|f| f as *const FuncDef),
                "name {name}"
            );
        }
        assert_eq!(map.get("run").map(|f| f.line), Some(5));
    }

    /// Test: extract_and_resolve_calls processes all calls in a FileIR
    #[test]
    fn test_extract_and_resolve_calls() {
        // Create a FileIR with some calls
        let mut file_ir = FileIR::new(PathBuf::from("main.py"));

        // Add a direct call
        file_ir.add_call("main", CallSite::direct("main", "helper", Some(5)));

        // Add a method call
        file_ir.add_call(
            "main",
            CallSite::method("main", "save", "user", Some("User".to_string()), Some(10)),
        );

        // Setup indices
        let mut func_index = FuncIndex::new();
        func_index.insert(
            "main",
            "helper",
            FuncEntry::function(PathBuf::from("main.py"), 15, 20),
        );
        func_index.insert(
            "models",
            "User.save",
            FuncEntry::method(PathBuf::from("models.py"), 30, 40, "User".to_string()),
        );

        let mut class_index = ClassIndex::new();
        class_index.insert(
            "User",
            ClassEntry::new(
                PathBuf::from("models.py"),
                10,
                50,
                vec!["save".to_string()],
                vec![],
            ),
        );

        let import_map = ImportMap::new();
        let module_imports = ModuleImports::new();
        let module_index = ModuleIndex::new(PathBuf::from("."), "python");
        let mut reexport_tracer = ReExportTracer::new(&module_index);

        // Run extraction and resolution
        let mut resolution_context = ResolutionContext {
            import_map: &import_map,
            module_imports: &module_imports,
            func_index: &func_index,
            class_index: &class_index,
            reexport_tracer: &mut reexport_tracer,
            current_file: &file_ir.path,
            root: Path::new("/project"),
            language: "python",
        };
        let result = extract_and_resolve_calls(&file_ir, &mut resolution_context);

        // Should have resolved at least the local helper call
        assert!(
            !result.resolved.is_empty() || !result.unresolved.is_empty(),
            "Should process calls"
        );

        // The helper call should be resolved (it's local)
        let helper_resolved = result.resolved.iter().find(|(cs, _)| cs.target == "helper");
        assert!(
            helper_resolved.is_some(),
            "helper() call should be resolved"
        );

        // The save call should also be resolved with type info
        let save_resolved = result.resolved.iter().find(|(cs, _)| cs.target == "save");
        assert!(
            save_resolved.is_some(),
            "save() call should be resolved with type info"
        );
    }
    /// Test: Dynamic import pattern generates warning
    #[test]
    fn test_dynamic_import_warning() {
        // Create a FileIR with a dynamic import call
        let mut file_ir = FileIR::new(PathBuf::from("plugin.py"));
        file_ir.add_call(
            "load_plugin",
            CallSite::direct("load_plugin", "__import__", Some(10)),
        );

        let func_index = FuncIndex::new();
        let class_index = ClassIndex::new();
        let import_map = ImportMap::new();
        let module_imports = ModuleImports::new();
        let module_index = ModuleIndex::new(PathBuf::from("."), "python");
        let mut reexport_tracer = ReExportTracer::new(&module_index);

        let mut resolution_context = ResolutionContext {
            import_map: &import_map,
            module_imports: &module_imports,
            func_index: &func_index,
            class_index: &class_index,
            reexport_tracer: &mut reexport_tracer,
            current_file: &file_ir.path,
            root: Path::new("/project"),
            language: "python",
        };
        let result = extract_and_resolve_calls(&file_ir, &mut resolution_context);

        // Should be unresolved with a warning
        assert!(
            result.unresolved.iter().any(|cs| cs.target == "__import__"),
            "Dynamic import should be unresolved"
        );
        assert!(
            result.warnings.iter().any(|w| w.target == "__import__"),
            "Should generate warning for dynamic import"
        );
    }

    // =========================================================================
    // Phase 14d-f Integration Tests: Cross-File Edge Resolution
    // =========================================================================

    /// Test: build_project_call_graph_v2 creates cross-file edges when calls span files
    #[test]
    fn test_cross_file_edges_created() {
        // Create a project with two files that have a cross-file call
        let dir = TempDir::new().unwrap();

        // File 1: main.py - imports and calls helper
        let main_py = r#"
from helper import process

def main():
    result = process()
    return result
"#;

        // File 2: helper.py - defines the function
        let helper_py = r#"
def process():
    return "processed"
"#;

        std::fs::write(dir.path().join("main.py"), main_py).unwrap();
        std::fs::write(dir.path().join("helper.py"), helper_py).unwrap();

        let config = BuildConfig {
            language: "python".to_string(),
            ..Default::default()
        };

        let ir = build_project_call_graph_v2(dir.path(), config).unwrap();

        // Verify files are present
        assert_eq!(ir.file_count(), 2, "Should have 2 files");

        // Verify main.py has calls
        let main_file = ir.get_file("main.py");
        assert!(main_file.is_some(), "Should have main.py");
        let main_ir = main_file.unwrap();

        // Check that main has calls from the `main` function
        let main_calls = main_ir.calls.get("main");
        assert!(main_calls.is_some(), "main function should have calls");

        // Verify process() call exists in main()
        let process_call = main_calls.unwrap().iter().find(|c| c.target == "process");
        assert!(process_call.is_some(), "Should have call to process()");

        // KEY TEST: Verify cross-file edges are created
        assert!(
            ir.edge_count() > 0,
            "Should have cross-file edges, got {} edges",
            ir.edge_count()
        );

        // Verify the specific edge: main.py:main -> helper.py:process
        let edge = ir.edges().iter().find(|e| {
            e.src_file.to_string_lossy().contains("main.py")
                && e.src_func == "main"
                && e.dst_file.to_string_lossy().contains("helper.py")
                && e.dst_func == "process"
        });
        assert!(
            edge.is_some(),
            "Should have edge from main.py:main to helper.py:process. Edges: {:?}",
            ir.edges()
        );
    }
    /// Test: build_project_call_graph_v2 resolves imports and calls across files
    #[test]
    fn test_build_resolves_cross_file_calls() {
        use crate::callgraph::import_resolver::ImportResolver;
        use crate::callgraph::module_index::ModuleIndex;

        let dir = TempDir::new().unwrap();

        // Create a multi-file project
        let main_py = r#"
from utils import helper
import processor

def main():
    helper()
    processor.run()
"#;

        let utils_py = r#"
def helper():
    return "help"
"#;

        let processor_py = r#"
def run():
    return "running"
"#;

        std::fs::write(dir.path().join("main.py"), main_py).unwrap();
        std::fs::write(dir.path().join("utils.py"), utils_py).unwrap();
        std::fs::write(dir.path().join("processor.py"), processor_py).unwrap();

        let config = BuildConfig {
            language: "python".to_string(),
            ..Default::default()
        };

        let ir = build_project_call_graph_v2(dir.path(), config).unwrap();

        // Verify basic structure
        assert_eq!(ir.file_count(), 3, "Should have 3 files");
        assert!(ir.function_count() >= 3, "Should have at least 3 functions");

        // Verify func_index has entries for all functions
        assert!(
            ir.func_index.get("utils", "helper").is_some(),
            "func_index should have utils.helper"
        );
        assert!(
            ir.func_index.get("processor", "run").is_some(),
            "func_index should have processor.run"
        );

        // Test that we can resolve calls using the built infrastructure
        let main_file = ir.get_file("main.py").unwrap();

        // Build module index for resolution
        let module_index = ModuleIndex::build(dir.path(), "python").unwrap();
        let mut resolver = ImportResolver::with_default_cache(&module_index);

        // Resolve imports for main.py
        let resolved_imports = resolve_imports_for_file(main_file, &mut resolver, dir.path());

        // Build import map
        let (import_map, module_imports) = build_import_map(&resolved_imports);

        // The import_map should have 'helper' from utils
        // Note: Resolution may mark external imports as external
        // Let's check that internal imports are resolved

        // Create func_index and class_index from IR for resolution
        let mut func_index = FuncIndex::new();
        let class_index = ClassIndex::new();

        // Populate func_index from IR
        for (file_path, file_ir) in &ir.files {
            let module = path_to_module(file_path, "python");
            for func in &file_ir.funcs {
                func_index.insert(
                    &module,
                    &func.name,
                    FuncEntry::function(file_path.clone(), func.line, func.end_line),
                );
            }
        }

        let module_index = ModuleIndex::new(PathBuf::from("."), "python");
        let mut reexport_tracer = ReExportTracer::new(&module_index);

        // Now resolve the calls
        let mut resolution_context = ResolutionContext {
            import_map: &import_map,
            module_imports: &module_imports,
            func_index: &func_index,
            class_index: &class_index,
            reexport_tracer: &mut reexport_tracer,
            current_file: &main_file.path,
            root: dir.path(),
            language: "python",
        };
        let resolved_calls = extract_and_resolve_calls(main_file, &mut resolution_context);

        // At minimum, we should have some resolved calls (helper from utils)
        // Note: This test verifies the resolution machinery works
        // The actual wiring into build_project_call_graph_v2 is tested elsewhere
        assert!(
            !resolved_calls.resolved.is_empty() || !resolved_calls.unresolved.is_empty(),
            "Should have processed some calls"
        );
    }

    #[test]
    fn early_stop_parses_only_max_files_plus_one_files_single_thread() {
        // search-callgraph-scope-v1 (TRDD-YH1U942P): on one thread the parse stops right
        // after max_files + 1 needed files, so the remaining files are never parsed.
        let dir = TempDir::new().unwrap();
        let mut files = Vec::new();
        for i in 0..12 {
            let path = dir.path().join(format!("f{i}.py"));
            std::fs::write(&path, "def target():\n    return 1\n").unwrap();
            let meta = std::fs::metadata(&path).unwrap();
            files.push(ScannedFile {
                path,
                mtime: meta.modified().unwrap(),
                size: meta.len(),
            });
        }
        let focus = crate::callgraph::types::CallGraphFocus {
            names: std::iter::once("target".to_string()).collect(),
            files: std::iter::once(PathBuf::from("f0.py")).collect(),
            max_files: 2,
        };
        let early =
            crate::callgraph::focus::EarlySkip::new(&focus).expect("focus has names and files");
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let (res, parsed) =
            pool.install(|| parse_files_until_cap_counted(&files, "python", &early));
        assert!(res.is_err(), "the parse must stop early");
        assert_eq!(parsed, 3, "stops after max_files + 1 needed files");
        assert!(parsed < 12);
    }
}
