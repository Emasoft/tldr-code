//! Whatbreaks command - unified impact analysis wrapper
//!
//! Auto-detects target type (function/file/module) and runs appropriate
//! sub-analyses to answer: "What breaks if I change X?"
//!
//! # Sub-Analyses by Target Type
//!
//! - **Function**: Runs `impact` analysis to find callers
//! - **File**: Runs `importers` + `change-impact` analysis
//! - **Module**: Runs `importers` analysis
//!
//! # Premortem Mitigations
//! - T14: CLI registration follows existing pattern
//! - T15: --type flag for disambiguation
//! - T18: Text formatting follows spec style guide

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Args, ValueEnum};

use tldr_core::analysis::whatbreaks::{whatbreaks_analysis, TargetType, WhatbreaksOptions};
use tldr_core::Language;

use crate::commands::remaining::explain::explain_project_root_marker;
use crate::commands::remaining::RemainingError;
use crate::output::{format_whatbreaks_text, OutputFormat, OutputWriter};
use crate::path_validation::require_directory;

/// Target type selection for CLI (T15 mitigation)
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TargetTypeArg {
    /// Function name - run impact analysis
    Function,
    /// File path - run importers + change-impact
    File,
    /// Module name - run importers
    Module,
}

impl From<TargetTypeArg> for TargetType {
    fn from(arg: TargetTypeArg) -> Self {
        match arg {
            TargetTypeArg::Function => TargetType::Function,
            TargetTypeArg::File => TargetType::File,
            TargetTypeArg::Module => TargetType::Module,
        }
    }
}

/// Analyze what breaks if a target is changed
///
/// Automatically detects whether target is a function, file, or module
/// and runs appropriate sub-analyses.
#[derive(Debug, Args)]
pub struct WhatbreaksArgs {
    /// Target to analyze (function name, file path, or module name)
    pub target: String,
    /// Project root directory (default: the current directory). When PATH is
    /// given, a file TARGET must lie inside it, else exit 2. When PATH is
    /// omitted and the file TARGET lies outside the current directory, the
    /// target's own project root (else its folder) is analyzed.
    pub path: Option<PathBuf>,

    /// Force target type (overrides auto-detection)
    #[arg(long = "type", short = 't', value_enum)]
    pub target_type: Option<TargetTypeArg>,

    /// Maximum depth for impact/caller traversal
    #[arg(long, short = 'd', default_value = "3")]
    pub depth: usize,

    /// Skip the change-impact analysis
    #[arg(long)]
    pub quick: bool,

    /// Programming language (auto-detect if not specified)
    #[arg(long, short = 'l')]
    pub lang: Option<Language>,
}

/// Where the analysis walks and which target string it receives.
struct Resolved {
    root: PathBuf,
    target: String,
    /// Set when PATH was not given and the target lies outside the current
    /// directory (case C): the root the user should be told about.
    note_root: Option<PathBuf>,
}

impl WhatbreaksArgs {
    /// Run the whatbreaks command
    pub fn run(&self, format: OutputFormat, quiet: bool) -> Result<()> {
        let writer = OutputWriter::new(format, quiet);

        // Validate path exists AND is a directory.
        // cli-error-clarity-v2 (P2.BUG-4).
        let base = self.base_path();
        require_directory(&base, "whatbreaks")?;

        // whatbreaks-root-v1 (issue #22): decide the root BEFORE any output,
        // so an unanswerable request (file target outside an explicit PATH)
        // exits 2 with nothing on stdout.
        let resolved = self.resolve_root(&base)?;
        if let Some(root) = &resolved.note_root {
            note_outside_cwd(&self.target, root, quiet);
        }

        writer.progress(&format!(
            "Analyzing what breaks if '{}' changes...",
            self.target
        ));

        // Build options
        let options = WhatbreaksOptions {
            depth: self.depth,
            quick: self.quick,
            language: self.lang,
            force_type: self.target_type.map(|t| t.into()),
        };

        // Run analysis
        let report = whatbreaks_analysis(&resolved.target, &resolved.root, &options)?;

        writer.progress(&format!(
            "Target type: {} ({})",
            report.target_type, report.detection_reason
        ));

        // Output based on format
        if writer.is_text() {
            let text = format_whatbreaks_text(&report);
            writer.write_text(&text)?;
        } else {
            writer.write(&report)?;
        }

        Ok(())
    }

    /// PATH as given, or the current directory when it was not given.
    fn base_path(&self) -> PathBuf {
        self.path.clone().unwrap_or_else(|| PathBuf::from("."))
    }

