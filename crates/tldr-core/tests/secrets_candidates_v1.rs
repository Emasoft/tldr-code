//! TRDD-S9RDV4P2: which files `scan_secrets` opens in a folder.
//!
//! The candidate rule was `Path::extension()` against a short list, which is
//! `None` for `.env`, `Some("local")` for `.env.local`, and `None` for a
//! `Dockerfile` or a key file, so the files that most often hold keys were never
//! opened. The rule is now by extension (more of them), by well-known file name,
//! and by shebang for an extensionless script; `.git` is never entered. A key
//! file and a lock file run every pattern but never the entropy rule, so a
//! certificate or an integrity hash is not a finding.
//!
//! Every secret-shaped string is built at run time: no realistic secret sits in
//! this source.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;
use tldr_core::security::secrets::scan_secrets;

fn aws_key() -> String {
    format!("AKIA{}", "Q7".repeat(8))
}

fn private_key_header() -> String {
    ["-----BEGIN", " RSA PRIVATE", " KEY-----"].concat()
}

/// 86 pseudo-random base64-alphabet characters, deterministic.
fn integrity_hash() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut state: u32 = 12345;
    let body: String = (0..86)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            ALPHABET[((state >> 16) as usize) % ALPHABET.len()] as char
        })
        .collect();
    format!("sha512-{body}")
}

fn write(dir: &Path, rel: &str, body: &[u8]) {
    let file = dir.join(rel);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).expect("mkdir");
    }
    std::fs::write(file, body).expect("write fixture");
}

fn scan(dir: &Path) -> Value {
    let report = scan_secrets(dir, 4.5, false, None).expect("scan");
    serde_json::to_value(&report).expect("serializes")
}

