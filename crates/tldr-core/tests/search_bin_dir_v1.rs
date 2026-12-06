//! search-bin-dir-v1 (issue 35): `bin` directories are Cargo's authored-binary
//! convention (`src/bin/*.rs`), so search must descend into them from a parent
//! root, while real skip dirs (`node_modules`) stay skipped and
//! `total_files_searched` counts only the files the walk actually searched.

use std::collections::HashSet;
use std::path::Path;

use tempfile::TempDir;
use tldr_core::search::bm25::Bm25Index;
use tldr_core::search::text::search;
use tldr_core::{enriched_search, EnrichedSearchOptions, Language, SearchMode};

const NEEDLE: &str = "needle_issue35_marker";

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

/// src/lib.rs (no needle), src/bin/tool.rs (needle), node_modules/dep.rs
/// (needle, must stay skipped).
fn fixture() -> TempDir {
    let tmp = tempfile::tempdir().unwrap();
    write(tmp.path(), "src/lib.rs", "pub fn lib_fn() {}\n");
    write(
        tmp.path(),
        "src/bin/tool.rs",
        &format!("fn main() {{ let {NEEDLE} = 1; }}\n"),
    );
    write(
        tmp.path(),
        "node_modules/dep.rs",
        &format!("fn dep() {{ let {NEEDLE} = 2; }}\n"),
    );
    tmp
}

#[test]
fn regex_search_finds_src_bin_from_parent_root() {
    let tmp = fixture();
    let results = search(NEEDLE, tmp.path(), None, 0, 100, 100, None).unwrap();
    assert!(
        results.iter().any(|m| m.file.ends_with("src/bin/tool.rs")),
        "src/bin/tool.rs must be searched from the parent root: {results:?}"
    );
    assert!(
        results
            .iter()
            .all(|m| !m.file.to_string_lossy().contains("node_modules")),
        "node_modules must stay skipped: {results:?}"
    );
}

#[test]
fn bm25_index_includes_src_bin_but_not_node_modules() {
    let tmp = fixture();
    let index = Bm25Index::from_project(tmp.path(), Language::Rust).unwrap();
    // src/lib.rs + src/bin/tool.rs; node_modules/dep.rs excluded.
    assert_eq!(index.document_count(), 2);
    let hits = index.search(NEEDLE, 10);
    assert!(
        hits.iter()
            .any(|r| r.file_path.ends_with("src/bin/tool.rs")),
        "BM25 must index src/bin/tool.rs: {hits:?}"
    );
    assert!(hits
        .iter()
        .all(|r| !r.file_path.to_string_lossy().contains("node_modules")));
}

#[test]
fn enriched_regex_total_files_searched_matches_walk() {
    let tmp = fixture();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::Regex(NEEDLE.to_string()),
    };
    let report = enriched_search(NEEDLE, tmp.path(), Language::Rust, options).unwrap();
    let files: HashSet<_> = report.results.iter().map(|r| r.file.clone()).collect();
    assert!(
        files.iter().any(|f| f.ends_with("src/bin/tool.rs")),
        "enriched regex must find src/bin/tool.rs: {files:?}"
    );
    // Searched: src/lib.rs + src/bin/tool.rs. The unfiltered walk also counted
    // node_modules/dep.rs (3), overcounting.
    assert_eq!(report.total_files_searched, 2);
    assert_eq!(report.total_results, report.results.len());
}

/// No `src/bin` here, so this isolates the count: the old unfiltered walk
/// counted node_modules/dep.rs too (2); the filtered walk counts only lib.rs (1).
#[test]
fn enriched_regex_count_excludes_skipped_dirs() {
    let tmp = tempfile::tempdir().unwrap();
    write(
        tmp.path(),
        "src/lib.rs",
        &format!("fn a() {{ let {NEEDLE} = 0; }}\n"),
    );
    write(
        tmp.path(),
        "node_modules/dep.rs",
        &format!("fn dep() {{ let {NEEDLE} = 2; }}\n"),
    );
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::Regex(NEEDLE.to_string()),
    };
    let report = enriched_search(NEEDLE, tmp.path(), Language::Rust, options).unwrap();
    assert_eq!(report.total_files_searched, 1);
    assert_eq!(report.total_results, report.results.len());
}
