//! Regex-based text search
//!
//! Implements the `search` command functionality (spec Section 2.6.1).
//!
//! # Features
//! - Regex pattern matching across files
//! - Context lines around matches
//! - File type filtering by extension
//! - Respects ignore patterns
//! - Skips default directories (node_modules, __pycache__, etc.)

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::error::TldrError;
use crate::fs::tree::DEFAULT_SKIP_DIRS;
use crate::types::IgnoreSpec;
use crate::TldrResult;

/// A single search match result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMatch {
    /// File path (relative to search root)
    pub file: PathBuf,
    /// Line number (1-indexed)
    pub line: u32,
    /// The matching line content
    pub content: String,
    /// Context lines before and after (if requested)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<Vec<String>>,
}

/// How a regex search reads each file (ansi-search-v1, TRDD-AFBD76TV). The `--ansi` flag of
/// `tldr search` names one of these; there is no second boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsiMode {
    /// Terminal-scrollback files are matched on their visible text (the default).
    Visible,
    /// Terminal-scrollback files are matched on each decoded control sequence (`CSI 31m`,
    /// `OSC 8;;<url>`), reported at the line where the control starts. Other files give no match.
    Codes,
    /// Every file is matched on its raw lines, with no ANSI parsing.
    Raw,
}

impl std::str::FromStr for AnsiMode {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "visible" => Ok(Self::Visible),
            "codes" => Ok(Self::Codes),
            "raw" => Ok(Self::Raw),
            other => Err(format!(
                "unknown ANSI mode '{other}' (use visible, codes or raw)"
            )),
        }
    }
}

/// Most skip warnings a search report lists. When more entries were skipped the
/// list ends with one `... and N more skipped files` summary line (the report's
/// `files_skipped` still carries the true total), so a tree full of binaries
/// cannot bury the matches in warning noise.
pub(crate) const MAX_SKIP_WARNINGS: usize = 50;

/// Skipped-entry bookkeeping of one search walk (issue 28).
#[derive(Debug, Default, Clone)]
pub(crate) struct SearchSkips {
    /// One `Skipped <path>: <reason>` line per skipped entry, uncapped, in walk order.
    pub warnings: Vec<String>,
    /// How many of those entries are FILES that pass the walk's own filters and so
    /// are also counted by the enriched `total_files_searched` walk (read errors,
    /// invalid UTF-8, permission denied). Walk errors never reach that count and a
    /// named binary root is already excluded from it, so neither is included here.
    pub counted_files: usize,
    /// Files the walk actually opened and searched (a file that could not be read
    /// is included). With `truncated`, this is how far the walk got.
    pub files_searched: usize,
    /// search-all-langs-v1 (issue #18): the match cap (`max_results`) or the file
    /// cap (`max_files`) was reached, so the walk stopped (or may have stopped
    /// inside a file) and entries after that point were NOT searched. The
    /// enriched report must not count those files or name their languages.
    pub truncated: bool,
    /// Languages of the files actually searched AND read, for the enriched
    /// `languages_searched`. A file that could not be read is not in it.
    pub languages: std::collections::BTreeSet<&'static str>,
}

/// Cap a full skip-warning list at `MAX_SKIP_WARNINGS`.
///
/// Returns `(listed_warnings, true_total)`. Over the cap, the first
/// `MAX_SKIP_WARNINGS - 1` entries are kept and one `... and N more skipped
/// files` line closes the list, so the skip lines never exceed the cap. Raw-match notes
/// follow them and are not capped.
pub(crate) fn cap_skip_warnings(warnings: Vec<String>) -> (Vec<String>, usize) {
    // visible-warning-v1: a raw-match note is not a skip, so it neither counts nor takes a cap slot.
    // It is kept after the list, uncapped (one per oversize scrollback file).
    let (mut skips, notes): (Vec<String>, Vec<String>) = warnings
        .into_iter()
        .partition(|line| !is_raw_match_note(line));
    let total = skips.len();
    if total > MAX_SKIP_WARNINGS {
        let keep = MAX_SKIP_WARNINGS - 1;
        skips.truncate(keep);
        skips.push(format!("... and {} more skipped files", total - keep));
    }
    skips.extend(notes);
    (skips, total)
}

/// Search files for a regex pattern
///
/// # Arguments
/// * `pattern` - Regex pattern to search for
/// * `root` - Root directory to search in
/// * `extensions` - Optional set of file extensions to include (e.g., `{".py", ".ts"}`)
/// * `context_lines` - Number of context lines before and after each match
/// * `max_results` - Maximum number of matches to return
/// * `max_files` - Maximum number of files to search
/// * `ignore_spec` - Optional gitignore-style patterns to exclude
///
/// # Returns
/// * `Ok(Vec<SearchMatch>)` - List of matches found
/// * `Err(TldrError)` - If pattern is invalid or other error occurs
///
/// Skipped entries are not reported here; use [`search_with_skips`] for the
/// `Skipped <path>: <reason>` list.
///
/// # Example
/// ```ignore
/// use std::collections::HashSet;
/// use tldr_core::search::text::search;
///
/// let extensions: HashSet<String> = [".py".to_string()].into_iter().collect();
/// let matches = search("def main", Path::new("src"), Some(&extensions), 2, 100, 100, None)?;
/// ```
pub fn search(
    pattern: &str,
    root: &Path,
    extensions: Option<&HashSet<String>>,
    context_lines: usize,
    max_results: usize,
    max_files: usize,
    ignore_spec: Option<&IgnoreSpec>,
) -> TldrResult<Vec<SearchMatch>> {
    search_with_mode(
        pattern,
        root,
        extensions,
        context_lines,
        max_results,
        max_files,
        ignore_spec,
        AnsiMode::Visible,
    )
}

