//! ansi-search-v1: a regex search matches the visible text of a terminal-scrollback file, so an
//! escape code between the letters of a word does not hide the word, and the match reports the
//! ORIGINAL line number. A source file with the same bytes keeps raw-line matching (no match).

use std::collections::HashSet;
use std::fs;

use tempfile::TempDir;
use tldr_core::search::text::{search, search_with_mode, AnsiMode};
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

/// ansi-search-v1 (TRDD-AFBD76TV): an OSC 8 hyperlink shows `click NEEDLE`; its URL is a control.
const HYPERLINK: &[u8] =
    b"see \x1b]8;;https://example.invalid/target-page\x1b\\click NEEDLE\x1b]8;;\x1b\\ end\n";

/// CR and U+009D (UTF-8 C2 9D) inside an OSC ended by ST, and BEL inside a DCS. BEL cannot sit
/// inside an OSC: it ends one, so BEL is put in a DCS, which BEL does not end.
const RAW_IN_CONTROLS: &[u8] =
    b"\x1b]8;;https://example.invalid/a\rb\xc2\x9dc\x1b\\text\n\x1bPpayload\x07tail\x1b\\ end\n";

#[test]
fn ansi_modes_split_visible_text_from_control_sequences() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("link.log"), HYPERLINK).unwrap();
    let run = |pattern: &str, mode: AnsiMode| {
        search_with_mode(
            pattern,
            dir.path(),
            Some(&extensions(".log")),
            0,
            100,
            100,
            None,
            mode,
        )
        .unwrap()
    };

    // visible: the link text is found, the URL is not
    assert_eq!(run("NEEDLE", AnsiMode::Visible).len(), 1);
    assert!(run("target-page", AnsiMode::Visible).is_empty());

    // codes: the URL is found in the decoded control, at the control's line; the link text is not
    let codes = run("target-page", AnsiMode::Codes);
    assert_eq!(codes.len(), 1, "{codes:?}");
    assert_eq!(codes[0].line, 1);
    assert_eq!(
        codes[0].content,
        "OSC 8;;https://example.invalid/target-page"
    );
    assert!(run("NEEDLE", AnsiMode::Codes).is_empty());

    // raw: the raw line holds the URL
    let raw = run("target-page", AnsiMode::Raw);
    assert_eq!(raw.len(), 1, "{raw:?}");
    assert_eq!(raw[0].line, 1);
    assert!(
        raw[0].content.contains("target-page"),
        "{:?}",
        raw[0].content
    );
    assert!(
        !raw[0].content.chars().any(char::is_control),
        "{:?}",
        raw[0].content
    );
}

#[test]
fn codes_match_text_holds_no_control_character() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("raw.log"), RAW_IN_CONTROLS).unwrap();

    let codes = search_with_mode(
        ".",
        dir.path(),
        Some(&extensions(".log")),
        0,
        100,
        100,
        None,
        AnsiMode::Codes,
    )
    .unwrap();

    assert!(!codes.is_empty());
    for control in &codes {
        assert!(
            !control.content.chars().any(char::is_control),
            "{:?}",
            control.content
        );
    }
    let all: Vec<&str> = codes.iter().map(|c| c.content.as_str()).collect();
    let all = all.join("\n");
    assert!(all.contains(r"\u{d}"), "{all:?}");
    assert!(all.contains(r"\u{9d}"), "{all:?}");
    assert!(all.contains(r"\u{7}"), "{all:?}");
}

/// nul-capture-v1 (TRDD-AFBD76TV): a terminal capture with one stray NUL byte is text, not binary.
/// The NUL sits in line 1, and one NUL is within the allowance of 8 NUL bytes.
const NUL_CAPTURE: &[u8] = b"alpha one\x00\n\x1b[31mNEE\x1b[1mDLE\x1b[0m\ngamma three\n";

