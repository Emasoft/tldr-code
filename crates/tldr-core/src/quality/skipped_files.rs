//! Shared by the analyses that degrade per file (complexity, cohesion, and the
//! CLI cohesion directory loop): how a skipped file is reported in `warnings`
//! and counted in `files_skipped`. TRDD-Q7VXK3M2.

use std::path::PathBuf;

/// serde helper: omit a zero count from the JSON.
pub fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Most failed files a report lists one by one in `warnings`; the rest are
/// summarised by one "and N more files skipped" entry.
pub const MAX_SKIP_WARNINGS: usize = 20;

/// Build the `warnings` of an analysis that degrades per file.
///
/// A failed file must not abort a whole-project run, but the degradation has
/// to be visible in the payload: an `Ok` report with no functions (or classes)
/// is otherwise the same as a run where every file failed. `failures` holds one
/// `(path, error text)` per failed file; `attempted` counts the files the
/// analysis tried to read, WITHOUT the ones skipped on purpose (unsupported
/// language), which are not failures and must be absent from both arguments.
///
/// Entries: when every attempted file failed, first
/// `"<analysis>: nothing was analyzed: <N> of <N> files failed; the empty result is not a clean result"`;
/// then `"skipped <path>: <error>"` for the first [`MAX_SKIP_WARNINGS`] failures
/// sorted by path (so the output is deterministic whatever order the files
/// were analysed in); then `"and <N> more files skipped"` for the rest. The
/// first and last entries sit outside the cap.
pub fn skipped_file_warnings(
    analysis: &str,
    attempted: usize,
    mut failures: Vec<(PathBuf, String)>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    if failures.is_empty() {
        return warnings;
    }
    failures.sort_by(|a, b| a.0.cmp(&b.0));
    if failures.len() == attempted {
        warnings.push(format!(
            "{analysis}: nothing was analyzed: {attempted} of {attempted} files failed; the empty result is not a clean result"
        ));
    }
    warnings.extend(
        failures
            .iter()
            .take(MAX_SKIP_WARNINGS)
            .map(|(path, error)| format!("skipped {}: {}", path.display(), error)),
    );
    if failures.len() > MAX_SKIP_WARNINGS {
        warnings.push(format!(
            "and {} more files skipped",
            failures.len() - MAX_SKIP_WARNINGS
        ));
    }
    warnings
}