/// Like [`search`], with the ANSI read mode of ansi-search-v1 (TRDD-AFBD76TV). `Visible` is what
/// [`search`] does. `Codes` matches only the decoded control sequences of a scrollback file, and
/// `Raw` matches the raw lines of every file. Outside `Visible`, the matched and shown text is
/// escaped with [`escape_controls`], so no raw control character leaves the search.
#[allow(clippy::too_many_arguments)]
pub fn search_with_mode(
    pattern: &str,
    root: &Path,
    extensions: Option<&HashSet<String>>,
    context_lines: usize,
    max_results: usize,
    max_files: usize,
    ignore_spec: Option<&IgnoreSpec>,
    ansi_mode: AnsiMode,
) -> TldrResult<Vec<SearchMatch>> {
    search_collect(
        pattern,
        root,
        extensions,
        context_lines,
        max_results,
        max_files,
        ignore_spec,
        false,
        ansi_mode,
    )
    .map(|(matches, _)| matches)
}

/// Like [`search`], but also returns one `Skipped <path>: <reason>` line
/// (`crate::fs::skipped_file_warning`) per entry the walk could not search:
/// a walked file whose read failed (reason = the io error, `not valid UTF-8`,
/// `permission denied`), a named root file that sniffs binary (`binary file`),
/// and each walkdir error. The list is complete (uncapped); the enriched report
/// caps it at 50 entries.
///
/// why (issue 28): a search that silently drops entries exits 0 with a smaller
/// answer than the user asked for; the skips must be visible in the output.
pub fn search_with_skips(
    pattern: &str,
    root: &Path,
    extensions: Option<&HashSet<String>>,
    context_lines: usize,
    max_results: usize,
    max_files: usize,
    ignore_spec: Option<&IgnoreSpec>,
) -> TldrResult<(Vec<SearchMatch>, Vec<String>)> {
    let (matches, skips) = search_collect(
        pattern,
        root,
        extensions,
        context_lines,
        max_results,
        max_files,
        ignore_spec,
        false,
        AnsiMode::Visible,
    )?;
    Ok((matches, skips.warnings))
}

/// The language of a WALKED file that has no extension and whose `#!` line names an
/// interpreter of a language the filter wants; `None` otherwise.
///
/// why (issue 36, search-shebang-walk-v1): a folder search filtered by extension
/// only, so a script such as `bin/deploy` was never searched and the report did
/// not say so. `wants` answers for one extension of the filter (with its dot).
///
/// Only regular files are opened: opening a FIFO with no writer blocks forever.
/// No file is read unless the filter can accept one of the shebang languages.
pub(crate) fn walked_script_language(
    entry: &walkdir::DirEntry,
    wants: impl Fn(&str) -> bool,
) -> Option<crate::types::Language> {
    use crate::types::Language;
    const SCRIPT_LANGUAGES: [Language; 4] = [
        Language::Bash,
        Language::Python,
        Language::JavaScript,
        Language::Ruby,
    ];
    if !entry.file_type().is_file() || entry.path().extension().is_some() {
        return None;
    }
    let wanted = |language: &Language| language.extensions().iter().any(|ext| wants(ext));
    if !SCRIPT_LANGUAGES.iter().any(&wanted) {
        return None;
    }
    crate::fs::sniff_language(entry.path())
        .filter(|language| SCRIPT_LANGUAGES.contains(language) && wanted(language))
}

