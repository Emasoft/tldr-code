//! Smart Search command - Enriched BM25 search with structure + call graph context.
//!
//! Returns enriched "search result cards" containing function-level context
//! (signature, callers, callees) for each BM25 match, minimizing round-trips
//! for LLM agents exploring a codebase.

use std::path::PathBuf;

use anyhow::Result;
use clap::Args;

use tldr_core::search::text::AnsiMode;
use tldr_core::{
    enriched_search_ansi, EnrichedSearchOptions, EnrichedSearchReport, Language, SearchMode,
};

use crate::commands::daemon_router::{params_for_enriched_search, try_daemon_route};
use crate::output::{format_enriched_search_text, OutputFormat, OutputWriter};

/// Enriched search: BM25 search with function-level context cards.
///
/// By default this command performs token-based ranking using BM25 with
/// structure and call-graph signals. Common high-frequency tokens
/// (stopwords like `fn`, `def`, `function`, `class`) are filtered out
/// of the BM25 query because they would otherwise dominate scoring
/// without adding signal.
///
/// ux-and-explain-completeness-v1 (P12.AGG12-13): when EVERY query
/// token is filtered (e.g. `fn new`, `function`, `def `), the command
/// transparently falls back to literal substring search so the query
/// still returns useful results. The report's `search_mode` field is
/// then `literal-fallback+structure` (or `+callgraph`).
///
/// Pass `--regex` to interpret the query as a regex pattern, or
/// `--hybrid <PATTERN>` to combine BM25 ranking with a regex filter.
#[derive(Debug, Args)]
pub struct SmartSearchArgs {
    /// Search query (natural language or code terms; BM25 by default,
    /// regex when `--regex` is set)
    ///
    /// Issue #13: flag-like queries (`tldr search '--port' <dir>`) used to be
    /// rejected by clap with a misleading "tip: a similar argument exists:
    /// '--format'". `allow_hyphen_values` lets the first positional swallow
    /// hyphen-prefixed tokens, so they are treated as the query. The explicit
    /// escape form (`tldr search -f json -- '--port' <dir>`) keeps working,
    /// and registered flags (`-f`, `-k`, `-l`, `--regex`, ...) are still
    /// parsed as flags, not values.
    #[arg(allow_hyphen_values = true)]
    pub query: String,

    /// Directory to search in (default: current directory); a single file also works
    #[arg(default_value = ".")]
    pub path: PathBuf,

    /// Programming language. Restricts the search to files of this language.
    /// Without it, a directory search (BM25, `--regex` and `--hybrid`) takes every
    /// non-binary file, selected by content (hidden files and folders are skipped).
    /// Callers and callees still cover one language: this one, else the one
    /// detected for the directory. One language per run (not repeatable).
    /// A single file named as the path is searched in every mode whatever its
    /// extension (a binary one is reported as skipped, with its reason); without
    /// `--lang` its language comes from its extension, else from its content (the
    /// shebang of an extensionless script), else it is plain text.
    #[arg(long, short = 'l')]
    pub lang: Option<Language>,

    /// Maximum number of result cards to return; `0` means no limit. When the answer
    /// is cut the report says so: JSON carries `total_matches` and `truncated`, text
    /// mode prints `showing N of M results`. In regex/hybrid mode this also sets how
    /// many matches the search collects, max(10 x this, 200), in path order; past
    /// that the later files are not searched and a `warnings` line says so. BM25
    /// stops at max(5 x this, 50) match windows the same way, and the total is then
    /// "at least" (`total_matches_is_lower_bound`). `-k 0` lifts both caps.
    #[arg(long, short = 'k', default_value = "10")]
    pub top_k: usize,

    /// Skip call graph enrichment (much faster, no callers/callees)
    #[arg(long)]
    pub no_callgraph: bool,

    /// Use regex pattern matching instead of BM25 ranking.
    /// The query is interpreted as a regex pattern. Without `--lang`, a directory
    /// search takes every non-binary file whatever its extension, and the report
    /// lists the recognised languages in `languages_searched`; with
    /// `--lang`, only that language's files.
    #[arg(long, conflicts_with = "hybrid")]
    pub regex: bool,

    /// Hybrid mode: combine BM25 relevance with regex filtering.
    /// The positional query is used for BM25 ranking, this pattern for regex filtering.
    #[arg(long, conflicts_with = "regex")]
    pub hybrid: Option<String>,

