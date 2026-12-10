//! search-all-text-v1 (TRDD-55TNC6W0): a folder search takes every textual file
//! whatever its extension. Files are selected by content: a binary file (NUL
//! bytes) and a FIFO are skipped, a non-UTF-8 text file (Latin-1) is searched.
//! `--lang X` keeps the extension list of X, widened with its sibling spellings.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// Names a folder search must take, each holding one NEEDLE line.
const TEXT_NAMES: &[&str] = &[
    "a.py",
    "a.pyi",
    "a.json",
    "a.jsonl",
    "a.ndjson",
    "a.jsonc",
    "a.json5",
    "a.mdx",
    "a.zsh",
    "a.sql",
    "a.ddl",
    "a.ini",
    "a.cfg",
    "a.conf",
    "a.env",
    "a.properties",
    "a.rst",
    "a.proto",
    "a.diff",
    "a.patch",
    "a.out",
    "a.lock",
    "a.ipynb",
    "a.tf",
    "a.gradle",
    "a.vue",
    "a.svelte",
    "a.dart",
    "a.zig",
    "a.r",
    "a.jl",
    "a.ps1",
    "a.bat",
    "a.cmake",
    "a.graphql",
    "a.plist",
    "a.sty",
    "a.cls",
    "a.bib",
    "a.bst",
    "a.ltx",
    "a.dtx",
    "a.def",
    "a.fd",
    "a.clo",
    "a.aux",
    "a.obscure",
    "Dockerfile",
    "Makefile",
    "LICENSE",
    "latexmkrc",
];

fn tldr_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tldr"))
}

/// Runs tldr with `args` (which end in `-f json`); returns the JSON report and exit code.
fn run_json(args: &[&str]) -> (serde_json::Value, Option<i32>) {
    let out = Command::new(tldr_bin())
        .args(args)
        .output()
        .expect("failed to execute tldr binary");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let v: serde_json::Value =
        serde_json::from_str(&stdout).expect("tldr stdout must be a JSON report");
    (v, out.status.code())
}

/// Regex search of `target` for NEEDLE with `extra` args, as JSON.
fn search_json(target: &Path, extra: &[&str]) -> (serde_json::Value, Option<i32>) {
    let mut args = vec!["search", "--regex", "NEEDLE", target.to_str().unwrap()];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["-f", "json"]);
    run_json(&args)
}

