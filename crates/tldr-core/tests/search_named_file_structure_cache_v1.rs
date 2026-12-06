//! search-named-file-parity-v1 (TRDD-90PAM0Z3): a file NAMED as the search root,
//! searched with a structure cache, gives the cards the uncached search gives.
//!
//! Reachability: `enriched_search_with_structure_cache` and `read_structure_cache`
//! have no caller outside tests and `examples/structure_cache_bench.rs` (the CLI,
//! the CLI daemon, the tldr-daemon crate and MCP never pass a structure cache), so
//! only a library consumer can reach this path. A single-file root has the EMPTY
//! relative path as its document id, which no structure cache holds: the lookup
//! misses and the file must fall back to a live parse (with its shebang language),
//! not turn into one module card.

use tempfile::TempDir;
use tldr_core::{
    enriched_search, enriched_search_with_structure_cache, get_code_structure,
    read_structure_cache, write_structure_cache, EnrichedSearchOptions, Language, SearchMode,
};

const PY_SCRIPT: &str =
    "#!/usr/bin/env python3\n\ndef NEEDLE_helper(x):\n    return x + 1\n\ndef other():\n    return 2\n";

fn opts(mode: SearchMode) -> EnrichedSearchOptions {
    EnrichedSearchOptions {
        top_k: 10,
        include_callgraph: false,
        search_mode: mode,
    }
}

fn card_names(report: &tldr_core::EnrichedSearchReport) -> Vec<String> {
    report
        .results
        .iter()
        .map(|r| format!("{}:{}", r.name, r.kind))
        .collect()
}

/// BM25 and regex, with and without a structure cache of the containing project:
/// the same cards, and the function card is there.
#[test]
fn named_extensionless_script_with_a_structure_cache_matches_uncached() {
    let dir = TempDir::new().expect("tempdir");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("mkdir");
    std::fs::write(project.join("a.py"), "def a():\n    return 1\n").expect("write a.py");
    let script = project.join("tool");
    std::fs::write(&script, PY_SCRIPT).expect("write script");

    let structure = get_code_structure(&project, Language::Python, 0, None).expect("structure");
    let cache_path = dir.path().join("structure.json");
    write_structure_cache(&structure, &cache_path).expect("write cache");
    let lookup = read_structure_cache(&cache_path).expect("read cache");

    for (label, query, mode) in [
        ("bm25 exact name", "NEEDLE_helper", SearchMode::Bm25),
        ("bm25 part of a name", "helper", SearchMode::Bm25),
        (
            "regex",
            "NEEDLE_helper",
            SearchMode::Regex("NEEDLE_helper".to_string()),
        ),
    ] {
        let uncached = enriched_search(query, &script, Language::Python, opts(mode.clone()))
            .expect("uncached search");
        let cached = enriched_search_with_structure_cache(
            query,
            &script,
            Language::Python,
            opts(mode),
            &lookup,
        )
        .expect("cached search");
        let names = card_names(&uncached);
        assert!(
            names.iter().any(|n| n == "NEEDLE_helper:function"),
            "{label}: uncached search must give the function card; got {names:?}"
        );
        assert_eq!(
            card_names(&cached),
            names,
            "{label}: cached and uncached cards must match"
        );
    }
}

/// TRDD-QLCVHO8W: the same with a Bash shebang script. Python code under a Python
/// default (the test above) passes with no shebang detection; here the language
/// reaches the parser as a hint, so the result depends on it. `tool` (no
/// extension, searched as Bash, as the CLI resolves it from the shebang) must give
/// the cards `tool.sh` gives, cached or not, and a WRONG hint (Python) must not:
/// that last assertion is what makes the test able to fail.
#[test]
fn named_bash_script_with_a_structure_cache_gets_the_bash_cards() {
    let dir = TempDir::new().expect("tempdir");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("mkdir");
    let text = "#!/bin/bash\nNEEDLE_fn() {\n  echo NEEDLE\n}\nNEEDLE_fn\n";
    let bare = project.join("tool");
    let with_ext = project.join("tool.sh");
    std::fs::write(&bare, text).expect("write tool");
    std::fs::write(&with_ext, text).expect("write tool.sh");

    // A structure cache of the project (it knows `tool.sh`, never the empty
    // relative path a single-file root uses).
    let structure = get_code_structure(&project, Language::Bash, 0, None).expect("structure");
    let cache_path = dir.path().join("structure.json");
    write_structure_cache(&structure, &cache_path).expect("write cache");
    let lookup = read_structure_cache(&cache_path).expect("read cache");

    let query = "NEEDLE_fn";
    let bash = |path: &std::path::Path| {
        enriched_search(query, path, Language::Bash, opts(SearchMode::Bm25)).expect("bash search")
    };
    let baseline = card_names(&bash(&with_ext));
    assert!(
        baseline.iter().any(|n| n == "NEEDLE_fn:function"),
        "baseline `tool.sh` must give the function card; got {baseline:?}"
    );
    assert_eq!(
        card_names(&bash(&bare)),
        baseline,
        "uncached: `tool` must give the cards `tool.sh` gives"
    );
    let cached = enriched_search_with_structure_cache(
        query,
        &bare,
        Language::Bash,
        opts(SearchMode::Bm25),
        &lookup,
    )
    .expect("cached search");
    assert_eq!(
        card_names(&cached),
        baseline,
        "cached: `tool` must give the cards `tool.sh` gives"
    );

    // Control: a Python hint on the same file gives different cards, so the
    // language does reach the parser and the equalities above are not vacuous.
    let wrong = enriched_search(query, &bare, Language::Python, opts(SearchMode::Bm25))
        .expect("python-hint search");
    assert_ne!(
        card_names(&wrong),
        baseline,
        "a Python hint must not give the Bash cards"
    );
}