/// File names (relative to `dir`) that carry a finding of `pattern`.
fn files_with(report: &Value, dir: &Path, pattern: &str) -> BTreeSet<String> {
    report["findings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|f| f["pattern"] == pattern)
                .filter_map(|f| f["file"].as_str())
                .map(|f| {
                    Path::new(f)
                        .strip_prefix(dir)
                        .unwrap_or(Path::new(f))
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Dotenv files, well-known credential files, more source extensions and
/// extensionless shebang scripts are opened.
#[test]
fn files_that_commonly_hold_keys_are_opened() {
    let tmp = TempDir::new().expect("tempdir");
    let key = aws_key();
    let names = [
        ".env",
        ".env.local",
        ".env.production",
        ".envrc",
        ".npmrc",
        ".netrc",
        "_netrc",
        ".pypirc",
        ".pgpass",
        ".git-credentials",
        ".aws/credentials",
        "Dockerfile",
        "Dockerfile.prod",
        "app.dockerfile",
        "main.tf",
        "prod.tfvars",
        "app.ini",
        "A.kt",
        "B.swift",
        "C.cs",
        "D.scala",
    ];
    for name in names {
        write(tmp.path(), name, format!("KEY={key}\n").as_bytes());
    }
    write(
        tmp.path(),
        "deploy",
        format!("#!/bin/sh\nexport KEY={key}\n").as_bytes(),
    );
    let report = scan(tmp.path());
    let found = files_with(&report, tmp.path(), "AWS Access Key");
    let mut expected: BTreeSet<String> = names.iter().map(|n| n.to_string()).collect();
    expected.insert("deploy".to_string());
    assert_eq!(found, expected, "{report}");
    assert_eq!(report["files_scanned"], expected.len(), "{report}");
}

/// What is not a candidate stays out: prose, images, an extensionless file with
/// no shebang, `.gitignore`, a public key.
#[test]
fn other_files_are_still_not_opened() {
    let tmp = TempDir::new().expect("tempdir");
    let key = aws_key();
    for name in [
        "notes.txt",
        "README.md",
        "Makefile",
        "LICENSE",
        ".gitignore",
        "id_rsa.pub",
        "a.png",
    ] {
        write(tmp.path(), name, format!("KEY={key}\n").as_bytes());
    }
    let report = scan(tmp.path());
    assert_eq!(report["files_scanned"], 0, "{report}");
    assert!(
        report["findings"].as_array().is_some_and(Vec::is_empty),
        "{report}"
    );
}

/// `.git` internals are never entered, whatever their names.
#[test]
fn git_internals_stay_out() {
    let tmp = TempDir::new().expect("tempdir");
    let key = aws_key();
    write(
        tmp.path(),
        ".git/hooks/pre-commit",
        format!("#!/bin/sh\nKEY={key}\n").as_bytes(),
    );
    write(
        tmp.path(),
        ".git/data.json",
        format!("{{\"k\": \"{key}\"}}\n").as_bytes(),
    );
    write(tmp.path(), ".git/config", format!("KEY={key}\n").as_bytes());
    write(tmp.path(), "ok.py", format!("KEY = \"{key}\"\n").as_bytes());
    let report = scan(tmp.path());
    assert_eq!(report["files_scanned"], 1, "{report}");
    let found = files_with(&report, tmp.path(), "AWS Access Key");
    assert_eq!(found, BTreeSet::from(["ok.py".to_string()]), "{report}");
}

/// A key file finds a private key; a certificate is not a finding (no pattern
/// matches it, and the entropy rule is off); a binary (DER) key is skipped
/// silently, not listed as a failure.
#[test]
fn key_files_find_private_keys_and_skip_certificates_and_der() {
    let tmp = TempDir::new().expect("tempdir");
    let header = private_key_header();
    for name in ["id_rsa", "id_ed25519", "server.pem", "tls.key"] {
        write(
            tmp.path(),
            name,
            format!("{header}\nMIIEowIBAAKCAQEA\n").as_bytes(),
        );
    }
    // The PKCS#8 encrypted form carries a different header word.
    write(
        tmp.path(),
        "enc.pem",
        format!(
            "{}\nMIIFHDBOBgkqhkiG9w0BBQ0w\n",
            header.replace("RSA ", "ENCRYPTED ")
        )
        .as_bytes(),
    );
    // A certificate with a quoted high-entropy line: the entropy rule does not
    // apply to a key file, and no pattern matches a certificate.
    let cert_line = integrity_hash().replace("sha512-", "");
    write(
        tmp.path(),
        "ca.pem",
        format!("-----BEGIN CERTIFICATE-----\n\"{cert_line}\"\n-----END CERTIFICATE-----\n")
            .as_bytes(),
    );
    // Binary DER keys, one with NUL bytes and one without.
    write(
        tmp.path(),
        "der_nul.key",
        b"\x30\x82\x04\xa4\x00\x00\x01\x02",
    );
    write(tmp.path(), "der_plain.key", b"\x30\x82\xff\xfe\xfd\xfc");
    let report = scan(tmp.path());
    assert_eq!(
        files_with(&report, tmp.path(), "Private Key"),
        BTreeSet::from([
            "id_ed25519".to_string(),
            "id_rsa".to_string(),
            "enc.pem".to_string(),
            "server.pem".to_string(),
            "tls.key".to_string()
        ]),
        "{report}"
    );
    assert_eq!(
        report["findings"].as_array().map_or(0, Vec::len),
        5,
        "no other finding from these key files (the entropy rule is off): {report}"
    );
    assert!(report.get("files_skipped").is_none(), "{report}");
    assert!(report.get("warnings").is_none(), "{report}");
}

/// A lock file never answers to the entropy rule (its integrity hashes are not
/// secrets), but a specific pattern still applies; the same line in another
/// JSON file is still a High Entropy finding (the rule is not off globally).
#[test]
fn lock_files_do_not_answer_to_the_entropy_rule() {
    let tmp = TempDir::new().expect("tempdir");
    let integrity = format!("      \"integrity\": \"{}\",\n", integrity_hash());
    write(tmp.path(), "package-lock.json", integrity.as_bytes());
    write(tmp.path(), "pnpm-lock.yaml", integrity.as_bytes());
    write(tmp.path(), "config.json", integrity.as_bytes());
    let report = scan(tmp.path());
    assert_eq!(
        files_with(&report, tmp.path(), "High Entropy"),
        BTreeSet::from(["config.json".to_string()]),
        "{report}"
    );
    // A real pattern in a lock file is still found.
    write(
        tmp.path(),
        "package-lock.json",
        format!("\"resolved\": \"{}\"\n", aws_key()).as_bytes(),
    );
    let report = scan(tmp.path());
    assert!(
        files_with(&report, tmp.path(), "AWS Access Key").contains("package-lock.json"),
        "{report}"
    );
}

/// Ordinary dotenv, Dockerfile and ini content is not a finding: the newly
/// opened files do not flood the report.
#[test]
fn ordinary_settings_are_quiet() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        ".env",
        b"DEBUG=true\nPORT=8080\nDATABASE_URL=sqlite:///db.sqlite3\nREDIS_URL=redis://localhost:6379/0\nSECRET_KEY=${SECRET_KEY}\nAPI_URL=\"https://api.example.com/v1/items\"\n",
    );
    write(
        tmp.path(),
        "Dockerfile",
        b"FROM python:3.12-slim\nRUN pip install -r requirements.txt\nENV PATH=\"/usr/local/bin:$PATH\"\nCMD [\"python\", \"app.py\"]\n",
    );
    write(
        tmp.path(),
        "app.ini",
        b"[server]\nhost = 0.0.0.0\nport = 8000\nlog_level = info\n",
    );
    write(
        tmp.path(),
        "main.tf",
        b"resource \"aws_s3_bucket\" \"b\" {\n  bucket = \"my-example-bucket-name\"\n}\n",
    );
    let report = scan(tmp.path());
    assert_eq!(report["files_scanned"], 4, "{report}");
    assert!(
        report["findings"].as_array().is_some_and(Vec::is_empty),
        "{report}"
    );
}
/// The same tree scanned twice gives byte-identical output, in path order.
#[test]
fn the_scan_is_deterministic() {
    let tmp = TempDir::new().expect("tempdir");
    let key = aws_key();
    for name in [
        ".env",
        ".env.local",
        "Dockerfile",
        "a.py",
        "z/deploy",
        "m/.npmrc",
    ] {
        write(
            tmp.path(),
            name,
            format!("#!/bin/sh\nKEY={key}\n").as_bytes(),
        );
    }
    let first = scan(tmp.path());
    let second = scan(tmp.path());
    assert_eq!(first.to_string(), second.to_string());
    let files: Vec<&str> = first["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter_map(|f| f["file"].as_str())
        .collect();
    let mut sorted = files.clone();
    sorted.sort_unstable();
    assert_eq!(files, sorted, "findings follow path order");
}

/// A single named file is scanned whatever its name.
#[test]
fn a_named_dotenv_file_is_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        ".env",
        format!("KEY={}\n", aws_key()).as_bytes(),
    );
    let report = scan(&tmp.path().join(".env"));
    assert_eq!(report["files_scanned"], 1, "{report}");
    assert_eq!(
        report["findings"].as_array().map_or(0, Vec::len),
        1,
        "{report}"
    );
}

/// Only the part below the scanned folder decides whether a file is a test
/// file: a project that lives under `/x/latest/` or `/x/mock-api/` is scanned.
#[test]
fn the_scanned_folders_own_path_never_marks_a_file_as_test() {
    let tmp = TempDir::new().expect("tempdir");
    let key = aws_key();
    write(
        tmp.path(),
        "latest/a.py",
        format!("KEY = \"{key}\"\n").as_bytes(),
    );
    write(
        tmp.path(),
        "mock-api/b.py",
        format!("KEY = \"{key}\"\n").as_bytes(),
    );
    write(
        tmp.path(),
        "contest_x.py",
        format!("KEY = \"{key}\"\n").as_bytes(),
    );
    let report = scan(tmp.path());
    assert_eq!(
        files_with(&report, tmp.path(), "AWS Access Key"),
        BTreeSet::from([
            "latest/a.py".to_string(),
            "contest_x.py".to_string(),
            // below the scanned folder, `mock` still marks a test helper
        ]),
        "{report}"
    );
    for sub in ["latest", "mock-api"] {
        let root = tmp.path().join(sub);
        let report = scan(&root);
        assert_eq!(report["files_scanned"], 1, "{sub}: {report}");
    }
}

/// Test, spec, fixture and mock files stay skipped by default; the match for
/// `test` and `spec` starts at a path or word boundary. `tests/` keeps the
/// behaviour it had before (`test[_/]` never matched `tests/`): its files are
/// scanned unless the file name itself says test.
#[test]
fn test_files_below_the_root_stay_skipped() {
    let tmp = TempDir::new().expect("tempdir");
    let key = aws_key();
    let skipped = [
        "test/a.py",
        "test_x.py",
        "x_test.go",
        "x.test.js",
        "spec/a.py",
        "x_spec.rb",
        "x.spec.ts",
        "conftest.py",
        "fixtures/a.py",
        "mocks/a.py",
        "src/test/a.py",
        "tests/test_x.py",
    ];
    let scanned = [
        "latest/a.py",
        "contest_x.py",
        "prospec/a.py",
        "tests/helper.py",
    ];
    for name in skipped.iter().chain(scanned.iter()) {
        write(tmp.path(), name, format!("KEY = \"{key}\"\n").as_bytes());
    }
    let report = scan(tmp.path());
    let expected: BTreeSet<String> = scanned.iter().map(|n| n.to_string()).collect();
    assert_eq!(
        files_with(&report, tmp.path(), "AWS Access Key"),
        expected,
        "{report}"
    );
}

/// A key file runs every pattern (an access key in `aws.key` is found) but not
/// the entropy rule, which stays for source and config text.
#[test]
fn key_files_run_every_pattern_but_not_the_entropy_rule() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "aws.key",
        format!("KEY={}\nx = \"{}\"\n", aws_key(), integrity_hash()).as_bytes(),
    );
    write(
        tmp.path(),
        "same.py",
        format!("x = \"{}\"\n", integrity_hash()).as_bytes(),
    );
    let report = scan(tmp.path());
    assert_eq!(
        files_with(&report, tmp.path(), "AWS Access Key"),
        BTreeSet::from(["aws.key".to_string()]),
        "{report}"
    );
    assert_eq!(
        files_with(&report, tmp.path(), "High Entropy"),
        BTreeSet::from(["same.py".to_string()]),
        "{report}"
    );
}

