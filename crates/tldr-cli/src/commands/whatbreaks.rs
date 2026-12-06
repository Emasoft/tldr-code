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

use tldr_core::analysis::whatbreaks::{
    whatbreaks_analysis_with_impact_root, TargetType, WhatbreaksOptions,
};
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
    /// given, a file TARGET must lie inside it, else exit 2. A relative file
    /// TARGET names the file under the current directory if it exists, else
    /// the one under PATH; when both exist and differ, the current directory
    /// wins and one stderr note says so. PATH is the scanned root, except
    /// that when the file's NEAREST project marker (package.json, Cargo.toml,
    /// pyproject.toml, .git, ...) is in a folder above PATH, that folder is
    /// the root (PATH then only checks containment). A PATH that contains the target's nearest marker
    /// folder is used as it is, so `whatbreaks packages/core/src/x.ts .`
    /// searches the whole workspace for importers (change-impact still covers
    /// the file's own project only); a PATH that is the filesystem root, the
    /// home folder or a system temp folder is not widened to, the marker
    /// folder stays the root. When PATH is omitted and the file TARGET lies
    /// outside the current directory, the target's own
    /// project root (else its folder) is analyzed. A final root (the current
    /// folder for a function or module TARGET) that is the filesystem root,
    /// the home folder or a system temp folder is refused (exit 2) unless
    /// PATH itself names that folder.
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
        let resolved = self.resolve_root(&base, quiet)?;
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
        let impact_root = self.impact_root(&resolved);
        let report = whatbreaks_analysis_with_impact_root(
            &resolved.target,
            &resolved.root,
            impact_root.as_deref(),
            &options,
        )?;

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

    /// The folder for the change-impact step when PATH widened the scan past the
    /// file's own project (TRDD-P0NWECVB): that project's marker folder. `None` when
    /// the scanned root is not wider.
    fn impact_root(&self, resolved: &Resolved) -> Option<PathBuf> {
        self.path.as_ref()?;
        let file = resolved.root.join(&resolved.target);
        if !file.is_file() {
            return None;
        }
        let marker = canonical_or_raw(&explain_project_root_marker(&file)?);
        let root = canonical_or_raw(&resolved.root);
        (marker != root && marker.starts_with(&root)).then_some(marker)
    }

    /// PATH as given, or the current directory when it was not given.
    fn base_path(&self) -> PathBuf {
        self.path.clone().unwrap_or_else(|| PathBuf::from("."))
    }

    /// The existing FILE the target names, if any: absolute as written, or a
    /// relative target taken from the current directory first, then from PATH
    /// (whatbreaks-spelling-v1, TRDD-6Y60EWI2: `fx/b.ts fx` names the file
    /// under the current directory, `b.ts fx` the one under PATH). When both
    /// exist and are different files the current directory wins and one
    /// stderr note says so. `None` for function/module names and missing
    /// files.
    fn existing_file_target(&self, base: &Path, quiet: bool) -> Option<PathBuf> {
        let target = Path::new(&self.target);
        if target.is_absolute() {
            return target.is_file().then(|| target.to_path_buf());
        }
        let under_cwd = target.is_file().then(|| target.to_path_buf());
        let under_base = base.join(target);
        let under_base = under_base.is_file().then_some(under_base);
        match (under_cwd, under_base) {
            (Some(cwd_file), Some(base_file)) => {
                if !same_file(&cwd_file, &base_file) {
                    note_two_files(&self.target, base, &cwd_file, quiet);
                }
                Some(cwd_file)
            }
            (Some(file), None) | (None, Some(file)) => Some(file),
            (None, None) => None,
        }
    }

    /// whatbreaks-root-v1 (issue #22): pick the analysis root.
    ///
    /// - `--type function|module`, or a target that is not an existing file:
    ///   unchanged (`base`, target as typed), except that `base` being the
    ///   filesystem root, the home folder or a system temp folder is refused
    ///   too (see below).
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
    ///
    /// whatbreaks-broad-root-v1 (TRDD-3PPUWCSL; function and module targets
    /// too since TRDD-N0U5G9BD): for any target, the FINAL root (cwd, parent
    /// folder or marker folder, with or without
    /// PATH) is refused with exit 2 when it is the filesystem root, the home
    /// folder or a system temp folder, unless an explicit PATH names that
    /// folder itself; see [`Self::refuse_broad_root`].
    fn resolve_root(&self, base: &Path, quiet: bool) -> Result<Resolved> {
        let unchanged = |root: PathBuf| Resolved {
            root,
            target: self.target.clone(),
            note_root: None,
        };
        // whatbreaks-misses (TRDD-N0U5G9BD): a function or module target (or
        // a name that is not an existing file) scans `base` whole, so it gets
        // the same broad-root refusal as a file target: the cwd (PATH left
        // out) being the filesystem root, the home folder or a system temp
        // folder is refused; an explicit PATH naming the folder is allowed.
        if matches!(
            self.target_type,
            Some(TargetTypeArg::Function) | Some(TargetTypeArg::Module)
        ) {
            self.refuse_broad_root(base, false)?;
            return Ok(unchanged(base.to_path_buf()));
        }
        let Some(file) = self.existing_file_target(base, quiet) else {
            self.refuse_broad_root(base, false)?;
            return Ok(unchanged(base.to_path_buf()));
        };
        let canon_file = file.canonicalize().unwrap_or_else(|_| file.clone());
        let canon_base = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
        // A file symlink that lives inside `base` but points elsewhere is
        // still "inside": check the spelled location (parent resolved, file
        // name not) as well as the fully resolved one, so B/E keep their
        // pre-fix behavior for it.
        // whatbreaks-misses (TRDD-N0U5G9BD): the target is passed on in this
        // spelled form (below), not as the canonical path, so an import of
        // the link's own name resolves.
        let spelled_file = spelled_location(&file);
        let spelled_inside = spelled_file
            .as_ref()
            .is_some_and(|spelled| spelled.starts_with(&canon_base));
        if canon_file.starts_with(&canon_base) || spelled_inside {
            let (root, from_marker) = self.analysis_root(base, &file);
            self.refuse_broad_root(&root, from_marker)?;
            // whatbreaks-importers-v1: a marker root above the cwd (or PATH)
            // makes a relative spelling relative to the wrong folder; pass the
            // file by its absolute path then (canonical folder, own name: a
            // symlink keeps its name), so the analysis finds the file and not
            // a same-named one under the root.
            // whatbreaks-spelling-v1 (TRDD-6Y60EWI2): the same goes for a
            // relative root other than `.` (PATH `fx`): the core joins the
            // target onto the root again when it reports change-impact
            // (`fx/fx/b.ts`), so every spelling reaches it in the one
            // absolute form.
            let typed_form_works = root
                .join(&self.target)
                .canonicalize()
                .is_ok_and(|joined| joined == canon_file)
                && (root.is_absolute() || root == Path::new("."));
            if typed_form_works || Path::new(&self.target).is_absolute() {
                return Ok(unchanged(root));
            }
            return Ok(Resolved {
                root,
                target: spelled_file
                    .unwrap_or(canon_file)
                    .to_string_lossy()
                    .into_owned(),
                note_root: None,
            });
        }
        if let Some(path) = &self.path {
            return Err(
                RemainingError::target_outside_root(self.target.clone(), path.clone()).into(),
            );
        }
        let marker_root = explain_project_root_marker(&canon_file);
        let from_marker = marker_root.is_some();
        let root = marker_root
            .or_else(|| canon_file.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| canon_base.clone());
        self.refuse_broad_root(&root, from_marker)?;
        Ok(Resolved {
            note_root: Some(root.clone()),
            root,
            target: canon_file.to_string_lossy().into_owned(),
        })
    }

    /// whatbreaks-broad-root-v1 (TRDD-3PPUWCSL): refuse a FINAL scan root that
    /// is the filesystem root, the home folder or a system temp folder, however
    /// it was chosen (the cwd, the file's parent folder, or a project marker).
    /// Walking one of those whole scans unrelated projects and can run for
    /// minutes. Exit 2, before any output.
    ///
    /// One exception: an explicit PATH that itself names that folder is the
    /// user's choice. A PATH BELOW a marker folder is not: the marker still sets
    /// the root, so the message then names the marker folder and says that only
    /// PATH naming that folder itself gets past the refusal.
    fn refuse_broad_root(&self, root: &Path, from_marker: bool) -> Result<()> {
        let Some(kind) = broad_root_kind(root) else {
            return Ok(());
        };
        if let Some(path) = &self.path {
            if same_folder(path, root) {
                return Ok(());
            }
        }
        let root = canonical_or_raw(root);
        let root = root.as_path();
        let message = if from_marker {
            format!(
                "target '{}' belongs to a project whose marker file sits in {}, which is {}; the project marker sets the scan root, so scanning it whole is refused (a PATH below it does not change that). Move the project into its own folder, remove the marker, or name that folder itself as PATH to scan it whole",
                self.target,
                root.display(),
                kind
            )
        } else {
            format!(
                "target '{}' would be analyzed with {} as the project root, which is {}; scanning it whole is refused. Pass PATH naming the project folder to scan",
                self.target,
                root.display(),
                kind
            )
        };
        Err(RemainingError::root_too_broad(message).into())
    }

    /// doc-target-whatbreaks-v1: the directory the analysis walks for a file
    /// target inside `base`, and whether a project marker chose it.
    ///
    /// `file` is the existing file the target names, already resolved by
    /// [`Self::existing_file_target`] (whatbreaks-spelling-v1: from the
    /// current directory or from PATH, never joined onto `base` again). The
    /// walk is scoped to that file's marker-based project root
    /// (`explain_project_root_marker`, the same detection `explain`/`impact`
    /// use). When no project marker exists in any ancestor `base` is kept, so
    /// pre-fix behavior is byte-identical for that case.
    ///
    /// whatbreaks-path-root-v1 (TRDD-P0NWECVB): an EXPLICIT PATH that
    /// contains the marker folder (the marker folder is strictly inside it)
    /// is the root, so a monorepo can be scanned whole
    /// (`whatbreaks packages/core/src/x.ts .`). A marker above PATH, or
    /// naming PATH itself, still sets the root; PATH omitted is unchanged; a
    /// PATH that is a broad folder (the filesystem root, the home folder, a
    /// system temp folder) is never widened to, the marker folder stays.
    fn analysis_root(&self, base: &Path, file: &Path) -> (PathBuf, bool) {
        if file.is_file() {
            if let Some(root) = explain_project_root_marker(file) {
                if self.path.is_some() && broad_root_kind(base).is_none() {
                    let canon_root = canonical_or_raw(&root);
                    let canon_base = canonical_or_raw(base);
                    if canon_root != canon_base && canon_root.starts_with(&canon_base) {
                        return (base.to_path_buf(), false);
                    }
                }
                return (root, true);
            }
        }
        (base.to_path_buf(), false)
    }
}

