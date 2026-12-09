//! Shared project walker built on `ignore::WalkBuilder`.
//!
//! Honors `.gitignore`, skips hidden dirs, skips vendor/build dirs by default,
//! does not follow symlinks. Every project-wide filesystem walk in tldr
//! should go through this module instead of using `walkdir::WalkDir` directly.
//!
//! # Why this exists
//!
//! Raw `walkdir::WalkDir` doesn't honor `.gitignore`, doesn't skip vendor dirs
//! (like `node_modules`, `target`, `dist`), and by default follows symlinks.
//! In pnpm monorepos `node_modules/.pnpm/` is a symlink forest that causes
//! infinite loops (`tldr smells` on a 2GB pnpm repo ran for 10+ minutes
//! before being killed) and produces false findings inside vendored code.
//!
//! # Typical usage
//!
//! ```rust,ignore
//! use tldr_core::walker::walk_project;
//!
//! for entry in walk_project("src") {
//!     // `entry` is an `ignore::DirEntry` yielded only for non-ignored files.
//! }
//! ```
//!
//! Or with more control:
//!
//! ```rust,ignore
//! use tldr_core::walker::ProjectWalker;
//!
//! let files: Vec<_> = ProjectWalker::new("src")
//!     .max_depth(10)
//!     .extensions(&["rs"])
//!     .iter()
//!     .collect();
//! ```

use std::path::{Path, PathBuf};

use ignore::{DirEntry, WalkBuilder};

/// Directories skipped by default regardless of `.gitignore` presence.
///
/// Commands that explicitly need to scan vendored code (e.g. auditing
/// dependencies) can disable this list via
/// [`ProjectWalker::no_default_ignore`].
///
/// **api-check-and-patterns-accuracy-v1 (P11.BUG-AGG-7)**: extended this
/// list to include common generated/vendored artifact dirs that previously
/// polluted language autodetection (e.g. doxygen `dox/` output, sphinx
/// `_build/`, gradle/maven build sinks, Python venvs and caches). These
/// directories ship in many third-party repositories — without skipping
/// them, `tldr patterns /tmp/repos/cpp-tinyxml2` mis-classified the project
/// as JavaScript-majority because the `docs/` doxygen output contained 63
/// generated `.js` files vs 3 actual `.cpp` source files.
pub const DEFAULT_EXCLUDE_DIRS: &[&str] = &[
    // Vendored / package-manager output
    "node_modules",
    "vendor",
    // Build sinks (general)
    "target",
    "dist",
    "build",
    "out",
    "bin",
    "obj",
    // JavaScript framework caches
    ".next",
    ".nuxt",
    // Doxygen output (typical custom-config dir; the more common `docs/`
    // is detected via the `doxygen.css` sentinel below since `docs/` may
    // legitimately hold authored markdown).
    "dox",
    // Python tooling
    "__pycache__",
    ".pytest_cache",
    ".tox",
    ".mypy_cache",
    ".ruff_cache",
    // Coverage artefacts
    "coverage",
    ".coverage",
    // JVM tooling
    ".gradle",
    // Version control
    ".git",
];

/// Files whose presence in a directory indicates it is generator output
/// rather than authored source. When a directory contains any of these
/// sentinels at its top level, the walker skips it (subject to
/// [`ProjectWalker::no_default_ignore`]).
///
/// This is the secondary mechanism used to detect generated docs whose
/// directory name is itself ambiguous (e.g. `docs/` may be authored
/// markdown OR doxygen html output). A name-only ignore list cannot
/// distinguish those without reading inside the dir.
///
/// Sentinels chosen here are unambiguous markers of *generated* output:
/// - `doxygen.css` / `doxygen.svg`: doxygen-emitted style/asset files
///   (placed alongside generated HTML+JS by `doxygen` in its target dir).
/// - `.doctrees/` is sphinx's internal cache, typically inside `_build/`.
const GENERATED_DIR_SENTINELS: &[&str] = &["doxygen.css", "doxygen.svg"];

/// JS/TS-friendly subset of [`DEFAULT_EXCLUDE_DIRS`]: directories that are
/// build sinks for some languages (Rust `build/`, Java `dist/`) but commonly
/// hold authored source for JS/TS (`src/build/emitter.ts` in ts-dom-gen,
/// monorepo `packages/x/dist/index.ts`). When a [`ProjectWalker`] is
/// configured with [`ProjectWalker::lang_hint`] set to JS or TS, these
/// names are NOT auto-excluded — the walker defers to `.gitignore` instead.
///
/// residual-bugs-v1 (P15.AGG14-7-cascade): mirrors the per-language gate
/// already in `crates/tldr-core/src/callgraph/scanner.rs`
/// (`should_skip_build_or_dist_for_lang`). Without this gate `tldr dead`
/// (which uses `ProjectWalker`) returned `functions_analyzed: 0` on
/// ts-dom-gen even though `tldr calls` (which uses the scanner) returned
/// 112 nodes / 200 edges from the same file (`src/build/emitter.ts`).
const JS_TS_PRESERVED_DIRS: &[&str] = &["build", "dist", "out", "bin", "obj"];