/// Sorted, de-duplicated file names of the result cards.
fn result_files(v: &serde_json::Value) -> Vec<String> {
    let mut files: Vec<String> = v["results"]
        .as_array()
        .expect("results array")
        .iter()
        .map(|r| {
            Path::new(r["file"].as_str().expect("file"))
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    files.sort();
    files.dedup();
    files
}

/// Asserts that every name in `names` is among the result files of `v`.
fn assert_names_found(label: &str, names: &[&str], v: &serde_json::Value) {
    let found = result_files(v);
    for &name in names {
        assert!(
            found.iter().any(|f| f == name),
            "{label}: {name} must be searched; found {found:?}; report: {v}"
        );
    }
}

#[test]
fn folder_regex_search_finds_every_text_format() {
    let tmp = TempDir::new().unwrap();
    for &name in TEXT_NAMES {
        std::fs::write(tmp.path().join(name), "NEEDLE\n").unwrap();
    }
    std::fs::write(tmp.path().join("blob.bin"), b"NEEDLE\0\0\0").unwrap();
    // A FIFO with no writer blocks whoever opens it: the walk must not.
    #[cfg(unix)]
    assert!(Command::new("mkfifo")
        .arg(tmp.path().join("pipe"))
        .status()
        .unwrap()
        .success());
    let dir = tmp.path().to_str().unwrap();

    let (regex, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "regex: exit code");
    assert_names_found("regex", TEXT_NAMES, &regex);
    assert!(
        !result_files(&regex)
            .iter()
            .any(|f| f == "blob.bin" || f == "pipe"),
        "regex: a binary file and a FIFO must not be searched; report: {regex}"
    );
    assert_eq!(
        regex["total_files_searched"].as_u64(),
        Some(TEXT_NAMES.len() as u64),
        "regex: report: {regex}"
    );

    // Ranked (default) and --hybrid select the same files by content when --lang is absent.
    let (ranked, code) = run_json(&[
        "search",
        "NEEDLE",
        dir,
        "--no-callgraph",
        "-k",
        "0",
        "-f",
        "json",
    ]);
    assert_eq!(code, Some(0), "ranked: exit code");
    assert_names_found("ranked", TEXT_NAMES, &ranked);

    let (hybrid, code) = run_json(&[
        "search",
        "NEEDLE",
        "--hybrid",
        "NEEDLE",
        dir,
        "--no-callgraph",
        "-k",
        "0",
        "-f",
        "json",
    ]);
    assert_eq!(code, Some(0), "hybrid: exit code");
    assert_names_found("hybrid", TEXT_NAMES, &hybrid);
}

/// `--lang json` takes the JSON sibling spellings, in regex and BM25 alike.
#[test]
fn lang_json_includes_json_lines_variants() {
    let names: &[&str] = &["a.json", "a.jsonl", "a.ndjson", "a.jsonc", "a.json5"];
    let tmp = TempDir::new().unwrap();
    for &name in names {
        std::fs::write(tmp.path().join(name), "NEEDLE\n").unwrap();
    }
    let dir = tmp.path().to_str().unwrap();

    let (regex, code) = search_json(tmp.path(), &["--lang", "json", "--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "regex: exit code");
    assert_names_found("regex --lang json", names, &regex);

    let (bm25, code) = run_json(&[
        "search",
        "NEEDLE",
        dir,
        "--lang",
        "json",
        "--no-callgraph",
        "-k",
        "0",
        "-f",
        "json",
    ]);
    assert_eq!(code, Some(0), "bm25: exit code");
    assert_names_found("bm25 --lang json", names, &bm25);
}

/// A large text file whose 3-byte character straddles the 64 KiB sniff cut is
/// not binary: it is searched.
#[test]
fn large_non_ascii_text_is_not_binary() {
    let tmp = TempDir::new().unwrap();
    let mut content = b"NEEDLE\n".to_vec();
    content.extend("é".repeat(40000).as_bytes());
    std::fs::write(tmp.path().join("big.obscure"), &content).unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    assert_names_found("big.obscure", &["big.obscure"], &v);
}

/// A Latin-1 (non-UTF-8) text file is searched in a folder search, not dropped.
#[test]
fn latin1_text_file_is_searched() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("latin1.tex"), b"caf\xe9 NEEDLE\n").unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    assert_names_found("latin1.tex", &["latin1.tex"], &v);
}

/// UTF-32 text in both byte orders is found by a folder search, without `--lang`.
#[test]
fn utf32_text_is_found_in_both_byte_orders() {
    let tmp = TempDir::new().unwrap();
    let mut le = vec![0xFF, 0xFE, 0x00, 0x00];
    let mut be = vec![0x00, 0x00, 0xFE, 0xFF];
    for c in "NEEDLE\n".chars() {
        le.extend_from_slice(&(c as u32).to_le_bytes());
        be.extend_from_slice(&(c as u32).to_be_bytes());
    }
    std::fs::write(tmp.path().join("utf32le.obscure"), &le).unwrap();
    std::fs::write(tmp.path().join("utf32be.obscure"), &be).unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    assert_names_found("utf32", &["utf32le.obscure", "utf32be.obscure"], &v);
}

/// A file that begins with a binary signature and is not UTF-8 is binary: skipped.
#[test]
fn magic_prefixed_binary_is_skipped() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.obscure"), "NEEDLE\n").unwrap();
    std::fs::write(tmp.path().join("pic.obscure"), b"GIF8\xff\xfe NEEDLE\n").unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    assert!(
        !result_files(&v).iter().any(|f| f == "pic.obscure"),
        "report: {v}"
    );
}

/// A text file that begins like a PDF is text, not binary.
#[test]
fn text_file_starting_with_pdf_magic_is_searched() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("notes.tex"), b"%PDF- notes NEEDLE\n").unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    assert_names_found("notes.tex", &["notes.tex"], &v);
}

/// A short UTF-16 file of odd length is broken: without `--lang` a folder search
/// names it in `warnings`, as it names a dangling link.
#[test]
fn broken_utf16_is_reported_without_lang() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.obscure"), "NEEDLE\n").unwrap();
    std::fs::write(tmp.path().join("broken.utf16"), b"\xff\xfe\xfd").unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    let warnings = v["warnings"].as_array().expect("warnings array; report");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("broken.utf16"))),
        "broken UTF-16 must be named in warnings; report: {v}"
    );
}