/// Canonical form for comparing folders (symlinks, `/tmp` versus
/// `/private/tmp`); the raw path when it cannot be resolved.
fn canonical_or_raw(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

fn same_folder(a: &Path, b: &Path) -> bool {
    canonical_or_raw(a) == canonical_or_raw(b)
}

/// A file as spelled: its parent folder canonical, its own name kept (so a
/// symlinked file keeps the link's name, which is what an import names).
/// `None` when the parent cannot be resolved.
fn spelled_location(file: &Path) -> Option<PathBuf> {
    let name = file.file_name()?;
    let parent = match file.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    parent.canonicalize().ok().map(|p| p.join(name))
}

/// whatbreaks-broad-root-v1 (TRDD-3PPUWCSL): what makes `dir` too broad to
/// scan whole, if anything: the filesystem root, the home folder, or a system
/// temp folder (`/tmp`, `/private/tmp`, `/var/tmp`, `std::env::temp_dir()`),
/// all compared canonicalized. Subfolders of them are fine.
pub(crate) fn broad_root_kind(dir: &Path) -> Option<&'static str> {
    let canon = canonical_or_raw(dir);
    if canon.parent().is_none() {
        return Some("the filesystem root");
    }
    if let Some(home) = dirs::home_dir() {
        if canon == canonical_or_raw(&home) {
            return Some("the home folder");
        }
    }
    let temps = [
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/var/tmp"),
        std::env::temp_dir(),
    ];
    if temps.iter().any(|t| canon == canonical_or_raw(t)) {
        return Some("a system temp folder");
    }
    None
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

/// Two spellings name the same file (canonical forms, so symlinks and
/// `/tmp` versus `/private/tmp` agree). An unresolvable one is never equal.
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// whatbreaks-spelling-v1 (TRDD-6Y60EWI2): one stderr line when a relative
/// target names a file under the current directory AND a different one under
/// PATH; the current directory wins. Silent under `--quiet` and
/// `TLDR_QUIET`, like `note_outside_cwd`.
fn note_two_files(target: &str, base: &Path, chosen: &Path, quiet: bool) {
    if quiet || std::env::var_os("TLDR_QUIET").is_some() {
        return;
    }
    eprintln!(
        "note: '{}' names a file under the current directory ({}) and a different one under PATH ({}); using the one under the current directory",
        target,
        chosen.display(),
        base.join(target).display()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broad_root_kind_flags_root_and_system_temp_folders() {
        assert_eq!(broad_root_kind(Path::new("/")), Some("the filesystem root"));
        for tmp in ["/tmp", "/private/tmp", "/var/tmp"] {
            if Path::new(tmp).exists() {
                assert_eq!(
                    broad_root_kind(Path::new(tmp)),
                    Some("a system temp folder"),
                    "{tmp}"
                );
            }
        }
        assert_eq!(
            broad_root_kind(&std::env::temp_dir()),
            Some("a system temp folder")
        );
    }

    #[test]
    fn broad_root_kind_allows_subfolders() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(broad_root_kind(dir.path()), None);
        if let Some(home) = dirs::home_dir() {
            assert_eq!(broad_root_kind(&home), Some("the home folder"));
        }
    }
}