#[test]
fn nul_capture_is_found_by_regex_all_langs_walk_at_original_line() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("nul.log"), NUL_CAPTURE).unwrap();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::RegexAllLangs("NEEDLE".to_string()),
    };

    let report = enriched_search("NEEDLE", dir.path(), Language::Rust, options).unwrap();

    let found: Vec<(String, u32)> = report
        .results
        .iter()
        .flat_map(|card| {
            card.matches
                .iter()
                .map(move |m| (card.file.display().to_string(), m.line))
        })
        .collect();
    assert_eq!(found, vec![("nul.log".to_string(), 2)], "{report:?}");
}

#[test]
fn nul_capture_is_found_by_ranked_search_at_original_line() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("nul.log"), NUL_CAPTURE).unwrap();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::Bm25AllText,
    };

    let report = enriched_search("NEEDLE", dir.path(), Language::Rust, options).unwrap();

    assert_eq!(report.results.len(), 1, "{report:?}");
    assert_eq!(report.results[0].file.display().to_string(), "nul.log");
    assert_eq!(report.results[0].line_range.0, 2, "{report:?}");
}

#[test]
fn nul_capture_named_file_is_found_by_regex_visible_and_codes() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("nul.log");
    fs::write(&file, NUL_CAPTURE).unwrap();

    let visible =
        search_with_mode("NEEDLE", &file, None, 0, 100, 100, None, AnsiMode::Visible).unwrap();
    assert_eq!(visible.len(), 1, "{visible:?}");
    assert_eq!(visible[0].line, 2);

    let codes = search_with_mode("1m", &file, None, 0, 100, 100, None, AnsiMode::Codes).unwrap();
    assert!(
        codes
            .iter()
            .any(|m| m.line == 2 && m.content.contains("1m")),
        "{codes:?}"
    );
}

/// Control (passes before the fix too): a real binary named .log, with many NUL bytes and an ESC [
/// inside, is still skipped as a binary file.
#[test]
fn real_binary_log_with_escape_code_is_still_skipped() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("bin.log");
    let mut bytes = vec![0u8; 200];
    bytes.extend_from_slice(b"\x1b[31mNEE\x1b[1mDLE\n\x01\x02\x03");
    fs::write(&file, &bytes).unwrap();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::RegexAllLangs("NEEDLE".to_string()),
    };

    let report = enriched_search("NEEDLE", &file, Language::Rust, options).unwrap();

    assert!(report.results.is_empty(), "{report:?}");
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.ends_with("bin.log: binary file")),
        "{:?}",
        report.warnings
    );
}

/// visible-warning-v1 (TRDD-AFBD76TV): a scrollback file over 8 MiB with an ESC byte is still searched
/// as raw text, and says so in a warning. It is not counted as skipped.
#[test]
fn oversize_scrollback_file_warns_in_regex_and_ranked_search_and_is_not_skipped() {
    let dir = TempDir::new().unwrap();
    let line: &[u8] = b"\x1b[31mNEE\x1b[1mDLE\x1b[0m line\n";
    let big = line.repeat(8 * 1024 * 1024 / line.len() + 1);
    fs::write(dir.path().join("big.log"), big).unwrap();
    let note =
        "big.log: over 8 MiB, matched as raw text (words split by escape codes can be missed)";

    let regex = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::RegexAllLangs("line".to_string()),
    };
    let report = enriched_search("line", dir.path(), Language::Rust, regex).unwrap();
    assert!(!report.results.is_empty(), "{report:?}");
    assert!(
        report.warnings.iter().any(|w| w.ends_with(note)),
        "{:?}",
        report.warnings
    );
    assert_eq!(report.files_skipped, 0, "{report:?}");

    let ranked = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::Bm25AllText,
    };
    let report = enriched_search("line", dir.path(), Language::Rust, ranked).unwrap();
    assert!(
        report.warnings.iter().any(|w| w.ends_with(note)),
        "{:?}",
        report.warnings
    );
    assert_eq!(report.files_skipped, 0, "{report:?}");
}

/// nul-capture-v1 (TRDD-AFBD76TV): a capture of the given NUL count, then an escape-coded NEEDLE, then
/// plain lines up to `filler_len` bytes.
fn nul_capture_bytes(nuls: usize, filler_len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; nuls];
    bytes.extend_from_slice(b"\x1b[31mNEE\x1b[1mDLE\x1b[0m\n");
    while bytes.len() < filler_len {
        bytes.extend_from_slice(b"abcdefghij\n");
    }
    bytes
}