/// A PEM with one Latin-1 byte in a comment is still scanned (lossily); a DER
/// key, with no PEM header, stays a silent skip.
#[test]
fn a_pem_with_a_stray_non_utf8_byte_is_still_scanned() {
    let tmp = TempDir::new().expect("tempdir");
    let mut pem = b"# caf\xe9 key\n".to_vec();
    pem.extend_from_slice(private_key_header().as_bytes());
    pem.extend_from_slice(b"\nMIIEowIBAAKCAQEA\n");
    write(tmp.path(), "latin1.pem", &pem);
    write(tmp.path(), "der.key", b"\x30\x82\xff\xfe\xfd\xfc");
    let report = scan(tmp.path());
    assert_eq!(
        files_with(&report, tmp.path(), "Private Key"),
        BTreeSet::from(["latin1.pem".to_string()]),
        "{report}"
    );
    assert_eq!(report["files_scanned"], 1, "{report}");
    assert!(report.get("files_skipped").is_none(), "{report}");
}

/// A key file that is neither UTF-8, PEM nor DER is listed as skipped.
#[test]
fn a_key_file_in_another_encoding_is_listed_as_skipped() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "latin1.key", b"caf\xe9 = 1\n");
    write(tmp.path(), "utf16.pem", b"\xff\xfea\x00b\x00");
    let report = scan(tmp.path());
    assert_eq!(report["files_skipped"], 2, "{report}");
}

