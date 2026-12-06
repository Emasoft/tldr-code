//! search-dangling-symlink-v1 (issue 28): a dangling symlink inside the walked
//! tree must not abort the whole search with a path-less `No such file or
//! directory (os error 2)`; the readable files still produce their hits. A
//! NAMED root that does not exist stays an error.
#![cfg(unix)]

use std::os::unix::fs::symlink;
use std::path::Path;

use tempfile::TempDir;
use tldr_core::search::text::{search, search_with_skips};
use tldr_core::{enriched_search, EnrichedSearchOptions, Language, SearchMode};

const NEEDLE: &str = "needle_issue28_marker";

/// a.js (needle) + broken.js -> missing target (dangling link, `.js` name).
fn fixture() -> TempDir {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.js"), format!("const {NEEDLE} = 1;\n")).unwrap();
    symlink(
        tmp.path().join("does_not_exist.js"),
        tmp.path().join("broken.js"),
    )
    .unwrap();
    tmp
}

#[test]
fn regex_search_survives_dangling_symlink() {
    let tmp = fixture();
    let exts: std::collections::HashSet<String> = [".js".to_string()].into_iter().collect();
    let results = search(NEEDLE, tmp.path(), Some(&exts), 0, 100, 100, None)
        .expect("a dangling symlink must not abort the search");
    assert_eq!(results.len(), 1, "exactly the a.js hit: {results:?}");
    assert!(results[0].file.ends_with("a.js"), "{results:?}");
}

#[test]
fn enriched_regex_survives_dangling_symlink() {
    let tmp = fixture();
    let options = EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::Regex(NEEDLE.to_string()),
    };
    let report = enriched_search(NEEDLE, tmp.path(), Language::JavaScript, options)
        .expect("a dangling symlink must not abort the enriched search");
    assert!(
        report.results.iter().any(|r| r.file.ends_with("a.js")),
        "a.js must be found: {:?}",
        report.results
    );
    assert_eq!(report.total_results, report.results.len());
}

#[test]
fn missing_named_root_is_still_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let missing: &Path = &tmp.path().join("nope.js");
    assert!(search(NEEDLE, missing, None, 0, 100, 100, None).is_err());
}

#[test]
fn regex_search_survives_dir_symlink_and_symlink_loop() {
    let tmp = fixture();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    // `.js`-named symlink to a directory (EISDIR on read) and a 2-link loop (ELOOP).
    symlink(tmp.path().join("sub"), tmp.path().join("dirlink.js")).unwrap();
    symlink(tmp.path().join("loop2.js"), tmp.path().join("loop1.js")).unwrap();
    symlink(tmp.path().join("loop1.js"), tmp.path().join("loop2.js")).unwrap();
    let exts: std::collections::HashSet<String> = [".js".to_string()].into_iter().collect();
    let results = search(NEEDLE, tmp.path(), Some(&exts), 0, 100, 100, None)
        .expect("unreadable symlinks must not abort the search");
    assert_eq!(results.len(), 1, "exactly the a.js hit: {results:?}");
}

fn regex_options() -> EnrichedSearchOptions {
    EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: SearchMode::Regex(NEEDLE.to_string()),
    }
}

#[test]
fn search_with_skips_names_the_dangling_link() {
    let tmp = fixture();
    let exts: std::collections::HashSet<String> = [".js".to_string()].into_iter().collect();
    let (matches, warnings) =
        search_with_skips(NEEDLE, tmp.path(), Some(&exts), 0, 100, 100, None).unwrap();
    assert_eq!(matches.len(), 1, "{matches:?}");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with("Skipped ") && warnings[0].contains("broken.js"),
        "{warnings:?}"
    );
}

#[test]
fn enriched_regex_reports_dangling_link_in_warnings() {
    let tmp = fixture();
    let report =
        enriched_search(NEEDLE, tmp.path(), Language::JavaScript, regex_options()).unwrap();
    assert!(
        report.warnings.iter().any(|w| w.contains("broken.js")),
        "dangling link must be named in warnings: {:?}",
        report.warnings
    );
    assert!(report.files_skipped >= 1, "{}", report.files_skipped);
    assert_eq!(report.total_results, report.results.len());
    // Count consistency: the skipped link is NOT a searched file, so the one
    // readable file is the whole searched count and nothing is counted twice.
    assert_eq!(report.total_files_searched, 1, "{report:?}");
    assert_eq!(report.files_skipped, 1, "{report:?}");
    let json = serde_json::to_value(&report).unwrap();
    assert!(json["warnings"].is_array(), "{json}");
}