/// Shared walk behind `search` and `search_with_skips`; also reports how many
/// skipped entries the enriched file count must subtract.
#[allow(clippy::too_many_arguments)]
pub(crate) fn search_collect(
    pattern: &str,
    root: &Path,
    extensions: Option<&HashSet<String>>,
    context_lines: usize,
    max_results: usize,
    max_files: usize,
    ignore_spec: Option<&IgnoreSpec>,
    include_scripts: bool,
    ansi_mode: AnsiMode,
) -> TldrResult<(Vec<SearchMatch>, SearchSkips)> {
    // Compile regex pattern
    let regex = Regex::new(pattern).map_err(|e| TldrError::ParseError {
        file: PathBuf::from("<pattern>"),
        line: None,
        message: format!("Invalid regex: {}", e),
    })?;

    // Validate root path
    if !root.exists() {
        return Err(TldrError::PathNotFound(root.to_path_buf()));
    }

    let canonical_root =
        dunce::canonicalize(root).map_err(|_| TldrError::PathNotFound(root.to_path_buf()))?;

    let mut results = Vec::new();
    let mut skips = SearchSkips::default();
    let mut files_searched = 0;

    // Walk directory tree
    // walk-determinism-v2 (T5 ripple of 1491e826): sort by full path so the
    // walk yields lexicographic order instead of OS readdir order. Both the
    // `max_files` cap (which files get searched at all) and the match row
    // order below break mid-walk, so visit order was user-observable.
    for entry in WalkDir::new(&canonical_root)
        .follow_links(false)
        .sort_by(|a, b| a.path().cmp(b.path()))
        .into_iter()
        .filter_entry(|e| should_include_entry(e, ignore_spec))
    {
        // why (issue 28): a walkdir error (unreadable directory, entry that
        // vanished mid-walk) used to be dropped by `filter_map(|e| e.ok())`,
        // so the omission was invisible. Record it, then keep walking.
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                // why (issue 18): once a cap is reached the walk only continues to
                // find out whether a file is left unsearched; an error in that
                // unreached tail is not a skipped file of this search, so it is
                // not recorded (the loop used to stop at the cap, recording none).
                if results.len() < max_results && files_searched < max_files {
                    let err_path = err
                        .path()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| canonical_root.clone());
                    skips
                        .warnings
                        .push(crate::fs::skipped_file_warning(&err_path, &err));
                }
                continue;
            }
        };

        let path = entry.path();

        // Skip directories
        if entry.file_type().is_dir() {
            continue;
        }

        // why (issues 25, 27, 33): a file the user NAMED as the search root
        // (WalkDir depth 0, not a directory) is searched regardless of the
        // extension filter. The filter is derived from the CLI language, which
        // for an unmapped extension (.out, .diff, none) or a mapped one whose
        // list omits it (.jsonl -> Json = .json only) would skip the very file
        // asked for: 0 files searched, exit 0. A named binary is still not
        // searched, and (issue 28) the skip is reported, not silent.
        let mut script_language = None;
        if is_named_root_file(&entry) {
            // Public `search` (include_scripts false) keeps its named-file rule; the
            // all-text walks use the content rule of `walked_file_is_binary`.
            let binary = if include_scripts {
                walked_file_is_binary(path)
            } else {
                named_file_is_binary(path)
            };
            if binary {
                skips
                    .warnings
                    .push(crate::fs::skipped_file_warning(path, "binary file"));
                continue;
            }
        } else if extensions.is_none() && include_scripts {
            // search-all-text-v1: with no extension list, a walked file is taken by
            // its content; is_all_text_candidate never opens a FIFO or socket.
            if !is_all_text_candidate(path) {
                continue;
            }
            script_language = walked_script_language(&entry, |_| true);
        } else if let Some(exts) = extensions {
            let has_match = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| {
                    let ext_with_dot = format!(".{}", e);
                    exts.contains(&ext_with_dot) || exts.contains(e)
                })
                .unwrap_or(false);

            if !has_match {
                if include_scripts {
                    script_language = walked_script_language(&entry, |ext| exts.contains(ext));
                }
                if script_language.is_none() {
                    continue;
                }
            }
        }

        // why (TRDD-55TNC6W0): a walked entry that is a FIFO, socket or device must never be
        // opened: opening a FIFO with no writer blocks the whole search forever, and the
        // extension branch above had no regular-file test (the all-text branch has one in
        // `is_all_text_candidate`). A metadata error keeps the entry, so `search_file` still
        // reports an unreadable file as a skip.
        if !is_named_root_file(&entry) && fs::metadata(path).is_ok_and(|meta| !meta.is_file()) {
            continue;
        }

        // why (issue 18): the match / file cap is checked HERE, at the first entry
        // that would really be searched, not at the top of the loop. Only then are
        // files known to remain unsearched; a trailing directory or a file the
        // extension filter rejects is not a lost file. Callers use `truncated` to
        // stop counting and naming files the walk never reached.
        if results.len() >= max_results || files_searched >= max_files {
            skips.truncated = true;
            break;
        }

        // Search file
        files_searched += 1;

        let (file_matches, skip_reason) = search_file(
            path,
            &canonical_root,
            &regex,
            context_lines,
            max_results.saturating_sub(results.len()),
            include_scripts,
            ansi_mode,
        )?;

        // visible-warning-v1 (TRDD-AFBD76TV): a scrollback file over the size cap is matched as raw text
        // in visible mode, so say so. Only a searched file gets the note: a skipped one is not matched.
        if skip_reason.is_none() && ansi_mode == AnsiMode::Visible && raw_match_oversize(path) {
            skips.warnings.push(raw_match_note(path));
        }
        if let Some(reason) = skip_reason {
            skips
                .warnings
                .push(crate::fs::skipped_file_warning(path, reason));
            // Same filters as the enriched count walk (the named-binary case
            // `continue`d above), so the enriched count must subtract it.
            skips.counted_files += 1;
        } else if let Some(lang) = crate::types::Language::from_path(path).or(script_language) {
            skips.languages.insert(lang.as_str());
        }

        results.extend(file_matches);
    }

    // why (issue 18): the last file searched may itself have been cut at the match
    // cap, so its later lines were not read even though no further file remains.
    if results.len() >= max_results {
        skips.truncated = true;
    }
    skips.files_searched = files_searched;

    Ok((results, skips))
}

