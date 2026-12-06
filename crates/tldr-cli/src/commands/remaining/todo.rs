//! Todo command - Improvement aggregator
//!
//! Aggregates improvement suggestions from multiple sub-analyses:
//! - Dead code analysis (existing `tldr dead`)
//! - Complexity analysis (existing `tldr complexity`)
//! - Cohesion analysis (existing `tldr cohesion`)
//! - Equivalence analysis (implement later, stub for now)
//! - Similar code analysis (existing `tldr similar`)
//!
//! # Example
//!
//! ```bash
//! tldr todo src/
//! tldr todo src/main.py --quick
//! tldr todo src/ --detail dead --format text
//! ```

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::ast_cache::AstCache;
use super::error::{RemainingError, RemainingResult};
use super::types::{TodoItem, TodoReport, TodoSummary};
use anyhow::Result;
use clap::Args;
use serde_json::Value;

use crate::output::OutputWriter;

// Import existing analysis modules
use crate::commands::dead::collect_module_infos_with_refcounts;
use tldr_core::analysis::dead::dead_code_analysis_refcount;
use tldr_core::{collect_all_functions, FunctionRef, Language};

// =============================================================================
// Constants
// =============================================================================

/// Priority levels for different categories
const PRIORITY_DEAD_CODE: u32 = 1;
const PRIORITY_COMPLEXITY: u32 = 2;
const PRIORITY_COHESION: u32 = 3;
const PRIORITY_EQUIVALENCE: u32 = 4;
const PRIORITY_SIMILAR: u32 = 5;

// =============================================================================
// Sub-Analysis Enum
// =============================================================================

/// Types of sub-analyses that todo command orchestrates
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubAnalysis {
    Dead,
    Complexity,
    Cohesion,
    Equivalence,
    Similar,
}

impl SubAnalysis {
    /// Get all analyses for full mode
    pub fn all() -> &'static [SubAnalysis] {
        &[
            SubAnalysis::Dead,
            SubAnalysis::Complexity,
            SubAnalysis::Cohesion,
            SubAnalysis::Equivalence,
            SubAnalysis::Similar,
        ]
    }

    /// Get analyses for quick mode (skip similar which is slowest)
    pub fn quick() -> &'static [SubAnalysis] {
        &[
            SubAnalysis::Dead,
            SubAnalysis::Complexity,
            SubAnalysis::Cohesion,
            SubAnalysis::Equivalence,
        ]
    }

    /// Get the priority for this analysis type
    pub fn priority(&self) -> u32 {
        match self {
            SubAnalysis::Dead => PRIORITY_DEAD_CODE,
            SubAnalysis::Complexity => PRIORITY_COMPLEXITY,
            SubAnalysis::Cohesion => PRIORITY_COHESION,
            SubAnalysis::Equivalence => PRIORITY_EQUIVALENCE,
            SubAnalysis::Similar => PRIORITY_SIMILAR,
        }
    }

    /// Get the category name for this analysis
    pub fn category(&self) -> &'static str {
        match self {
            SubAnalysis::Dead => "dead_code",
            SubAnalysis::Complexity => "complexity",
            SubAnalysis::Cohesion => "cohesion",
            SubAnalysis::Equivalence => "equivalence",
            SubAnalysis::Similar => "similar",
        }
    }
}

impl std::str::FromStr for SubAnalysis {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "dead" | "dead_code" => Ok(SubAnalysis::Dead),
            "complexity" | "complex" => Ok(SubAnalysis::Complexity),
            "cohesion" | "lcom4" => Ok(SubAnalysis::Cohesion),
            "equivalence" | "equiv" | "gvn" => Ok(SubAnalysis::Equivalence),
            "similar" | "sim" => Ok(SubAnalysis::Similar),
            _ => Err(format!("Unknown analysis: {}", s)),
        }
    }
}

// =============================================================================
// CLI Arguments
// =============================================================================

/// Aggregate improvement suggestions from multiple analyses
///
/// Runs dead code, complexity, cohesion, equivalence, and similar code analyses,
/// then aggregates findings into a priority-sorted list of improvement items.
///
/// # Example
///
/// ```bash
/// tldr todo src/
/// tldr todo src/main.py --quick
/// tldr todo src/ --detail dead
/// ```
#[derive(Debug, Args)]
pub struct TodoArgs {
    /// File or directory to analyze
    pub path: PathBuf,

    /// Show details for specific sub-analysis
    #[arg(long)]
    pub detail: Option<String>,

    /// Run quick mode (skip similar analysis)
    #[arg(long)]
    pub quick: bool,

    /// Maximum number of items to display (0 = show all)
    #[arg(long, default_value = "20")]
    pub max_items: usize,

    /// Output file (optional, stdout if not specified)
    #[arg(long, short = 'O')]
    pub output: Option<PathBuf>,
}