/// A file name that is not UTF-8 is still a candidate by its extension.
#[cfg(target_os = "linux")]
#[test]
fn a_file_name_that_is_not_utf8_is_still_scanned() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = TempDir::new().expect("tempdir");
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.py");
    std::fs::write(tmp.path().join(name), format!("KEY = \"{}\"\n", aws_key()))
        .expect("write fixture");
    // Not serialized: a non-UTF-8 path cannot be turned into JSON.
    let report = scan_secrets(tmp.path(), 4.5, false, None).expect("scan");
    assert_eq!(report.files_scanned, 1);
    assert!(report
        .findings
        .iter()
        .any(|f| f.pattern == "AWS Access Key"));
}

/// An extensionless file that cannot be opened is listed as skipped, not
/// dropped without a word.
#[cfg(unix)]
#[test]
fn an_unreadable_extensionless_file_is_listed_as_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "deploy", b"#!/bin/sh\nexit 0\n");
    let file = tmp.path().join("deploy");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    // A reader with enough rights (root) opens it anyway: nothing to prove then.
    if std::fs::File::open(&file).is_ok() {
        return;
    }
    let report = scan(tmp.path());
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("restore");
    assert_eq!(report["files_skipped"], 1, "{report}");
    assert!(
        report["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("deploy") && w.contains("could not be read")),
        "{report}"
    );
}