/// Directory names the search walkers skip: `DEFAULT_SKIP_DIRS` minus `bin`.
///
/// why (issue 35): `bin` is in `DEFAULT_SKIP_DIRS` as a build-output sink for
/// tree/structure walkers, but Cargo's `src/bin/*.rs` holds authored binary
/// sources. Search must not prune it; real binaries are still excluded by the
/// extension filter and the non-UTF-8 skip in `search_file`.
pub(crate) fn is_search_skip_dir(name: &str) -> bool {
    name != "bin" && DEFAULT_SKIP_DIRS.contains(&name)
}

/// True for the search root itself when the user named a FILE (WalkDir depth 0,
/// not a directory).
///
/// why (issues 25, 27, 33): an explicitly named file bypasses the language
/// extension filter in both the regex walk and the enriched file count, so
/// `tldr search --regex PAT notes.out` searches `notes.out`.
pub(crate) fn is_named_root_file(entry: &walkdir::DirEntry) -> bool {
    entry.depth() == 0 && !entry.file_type().is_dir()
}

/// Content-sniff a named file: true when its first `BINARY_SAMPLE_MAX` bytes
/// look binary (the repo-wide rule in `fs::sniff`). An unreadable file is
/// reported as not binary so `search_file` keeps its own error handling.
pub(crate) fn named_file_is_binary(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut buf = Vec::new();
    if file
        .take(crate::fs::sniff::BINARY_SAMPLE_MAX as u64)
        .read_to_end(&mut buf)
        .is_err()
    {
        return false;
    }
    // why: the sample is a truncated prefix, so a multibyte char straddling the
    // cut would trip the sniff's invalid-UTF-8 rule and wrongly skip a large
    // text file. Drop an INCOMPLETE trailing sequence (error_len() == None);
    // a genuinely invalid byte (error_len() == Some) is kept and stays binary.
    if let Err(e) = std::str::from_utf8(&buf) {
        if e.error_len().is_none() {
            buf.truncate(e.valid_up_to());
        }
    }
    // nul-capture-v1 (TRDD-AFBD76TV): a scrollback capture with a few NUL bytes is not binary.
    capture_is_binary(path, &buf)
}

/// Check if a directory entry should be included in search
///
/// Shared by the regex walk and the enriched `total_files_searched` count so
/// both agree on what is searched. The BM25 index walk has its own closure and
/// shares only the skip list (`is_search_skip_dir`).
pub(crate) fn should_include_entry(
    entry: &walkdir::DirEntry,
    ignore_spec: Option<&IgnoreSpec>,
) -> bool {
    // Always include the root directory (depth 0)
    if entry.depth() == 0 {
        return true;
    }

    let name = entry.file_name().to_string_lossy();

    // Skip hidden files/directories
    if name.starts_with('.') && name != "." {
        return false;
    }

    // Skip default directories (search-local list; keeps `bin`, issue 35)
    if entry.file_type().is_dir() && is_search_skip_dir(name.as_ref()) {
        return false;
    }

    // Check ignore spec
    if let Some(spec) = ignore_spec {
        if spec.is_ignored(entry.path()) {
            return false;
        }
    }

    true
}