    /// How a `--regex` search reads terminal-scrollback files (ansi-search-v1, TRDD-AFBD76TV).
    /// `visible` (default): match the visible text, so an escape code between two letters does not
    /// hide a word. `codes`: match each decoded control sequence (`CSI 31m`, `OSC 8;;<url>`),
    /// reported at the line where it starts. `raw`: match the file's raw lines. `codes` and `raw`
    /// need `--regex`. Output escapes every control character (`\u{1b}`), so no raw control byte
    /// reaches the terminal.
    /// A scrollback file over 8 MiB is skipped in `codes` mode, with a `Skipped` warning.
    #[arg(long, value_name = "MODE", default_value = "visible")]
    pub ansi: AnsiMode,
}

impl SmartSearchArgs {
    /// Run the search command
    pub fn run(&self, format: OutputFormat, quiet: bool) -> Result<()> {
        let writer = OutputWriter::new(format, quiet);

        // ansi-search-v1 (TRDD-AFBD76TV): `codes` and `raw` describe the file's control sequences or
        // raw lines, which only a regex scan asks for. Refused before any search or daemon route.
        if self.ansi != AnsiMode::Visible && !self.regex {
            anyhow::bail!("--ansi codes and --ansi raw require --regex");
        }

        // Validate path exists BEFORE language detection / progress banner
        // (lang-detect-default-v1)
        if !self.path.exists() {
            anyhow::bail!("Path not found: {}", self.path.display());
        }

        // Determine language (auto-detect from directory, default to Python).
        //
        // Single FILE input: `from_path` first. The search root may be a
        // single file (see tldr-core `search::enriched::resolve_indexed_path`:
        // "when the search root IS a file, e.g. `tldr search 'dres'
        // public/app.js`"), and `from_directory` deliberately filters the 7
        // formats languages via `is_project_language_signal`, so a lone
        // `data.json` would otherwise fall through to Python and the BM25
        // index (which filters by `language.extensions()`) would silently
        // skip the file. For an unrecognized single file, use its content
        // (shebang), else Language::Text
        // (never the parent directory: issues 25, 27, 33); a directory root
        // uses its dominant language, then the historical Python default.
        let language = self.lang.unwrap_or_else(|| {
            if self.path.is_file() {
                // why (issues 25, 27, 33): an unmapped FILE must not fall back to
                // `from_directory(parent)`: that walks the whole parent dir (for
                // `~/.zshrc` that is `$HOME`, the issue-33 stall). A file named as
                // the search root bypasses the extension filter in tldr-core, so
                // Text is enough for one whose content names no language.
                //
                // why (TRDD-J67Z5SR9): an extensionless script (`#!/usr/bin/env
                // python3`) is classified by its content (shebang) through the one
                // single-file resolver, so it gets function cards, not one module
                // card. Binary content, an unsupported shebang and a container the
                // resolver leaves open (`Err` or `Ok(None)`) stay Text; a binary file
                // is then reported as skipped by the search itself. One bounded
                // read (64 KiB) of this file, never of its folder.
                tldr_core::resolve_target_language(&self.path)
                    .ok()
                    .flatten()
                    .unwrap_or(Language::Text)
            } else {
                Language::from_directory(&self.path).unwrap_or(Language::Python)
            }
        });

        // search-all-text-v1: without `--lang`, a search of a directory selects its
        // files by content, every textual file whatever its extension (ranked,
        // `--hybrid` and `--regex` alike). A named file root keeps its current
        // handling (it bypasses the language filter in tldr-core). With `--lang`
        // the modes match the extensions of one language as before, and decode non-UTF-8 text.
        let all_langs = self.lang.is_none() && self.path.is_dir();

        writer.progress(&format!(
            "Smart searching for '{}' in {} ({})...",
            self.query,
            self.path.display(),
            if all_langs {
                "all languages"
            } else {
                language.as_str()
            }
        ));

        let search_mode = match (all_langs, self.regex, self.hybrid.as_ref()) {
            (true, true, _) => SearchMode::RegexAllLangs(self.query.clone()),
            (false, true, _) => SearchMode::Regex(self.query.clone()),
            (true, false, Some(pattern)) => SearchMode::HybridAllText {
                query: self.query.clone(),
                pattern: pattern.clone(),
            },
            (false, false, Some(pattern)) => SearchMode::Hybrid {
                query: self.query.clone(),
                pattern: pattern.clone(),
            },
            (true, false, None) => SearchMode::Bm25AllText,
            (false, false, None) => SearchMode::Bm25,
        };

        let options = EnrichedSearchOptions {
            top_k: self.top_k,
            include_callgraph: !self.no_callgraph,
            search_mode,
        };

        // Issue #65: route through the daemon FIRST (same pattern as
        // imports/context). The daemon computes the SAME core
        // `enriched_search` this binary would run (one code path — no drift)
        // and memoizes the report keyed by every query-affecting parameter
        // with project-root input hashes, so the expensive per-invocation
        // BM25/call-graph work is paid once per project state instead of
        // once per query. Any failure — daemon not running, IPC error,
        // unparseable/deserializing response — yields `None` and the router
        // appends the issue-#67 `fallback` line; we then compute directly,
        // exactly as before this route existed (a project with no daemon
        // ever sees zero behavior change beyond the failed route attempt).
        //
        // Socket discovery follows the established convention: the search
        // root when it is a directory (the common case — the served project
        // root), the file's parent when the user searched a single file.
        // A subdirectory root simply finds no daemon and falls back, which
        // is the same conservative behavior every other routed command has.
        let canonical_root = self
            .path
            .canonicalize()
            .unwrap_or_else(|_| self.path.clone());
        let project_for_daemon = if canonical_root.is_file() {
            canonical_root
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .to_path_buf()
        } else {
            canonical_root.clone()
        };
        // search-top-k-notice-v1 (issue #19): an older daemon reads `top_k: 0` as
        // "return nothing", so `-k 0` (no limit) skips the daemon and computes
        // here, where the core maps 0 to no limit.
        // ansi-search-v1 (TRDD-AFBD76TV): a non-visible `--ansi` mode is computed here, never routed:
        // the daemon runs the default visible-text search only.
        let routed = if self.top_k == 0 || self.ansi != AnsiMode::Visible {
            None
        } else {
            try_daemon_route::<EnrichedSearchReport>(
                &project_for_daemon,
                "enriched_search",
                params_for_enriched_search(
                    &canonical_root,
                    &self.query,
                    Some(language.as_str()),
                    self.top_k,
                    !self.no_callgraph,
                    &options.search_mode,
                ),
            )
        };
        if let Some(report) = routed {
            return write_enriched_report(&writer, &report);
        }
        // Fallback to direct compute (client-local, as before issue #65).
        let report = enriched_search_ansi(&self.query, &self.path, language, options, self.ansi)?;

        // Output based on format
        write_enriched_report(&writer, &report)?;
        note_large_unlimited_result(&report, self.top_k, quiet);

        Ok(())
    }
}