/// A traversal error [`ProjectWalker::iter_results`] hands back instead of
/// dropping: a folder or entry the walk could not read.
#[derive(Debug, Clone)]
pub struct WalkIssue {
    /// The entry that could not be read, when the error names one.
    pub path: Option<PathBuf>,
    /// The underlying error, without the path.
    pub detail: String,
}

impl WalkIssue {
    /// pub(crate) for the raw `ignore` walks outside this module (TRDD-8C9BR81A).
    pub(crate) fn from_ignore(err: &ignore::Error) -> Self {
        // Peel the path/depth wrappers so the detail is the OS error alone.
        let mut path = None;
        let mut inner = err;
        loop {
            match inner {
                ignore::Error::WithPath { path: p, err } => {
                    path.get_or_insert_with(|| p.clone());
                    inner = err;
                }
                ignore::Error::WithDepth { err, .. } => inner = err,
                _ => break,
            }
        }
        WalkIssue {
            path,
            detail: inner.to_string(),
        }
    }
}

impl std::fmt::Display for WalkIssue {
    /// The warning line the commands print: `Skipped <path>: could not be read (<why>)`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.path {
            Some(p) => write!(
                f,
                "Skipped {}: could not be read ({})",
                p.display(),
                self.detail
            ),
            None => write!(f, "Skipped an entry: could not be read ({})", self.detail),
        }
    }
}

impl WalkIssue {
    /// An issue from a walk that is not an `ignore` walk (a raw `read_dir` or
    /// `walkdir` loop): the entry that failed and the OS error text.
    pub fn new(path: Option<PathBuf>, detail: impl Into<String>) -> Self {
        WalkIssue {
            path,
            detail: detail.into(),
        }
    }
}

/// Most distinct issues the sink below keeps; a walk over a pathological tree
/// must not grow it without bound.
const MAX_RECORDED_WALK_ISSUES: usize = 1000;

/// The sink for walk errors that a caller of [`ProjectWalker::iter`] never sees
/// (TRDD-JC5WUKRQ). `None` means recording is off, which is the default: a
/// long-lived process (daemon, MCP server) never turns it on, so nothing
/// piles up and no request can read another request's issues. The one-shot
/// `tldr` command line turns it on once, before the command runs, and reports
/// what was recorded when it prints the answer.
static WALK_ISSUE_SINK: std::sync::Mutex<Option<Vec<RecordedIssue>>> = std::sync::Mutex::new(None);

/// An issue and its dedup key: the canonical path, so the same folder met
/// through two spellings (`/var/..` and `/private/var/..`) is one issue.
type RecordedIssue = (Option<PathBuf>, WalkIssue);

fn lock_sink() -> std::sync::MutexGuard<'static, Option<Vec<RecordedIssue>>> {
    WALK_ISSUE_SINK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The folders a command has named itself (see [`mark_walk_issue_reported`]).
static REPORTED_WALK_ISSUES: std::sync::Mutex<Vec<Option<PathBuf>>> =
    std::sync::Mutex::new(Vec::new());

fn lock_reported() -> std::sync::MutexGuard<'static, Vec<Option<PathBuf>>> {
    REPORTED_WALK_ISSUES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Folders a command reported but has not yet printed (see
/// [`commit_reported_walk_issues`]).
static STAGED_WALK_ISSUES: std::sync::Mutex<Vec<Option<PathBuf>>> =
    std::sync::Mutex::new(Vec::new());

fn lock_staged() -> std::sync::MutexGuard<'static, Vec<Option<PathBuf>>> {
    STAGED_WALK_ISSUES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

thread_local! {
    /// The scope of the request running on this thread, if any (see [`WalkScope`]).
    static CURRENT_SCOPE: std::cell::RefCell<Option<WalkScope>> =
        const { std::cell::RefCell::new(None) };
}

/// The canonical-path dedup key of an issue (see [`RecordedIssue`]).
fn issue_key(issue: &WalkIssue) -> Option<PathBuf> {
    issue
        .path
        .as_ref()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
}

/// One request's own record of the folders its walks could not open
/// (TRDD-3RTDMPCX). Unlike the process-wide sink, which the one-shot command
/// line uses, a scope belongs to ONE request, so a long-lived process (the
/// daemon, the MCP server) can serve many requests without their lists mixing.
///
/// A scope records on the thread that [`WalkScope::enter`]ed it: the walk
/// helpers ([`record_walk_issue`], [`ok_or_record`], [`read_dir_or_record`],
/// [`ProjectWalker::iter`]) look for it in a thread-local. Why a thread-local
/// and not a parameter: ~100 walks sit under ~30 entry points, and none of
/// them takes a context. Rayon workers do not inherit it, so code that records
/// from a worker thread must capture [`WalkScope::current`] outside the closure
/// and `enter` it first inside; today no per-file closure walks (audit in
/// TRDD-3RTDMPCX), so a record on a worker goes nowhere instead of into
/// another request's scope.
#[derive(Clone, Default)]
pub struct WalkScope(std::sync::Arc<std::sync::Mutex<Vec<RecordedIssue>>>);

/// Keeps a [`WalkScope`] current on this thread until dropped; the previous
/// scope, if any, comes back then, so scopes nest. It is `!Send` on purpose:
/// holding it across an `.await` in a `Send` future does not compile (use a
/// future that enters the scope on each poll instead).
pub struct WalkScopeGuard {
    previous: Option<WalkScope>,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Drop for WalkScopeGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        // `try_with`: at thread exit the slot may already be gone.
        let _ = CURRENT_SCOPE.try_with(|current| *current.borrow_mut() = previous);
    }
}