/// Text of a file's bytes whatever their encoding (search-all-text-v1): UTF-16
/// with a BOM is decoded, anything else is read as UTF-8 with bad bytes replaced.
pub(crate) fn decode_text(bytes: &[u8]) -> String {
    let utf32 = |rest: &[u8], little_endian: bool| {
        rest.as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let unit = if little_endian {
                    u32::from_le_bytes([c[0], c[1], c[2], c[3]])
                } else {
                    u32::from_be_bytes([c[0], c[1], c[2], c[3]])
                };
                char::from_u32(unit).unwrap_or('\u{FFFD}')
            })
            .collect::<String>()
    };
    let utf16 = |rest: &[u8], little_endian: bool| {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if little_endian {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, 0x00, 0x00, rest @ ..] => utf32(rest, true),
        [0x00, 0x00, 0xFE, 0xFF, rest @ ..] => utf32(rest, false),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// True when a walked file is binary (search-all-text-v1). A UTF-32 or UTF-16 BOM makes it
/// text, except a short UTF-16 file of odd length, which is broken. Otherwise it is binary
/// when it begins with a known binary signature and its bytes are not UTF-8, or when the
/// sniff rejects its first bytes after bad UTF-8 is replaced (NUL and control bytes).
pub(crate) fn walked_file_is_binary(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut buf = Vec::new();
    if file
        .take(crate::fs::sniff::BINARY_SAMPLE_MAX as u64)
        .read_to_end(&mut buf)
        .is_err()
    {
        return false;
    }
    // UTF-32 BOM: text, decode_text reads it. It starts with the UTF-16 BOM, so test it first.
    if buf.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || buf.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return false;
    }
    // UTF-16 BOM: the file must be whole 16-bit units. A short file of odd length is broken
    // UTF-16 and is skipped; a long one is cut by the sample, so it is text.
    if buf.starts_with(&[0xFF, 0xFE]) || buf.starts_with(&[0xFE, 0xFF]) {
        return buf.len() < crate::fs::sniff::BINARY_SAMPLE_MAX && buf.len() % 2 != 0;
    }
    // A known binary signature marks a file binary only when its bytes are not UTF-8: a
    // text file may begin with %PDF- or GIF8, and the sniff below can pass real binaries.
    const BINARY_MAGIC: [&[u8]; 7] = [
        b"\x89PNG",
        b"%PDF-",
        b"PK\x03\x04",
        b"\x7fELF",
        b"GIF8",
        b"\xff\xd8\xff",
        b"\x1f\x8b",
    ];
    if matches!(std::str::from_utf8(&buf), Err(e) if e.error_len().is_some())
        && BINARY_MAGIC.iter().any(|magic| buf.starts_with(magic))
    {
        return true;
    }
    let text = String::from_utf8_lossy(&buf);
    // Replacement characters are 3 bytes, so the decoded text can outgrow the
    // sample and the sniff would cut a character in half: cut on a boundary.
    let mut end = text.len().min(crate::fs::sniff::BINARY_SAMPLE_MAX);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    // nul-capture-v1 (TRDD-AFBD76TV): a scrollback capture with a few NUL bytes is not binary.
    capture_is_binary(path, &text.as_bytes()[..end])
}

/// Reads a file as search text. Without `decode_any` this is `fs::read_to_string`.
/// With it (search-all-text-v1) the bytes are decoded: valid UTF-8 as is, UTF-16
/// with a BOM by `decode_text`, other text lossily. A binary file is an
/// `InvalidData` error, which `search_file` reports as not valid UTF-8.
/// nul-capture-v1 (TRDD-AFBD76TV): a scrollback capture that is not binary loses its NUL bytes here,
/// so every match sees the text a terminal showed. Line numbers do not change.
pub(crate) fn read_search_text(file_path: &Path, decode_any: bool) -> std::io::Result<String> {
    let text = read_search_text_as_is(file_path, decode_any)?;
    if is_nul_tolerant_capture(file_path, text.as_bytes()) {
        return Ok(text.replace('\0', ""));
    }
    Ok(text)
}

/// The text of `read_search_text` before the NUL bytes of a capture are removed.
fn read_search_text_as_is(file_path: &Path, decode_any: bool) -> std::io::Result<String> {
    if !decode_any {
        return fs::read_to_string(file_path);
    }
    let bytes = fs::read(file_path)?;
    let utf16_bom = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if utf16_bom && walked_file_is_binary(file_path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "not valid UTF-8",
        ));
    }
    if !utf16_bom {
        if let Ok(text) = std::str::from_utf8(&bytes) {
            return Ok(text.to_string());
        }
        if walked_file_is_binary(file_path) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "not valid UTF-8",
            ));
        }
    }
    Ok(decode_text(&bytes))
}

/// All-text selection (no `--lang`): a regular file that is not binary, or a link
/// that cannot be read, or a broken UTF-16 file, which `search_file` then reports as
/// skipped (issue 28).
/// FIFOs and sockets are never opened.
pub(crate) fn is_all_text_candidate(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(m) if m.is_file() => !walked_file_is_binary(path) || starts_with_utf16_bom(path),
        Ok(m) => m.is_dir() && path.is_symlink(),
        Err(_) => true,
    }
}

/// True when the file begins with a UTF-16 BOM (either byte order).
fn starts_with_utf16_bom(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 2];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && (head == [0xFF, 0xFE] || head == [0xFE, 0xFF])
}