/// Emit an enriched-search report through the CLI writer.
///
/// Shared by the daemon route and the direct-compute fallback so both paths
/// produce byte-identical output (same formatter for text, same serde
/// serialization for JSON).
fn write_enriched_report(
    writer: &OutputWriter,
    report: &EnrichedSearchReport,
) -> anyhow::Result<()> {
    if writer.is_text() {
        let text = format_enriched_search_text(report);
        writer.write_text(&text)?;
    } else {
        writer.write(report)?;
    }
    Ok(())
}

/// Result count above which `-k 0` prints a one-line stderr note.
const UNLIMITED_RESULTS_NOTE_THRESHOLD: usize = 1000;

/// search-top-k-notice-v1 (issue #19): `-k 0` removes every limit, so a broad
/// query can print thousands of cards. Past 1000 results, say so once on stderr.
/// Silent under `--quiet` and `TLDR_QUIET` (which `main` also sets for json,
/// compact and sarif output), so machine-readable runs and pipes stay clean.
fn note_large_unlimited_result(report: &EnrichedSearchReport, top_k: usize, quiet: bool) {
    if top_k != 0
        || quiet
        || std::env::var_os("TLDR_QUIET").is_some()
        || report.results.len() <= UNLIMITED_RESULTS_NOTE_THRESHOLD
    {
        return;
    }
    eprintln!(
        "note: -k 0 returned {} results; use -k N to limit the output",
        report.results.len()
    );
}