impl WalkScope {
    /// A new, empty scope.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<RecordedIssue>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Make this scope the one that walk errors on this thread are recorded in.
    pub fn enter(&self) -> WalkScopeGuard {
        let previous = CURRENT_SCOPE
            .try_with(|current| current.borrow_mut().replace(self.clone()))
            .ok()
            .flatten();
        WalkScopeGuard {
            previous,
            _not_send: std::marker::PhantomData,
        }
    }

    /// The scope current on this thread, if any.
    pub fn current() -> Option<WalkScope> {
        CURRENT_SCOPE
            .try_with(|current| current.borrow().clone())
            .ok()
            .flatten()
    }

    /// Whether nothing was recorded in this scope.
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Take everything recorded, sorted by path, leaving the scope empty.
    pub fn take(&self) -> Vec<WalkIssue> {
        let recorded = std::mem::take(&mut *self.lock());
        let mut issues: Vec<WalkIssue> = recorded.into_iter().map(|(_, issue)| issue).collect();
        issues.sort_by(|a, b| a.path.cmp(&b.path));
        issues
    }

    /// Keep one issue: same cap and same dedup (canonical path) as the
    /// process-wide sink.
    fn record(&self, issue: WalkIssue) {
        let key = issue_key(&issue);
        let mut issues = self.lock();
        if issues.len() >= MAX_RECORDED_WALK_ISSUES {
            return;
        }
        if !issues.iter().any(|(k, _)| *k == key) {
            issues.push((key, issue));
        }
    }
}

/// Turn the sink on: from now on [`ProjectWalker::iter`] and
/// [`record_walk_issue`] keep the errors they would have dropped.
pub fn start_recording_walk_issues() {
    let mut sink = lock_sink();
    if sink.is_none() {
        *sink = Some(Vec::new());
        // A fresh run: no folder has been named by a command yet.
        lock_reported().clear();
        lock_staged().clear();
    }
}

/// Keep one walk error for the report. Does nothing while the sink is off;
/// an entry already recorded (same path) is kept once, since an aggregate
/// command walks the same tree several times.
pub fn record_walk_issue(issue: WalkIssue) {
    // TRDD-3RTDMPCX: a request scope current on this thread wins over the
    // process-wide sink, so a daemon or MCP request records into its own list.
    if let Some(scope) = WalkScope::current() {
        scope.record(issue);
        return;
    }
    let mut sink = lock_sink();
    if let Some(issues) = sink.as_mut() {
        if issues.len() >= MAX_RECORDED_WALK_ISSUES {
            return;
        }
        let key = issue_key(&issue);
        if lock_reported().contains(&key) {
            return;
        }
        if !issues.iter().any(|(k, _)| *k == key) {
            issues.push((key, issue));
        }
    }
}

/// A command that names an unreadable folder in its own report (it walks with
/// [`ProjectWalker::iter_results`]) calls this for each issue it reported. It
/// only STAGES the folder: nothing leaves the shared report until the command
/// has printed that report and calls [`commit_reported_walk_issues`].
pub fn mark_walk_issue_reported(issue: &WalkIssue) {
    let key = issue
        .path
        .as_ref()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()));
    lock_staged().push(key);
}

/// Called once the command has printed its report to stdout: every folder
/// staged by [`mark_walk_issue_reported`] now counts as named. A command that
/// failed, or wrote its report to a file (`-O`), never calls it, so the shared
/// report still shows those folders (on stderr / last in text).
pub fn commit_reported_walk_issues() {
    let staged: Vec<Option<PathBuf>> = std::mem::take(&mut *lock_staged());
    let mut sink = lock_sink();
    let Some(issues) = sink.as_mut() else {
        return;
    };
    for key in staged {
        issues.retain(|(k, _)| *k != key);
        lock_reported().push(key);
    }
}

/// Take everything recorded so far, sorted by path, and leave the sink empty
/// (still on). Empty when recording is off.
pub fn take_recorded_walk_issues() -> Vec<WalkIssue> {
    let mut sink = lock_sink();
    let recorded = sink.as_mut().map(std::mem::take).unwrap_or_default();
    let mut issues: Vec<WalkIssue> = recorded.into_iter().map(|(_, issue)| issue).collect();
    issues.sort_by(|a, b| a.path.cmp(&b.path));
    issues
}