/// Search a single file for matches.
///
/// Returns `(matches, skip_reason)`: `skip_reason` is `Some` when the file could
/// not be read and was skipped (issue 28), so the caller can report it.
fn search_file(
    file_path: &Path,
    root: &Path,
    regex: &Regex,
    context_lines: usize,
    max_matches: usize,
    decode_any: bool,
    ansi_mode: AnsiMode,
) -> TldrResult<(Vec<SearchMatch>, Option<String>)> {
    // Read file content
    let content = match read_search_text(file_path, decode_any) {
        Ok(c) => c,
        Err(e) => {
            // Skip binary files or files with encoding issues
            if e.kind() == std::io::ErrorKind::InvalidData {
                return Ok((Vec::new(), Some("not valid UTF-8".to_string())));
            }
            // Permission errors are recoverable
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                return Ok((Vec::new(), Some("permission denied".to_string())));
            }
            // why (issue 28): during a walk, one unreadable entry must not abort
            // the whole search with a path-less error. WalkDir yields (with
            // follow_links(false)) a dangling symlink (NotFound), a symlink to a
            // directory (EISDIR) and a symlink loop (ELOOP); read_to_string
            // follows them and fails. A file removed mid-walk is NotFound too.
            // Only the NAMED root file (file_path == root, depth 0) keeps
            // propagating: the user asked for exactly that file. A nonexistent
            // named root never reaches here (search() returns PathNotFound).
            // The skip is returned with its reason; the caller records it as a
            // `Skipped <path>: <reason>` warning instead of dropping it silently.
            if file_path != root {
                return Ok((Vec::new(), Some(e.to_string())));
            }
            return Err(e.into());
        }
    };

    // ansi-search-v1 (TRDD-AFBD76TV): `Visible` matches the visible text of a terminal-scrollback
    // file, so an escape code between two letters does not hide a word. `Codes` matches the decoded
    // control sequences of such a file, each at its own line. `Raw`, and every other file, is matched
    // line by line as it was read. Each line keeps its ORIGINAL line number.
    let codes = match ansi_mode {
        // why: a scrollback file over the size cap is not matched; it is reported as a skip (a
        // `Skipped` warning) rather than giving no match silently. Only a file with an ESC byte
        // is one this mode would have matched.
        AnsiMode::Codes
            if content.len() > SCROLLBACK_MAX_BYTES
                && is_scrollback_file(file_path)
                && content.as_bytes().contains(&0x1b) =>
        {
            return Ok((
                Vec::new(),
                Some(format!(
                    "too large for --ansi codes (over {} MiB)",
                    SCROLLBACK_MAX_BYTES / (1024 * 1024)
                )),
            ));
        }
        AnsiMode::Codes => match scrollback_codes(file_path, &content) {
            Some(codes) => codes,
            // why: `Codes` is about control sequences; a file that is not scrollback, or has no
            // ESC byte, has none, so it gives no match rather than a match on its raw lines.
            None => return Ok((Vec::new(), None)),
        },
        AnsiMode::Visible | AnsiMode::Raw => Vec::new(),
    };
    let ansi = match ansi_mode {
        AnsiMode::Visible => scrollback_visible_text(file_path, &content),
        AnsiMode::Codes | AnsiMode::Raw => None,
    };
    let numbered: Vec<(&str, u32)> = if ansi_mode == AnsiMode::Codes {
        codes
            .iter()
            .map(|(text, line)| (text.as_str(), *line))
            .collect()
    } else {
        match &ansi {
            Some(parsed) => parsed
                .visible
                .lines()
                .enumerate()
                .map(|(idx, text)| {
                    let line_no = parsed
                        .line_map
                        .get(idx)
                        .copied()
                        .unwrap_or((idx + 1) as u32);
                    (text, line_no)
                })
                .collect(),
            None => content
                .lines()
                .enumerate()
                .map(|(idx, text)| (text, (idx + 1) as u32))
                .collect(),
        }
    };
    let mut matches = Vec::new();

    // Get relative path
    let relative_path = file_path
        .strip_prefix(root)
        .unwrap_or(file_path)
        .to_path_buf();

    for (line_idx, &(line, line_no)) in numbered.iter().enumerate() {
        if matches.len() >= max_matches {
            break;
        }

        if regex.is_match(line) {
            let context = if context_lines > 0 {
                Some(
                    get_context(&numbered, line_idx, context_lines)
                        .iter()
                        .map(|shown_line| shown(shown_line, ansi_mode))
                        .collect(),
                )
            } else {
                None
            };

            matches.push(SearchMatch {
                file: relative_path.clone(),
                line: line_no,
                content: shown(line, ansi_mode),
                context,
            });
        }
    }

    Ok((matches, None))
}

/// Get context lines around a match. Each line is paired with its original line number,
/// so an ANSI-matched file (ansi-search-v1) labels context by the source file lines.
fn get_context(numbered: &[(&str, u32)], center_idx: usize, context_count: usize) -> Vec<String> {
    let start = center_idx.saturating_sub(context_count);
    let end = (center_idx + context_count + 1).min(numbered.len());

    numbered[start..end]
        .iter()
        .enumerate()
        .map(|(i, &(line, line_num))| {
            if start + i == center_idx {
                format!("{}: > {}", line_num, line)
            } else {
                format!("{}:   {}", line_num, line)
            }
        })
        .collect()
}

/// Largest decoded file the ANSI visible-text match reads (ansi-search-v1). A bigger file
/// is matched as raw text, as before.
const SCROLLBACK_MAX_BYTES: usize = 8 * 1024 * 1024;

