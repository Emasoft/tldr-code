//! ansi-search-v1: a regex search matches the visible text of a terminal-scrollback file, so an
//! escape code between the letters of a word does not hide the word, and the match reports the
//! ORIGINAL line number. A source file with the same bytes keeps raw-line matching (no match).

use std::collections::HashSet;
use std::fs;

use tempfile::TempDir;
use tldr_core::search::text::search;
use tldr_core::{
    enriched_search, hybrid_search, Bm25Index, EnrichedSearchOptions, Language, SearchMode,
};

/// Line 2 holds the word NEEDLE split by SGR escape codes: NEE ESC[1m DLE.
const SCROLLBACK: &[u8] = b"alpha one\n\x1b[31mNEE\x1b[1mDLE\x1b[0m\ngamma three\n";

fn extensions(ext: &str) -> HashSet<String> {
    [ext.to_string()].into_iter().collect()
}

#[test]
fn text_search_finds_word_split_by_escape_codes_in_log_at_original_line() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("scrollback.log"), SCROLLBACK).unwrap();

    let matches = search(
        "NEEDLE",
        dir.path(),
        Some(&extensions(".log")),
        0,
        100,
        100,
        None,
    )
    .unwrap();

    assert_eq!(matches.len(), 1, "{matches:?}");
    assert_eq!(matches[0].line, 2);
    assert_eq!(matches[0].content, "NEEDLE");
}

#[test]
fn text_search_context_labels_use_original_line_numbers() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("scrollback.log"), SCROLLBACK).unwrap();

    let matches = search(
        "NEEDLE",
        dir.path(),
        Some(&extensions(".log")),
        1,
        100,
        100,
        None,
    )
    .unwrap();

    assert_eq!(matches.len(), 1, "{matches:?}");
    assert_eq!(
        matches[0].context,
        Some(vec![
            "1:   alpha one".to_string(),
            "2: > NEEDLE".to_string(),
            "3:   gamma three".to_string(),
        ])
    );
}

#[test]
fn text_search_keeps_raw_line_matching_for_source_file_with_same_bytes() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("source.rs"), SCROLLBACK).unwrap();

    let matches = search(
        "NEEDLE",
        dir.path(),
        Some(&extensions(".rs")),
        0,
        100,
        100,
        None,
    )
    .unwrap();

    assert!(matches.is_empty(), "{matches:?}");
}

#[test]
fn regex_all_langs_enriched_search_reports_word_at_original_line_only_for_log() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("scrollback.log"), SCROLLBACK).unwrap();
    fs::write(dir.path().join("source.rs"), SCROLLBACK).unwrap();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::RegexAllLangs("NEEDLE".to_string()),
    };

    let report = enriched_search("NEEDLE", dir.path(), Language::Rust, options).unwrap();

    let found: Vec<(String, u32, String)> = report
        .results
        .iter()
        .flat_map(|card| {
            card.matches
                .iter()
                .map(move |m| (card.file.display().to_string(), m.line, m.text.clone()))
        })
        .collect();
    assert_eq!(
        found,
        vec![("scrollback.log".to_string(), 2, "NEEDLE".to_string())],
        "{report:?}"
    );
}

/// A stray C1 character without any ESC is ordinary text: the words after it stay searchable.
#[test]
fn text_search_keeps_raw_lines_when_a_c1_character_comes_without_esc() {
    let dir = TempDir::new().unwrap();
    let bytes = "alpha one\n\u{9d} NEEDLE two\n".as_bytes();
    fs::write(dir.path().join("c1.txt"), bytes).unwrap();

    let matches = search(
        "NEEDLE",
        dir.path(),
        Some(&extensions(".txt")),
        0,
        100,
        100,
        None,
    )
    .unwrap();

    assert_eq!(matches.len(), 1, "{matches:?}");
    assert_eq!(matches[0].line, 2);
}

/// Real captures often lack a final newline, end in a bare escape code, hold escape-only
/// lines or use CRLF. None of these may silently drop back to raw-line matching.
#[test]
fn text_search_stays_on_visible_text_for_ragged_captures() {
    let cases: [(&str, &[u8], u32); 4] = [
        ("no_final_newline", b"a\nNEE\x1b[1mDLE", 2),
        ("escape_only_last_line", b"a\nNEE\x1b[1mDLE\n\x1b[0m", 2),
        (
            "escape_only_middle_line",
            b"a\n\x1b[0m\nNEE\x1b[1mDLE\nz\n",
            3,
        ),
        ("crlf", b"a\r\nNEE\x1b[1mDLE\r\n\x1b[0m\r\n", 2),
    ];
    for (name, bytes, line) in cases {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("capture.log"), bytes).unwrap();

        let matches = search(
            "NEEDLE",
            dir.path(),
            Some(&extensions(".log")),
            0,
            100,
            100,
            None,
        )
        .unwrap();

        assert_eq!(matches.len(), 1, "{name}: {matches:?}");
        assert_eq!(matches[0].line, line, "{name}");
    }
}