/// For a raw `walkdir` loop: keep the entry, or record why it could not be read
/// and drop it. Use as `.filter_map(walker::ok_or_record)` in place of
/// `.filter_map(|e| e.ok())`, which loses the error in silence.
pub fn ok_or_record(res: Result<walkdir::DirEntry, walkdir::Error>) -> Option<walkdir::DirEntry> {
    match res {
        Ok(entry) => Some(entry),
        Err(err) => {
            // A symlink loop and a link to nothing are not read failures: a
            // walk that follows links meets them in healthy trees, and nothing
            // a command would read is hidden by them.
            let broken_link = err
                .io_error()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound);
            if err.loop_ancestor().is_some() || broken_link {
                return None;
            }
            let detail = err
                .io_error()
                .map_or_else(|| err.to_string(), |io| io.to_string());
            record_walk_issue(WalkIssue::new(err.path().map(Path::to_path_buf), detail));
            None
        }
    }
}

/// For a raw `read_dir` walk: the entries of `dir`, or `None` once the reason it
/// could not be opened is recorded. A folder that is gone is not recorded.
pub fn read_dir_or_record(dir: &Path) -> Option<std::fs::ReadDir> {
    match std::fs::read_dir(dir) {
        Ok(entries) => Some(entries),
        Err(err) => {
            if err.kind() != std::io::ErrorKind::NotFound {
                record_walk_issue(WalkIssue::new(Some(dir.to_path_buf()), err.to_string()));
            }
            None
        }
    }
}

/// The `warnings` entries for `issues`: one `Skipped <path>: could not be read
/// (<why>)` line per issue for the first [`MAX_SKIP_WARNINGS`] of them, then
/// one `and <N> more entries skipped` line. Same order as `issues`.
///
/// [`MAX_SKIP_WARNINGS`]: crate::quality::skipped_files::MAX_SKIP_WARNINGS
pub fn walk_issue_warnings(issues: &[WalkIssue]) -> Vec<String> {
    use crate::quality::skipped_files::MAX_SKIP_WARNINGS;
    let mut warnings: Vec<String> = issues
        .iter()
        .take(MAX_SKIP_WARNINGS)
        .map(WalkIssue::to_string)
        .collect();
    if issues.len() > MAX_SKIP_WARNINGS {
        warnings.push(format!(
            "and {} more entries skipped",
            issues.len() - MAX_SKIP_WARNINGS
        ));
    }
    warnings
}

/// Whether `haystack` (a report's own warnings or text) already names the
/// folder of `issue`, under either spelling of its path (`/var/..` and
/// `/private/var/..`). A command that reports an unreadable folder itself
/// (`vuln`, `secure`) must not have it counted a second time. Whole paths are
/// compared: `/x/ab` or `/x/a/b` do not name `/x/a`, so a sibling or a child
/// never hides a folder that was not reported.
pub fn already_named(issue: &WalkIssue, haystack: &str) -> bool {
    let Some(path) = issue.path.as_ref() else {
        return false;
    };
    let plain = path.display().to_string();
    if names_whole_path(haystack, &plain) {
        return true;
    }
    std::fs::canonicalize(path)
        .map(|p| names_whole_path(haystack, &p.display().to_string()))
        .unwrap_or(false)
}

/// `haystack` says why `path` was skipped: the whole path followed by `: ` (as in
/// `Skipped /x/a: could not be read`). A header or a row that only mentions the
/// path, or a sibling such as `/x/a b`, does not count.
fn names_whole_path(haystack: &str, path: &str) -> bool {
    haystack.match_indices(path).any(|(start, _)| {
        let glued = haystack[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '\\' | '_' | '-' | '.'));
        !glued && haystack[start + path.len()..].starts_with(": ")
    })
}

/// Add the walk issues the report does not name yet to a JSON report:
/// `files_skipped` grows by their number (it is created when the report has
/// none) and `warnings` gets their lines appended. Returns `false`, touching
/// nothing, when the report is not an object or its `warnings` is not a list.
/// Shared by the command line, the daemon and the MCP server (TRDD-3RTDMPCX).
pub fn merge_walk_issues(value: &mut serde_json::Value, issues: &[WalkIssue]) -> bool {
    let Some(object) = value.as_object_mut() else {
        return false;
    };
    if object.get("warnings").is_some_and(|w| !w.is_array()) {
        return false;
    }
    let named = object
        .get("warnings")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let new_issues: Vec<WalkIssue> = issues
        .iter()
        .filter(|issue| !already_named(issue, &named))
        .cloned()
        .collect();
    if new_issues.is_empty() {
        return true;
    }
    let skipped = object
        .get("files_skipped")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
        + new_issues.len() as u64;
    object.insert("files_skipped".to_string(), serde_json::json!(skipped));
    if let Some(list) = object
        .entry("warnings")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
    {
        list.extend(
            walk_issue_warnings(&new_issues)
                .into_iter()
                .map(|w| serde_json::json!(w)),
        );
    }
    true
}

/// The text-mode block for the walk issues, same shape as the skipped-files
/// block of the search report.
pub fn walk_issue_text(issues: &[WalkIssue]) -> String {
    let mut block = format!("\nFiles skipped: {} (results exclude them)\n", issues.len());
    for warning in walk_issue_warnings(issues) {
        block.push_str(&format!("  {warning}\n"));
    }
    block
}