impl TodoArgs {
    /// Run the todo command
    pub fn run(
        &self,
        format: crate::output::OutputFormat,
        quiet: bool,
        lang: Option<Language>,
    ) -> Result<()> {
        let writer = OutputWriter::new(format, quiet);
        let start = Instant::now();

        writer.progress(&format!(
            "Analyzing {} for improvements...",
            self.path.display()
        ));

        // Validate path exists
        if !self.path.exists() {
            return Err(RemainingError::file_not_found(&self.path).into());
        }

        // Determine language from CLI option or auto-detect
        let language = if let Some(l) = lang {
            l
        } else {
            detect_language(&self.path)?
        };

        // Create AST cache for shared parsing
        let mut cache = AstCache::default();

        // Determine which analyses to run
        let analyses = if self.quick {
            SubAnalysis::quick()
        } else {
            SubAnalysis::all()
        };

        // Run sub-analyses and collect results
        let mut sub_results: HashMap<String, Value> = HashMap::new();
        let mut warnings: Vec<String> = Vec::new();
        let mut files_skipped: usize = 0;
        let mut all_items: Vec<TodoItem> = Vec::new();
        let mut summary = TodoSummary::default();

        for analysis in analyses {
            writer.progress(&format!("Running {} analysis...", analysis.category()));

            match run_sub_analysis(*analysis, &self.path, language, &mut cache) {
                Ok((items, result_value)) => {
                    // Update summary
                    update_summary(&mut summary, *analysis, &items);

                    // Lift this sub-report's warnings to the root, UNGATED.
                    // `result_value` is returned on every run; only its
                    // insertion into `sub_results` below is gated on `--detail`,
                    // so this is what makes a skipped file visible to a plain
                    // `-f json` consumer (TRDD-K3XQ7M2V).
                    //
                    // MUST stay BEFORE the `sub_results.insert(..)` below, which
                    // MOVES `result_value`. Moving it after stops compiling.
                    //
                    // ponytail: no dedupe. `dead_code` (its own skipped-file list)
                    // and, since TRDD-Q7VXK3M2, `complexity` and `cohesion` emit a
                    // top-level `warnings` key. Their entries are prefixed with
                    // the analysis name below, so they cannot collide with each
                    // other; dead's are lifted verbatim, as before. Add a
                    // dedupe when a producer warns about the same file twice
                    // under the same prefix.
                    let lifted_from = warnings.len();
                    lift_warnings(&result_value, &mut warnings);
                    // TRDD-Q7VXK3M2: the analyses overlap (one unparseable file
                    // is skipped by dead, complexity and cohesion alike), so the
                    // report-level count is the largest single count, never a sum.
                    files_skipped = files_skipped.max(lift_files_skipped(&result_value));
                    if matches!(*analysis, SubAnalysis::Complexity | SubAnalysis::Cohesion) {
                        for warning in &mut warnings[lifted_from..] {
                            *warning = prefix_analysis_warning(analysis.category(), warning);
                        }
                    }

                    // Store raw results if detail requested (match by parsing the detail arg)
                    if let Some(ref detail) = self.detail {
                        if let Ok(detail_analysis) = detail.parse::<SubAnalysis>() {
                            if detail_analysis == *analysis {
                                sub_results.insert(analysis.category().to_string(), result_value);
                            }
                        }
                    }

                    // Add items to aggregate list
                    all_items.extend(items);
                }
                Err(e) => {
                    // Log error but continue with other analyses.
                    //
                    // TRDD-RX6JWVVZ: `writer.progress` is silent under
                    // `-f json`/`compact`/`sarif` (see `OutputWriter::progress`),
                    // so without this push a wholly failed sub-analysis was
                    // indistinguishable in JSON from one that ran and found
                    // nothing. Pushing into `warnings` (already emitted
                    // unconditionally, unlike `sub_results`) surfaces it in
                    // every format, and `format_todo_text` below reads the
                    // same field for text mode.
                    let message = analysis_failure_warning(*analysis, &e);
                    warnings.push(message.clone());
                    writer.progress(&format!("Warning: {message}"));
                }
            }
        }

        // cross-cutting-and-clear-fix-bugs-v1 (P18.Pattern-B): when the
        // sub-analyzers (e.g. csharp complexity) emit the same finding
        // twice — once with a bare function name and once with a
        // class-qualified name — at the same source line, dedup by
        // (category, file, line) so the user sees one item per real
        // problem.
        {
            use std::collections::HashSet;
            let mut seen: HashSet<(String, String, u32)> = HashSet::new();
            all_items
                .retain(|item| seen.insert((item.category.clone(), item.file.clone(), item.line)));
        }

        // Sort items by priority
        all_items.sort_by_key(|item| item.priority);

        // Apply max_items truncation
        let total_items = all_items.len();
        let truncated = self.max_items > 0 && total_items > self.max_items;
        if truncated {
            all_items.truncate(self.max_items);
        }

        // Build report
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        let report = TodoReport {
            wrapper: "todo".to_string(),
            path: self.path.display().to_string(),
            items: all_items,
            summary,
            sub_results,
            warnings,
            files_skipped,
            total_elapsed_ms: elapsed_ms,
        };

        // Write output
        if let Some(ref output_path) = self.output {
            // Write to file based on format
            if writer.is_text() {
                let text = format_todo_text(&report, truncated, total_items);
                fs::write(output_path, text)?;
            } else {
                let json = serde_json::to_string_pretty(&report)?;
                fs::write(output_path, json)?;
            }
        } else {
            // Write to stdout
            if writer.is_text() {
                let text = format_todo_text(&report, truncated, total_items);
                writer.write_text(&text)?;
            } else {
                writer.write(&report)?;
            }
        }

        Ok(())
    }
}