/// ansi-search-v1: true when `file_path` is a text, log or terminal-capture file: it resolves
/// to Text or Log, or has no extension, or the extension ans, ansi, log, txt or typescript.
/// Source code and other formats (Markdown, JSON and the like) keep raw-line matching.
fn is_scrollback_file(file_path: &Path) -> bool {
    match crate::types::Language::from_path(file_path) {
        Some(crate::types::Language::Text | crate::types::Language::Log) => true,
        Some(_) => false,
        None => match file_path.extension().and_then(|ext| ext.to_str()) {
            None => true,
            Some(ext) => matches!(ext, "ans" | "ansi" | "log" | "txt" | "typescript"),
        },
    }
}

/// nul-capture-v1 (TRDD-AFBD76TV): the most NUL bytes a scrollback capture may hold and still be text,
/// whatever its size. Above it the NUL bytes must also stay under 1% of the bytes read.
const NUL_TOLERANCE_COUNT: usize = 8;

/// nul-capture-v1 (TRDD-AFBD76TV): true when `bytes` is a scrollback capture that may hold stray NUL
/// bytes: its name is scrollback-eligible, it holds an ESC [, and its NUL bytes in the first 8 KiB are
/// at most NUL_TOLERANCE_COUNT, or under 1% of the bytes read there.
///
/// why: the sniff calls any NUL byte in its first 8 KiB binary, so one stray NUL made a whole terminal
/// capture unsearchable. A real binary carries many NUL bytes and keeps the binary verdict.
fn is_nul_tolerant_capture(file_path: &Path, bytes: &[u8]) -> bool {
    let window = &bytes[..bytes.len().min(crate::fs::sniff::NUL_SCAN_PREFIX)];
    let nuls = window.iter().filter(|b| **b == 0).count();
    is_scrollback_file(file_path)
        && bytes.windows(2).any(|pair| pair == [0x1b, b'['])
        && (nuls <= NUL_TOLERANCE_COUNT || nuls * 100 < window.len())
}

/// nul-capture-v1: the sniff verdict for a file whose sample is `bytes`. A tolerant capture is sniffed
/// with its NUL bytes removed, so the NUL rule does not apply to it; the control-byte and UTF-8 rules
/// still do.
fn capture_is_binary(file_path: &Path, bytes: &[u8]) -> bool {
    if is_nul_tolerant_capture(file_path, bytes) {
        let stripped: Vec<u8> = bytes.iter().copied().filter(|b| *b != 0).collect();
        return crate::fs::sniff::is_probably_binary(&stripped);
    }
    crate::fs::sniff::is_probably_binary(bytes)
}

/// visible-warning-v1 (TRDD-AFBD76TV): the tail of the warning for a scrollback file over
/// SCROLLBACK_MAX_BYTES with an ESC byte, which visible mode matches as raw text.
fn raw_match_tail() -> String {
    format!(
        "over {} MiB, matched as raw text (words split by escape codes can be missed)",
        SCROLLBACK_MAX_BYTES / (1024 * 1024)
    )
}

/// visible-warning-v1: the warning line `<path>: over 8 MiB, matched as raw text (...)`. It is not a
/// `Skipped` line, because the file is still searched.
pub(crate) fn raw_match_note(path: &Path) -> String {
    format!("{}: {}", path.display(), raw_match_tail())
}

/// visible-warning-v1: true for a line made by `raw_match_note`. Such a line is a note, not a skipped file;
/// the daemon and MCP skip counts use this to leave it out.
pub fn is_raw_match_note(line: &str) -> bool {
    line.ends_with(raw_match_tail().as_str())
}

/// visible-warning-v1: true when `file_path` is a scrollback file over SCROLLBACK_MAX_BYTES that holds an
/// ESC byte, so visible mode matches its raw lines. The size is read first and the bytes only for a
/// file over the cap; an unreadable file is false.
pub(crate) fn raw_match_oversize(file_path: &Path) -> bool {
    let over_cap = fs::metadata(file_path)
        .map(|meta| meta.len() > SCROLLBACK_MAX_BYTES as u64)
        .unwrap_or(false);
    over_cap && is_scrollback_file(file_path) && file_has_esc(file_path)
}

/// visible-warning-v1: true when the file holds an ESC byte. It is read in chunks that stop at the
/// first one, so a scrollback file with an early escape code is not read in full. An unreadable file
/// is false.
fn file_has_esc(file_path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = fs::File::open(file_path) else {
        return false;
    };
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return false,
            Ok(read) => {
                if chunk[..read].contains(&0x1b) {
                    return true;
                }
            }
            Err(_) => return false,
        }
    }
}