    /// The existing FILE the target names, if any: absolute as written, or a
    /// relative target resolved against PATH first, then the current
    /// directory. `None` for function/module names and missing files.
    fn existing_file_target(&self, base: &Path) -> Option<PathBuf> {
        let target = Path::new(&self.target);
        if target.is_absolute() {
            return target.is_file().then(|| target.to_path_buf());
        }
        let under_base = base.join(target);
        if under_base.is_file() {
            return Some(under_base);
        }
        target.is_file().then(|| target.to_path_buf())
    }

    /// whatbreaks-root-v1 (issue #22): pick the analysis root.
    ///
    /// - `--type function|module`, or a target that is not an existing file:
    ///   unchanged (`base`, target as typed).
    /// - existing file INSIDE `base` (B when PATH is not given, E when it is):
    ///   unchanged, via [`Self::analysis_root`].
    /// - existing file OUTSIDE `base`, PATH given (D): error, exit 2. Even
    ///   when the file has a marker root: PATH was an explicit choice, and
    ///   silently ignoring it would be the bug this fixes.
    /// - existing file OUTSIDE `base`, PATH not given (C): the file's marker
    ///   root, else its parent folder; the target is passed as its canonical
    ///   absolute path because a relative spelling is relative to the cwd,
    ///   not to the new root.
    ///
    /// Insideness compares canonicalized paths, so symlinks and `/tmp` versus
    /// `/private/tmp` spellings are equal.
    fn resolve_root(&self, base: &Path) -> Result<Resolved> {
        let unchanged = |root: PathBuf| Resolved {
            root,
            target: self.target.clone(),
            note_root: None,
        };
        if matches!(
            self.target_type,
            Some(TargetTypeArg::Function) | Some(TargetTypeArg::Module)
        ) {
            return Ok(unchanged(base.to_path_buf()));
        }
        let Some(file) = self.existing_file_target(base) else {
            return Ok(unchanged(base.to_path_buf()));
        };
        let canon_file = file.canonicalize().unwrap_or_else(|_| file.clone());
        let canon_base = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
        // A file symlink that lives inside `base` but points elsewhere is
        // still "inside": check the spelled location (parent resolved, file
        // name not) as well as the fully resolved one, so B/E keep their
        // pre-fix behavior for it.
        let spelled_inside = file
            .file_name()
            .and_then(|name| {
                let parent = match file.parent() {
                    Some(p) if !p.as_os_str().is_empty() => p,
                    _ => Path::new("."),
                };
                parent.canonicalize().ok().map(|p| p.join(name))
            })
            .is_some_and(|spelled| spelled.starts_with(&canon_base));
        if canon_file.starts_with(&canon_base) || spelled_inside {
            return Ok(unchanged(self.analysis_root(base)));
        }
        if let Some(path) = &self.path {
            return Err(
                RemainingError::target_outside_root(self.target.clone(), path.clone()).into(),
            );
        }
        let root = explain_project_root_marker(&canon_file)
            .or_else(|| canon_file.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| canon_base.clone());
        Ok(Resolved {
            note_root: Some(root.clone()),
            root,
            target: canon_file.to_string_lossy().into_owned(),
        })
    }

    /// doc-target-whatbreaks-v1: the directory the analysis walks for a file
    /// target inside `base`.
    ///
    /// When `target` resolves to an EXISTING FILE (absolute, or relative to
    /// `base`), the walk is scoped to that file's marker-based project root
    /// (`explain_project_root_marker`, the same detection `explain`/`impact`
    /// use). When no project marker exists in any ancestor — or the target is
    /// not an existing file (function/module names) — `base` is kept, so
    /// pre-fix behavior is byte-identical for those cases.
    fn analysis_root(&self, base: &Path) -> PathBuf {
        let target_path = if Path::new(&self.target).is_absolute() {
            PathBuf::from(&self.target)
        } else {
            base.join(&self.target)
        };
        if target_path.is_file() {
            if let Some(root) = explain_project_root_marker(&target_path) {
                return root;
            }
        }
        base.to_path_buf()
    }
}

/// whatbreaks-root-v1 (issue #22): one stderr line when the root was chosen
/// for the user (case C). Silent under `--quiet` and `TLDR_QUIET` (which
/// `main` also sets for json, compact and sarif output), like the other
/// stderr notes.
fn note_outside_cwd(target: &str, root: &Path, quiet: bool) {
    if quiet || std::env::var_os("TLDR_QUIET").is_some() {
        return;
    }
    eprintln!(
        "note: '{}' is outside the current directory; analyzing {} (pass PATH to choose another root)",
        target,
        root.display()
    );
}