/// Format the message recorded for a sub-analysis that returned `Err`.
///
/// TRDD-RX6JWVVZ: extracted so the exact wording pushed into `TodoReport.warnings`
/// (machine-readable, every format) and the wording sent to `writer.progress`
/// (human-readable, text mode only) can never drift apart — before this both were
/// built by separate `format!` calls at the call site.
fn analysis_failure_warning(analysis: SubAnalysis, err: &RemainingError) -> String {
    format!("{} analysis failed: {}", analysis.category(), err)
}

#[cfg(test)]
mod analysis_failure_warning_tests {
    use super::*;

    /// Confirms the Err-arm message names the failed analysis and carries the
    /// real error text, using a genuine `RemainingError` (the crate's own error
    /// type) — never a mock.
    ///
    /// TRDD-RX6JWVVZ: this is the closest a test gets to a "real failing
    /// analysis" reproducer. See the card's STATE block: every one of the 5
    /// sub-analyses (`run_dead_analysis`/`run_complexity_analysis`/
    /// `run_cohesion_analysis`/`run_equivalence_analysis`/`run_similar_analysis`)
    /// was read end-to-end and each swallows its own per-file errors before
    /// returning — none can return `Err` from `run_sub_analysis` for any real
    /// filesystem input today, so the `Err` arm this function feeds is
    /// currently unreachable through the CLI. This test instead pins the exact
    /// code that arm runs, fed a real `RemainingError`, so the day one of those
    /// analyses stops swallowing its own errors, the message is already
    /// correct and already covered.
    #[test]
    fn names_the_failed_analysis_and_keeps_the_real_error_text() {
        let err = RemainingError::analysis_error("disk read failed");
        let msg = analysis_failure_warning(SubAnalysis::Complexity, &err);
        assert_eq!(
            msg,
            "complexity analysis failed: analysis error: disk read failed"
        );
    }

    /// Red-proof control: a DIFFERENT analysis must produce a DIFFERENT
    /// category name, so a hardcoded string literal in `analysis_failure_warning`
    /// could not pass both this and the test above.
    #[test]
    fn category_name_tracks_which_analysis_failed() {
        let err = RemainingError::analysis_error("boom");
        let dead_msg = analysis_failure_warning(SubAnalysis::Dead, &err);
        let cohesion_msg = analysis_failure_warning(SubAnalysis::Cohesion, &err);
        assert_ne!(dead_msg, cohesion_msg);
        assert!(dead_msg.starts_with("dead"));
        assert!(cohesion_msg.starts_with("cohesion"));
    }
}

/// Collect a sub-report's top-level `warnings` array into `out`.
///
/// TRDD-K3XQ7M2V. Extracted from the call site so its behaviours can be pinned
/// by tests — each is a way this could silently drop a warning, the very
/// failure the lift exists to close.
///
/// A string entry goes through `as_str()` FIRST, because `Display` for `Value`
/// is JSON serialization: `Value::String("x").to_string()` is `"\"x\""`, quotes
/// included. Skipping that step re-quotes every plain warning. A non-string
/// entry is stringified rather than dropped, which is why `filter_map(as_str)`
/// — which would discard it with no error — is not used.
///
/// The read is a single top-level `get("warnings")`. A producer that nests its
/// warnings deeper, or names the key differently, contributes nothing and
/// raises no error. That is a LIMIT of this function, not an enforced contract:
/// nothing fails if a producer violates it.
fn lift_warnings(result_value: &Value, out: &mut Vec<String>) {
    let Some(ws) = result_value.get("warnings").and_then(Value::as_array) else {
        return;
    };
    out.extend(ws.iter().map(|w| match w.as_str() {
        Some(s) => s.to_string(),
        None => w.to_string(),
    }));
}

/// `files_skipped` of one sub-report (0 when absent: a clean run omits it).
fn lift_files_skipped(result_value: &Value) -> usize {
    result_value
        .get("files_skipped")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(0)
}