/// nul-capture-v1: up to 8 NUL bytes are always allowed; past 8, the NUL bytes of the first 8 KiB must
/// stay under 1% of the bytes read there. The edges: 8 and 9 NULs in a short capture, and 81 and 82
/// NULs in a 9000-byte capture (81 * 100 < 8192, 82 * 100 >= 8192).
#[test]
fn nul_tolerance_edges_are_eight_nuls_then_one_percent_of_the_window() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("edge.log");
    let matches_in = |bytes: Vec<u8>| {
        fs::write(&file, &bytes).unwrap();
        search_with_mode("NEEDLE", &file, None, 0, 100, 100, None, AnsiMode::Visible)
            .unwrap()
            .len()
    };

    assert_eq!(matches_in(nul_capture_bytes(8, 0)), 1);
    assert_eq!(matches_in(nul_capture_bytes(9, 0)), 0);
    assert_eq!(matches_in(nul_capture_bytes(81, 9000)), 1);
    assert_eq!(matches_in(nul_capture_bytes(82, 9000)), 0);
}

/// ansi-search-v1 (TRDD-AFBD76TV): `--ansi codes` skips a scrollback file over 8 MiB with the same
/// `Skipped` warning the CLI prints, and the file counts as one skip.
#[test]
fn codes_mode_skips_oversize_scrollback_file_with_a_skipped_warning() {
    let dir = TempDir::new().unwrap();
    let line: &[u8] = b"\x1b[31mred\x1b[0m line\n";
    let big = line.repeat(8 * 1024 * 1024 / line.len() + 1);
    fs::write(dir.path().join("big.log"), big).unwrap();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::RegexAllLangs("red".to_string()),
    };

    let report = tldr_core::search::enriched::enriched_search_ansi(
        "red",
        dir.path(),
        Language::Rust,
        options,
        AnsiMode::Codes,
    )
    .unwrap();

    assert!(report.results.is_empty(), "{report:?}");
    assert_eq!(report.files_skipped, 1, "{report:?}");
    assert!(
        report.warnings.iter().any(|w| {
            w.starts_with("Skipped ")
                && w.ends_with("big.log: too large for --ansi codes (over 8 MiB)")
        }),
        "{:?}",
        report.warnings
    );
}

/// visible-warning-v1: a raw-match note is listed but is not a skip, so a count that leaves it out is
/// right. A file that cannot be read is skipped and gets no note, even when it is over the cap.
#[test]
fn raw_match_note_is_listed_but_a_skipped_file_gets_no_note() {
    let dir = TempDir::new().unwrap();
    let line: &[u8] = b"\x1b[31mNEE\x1b[1mDLE\x1b[0m line\n";
    let big = line.repeat(8 * 1024 * 1024 / line.len() + 1);
    fs::write(dir.path().join("big.log"), &big).unwrap();
    let mut bad = big;
    bad.push(0xff);
    fs::write(dir.path().join("bad.log"), bad).unwrap();

    let (_matches, warnings) = tldr_core::search::text::search_with_skips(
        "line",
        dir.path(),
        Some(&extensions(".log")),
        0,
        100,
        100,
        None,
    )
    .unwrap();

    let notes: Vec<&String> = warnings
        .iter()
        .filter(|w| tldr_core::search::text::is_raw_match_note(w))
        .collect();
    assert_eq!(notes.len(), 1, "{warnings:?}");
    assert!(
        notes[0].ends_with(
            "big.log: over 8 MiB, matched as raw text (words split by escape codes can be missed)"
        ),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.starts_with("Skipped ") && w.ends_with("bad.log: not valid UTF-8")),
        "{warnings:?}"
    );
    let skipped = warnings
        .iter()
        .filter(|w| !tldr_core::search::text::is_raw_match_note(w))
        .count();
    assert_eq!(skipped, 1, "{warnings:?}");
}