/// Builder for project walks.
///
/// Produces an iterator of [`ignore::DirEntry`]s after applying:
/// - `.gitignore` / global gitignore / `.git/info/exclude` (default on)
/// - hidden-file filtering (always on)
/// - the [`DEFAULT_EXCLUDE_DIRS`] list (default on, disable via
///   [`ProjectWalker::no_default_ignore`])
/// - `follow_links(false)` (always — critical for pnpm symlink forests)
/// - optional max depth
/// - optional extension allow-list
/// - optional language hint that relaxes the JS/TS-friendly subset
///   (`JS_TS_PRESERVED_DIRS`) when set to `Language::JavaScript` or
///   `Language::TypeScript`
pub struct ProjectWalker {
    root: PathBuf,
    respect_gitignore: bool,
    default_ignore: bool,
    max_depth: Option<usize>,
    extensions: Option<Vec<&'static str>>,
    lang_hint: Option<crate::types::Language>,
}

impl ProjectWalker {
    /// Create a walker rooted at `root` with all default filters on.
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            respect_gitignore: true,
            default_ignore: true,
            max_depth: None,
            extensions: None,
            lang_hint: None,
        }
    }

    /// Tell the walker which language it is being run for. When set to
    /// `Language::JavaScript` or `Language::TypeScript`, the walker stops
    /// auto-excluding `JS_TS_PRESERVED_DIRS` (`build`, `dist`, `out`,
    /// `bin`, `obj`) — JS/TS projects routinely keep authored source under
    /// these names. For all other languages the hint is a no-op (the
    /// default exclusion list applies).
    ///
    /// residual-bugs-v1 (P15.AGG14-7-cascade): without this hook, callers
    /// that already know the language (e.g. `tldr dead --lang typescript`)
    /// could not opt into the same per-language gate the call-graph
    /// scanner already implements, leading to 0-result outputs on repos
    /// like ts-dom-gen whose entire source surface lives at
    /// `src/build/emitter.ts`.
    pub fn lang_hint(mut self, lang: crate::types::Language) -> Self {
        self.lang_hint = Some(lang);
        self
    }

    /// Disable the [`DEFAULT_EXCLUDE_DIRS`] list.
    ///
    /// Use when a command explicitly needs to scan vendored code
    /// (e.g. `node_modules`, `target`). `.gitignore` is still honored
    /// unless `ProjectWalker::respect_gitignore(false)` is also set.
    pub fn no_default_ignore(mut self) -> Self {
        self.default_ignore = false;
        self
    }

    /// Control whether `.gitignore` rules are honored. Default: `true`.
    pub fn respect_gitignore(mut self, yes: bool) -> Self {
        self.respect_gitignore = yes;
        self
    }

    /// Limit recursion depth.
    pub fn max_depth(mut self, n: usize) -> Self {
        self.max_depth = Some(n);
        self
    }

    /// Only yield files with these extensions (e.g. `&["rs", "ts", "tsx"]`).
    ///
    /// Extensions should NOT include the leading dot. Matching is
    /// case-sensitive. Callers that want language-aware filtering should
    /// prefer `Language::from_path` after the walk.
    pub fn extensions(mut self, exts: &[&'static str]) -> Self {
        self.extensions = Some(exts.to_vec());
        self
    }

    /// Iterate yielded entries.
    ///
    /// Errors during traversal (permission denied, broken symlinks, etc.)
    /// are not yielded: the caller gets only successful `DirEntry`s. They go
    /// to the sink ([`start_recording_walk_issues`]) when it is on, which is
    /// how the `tldr` command line reports an unreadable folder for every
    /// command. A caller that must name them itself uses
    /// [`ProjectWalker::iter_results`] instead.
    pub fn iter(self) -> impl Iterator<Item = DirEntry> {
        self.iter_results().filter_map(|item| match item {
            Ok(entry) => Some(entry),
            Err(issue) => {
                // Dropped here, but handed to the sink so a command line run
                // can still say the answer is incomplete (TRDD-JC5WUKRQ).
                record_walk_issue(issue);
                None
            }
        })
    }

    /// Like [`ProjectWalker::iter`], but a traversal error (an unreadable
    /// folder, a failed read) is yielded as `Err(WalkIssue)` in place of being
    /// dropped, so the caller can count it and warn (TRDD-9LWUVMOU). The
    /// `Ok` items are exactly what `iter` yields.
    pub fn iter_results(self) -> impl Iterator<Item = Result<DirEntry, WalkIssue>> {
        let default_ignore = self.default_ignore;
        let extensions = self.extensions.clone();
        // residual-bugs-v1 (P15.AGG14-7-cascade): when the caller passes
        // a JS/TS language hint, the JS/TS-preserved subset of the
        // default exclude list is treated as opt-in (deferred to
        // `.gitignore`). Captured into a single bool so the closure
        // below stays cheap.
        //
        // cross-cutting-and-clear-fix-bugs-v1 (P18.X4): when no lang_hint
        // was supplied AND the root dir is dominated by JS/TS extensions
        // (counted permissively, ignoring the default skip list so the
        // count reflects actual content), opt into the same preservation
        // automatically. This fixes commands that don't explicitly set
        // `lang_hint` (patterns, deps, search, etc.) on JS/TS layouts
        // like `src/build/emitter.ts` where the only source is under a
        // name that's normally a build sink.
        let auto_js_ts = self.lang_hint.is_none() && root_is_js_ts_dominated(&self.root);
        let preserve_js_ts_dirs = auto_js_ts
            || matches!(
                self.lang_hint,
                Some(crate::types::Language::JavaScript) | Some(crate::types::Language::TypeScript)
            );

        let mut builder = WalkBuilder::new(&self.root);
        builder
            .hidden(true) // skip .hidden files/dirs
            .git_ignore(self.respect_gitignore)
            .git_global(self.respect_gitignore)
            .git_exclude(self.respect_gitignore)
            .parents(self.respect_gitignore)
            .follow_links(false) // CRITICAL: avoid pnpm symlink loops
            // issue #74 (determinism sweep, metrics/file_utils.rs:232 region):
            // the `ignore` crate yields directory entries in OS readdir order,
            // which is filesystem-dependent (creation order on APFS, hash order
            // on ext4 htree). Without an explicit sort, every command that
            // consumes `ProjectWalker` (dead, smells, patterns, deps,
            // references, hubs, clones, health, contracts, ...) inherits that
            // order — and any order-sensitive consumer downstream (truncation
            // caps, first-wins insertions, output row order) becomes
            // run-to-run and platform dependent. Sorting makes the traversal
            // a deterministic depth-first walk over per-directory
            // lexically-sorted entries. Cost is O(n log n) over the yielded
            // entries — negligible next to the I/O.
            // ignore 0.4.x API: `sort_by_file_path` takes a comparator over
            // full entry paths (sibling entries within a directory), not a
            // bool. Lexicographic path order = deterministic DFS.
            .sort_by_file_path(|a, b| a.cmp(b));

        if let Some(depth) = self.max_depth {
            builder.max_depth(Some(depth));
        }

        if default_ignore {
            builder.filter_entry(move |entry| {
                // Only filter directory entries by the exclude list; files
                // named "node_modules" are fine to yield (edge case).
                let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
                if !is_dir {
                    return true;
                }
                let name_excluded = match entry.file_name().to_str() {
                    Some(name) => {
                        if preserve_js_ts_dirs && JS_TS_PRESERVED_DIRS.contains(&name) {
                            // JS/TS hint active and the directory name is
                            // one of the names JS/TS callers commonly use
                            // for authored source — defer to .gitignore.
                            false
                        } else {
                            DEFAULT_EXCLUDE_DIRS.contains(&name)
                        }
                    }
                    None => false,
                };
                if name_excluded {
                    return false;
                }
                // api-check-and-patterns-accuracy-v1 (P11.BUG-AGG-7):
                // sentinel-file detection for generator output whose
                // directory name is ambiguous (e.g. `docs/` containing
                // doxygen output). When a directory contains any of the
                // sentinel files at its top level, treat it as generated
                // and skip descent. This is a cheap top-level dir read,
                // performed only on directories not already excluded by
                // name above.
                if dir_has_generated_sentinel(entry.path()) {
                    return false;
                }
                true
            });
        }

        builder.build().filter_map(move |res| {
            let entry = match res {
                Ok(entry) => entry,
                Err(err) => return Some(Err(WalkIssue::from_ignore(&err))),
            };
            if let Some(ref allowed) = extensions {
                // Only apply extension filter to files; directories must
                // still pass through so we can descend into them.
                let is_file = entry.file_type().map(|ft| ft.is_file()).unwrap_or(false);
                if is_file {
                    let ext = entry.path().extension().and_then(|s| s.to_str());
                    match ext {
                        Some(e) if allowed.contains(&e) => Some(Ok(entry)),
                        _ => None,
                    }
                } else {
                    Some(Ok(entry))
                }
            } else {
                Some(Ok(entry))
            }
        })
    }
}