/// Name the analysis a lifted warning came from.
///
/// TRDD-Q7VXK3M2: a `complexity`/`cohesion` report's warnings are per-file
/// entries ("skipped <path>: <error>", "and N more files skipped") that say
/// nothing about their origin once merged into `TodoReport.warnings`, so they
/// get the `<analysis>: ` prefix. The "all N files failed" entry already
/// starts with it and is returned unchanged, not prefixed twice.
fn prefix_analysis_warning(analysis: &str, warning: &str) -> String {
    let prefix = format!("{analysis}: ");
    if warning.starts_with(&prefix) {
        warning.to_string()
    } else {
        format!("{prefix}{warning}")
    }
}

#[cfg(test)]
mod lift_warnings_tests {
    use super::lift_warnings;
    use serde_json::json;

    /// A plain string warning is APPENDED, without acquiring JSON quotes.
    ///
    /// `out` is seeded AND the input carries TWO entries. Both are load-bearing:
    /// the call site invokes this once per sub-analysis into one shared vec, so
    /// an implementation that assigned (`*out = ...collect()`) would keep only
    /// the LAST analysis's warnings; and a single-entry input would pass
    /// `ws.iter().take(1)`, which drops every skipped file but the first — the
    /// card's whole subject is that EVERY skipped file is named.
    ///
    /// Two entries kills `take(1)`/`skip(1)`/`last()`/`rev()`, NOT cardinality
    /// in general: a unit test with N elements can never exclude `take(N)`. The
    /// integration test's five-file loop is what covers that. And the order
    /// assertion is against a LITERAL, not a promise about any real report's
    /// iteration order — do not "improve" it by sourcing a live sub-report.
    #[test]
    fn string_warnings_are_appended_unquoted() {
        let mut out = vec!["from an earlier analysis".to_string()];
        lift_warnings(
            &json!({"warnings": ["bad.py: unreadable", "u32be.py: unreadable"]}),
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                "from an earlier analysis".to_string(),
                "bad.py: unreadable".to_string(),
                "u32be.py: unreadable".to_string(),
            ]
        );
    }

    /// A struct-shaped warning survives the lift instead of vanishing.
    ///
    /// An untested branch guarding against silent loss is indistinguishable from
    /// one that does not work. It pins information PRESERVATION, not format —
    /// `Debug` output would contain both substrings too.
    ///
    /// NO claim is made here about whether any producer emits a non-string
    /// warning today. That would be a statement about array CONTENTS, and the
    /// survey behind it read only KEYS; `DeadCodeReport` is also defined in two
    /// places (`tldr-core/src/types.rs`, `tldr-core/src/quality/dead_code.rs`),
    /// so even its field type is not a one-read answer. The test earns its place
    /// from the branch existing, not from a census of who reaches it.
    #[test]
    fn struct_shaped_warnings_survive_the_lift() {
        let mut out = Vec::new();
        lift_warnings(
            &json!({"warnings": [{"file": "bad.py", "reason": "unreadable"}]}),
            &mut out,
        );
        assert_eq!(out.len(), 1, "a non-string warning must not vanish");
        // Both fields, not just the name: an implementation that kept only
        // `w["file"]` would satisfy a filename-only assertion while dropping
        // the reason the file was skipped.
        assert!(
            out[0].contains("bad.py") && out[0].contains("unreadable"),
            "both fields of the entry must survive stringification, got {}",
            out[0]
        );
    }

    /// A missing or non-array `warnings` adds nothing AND disturbs nothing.
    ///
    /// Seeded, and this is the more dangerous case: today only the dead-code
    /// sub-report emits a top-level `warnings` key, so the early return is the
    /// common path. An `else` branch that cleared `out` would satisfy an
    /// empty-start `is_empty()` assertion while wiping every warning collected
    /// before it — the original silent-drop bug, under a green suite.
    #[test]
    fn absent_or_misshapen_warnings_are_a_no_op() {
        let mut out = vec!["from an earlier analysis".to_string()];
        lift_warnings(&json!({"dead_functions": []}), &mut out);
        lift_warnings(&json!({"warnings": "not an array"}), &mut out);
        assert_eq!(
            out,
            vec!["from an earlier analysis".to_string()],
            "a report with no usable `warnings` must not disturb what is already collected"
        );
    }
}

// =============================================================================
// Sub-Analysis Runners
// =============================================================================

/// Run a sub-analysis and return items + raw result
fn run_sub_analysis(
    analysis: SubAnalysis,
    path: &Path,
    language: Language,
    _cache: &mut AstCache,
) -> RemainingResult<(Vec<TodoItem>, Value)> {
    match analysis {
        SubAnalysis::Dead => run_dead_analysis(path, language),
        SubAnalysis::Complexity => run_complexity_analysis(path, language),
        SubAnalysis::Cohesion => run_cohesion_analysis(path, language),
        SubAnalysis::Equivalence => run_equivalence_analysis(path),
        SubAnalysis::Similar => run_similar_analysis(path),
    }
}