/// Wide (UTF-16LE with BOM), Latin-1 and large non-ASCII text files in one folder
/// are all searched; the large ones put bad or multibyte bytes across the sniff cut.
#[test]
fn wide_latin1_and_big_text_files_are_found() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("latin1.tex"), b"caf\xe9 NEEDLE\n").unwrap();
    let mut wide = vec![0xFF, 0xFE];
    for unit in "NEEDLE\n".encode_utf16() {
        wide.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(tmp.path().join("wide.txt"), &wide).unwrap();
    let mut big_utf8 = b"NEEDLE\n".to_vec();
    big_utf8.extend("é".repeat(40000).as_bytes());
    std::fs::write(tmp.path().join("big_utf8.obscure"), &big_utf8).unwrap();
    let mut big_latin1 = b"NEEDLE\n".to_vec();
    big_latin1.extend_from_slice(&[0xE9u8; 70000]);
    std::fs::write(tmp.path().join("big_latin1.obscure"), &big_latin1).unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    assert_names_found(
        "folder regex",
        &[
            "latin1.tex",
            "wide.txt",
            "big_utf8.obscure",
            "big_latin1.obscure",
        ],
        &v,
    );
}

/// A Latin-1 file named on the command line is searched, as in a folder search.
#[test]
fn latin1_named_file_is_searched() {
    let tmp = TempDir::new().unwrap();
    let target = tmp.path().join("latin1.tex");
    std::fs::write(&target, b"caf\xe9 NEEDLE\n").unwrap();
    let (v, code) = search_json(&target, &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    assert_eq!(v["total_files_searched"].as_u64(), Some(1), "report: {v}");
    assert_names_found("named latin1.tex", &["latin1.tex"], &v);
}

/// Without `--lang`, a dangling link in a folder is still named in `warnings`:
/// all-text selection does not hide a link it cannot read (issue 28).
#[cfg(unix)]
#[test]
fn dangling_link_in_folder_is_reported_without_lang() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.obscure"), "NEEDLE\n").unwrap();
    std::os::unix::fs::symlink(
        tmp.path().join("gone.obscure"),
        tmp.path().join("broken.obscure"),
    )
    .unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    let warnings = v["warnings"].as_array().expect("warnings array; report");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("broken.obscure"))),
        "dangling link must be named in warnings; report: {v}"
    );
}

/// Ranked (default) search without `--lang` also names a dangling link in
/// `warnings`: the BM25 walk reports a file it cannot read (issue 28).
#[cfg(unix)]
#[test]
fn dangling_link_is_reported_in_ranked_mode() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.obscure"), "NEEDLE\n").unwrap();
    std::os::unix::fs::symlink(
        tmp.path().join("gone.obscure"),
        tmp.path().join("broken.obscure"),
    )
    .unwrap();
    let dir = tmp.path().to_str().unwrap();
    let (v, code) = run_json(&[
        "search",
        "NEEDLE",
        dir,
        "--no-callgraph",
        "-k",
        "0",
        "-f",
        "json",
    ]);
    assert_eq!(code, Some(0), "exit code");
    let warnings = v["warnings"].as_array().expect("warnings array; report");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("broken.obscure"))),
        "ranked: dangling link must be named in warnings; report: {v}"
    );
}

/// `--hybrid` without `--lang` also names a dangling link in `warnings`: its
/// regex half walks every textual file, as the regex search does (issue 28).
#[cfg(unix)]
#[test]
fn dangling_link_is_reported_in_hybrid_mode() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.obscure"), "NEEDLE\n").unwrap();
    std::os::unix::fs::symlink(
        tmp.path().join("gone.obscure"),
        tmp.path().join("broken.obscure"),
    )
    .unwrap();
    let dir = tmp.path().to_str().unwrap();
    let (v, code) = run_json(&[
        "search",
        "NEEDLE",
        "--hybrid",
        "NEEDLE",
        dir,
        "--no-callgraph",
        "-k",
        "0",
        "-f",
        "json",
    ]);
    assert_eq!(code, Some(0), "exit code");
    let warnings = v["warnings"].as_array().expect("warnings array; report");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("broken.obscure"))),
        "hybrid: dangling link must be named in warnings; report: {v}"
    );
}

/// A symlink to a directory in a folder search is listed as skipped and is not
/// counted as a searched file (the directory holds no text).
#[cfg(unix)]
#[test]
fn symlink_to_directory_is_skipped_not_searched() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.obscure"), "NEEDLE\n").unwrap();
    std::fs::create_dir(tmp.path().join("empty_dir")).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("empty_dir"), tmp.path().join("linkdir")).unwrap();
    let (v, code) = search_json(tmp.path(), &["--no-callgraph", "-k", "0"]);
    assert_eq!(code, Some(0), "exit code");
    assert_eq!(v["total_files_searched"].as_u64(), Some(1), "report: {v}");
    assert_eq!(v["files_skipped"].as_u64(), Some(1), "report: {v}");
    let warnings = v["warnings"].as_array().expect("warnings array; report");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("linkdir"))),
        "symlink to a directory must be named in warnings; report: {v}"
    );
}