/// ansi-search-v1: ranked search (BM25, the CLI default for a directory) indexes the visible
/// text of a terminal-scrollback file and reports the ORIGINAL line number.
#[test]
fn ranked_search_finds_word_split_by_escape_codes_at_original_line() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("scrollback.log"), SCROLLBACK).unwrap();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::Bm25AllText,
    };

    // Control: a word with no escape code inside is found on its own line, before and after the fix.
    let control = enriched_search("gamma", dir.path(), Language::Rust, options.clone()).unwrap();
    assert_eq!(control.results.len(), 1, "{control:?}");
    assert_eq!(control.results[0].line_range.0, 3, "{control:?}");

    let report = enriched_search("NEEDLE", dir.path(), Language::Rust, options).unwrap();
    assert_eq!(report.results.len(), 1, "{report:?}");
    assert_eq!(
        report.results[0].file.display().to_string(),
        "scrollback.log"
    );
    assert_eq!(report.results[0].line_range.0, 2, "{report:?}");
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("\\u001b"), "{json}");
}

/// ansi-search-v1: the BM25 index holds the visible text of a terminal-scrollback file, and each
/// window keeps its ORIGINAL line number and a snippet without escape codes.
#[test]
fn bm25_index_reports_original_line_and_visible_snippet_for_split_word() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("scrollback.log"), SCROLLBACK).unwrap();
    let (index, _skips) = Bm25Index::from_project_all_text(dir.path(), Language::Rust).unwrap();

    let control = index.search("gamma", 10);
    assert_eq!(control.len(), 1, "{control:?}");
    assert_eq!(control[0].line_start, 3, "{control:?}");

    let hits = index.search("NEEDLE", 10);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].line_start, 2, "{hits:?}");
    assert_eq!(hits[0].line_end, 2, "{hits:?}");
    assert!(hits[0].snippet.contains("NEEDLE"), "{:?}", hits[0].snippet);
    assert!(!hits[0].snippet.contains("\u{1b}"), "{:?}", hits[0].snippet);
}

/// A capture whose OSC string spans a line break: visible line 2 is original line 3, so the
/// reported line must come from line_map (3), not from the visible index (2).
const OSC_SPAN: &[u8] = b"alpha one\n\x1b]0;ti\ntle\x07NEE\x1b[1mDLE\ngamma three\n";

#[test]
fn bm25_index_reports_original_line_after_a_string_spanning_a_line_break() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("osc.log"), OSC_SPAN).unwrap();
    let (index, _skips) = Bm25Index::from_project_all_text(dir.path(), Language::Rust).unwrap();

    let control = index.search("gamma", 10);
    assert_eq!(control.len(), 1, "{control:?}");
    assert_eq!(control[0].line_start, 4, "{control:?}");

    let hits = index.search("NEEDLE", 10);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].line_start, 3, "{hits:?}");
}

/// ansi-search-v1: the hybrid search of the CLI (--hybrid, BM25 plus regex) finds the split word
/// at its ORIGINAL line, through its BM25 half and its regex half.
#[test]
fn hybrid_search_finds_word_split_by_escape_codes_at_original_line() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("scrollback.log"), SCROLLBACK).unwrap();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::HybridAllText {
            query: "NEEDLE".to_string(),
            pattern: "NEEDLE".to_string(),
        },
    };

    let report = enriched_search("NEEDLE", dir.path(), Language::Rust, options).unwrap();
    assert_eq!(report.results.len(), 1, "{report:?}");
    assert_eq!(
        report.results[0].file.display().to_string(),
        "scrollback.log"
    );
    assert_eq!(report.results[0].line_range.0, 2, "{report:?}");
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("\\u001b"), "{json}");
}

/// ansi-search-v1: the library hybrid search (its BM25 half, without embeddings, as the MCP
/// semantic tool calls it) returns a snippet of the visible text of a terminal-scrollback file.
#[test]
fn library_hybrid_search_snippet_is_visible_text_for_split_word() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("scrollback.log");
    fs::write(&file, SCROLLBACK).unwrap();

    let report = hybrid_search("NEEDLE", &file, Language::Rust, 10, 60.0, None).unwrap();
    assert_eq!(report.results.len(), 1, "{report:?}");
    assert!(
        report.results[0].snippet.contains("NEEDLE"),
        "{:?}",
        report.results[0].snippet
    );
    assert!(
        !report.results[0].snippet.contains("\u{1b}"),
        "{:?}",
        report.results[0].snippet
    );
}