#[test]
fn clean_tree_omits_warnings_and_files_skipped_from_json() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.js"), format!("const {NEEDLE} = 1;\n")).unwrap();
    let report =
        enriched_search(NEEDLE, tmp.path(), Language::JavaScript, regex_options()).unwrap();
    let json = serde_json::to_value(&report).unwrap();
    assert!(json.get("warnings").is_none(), "{json}");
    assert!(json.get("files_skipped").is_none(), "{json}");
    // Older daemon payloads (no such fields) still deserialize.
    let mut old = json.clone();
    old.as_object_mut().unwrap().remove("warnings");
    let back: tldr_core::EnrichedSearchReport = serde_json::from_value(old).unwrap();
    assert!(back.warnings.is_empty() && back.files_skipped == 0);
}

#[test]
fn named_binary_root_yields_binary_file_warning() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("blob.js");
    std::fs::write(&bin, b"\x00\x01\x02 needle_issue28_marker \x00\xff").unwrap();
    let report = enriched_search(NEEDLE, &bin, Language::JavaScript, regex_options()).unwrap();
    assert!(report.results.is_empty(), "{report:?}");
    assert!(
        report.warnings.iter().any(|w| w.contains("binary file")),
        "{:?}",
        report.warnings
    );
    assert_eq!(report.files_skipped, 1);
    assert_eq!(report.total_files_searched, 0, "binary root not counted");
}

#[test]
fn skip_warnings_are_capped_at_50_with_true_total() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.js"), format!("const {NEEDLE} = 1;\n")).unwrap();
    for i in 0..60 {
        // Invalid UTF-8 (0xff 0xfe), no NUL: read_to_string fails InvalidData.
        std::fs::write(tmp.path().join(format!("bad{i:02}.js")), b"\xff\xfe\xfd").unwrap();
    }
    let report =
        enriched_search(NEEDLE, tmp.path(), Language::JavaScript, regex_options()).unwrap();
    assert_eq!(report.files_skipped, 60, "true total, not the capped list");
    assert_eq!(report.warnings.len(), 50, "{:?}", report.warnings);
    assert_eq!(
        report.warnings.last().map(String::as_str),
        Some("... and 11 more skipped files")
    );
    assert!(report.warnings[0].contains("not valid UTF-8"));
    assert_eq!(report.total_files_searched, 1, "skipped files not counted");
}

#[test]
fn walk_error_on_unreadable_dir_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.js"), format!("const {NEEDLE} = 1;\n")).unwrap();
    let locked = tmp.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // The locked dir must really be unreadable, else the test proves nothing.
    let readable = std::fs::read_dir(&locked).is_ok();
    let exts: std::collections::HashSet<String> = [".js".to_string()].into_iter().collect();
    let result = search_with_skips(NEEDLE, tmp.path(), Some(&exts), 0, 100, 100, None);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (matches, warnings) = result.unwrap();
    assert_eq!(matches.len(), 1, "{matches:?}");
    if readable {
        eprintln!("skipping: mode-000 directory is still readable (running as root?)");
        return;
    }
    assert!(
        warnings.iter().any(|w| w.contains("locked")),
        "unreadable dir must be named: {warnings:?}"
    );
}

#[test]
fn enriched_count_excludes_dir_symlink_and_loop_skips() {
    let tmp = fixture();
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    symlink(tmp.path().join("sub"), tmp.path().join("dirlink.js")).unwrap();
    symlink(tmp.path().join("loop2.js"), tmp.path().join("loop1.js")).unwrap();
    symlink(tmp.path().join("loop1.js"), tmp.path().join("loop2.js")).unwrap();
    let report =
        enriched_search(NEEDLE, tmp.path(), Language::JavaScript, regex_options()).unwrap();
    // broken.js, dirlink.js, loop1.js, loop2.js skipped; only a.js searched.
    assert_eq!(report.files_skipped, 4, "{report:?}");
    assert_eq!(report.total_files_searched, 1, "{report:?}");
}