/// Run dead code analysis using reference counting (low false-positive rate)
fn run_dead_analysis(path: &Path, language: Language) -> RemainingResult<(Vec<TodoItem>, Value)> {
    // For single files, use parent directory for scanning (needs directory context)
    let project_root = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };

    // Single-pass: collect module infos and identifier reference counts together.
    // TRDD-O66FM8TN: a file the scan couldn't read is a file dropped from the
    // whole-program call graph, so its only-caller functions look dead when
    // they aren't. Carry the skip list into the emitted `DeadCodeReport`
    // (`files_skipped`/`warnings`, both already `#[serde(default)]`) so a
    // machine-readable consumer sees it.
    //
    // BOTH channels, deliberately, and the stderr line is the load-bearing one
    // on the default path: `result_value` reaches the output only through the
    // `sub_results.insert(..)` in `TodoCommand::run`, gated on
    // `--detail <this analysis>`, which a plain `tldr todo` never evaluates.
    //
    // Do NOT delete this as duplication of the complexity analysis's
    // `Warning: skipping <path> due to parse error`
    // (tldr-core/src/quality/complexity.rs:235). If you are looking at a run
    // where both lines name the same files, that is the trap: an undecodable
    // file defeats BOTH analyses, so the two sets coincide on exactly the input
    // that makes them look redundant. Neither covers the other. Same walker,
    // different filters -- the sets come apart elsewhere (`.h` under a C++ scan,
    // `.d.ts` under a TypeScript scan). Worked mechanism and the source reads
    // behind it: TRDD-O66FM8TN, "Why the complexity warning is not this one".
    let (module_infos, merged_ref_counts, skipped) =
        collect_module_infos_with_refcounts(project_root, language, false);
    for warning in &skipped {
        eprintln!("Warning: {warning}");
    }
    let all_functions: Vec<FunctionRef> = collect_all_functions(&module_infos);

    // Run refcount-based analysis (rescues functions that are referenced by name)
    let mut report = dead_code_analysis_refcount(&all_functions, &merged_ref_counts, None)
        .map_err(|e| RemainingError::analysis_error(format!("Dead code analysis failed: {}", e)))?;
    report.files_skipped = skipped.len();
    report.warnings = skipped;
    // TRDD-Q7VXK3M2: every file failed => say so; stays Ok.
    if let Some(header) =
        tldr_core::analysis::dead::nothing_analyzed_warning(module_infos.len(), &report.warnings)
    {
        report.warnings.insert(0, header);
    }

    // Convert to TodoItems. Preserve the real start line from DeadFunction
    // (BUG-05: previously hardcoded 0, losing the line of the dead symbol).
    let items: Vec<TodoItem> = report
        .dead_functions
        .iter()
        .map(|func| {
            TodoItem::new(
                "dead_code",
                PRIORITY_DEAD_CODE,
                format!("Unused function: {}", func.name),
            )
            .with_location(func.file.display().to_string(), func.line)
            .with_severity("medium")
        })
        .collect();

    let result_value = serde_json::to_value(&report).unwrap_or(Value::Null);

    Ok((items, result_value))
}

/// Run complexity analysis (hotspots)
///
/// WRAPPER-CROSS-CONSISTENCY-V1 (BUG-04): delegates to
/// `tldr_core::quality::complexity::analyze_complexity` with the same
/// `hotspot_threshold = 10` that `tldr health` uses (default
/// `ThresholdPreset::Default`). Previously this routed through
/// `tldr_core::calculate_complexity` per-function — a different code path
/// — and produced divergent hotspot counts vs. health (e.g. flask
/// health=11 vs todo=6). Sharing the canonical analyzer makes
/// `tldr health` and `tldr todo` agree by construction on the same path.
fn run_complexity_analysis(
    path: &Path,
    language: Language,
) -> RemainingResult<(Vec<TodoItem>, Value)> {
    use tldr_core::quality::complexity::{analyze_complexity, ComplexityOptions};

    let options = ComplexityOptions {
        hotspot_threshold: 10,
        // Don't truncate: `health` aggregates the full hotspot count,
        // so todo must enumerate all hotspots to match.
        max_hotspots: usize::MAX,
        ..Default::default()
    };

    let report = analyze_complexity(path, Some(language), Some(options)).map_err(|e| {
        RemainingError::analysis_error(format!("Complexity analysis failed: {}", e))
    })?;

    let items: Vec<TodoItem> = report
        .hotspots
        .iter()
        .map(|h| {
            TodoItem::new(
                "complexity",
                PRIORITY_COMPLEXITY,
                format!(
                    "High complexity in {}: cyclomatic={}, consider refactoring",
                    h.name, h.cyclomatic
                ),
            )
            .with_location(h.file.display().to_string(), h.line as u32)
            .with_severity(if h.cyclomatic > 20 { "high" } else { "medium" })
            .with_score(h.cyclomatic as f64 / 50.0)
        })
        .collect();

    let result_value = serde_json::to_value(&report).unwrap_or(Value::Null);

    Ok((items, result_value))
}