/// Whether a directory contains any [`GENERATED_DIR_SENTINELS`] at its
/// top level. Used by [`ProjectWalker::iter`]'s `filter_entry` to skip
/// generator output dirs whose name is ambiguous.
///
/// The check reads only the top-level entries of `dir`; nested matches
/// are not considered (a project that authors a `doxygen.css` deep inside
/// its source tree is legitimate). Errors during read (permission denied,
/// non-directory) are treated as "no sentinel found" — the walker then
/// falls through to the normal name-based exclusion logic.
fn dir_has_generated_sentinel(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str() {
            if GENERATED_DIR_SENTINELS.contains(&name) {
                return true;
            }
        }
    }
    false
}

/// cross-cutting-and-clear-fix-bugs-v1 (P18.X4): permissive JS/TS
/// dominance check. Walks `dir` ignoring the default skip list (so the
/// count reflects what's REALLY there, not what's left after stripping
/// `build/`, `dist/`, etc.) and reports whether `.ts`/`.tsx`/`.js`/`.jsx`/
/// `.mjs`/`.cjs` files outnumber any other recognised language. Used to
/// opt ProjectWalker into JS/TS-preservation when the caller did not set
/// an explicit `lang_hint`.
///
/// To keep the cost bounded, the walk caps at 256 inspected files —
/// enough to disambiguate even small libraries without scanning a giant
/// monorepo every time.
fn root_is_js_ts_dominated(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let mut js_ts_count = 0usize;
    let mut other_count = 0usize;
    let mut inspected = 0usize;
    const CAP: usize = 256;
    let mut walker = WalkBuilder::new(dir);
    walker
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .parents(true)
        .follow_links(false)
        // issue #74 ripple: with >256 eligible files the CAP below makes the
        // js_ts/other counts depend on WHICH files the walk visits first, so
        // an OS-readdir-ordered walk could flip the auto JS/TS detection
        // (and with it the build/dist skip behavior) between platforms or
        // directory mutations. Sorting pins the inspected window to the
        // lexicographically-first files. See ProjectWalker::iter for the
        // full rationale.
        .sort_by_file_path(|a, b| a.cmp(b));
    for entry in walker.build().flatten() {
        if inspected >= CAP {
            break;
        }
        if !entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
            continue;
        }
        let p = entry.path();
        let Some(ext) = p.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        match ext {
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => {
                js_ts_count += 1;
                inspected += 1;
            }
            "py" | "rs" | "go" | "java" | "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "kt"
            | "swift" | "rb" | "php" | "scala" | "lua" | "luau" | "ex" | "exs" | "ml" | "mli"
            | "cs" => {
                other_count += 1;
                inspected += 1;
            }
            _ => {}
        }
    }
    js_ts_count > other_count && js_ts_count > 0
}

