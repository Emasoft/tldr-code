//! outline-no-fallback-v1: an outline format that yields no definitions stays
//! empty. The plain-text heading fallback must not run for such a file, because
//! it would print the file comment lines, secrets included.

use std::fs;

use tempfile::TempDir;
use tldr_core::{get_code_structure, Language};

#[test]
fn conf_outline_with_no_definitions_does_not_fall_back_to_headings() {
    assert_outline_format_stays_empty("a.conf");
}

#[test]
fn tfvars_outline_with_no_definitions_does_not_fall_back_to_headings() {
    assert_outline_format_stays_empty("a.tfvars");
}

fn assert_outline_format_stays_empty(filename: &str) {
    let dir =
        TempDir::new().unwrap_or_else(|e| panic!("outline-no-fallback-v1: tempdir failed: {e}")); // ubs:ignore - test helper: a panic fails the test
    let path = dir.path().join(filename);
    fs::write(&path, "# password fake-value\n")
        .unwrap_or_else(|e| panic!("outline-no-fallback-v1: failed to write {filename}: {e}")); // ubs:ignore - test helper: a panic fails the test
    let structure = get_code_structure(&path, Language::Text, 0, None).unwrap_or_else(|e| {
        panic!("outline-no-fallback-v1: extraction failed for {filename}: {e}") // ubs:ignore - test helper: a panic fails the test
    });
    assert_eq!(
        structure.files.len(),
        1,
        "outline-no-fallback-v1: {filename} produced no file structure"
    );
    assert!(
        structure.files[0].definitions.is_empty(),
        "outline-no-fallback-v1: {filename} produced {} definitions",
        structure.files[0].definitions.len()
    );
}