/// Run cohesion analysis (LCOM4)
///
/// WRAPPER-CROSS-CONSISTENCY-V1 (BUG-04): delegates to
/// `tldr_core::quality::cohesion::analyze_cohesion` with the same
/// `threshold = 2` that `tldr health` uses (default
/// `ThresholdPreset::Default`). Previously this routed through
/// `crate::commands::patterns::cohesion::run` (a different impl) and
/// applied `lcom4 > 1` — both differed from health's `lcom4 > 2`. Sharing
/// the canonical analyzer + threshold makes `tldr health` and
/// `tldr todo` agree by construction on the same path.
fn run_cohesion_analysis(
    path: &Path,
    language: Language,
) -> RemainingResult<(Vec<TodoItem>, Value)> {
    use tldr_core::quality::cohesion::analyze_cohesion;

    let report = analyze_cohesion(path, Some(language), 2)
        .map_err(|e| RemainingError::analysis_error(format!("Cohesion analysis failed: {}", e)))?;

    let items: Vec<TodoItem> = report
        .classes
        .iter()
        .filter(|c| c.lcom4 > 2)
        .map(|c| {
            TodoItem::new(
                "cohesion",
                PRIORITY_COHESION,
                format!(
                    "Low cohesion in class {}: LCOM4={}, consider splitting",
                    c.name, c.lcom4
                ),
            )
            .with_location(c.file.display().to_string(), c.line as u32)
            .with_severity(if c.lcom4 > 3 { "high" } else { "medium" })
            .with_score(c.lcom4 as f64 / 5.0)
        })
        .collect();

    let result_value = serde_json::to_value(&report).unwrap_or(Value::Null);

    Ok((items, result_value))
}

/// Run equivalence analysis (GVN - stub for now)
fn run_equivalence_analysis(_path: &Path) -> RemainingResult<(Vec<TodoItem>, Value)> {
    // TODO: Implement GVN equivalence detection in Phase 9
    // For now, return empty results
    let result_value = serde_json::json!({
        "status": "not_implemented",
        "message": "GVN equivalence analysis will be implemented in Phase 9"
    });

    Ok((Vec::new(), result_value))
}

/// Run similar code analysis (stub - uses semantic search)
fn run_similar_analysis(_path: &Path) -> RemainingResult<(Vec<TodoItem>, Value)> {
    // TODO: Integrate with tldr similar command
    // For now, return empty results as similar analysis is expensive
    let result_value = serde_json::json!({
        "status": "skipped",
        "message": "Similar code analysis is expensive, consider using 'tldr similar' directly"
    });

    Ok((Vec::new(), result_value))
}

// =============================================================================
// Helper Functions
// =============================================================================