/// ansi-search-v1: the visible text of a terminal-scrollback file, whose line_map gives the
/// original line number of each visible line. `None` when the file is matched as raw text:
/// not a scrollback file, larger than SCROLLBACK_MAX_BYTES, no ESC byte in it, or
/// its visible lines and line_map do not pair up one to one.
///
/// why: a regex matched raw lines, so an escape code between the letters of a word hid the
/// word. A terminal shows the visible text, so the match must run on that text.
pub(crate) fn scrollback_visible_text(
    file_path: &Path,
    content: &str,
) -> Option<crate::ast::ansi::AnsiText> {
    if content.len() > SCROLLBACK_MAX_BYTES || !is_scrollback_file(file_path) {
        return None;
    }
    let bytes = content.as_bytes();
    // ESC only, not has_ansi: UTF-8 text with a stray C1 character (U+009D) and no ESC is
    // not terminal output, and the parser would read that character as the start of a
    // control string and hide the text after it from the search.
    if !bytes.contains(&0x1b) {
        return None;
    }
    let parsed = crate::ast::ansi::parse(bytes);
    let paired = parsed.line_map.len() == parsed.visible.lines().count();
    paired.then_some(parsed)
}

/// ansi-search-v1 (TRDD-AFBD76TV): the decoded control sequences of a terminal-scrollback file,
/// each with the original line where it starts, for `AnsiMode::Codes`. `None` when the file is not
/// matched as scrollback: not a scrollback file, larger than SCROLLBACK_MAX_BYTES, or no ESC byte.
///
/// why: the decoded text of a control can hold a raw control character (a carriage return or a
/// UTF-8 C1 character inside an OSC, a BEL inside a DCS). Each one is escaped here, so no output of
/// this mode carries it.
fn scrollback_codes(file_path: &Path, content: &str) -> Option<Vec<(String, u32)>> {
    if content.len() > SCROLLBACK_MAX_BYTES || !is_scrollback_file(file_path) {
        return None;
    }
    let bytes = content.as_bytes();
    if !bytes.contains(&0x1b) {
        return None;
    }
    let parsed = crate::ast::ansi::parse(bytes);
    Some(
        parsed
            .controls
            .iter()
            .map(|control| (escape_controls(&control.decoded), control.line))
            .collect(),
    )
}

/// Escapes every control character (Unicode `Cc`: C0, DEL and C1) as `\u{hex}`. A tab is kept as
/// it is. why: a non-visible mode prints file content, and a raw ESC, CR or BEL in the output would
/// move or ring the reader's terminal.
pub(crate) fn escape_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c != '\t' && c.is_control() {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// The text a match or context line shows. `Visible` shows the line as it was read (today's
/// output); every other mode escapes its control characters with [`escape_controls`].
pub(crate) fn shown(text: &str, mode: AnsiMode) -> String {
    match mode {
        AnsiMode::Visible => text.to_string(),
        AnsiMode::Codes | AnsiMode::Raw => escape_controls(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use tempfile::TempDir;

    fn create_test_file(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut file = File::create(&path).unwrap();
        // Write content directly without additional newline
        write!(file, "{}", content).unwrap();
        path
    }

    #[test]
    fn test_search_finds_pattern() {
        let tmp = TempDir::new().unwrap();
        create_test_file(
            tmp.path(),
            "test.py",
            "def main():\n    pass\ndef helper():\n    pass",
        );

        let results = search("def main", tmp.path(), None, 0, 100, 100, None).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].line, 1);
        assert!(results[0].content.contains("def main"));
    }

    #[test]
    fn test_search_regex() {
        let tmp = TempDir::new().unwrap();
        create_test_file(
            tmp.path(),
            "test.py",
            "def foo():\n    pass\ndef bar():\n    pass",
        );

        let results = search(r"def\s+\w+", tmp.path(), None, 0, 100, 100, None).unwrap();
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn test_search_with_context() {
        let tmp = TempDir::new().unwrap();
        create_test_file(
            tmp.path(),
            "test.py",
            "line1\nline2\ndef main():\nline4\nline5",
        );

        let results = search("def main", tmp.path(), None, 1, 100, 100, None).unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].context.is_some());
        let ctx = results[0].context.as_ref().unwrap();
        assert_eq!(ctx.len(), 3); // 1 before + match + 1 after
    }

    #[test]
    fn test_search_extension_filter() {
        let tmp = TempDir::new().unwrap();
        create_test_file(tmp.path(), "test.py", "def main():");
        create_test_file(tmp.path(), "test.js", "function main() {}");

        let exts: HashSet<String> = [".py".to_string()].into_iter().collect();
        let results = search("main", tmp.path(), Some(&exts), 0, 100, 100, None).unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].file.to_string_lossy().ends_with(".py"));
    }

    #[test]
    fn test_search_max_results() {
        let tmp = TempDir::new().unwrap();
        create_test_file(
            tmp.path(),
            "test.py",
            "def a():\ndef b():\ndef c():\ndef d():",
        );

        let results = search("def", tmp.path(), None, 0, 2, 100, None).unwrap();
        assert!(results.len() <= 2);
    }

    #[test]
    fn test_search_no_matches() {
        let tmp = TempDir::new().unwrap();
        create_test_file(tmp.path(), "test.py", "def main():");

        let results = search("nonexistent_pattern", tmp.path(), None, 0, 100, 100, None).unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_search_invalid_regex() {
        let tmp = TempDir::new().unwrap();
        let result = search("[invalid(", tmp.path(), None, 0, 100, 100, None);
        assert!(result.is_err());
    }
}