/// The armored PGP private key block header is a Private Key finding.
#[test]
fn a_pgp_private_key_block_is_found() {
    let tmp = TempDir::new().expect("tempdir");
    let header = ["-----BEGIN PGP", " PRIVATE KEY", " BLOCK-----"].concat();
    write(
        tmp.path(),
        "pgp.pem",
        format!("{header}\nlQdGBF\n").as_bytes(),
    );
    write(
        tmp.path(),
        "pgp.py",
        format!("K = \"\"\"{header}\n\"\"\"\n").as_bytes(),
    );
    let report = scan(tmp.path());
    assert_eq!(
        files_with(&report, tmp.path(), "Private Key"),
        BTreeSet::from(["pgp.pem".to_string(), "pgp.py".to_string()]),
        "{report}"
    );
}

/// A folder whose only candidates are test files scans nothing: the report says
/// how many were left out and that `include_test` scans them. No warning when
/// at least one file was scanned, when `include_test` is set, or when the folder
/// had no candidate at all.
#[test]
fn an_all_test_folder_warns_that_candidates_were_left_out() {
    let tmp = TempDir::new().expect("tempdir");
    let key = aws_key();
    write(
        tmp.path(),
        "test/a.py",
        format!("KEY = \"{key}\"\n").as_bytes(),
    );
    write(
        tmp.path(),
        "test_b.py",
        format!("KEY = \"{key}\"\n").as_bytes(),
    );
    let report = scan(tmp.path());
    assert_eq!(report["files_scanned"], 0, "{report}");
    let warnings = report["warnings"].as_array().expect("one warning");
    assert_eq!(warnings.len(), 1, "{report}");
    let text = warnings[0].as_str().expect("text");
    assert!(
        text.contains(" 2 candidate file(s)") && text.contains("include_test"),
        "{report}"
    );
    // No file was unreadable, so none is counted as skipped.
    assert!(report.get("files_skipped").is_none(), "{report}");

    // `include_test` scans them: no warning.
    let all = scan_secrets(tmp.path(), 4.5, true, None).expect("scan");
    assert_eq!(all.files_scanned, 2);
    assert!(all.warnings.is_empty(), "{:?}", all.warnings);

    // At least one scanned file: no warning.
    write(tmp.path(), "ok.py", format!("KEY = \"{key}\"\n").as_bytes());
    let report = scan(tmp.path());
    assert_eq!(report["files_scanned"], 1, "{report}");
    assert!(report.get("warnings").is_none(), "{report}");

    // No candidate at all: no warning.
    let empty = TempDir::new().expect("tempdir");
    write(empty.path(), "notes.txt", b"hello\n");
    assert!(scan(empty.path()).get("warnings").is_none());
}