/// Detect language from path (auto-detect from extension or directory contents).
///
/// cross-language-extraction-v2 P2.BUG-3: previously this function only
/// recognised 5 languages (Python / TS / JS / Rust / Go), so `tldr todo`
/// without `--lang` would silently default to Python on Java/Kotlin/Elixir/
/// OCaml/Ruby/PHP/Scala/C#/Lua trees and emit zero items. The other commands
/// (`structure`, `vuln`, `secure`, …) had been migrated to
/// `Language::from_path` / `Language::from_directory` in the AA1 milestone;
/// `todo` was missed. We now route through the shared helpers for parity.
fn detect_language(path: &Path) -> RemainingResult<Language> {
    if path.is_file() {
        if let Some(lang) = Language::from_path(path) {
            return Ok(lang);
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        return Err(RemainingError::unsupported_language(ext));
    }
    if path.is_dir() {
        if let Some(lang) = Language::from_directory(path) {
            return Ok(lang);
        }
        // Empty / unrecognised directory: keep the prior fallback to Python so
        // existing callers that point at directories with no source files still
        // get a deterministic answer rather than a hard error.
        return Ok(Language::Python);
    }
    Err(RemainingError::file_not_found(path))
}

/// Update summary based on analysis results
fn update_summary(summary: &mut TodoSummary, analysis: SubAnalysis, items: &[TodoItem]) {
    match analysis {
        SubAnalysis::Dead => summary.dead_count = items.len() as u32,
        SubAnalysis::Complexity => summary.hotspot_count = items.len() as u32,
        SubAnalysis::Cohesion => summary.low_cohesion_count = items.len() as u32,
        SubAnalysis::Equivalence => summary.equivalence_groups = items.len() as u32,
        SubAnalysis::Similar => summary.similar_pairs = items.len() as u32,
    }
}

/// Format todo report as human-readable text
///
/// When `truncated` is true, a footer message is appended indicating how many
/// items were omitted and how to see all of them. `total_items` is the count
/// before truncation.
pub fn format_todo_text(report: &TodoReport, truncated: bool, total_items: usize) -> String {
    let mut lines = Vec::new();

    lines.push(format!("TODO Report for: {}", report.path));
    lines.push(format!("Total items: {}", total_items));
    lines.push(String::new());

    // Summary
    lines.push("Summary:".to_string());
    lines.push(format!("  Dead code items: {}", report.summary.dead_count));
    lines.push(format!(
        "  Complexity hotspots: {}",
        report.summary.hotspot_count
    ));
    lines.push(format!(
        "  Low cohesion classes: {}",
        report.summary.low_cohesion_count
    ));
    lines.push(format!(
        "  Similar code pairs: {}",
        report.summary.similar_pairs
    ));
    lines.push(format!(
        "  Equivalence groups: {}",
        report.summary.equivalence_groups
    ));
    lines.push(String::new());

    // TRDD-OGK2ROKJ: `dead`/`calls` name skipped files in their stdout
    // report (`dead.rs:566-575`, `calls.rs:352-359`); `todo` only did it on
    // stderr (`:475` below), so a report redirected to a file or a pager
    // said nothing about being partial. `report.warnings` already names
    // each file (TRDD-K3XQ7M2V's lift), so the count is its length — no
    // separate skipped-file counter exists on `TodoReport`. Following the
    // siblings' wording; "items" is the todo-specific analogue of their
    // "results"/"edges".
    if !report.warnings.is_empty() {
        // TRDD-Q7VXK3M2: the count is `files_skipped` (a LOWER BOUND of the
        // distinct files: the most any one analysis skipped), not the number of warning lines:
        // three analyses skipping the same 3 files write 3 lines each plus
        // their "nothing was analyzed" headers. A todo run whose only warning
        // is a failed sub-analysis skipped no file and says "Warnings".
        if report.files_skipped > 0 {
            lines.push(format!(
                "Files skipped: {} (items exclude them; at least, each analysis counts its own)",
                report.files_skipped
            ));
        } else {
            lines.push(format!("Warnings: {}", report.warnings.len()));
        }
        for warning in &report.warnings {
            lines.push(format!("  {}", warning));
        }
        lines.push(String::new());
    }

    if report.items.is_empty() {
        lines.push("No improvement items found.".to_string());
    } else {
        lines.push("Items (sorted by priority):".to_string());
        lines.push(String::new());

        for (i, item) in report.items.iter().enumerate() {
            lines.push(format!(
                "{}. [{}] {} (priority: {})",
                i + 1,
                item.category,
                item.description,
                item.priority
            ));

            if !item.file.is_empty() {
                lines.push(format!("   Location: {}:{}", item.file, item.line));
            }

            if !item.severity.is_empty() {
                lines.push(format!("   Severity: {}", item.severity));
            }
        }

        if truncated {
            let remaining = total_items - report.items.len();
            lines.push(String::new());
            lines.push(format!(
                "... and {} more items. Use --max-items 0 to show all.",
                remaining
            ));
        }
    }

    lines.push(String::new());
    lines.push(format!("Analysis time: {:.2}ms", report.total_elapsed_ms));

    lines.join("\n")
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// TRDD-MYB7R6UC: a todo run whose only warning is a failed sub-analysis
    /// skipped no file, so the text header says "Warnings: N", not "Files
    /// skipped". No filesystem input reaches this line through the CLI today
    /// (the sub-analyses never return `Err`, see
    /// `analysis_failure_warning_tests`), so the formatter is pinned directly.
    #[test]
    fn text_says_warnings_not_files_skipped_when_no_file_was_skipped() {
        let mut report = TodoReport::new("p");
        report.warnings = vec!["complexity analysis failed: analysis error: boom".to_string()];
        let text = format_todo_text(&report, false, 0);
        assert!(text.contains("Warnings: 1"), "{text}");
        assert!(text.contains("complexity analysis failed"), "{text}");
        assert!(!text.contains("Files skipped"), "{text}");

        // Control: with a file count the header is the file count.
        report.files_skipped = 2;
        let text = format_todo_text(&report, false, 0);
        assert!(text.contains("Files skipped: 2 "), "{text}");
        assert!(!text.contains("Warnings: 1"), "{text}");
    }

    #[test]
    fn test_sub_analysis_from_str() {
        assert_eq!("dead".parse::<SubAnalysis>().unwrap(), SubAnalysis::Dead);
        assert_eq!(
            "complexity".parse::<SubAnalysis>().unwrap(),
            SubAnalysis::Complexity
        );
        assert_eq!(
            "cohesion".parse::<SubAnalysis>().unwrap(),
            SubAnalysis::Cohesion
        );
        assert!("unknown".parse::<SubAnalysis>().is_err());
    }

    #[test]
    fn test_sub_analysis_priority() {
        assert!(SubAnalysis::Dead.priority() < SubAnalysis::Complexity.priority());
        assert!(SubAnalysis::Complexity.priority() < SubAnalysis::Cohesion.priority());
    }

    #[test]
    fn test_quick_mode_skips_similar() {
        let quick = SubAnalysis::quick();
        let all = SubAnalysis::all();

        assert!(quick.len() < all.len());
        assert!(!quick.contains(&SubAnalysis::Similar));
        assert!(all.contains(&SubAnalysis::Similar));
    }

    #[test]
    fn test_format_todo_text() {
        let mut report = TodoReport::new("/path/to/project");
        report
            .items
            .push(TodoItem::new("dead_code", 1, "Unused function"));
        report.summary.dead_count = 1;
        report.total_elapsed_ms = 100.5;

        let text = format_todo_text(&report, false, 1);
        assert!(text.contains("TODO Report"));
        assert!(text.contains("Dead code items: 1"));
        assert!(text.contains("Unused function"));
    }

    #[test]
    fn test_todo_args_max_items_default() {
        // Default max_items should be 20
        use clap::Parser;

        #[derive(Debug, Parser)]
        struct Wrapper {
            #[command(flatten)]
            todo: TodoArgs,
        }

        let w = Wrapper::parse_from(["test", "src/"]);
        assert_eq!(w.todo.max_items, 20, "default max_items should be 20");
    }

    #[test]
    fn test_todo_args_max_items_flag() {
        // --max-items 10 should parse correctly
        use clap::Parser;

        #[derive(Debug, Parser)]
        struct Wrapper {
            #[command(flatten)]
            todo: TodoArgs,
        }

        let w = Wrapper::parse_from(["test", "src/", "--max-items", "10"]);
        assert_eq!(w.todo.max_items, 10);
    }

    #[test]
    fn test_todo_output_respects_max_items() {
        // When max_items is set, format_todo_text should only show that many items
        let mut report = TodoReport::new("/path/to/project");
        for i in 0..20 {
            report.items.push(TodoItem::new(
                "dead_code",
                1,
                format!("Unused function: fn_{}", i),
            ));
        }
        report.summary.dead_count = 20;
        report.total_elapsed_ms = 50.0;

        // Apply max_items=5 truncation
        let max_items: usize = 5;
        let total = report.items.len();
        let truncated = total > max_items && max_items > 0;
        if truncated {
            report.items.truncate(max_items);
        }

        let text = format_todo_text(&report, truncated, total);
        // Should contain exactly 5 numbered items
        assert!(text.contains("1. [dead_code]"));
        assert!(text.contains("5. [dead_code]"));
        assert!(!text.contains("6. [dead_code]"));
        // Should contain truncation message
        assert!(text.contains("... and 15 more items"));
        assert!(text.contains("--max-items 0"));
    }

    #[test]
    fn test_todo_output_no_truncation_message_when_not_truncated() {
        let mut report = TodoReport::new("/path/to/project");
        for i in 0..3 {
            report.items.push(TodoItem::new(
                "dead_code",
                1,
                format!("Unused function: fn_{}", i),
            ));
        }
        report.summary.dead_count = 3;
        report.total_elapsed_ms = 10.0;

        let text = format_todo_text(&report, false, 3);
        assert!(!text.contains("... and"));
        assert!(!text.contains("--max-items"));
    }

    #[test]
    fn test_detect_language_from_extension() {
        use std::fs::File;
        use tempfile::TempDir;

        let temp = TempDir::new().unwrap();
        let py_file = temp.path().join("test.py");
        File::create(&py_file).unwrap();

        let lang = detect_language(&py_file).unwrap();
        assert_eq!(lang, Language::Python);
    }

    #[test]
    fn test_run_dead_analysis_uses_refcount() {
        // Verify run_dead_analysis uses the refcount-based analyzer (not old call-graph).
        // Create a minimal Python project with one "dead" function.
        use std::fs;
        use tempfile::TempDir;

        let temp = TempDir::new().unwrap();
        let py_file = temp.path().join("sample.py");
        // _dead_func is private (leading underscore) and only appears once (definition),
        // so refcount=1 -> dead. used_func appears twice (def + call), so refcount=2 -> alive.
        fs::write(
            &py_file,
            "def used_func():\n    pass\n\ndef _dead_func():\n    pass\n\nused_func()\n",
        )
        .unwrap();

        let (items, value) = run_dead_analysis(temp.path(), Language::Python).unwrap();
        // The refcount analyzer should find _dead_func as dead (private, ref_count=1)
        // but not used_func (ref_count=2, rescued by refcount).
        let dead_names: Vec<&str> = items.iter().map(|i| i.description.as_str()).collect();
        assert!(
            dead_names.iter().any(|d| d.contains("_dead_func")),
            "Expected _dead_func to be reported as dead, got: {:?}",
            dead_names
        );
        assert!(
            !dead_names.iter().any(|d| d.contains("used_func")),
            "used_func should NOT be reported as dead, got: {:?}",
            dead_names
        );
        // The result value should serialize successfully
        assert!(!value.is_null(), "Expected non-null result value");
    }
}