/// Convenience free function: walk project with all defaults on.
///
/// Equivalent to `ProjectWalker::new(root).iter()`. Use [`ProjectWalker`]
/// directly for finer control (extension filters, max depth, opt-outs).
pub fn walk_project(root: impl AsRef<Path>) -> impl Iterator<Item = DirEntry> {
    ProjectWalker::new(root).iter()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }

    fn collect_rel_files(root: &Path, walker: impl Iterator<Item = DirEntry>) -> Vec<String> {
        let mut out: Vec<String> = walker
            .filter(|e| e.file_type().map(|ft| ft.is_file()).unwrap_or(false))
            .map(|e| {
                e.path()
                    .strip_prefix(root)
                    .unwrap_or(e.path())
                    .to_string_lossy()
                    .replace('\\', "/")
                    .to_string()
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn test_skips_node_modules_by_default() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_file(&root.join("foo.rs"), "fn main() {}");
        write_file(&root.join("node_modules/bad.py"), "import os");

        let files = collect_rel_files(root, walk_project(root));
        assert_eq!(files, vec!["foo.rs".to_string()]);
    }

    #[test]
    fn test_skips_target_dist_build_cache() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_file(&root.join("src/lib.rs"), "fn main() {}");
        write_file(&root.join("target/debug/x.rs"), "fn x() {}");
        write_file(&root.join("dist/bundle.js"), "// bundled");
        write_file(&root.join("build/out.o"), "binary");
        write_file(&root.join("__pycache__/cached.pyc"), "binary");
        write_file(&root.join(".next/cache.js"), "// cached");
        write_file(&root.join("vendor/dep.go"), "package v");

        let files = collect_rel_files(root, walk_project(root));
        assert_eq!(files, vec!["src/lib.rs".to_string()]);
    }

    #[test]
    fn test_respects_gitignore() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        // Gotcha: ignore crate only activates gitignore under a git repo or
        // if we register a custom ignore. Create a .git dir so it's treated
        // as a repo root.
        fs::create_dir_all(root.join(".git")).unwrap();
        write_file(&root.join(".gitignore"), "secret/\n");
        write_file(&root.join("foo.rs"), "fn main() {}");
        write_file(&root.join("secret/x.rs"), "fn x() {}");

        let files = collect_rel_files(root, walk_project(root));
        assert_eq!(files, vec!["foo.rs".to_string()]);
    }

    #[test]
    fn test_hidden_dirs_skipped() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_file(&root.join("visible.rs"), "fn main() {}");
        write_file(&root.join(".hidden/secret.rs"), "fn secret() {}");

        let files = collect_rel_files(root, walk_project(root));
        assert_eq!(files, vec!["visible.rs".to_string()]);
    }

    #[test]
    fn test_does_not_follow_symlinks_into_loop() {
        // Build root/a.rs plus root/loop -> root to exercise the symlink
        // guard. On systems where symlinks aren't supported the call errors
        // out; just skip those.
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_file(&root.join("a.rs"), "fn a() {}");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            // Point a child dir back to root -> would loop if followed.
            let loop_path = root.join("loop");
            symlink(root, &loop_path).unwrap();
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::symlink_dir;
            let loop_path = root.join("loop");
            // May fail without dev-mode; swallow the error so the rest of
            // the test still exercises normal traversal.
            let _ = symlink_dir(root, &loop_path);
        }

        // Traversal must terminate. Collect with a reasonable cap to
        // prevent a runaway test from hanging CI for infinity.
        let files: Vec<_> = walk_project(root).take(10_000).collect();
        // Must find a.rs exactly once; symlink target must not be
        // descended into.
        let count_a = files.iter().filter(|e| e.file_name() == "a.rs").count();
        assert_eq!(count_a, 1, "expected exactly one a.rs, got {}", count_a);
    }

    #[test]
    fn test_no_default_ignore_walks_node_modules() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_file(&root.join("foo.rs"), "fn main() {}");
        write_file(&root.join("node_modules/bad.py"), "import os");

        let files = collect_rel_files(root, ProjectWalker::new(root).no_default_ignore().iter());
        assert!(
            files.contains(&"foo.rs".to_string()),
            "missing foo.rs: {files:?}"
        );
        assert!(
            files.contains(&"node_modules/bad.py".to_string()),
            "expected node_modules/bad.py to be walked with no_default_ignore: {files:?}"
        );
    }

    #[test]
    fn test_extensions_filter() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_file(&root.join("a.rs"), "fn a() {}");
        write_file(&root.join("b.py"), "def b(): pass");
        write_file(&root.join("c.ts"), "function c() {}");

        let files = collect_rel_files(root, ProjectWalker::new(root).extensions(&["rs"]).iter());
        assert_eq!(files, vec!["a.rs".to_string()]);
    }

    #[test]
    fn test_max_depth_limits_recursion() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_file(&root.join("top.rs"), "fn top() {}");
        write_file(&root.join("a/b/deep.rs"), "fn deep() {}");

        // max_depth(1) should include entries exactly one level deep, i.e.
        // files immediately under root (top.rs and the `a` directory) but
        // not a/b/deep.rs.
        let files = collect_rel_files(root, ProjectWalker::new(root).max_depth(1).iter());
        assert!(files.contains(&"top.rs".to_string()), "{files:?}");
        assert!(
            !files.contains(&"a/b/deep.rs".to_string()),
            "max_depth=1 should have excluded deep file: {files:?}"
        );
    }

    /// A subfolder the walk cannot open used to vanish: `iter` drops the error.
    /// `iter_results` hands it back (TRDD-9LWUVMOU), and `iter` is unchanged.
    #[cfg(unix)]
    #[test]
    fn test_iter_results_reports_an_unreadable_directory() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        write_file(&root.join("good.rs"), "fn good() {}");
        write_file(&root.join("locked/hidden.rs"), "fn hidden() {}");
        let locked = root.join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&locked).is_ok();

        let mut files = Vec::new();
        let mut issues = Vec::new();
        for item in ProjectWalker::new(root).iter_results() {
            match item {
                Ok(e) if e.file_type().is_some_and(|ft| ft.is_file()) => files.push(e),
                Ok(_) => {}
                Err(issue) => issues.push(issue),
            }
        }
        let plain = collect_rel_files(root, ProjectWalker::new(root).iter());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if readable {
            return; // running as root: nothing is unreadable
        }

        assert_eq!(files.len(), 1, "{files:?}");
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(issues[0].to_string().contains("locked"), "{}", issues[0]);
        assert_eq!(issues[0].path.as_deref(), Some(locked.as_path()));
        assert_eq!(plain, vec!["good.rs".to_string()]);
    }

    /// TRDD-JC5WUKRQ: a folder a command named itself leaves the shared report
    /// (now and when a later walk meets it again); another folder stays.
    #[test]
    fn test_mark_walk_issue_reported_forgets_only_that_folder() {
        start_recording_walk_issues();
        let named = PathBuf::from("/nonexistent-walker-test/named");
        let other = PathBuf::from("/nonexistent-walker-test/other");
        record_walk_issue(WalkIssue::new(Some(named.clone()), "denied"));
        record_walk_issue(WalkIssue::new(Some(other.clone()), "denied"));
        mark_walk_issue_reported(&WalkIssue::new(Some(named.clone()), "denied"));
        // Staged only: nothing is forgotten before the command printed its report.
        assert_eq!(
            take_recorded_walk_issues()
                .into_iter()
                .filter(|i| i
                    .path
                    .as_ref()
                    .is_some_and(|p| p.starts_with("/nonexistent-walker-test")))
                .count(),
            2
        );
        record_walk_issue(WalkIssue::new(Some(named.clone()), "denied"));
        record_walk_issue(WalkIssue::new(Some(other.clone()), "denied"));
        commit_reported_walk_issues();
        // Met again by a later walk: still not recorded.
        record_walk_issue(WalkIssue::new(Some(named.clone()), "denied"));
        let kept: Vec<Option<PathBuf>> = take_recorded_walk_issues()
            .into_iter()
            .map(|i| i.path)
            .filter(|p| {
                p.as_ref()
                    .is_some_and(|p| p.starts_with("/nonexistent-walker-test"))
            })
            .collect();
        assert_eq!(kept, vec![Some(other)]);
    }
}
