//! TRDD-9LWUVMOU: a secrets scan that skipped files says so.
//!
//! `scan_secrets` swallowed an unreadable file (`if let Ok(..)`) and an
//! unreadable folder (`filter_map(|e| e.ok())`), so a scan that missed files
//! looked complete. The report now carries `files_skipped` and `warnings`
//! (additive: absent when nothing was skipped). A file that is binary is a
//! deliberate skip and is not listed; so is a file whose extension is not one
//! of the scanned text types.
//!
//! Assertions read the SERIALIZED report, the wire the MCP tool and the daemon
//! route hand to consumers.

use std::path::{Path, PathBuf};

use serde_json::Value;
use tempfile::TempDir;
use tldr_core::security::secrets::scan_secrets;

/// A secret-shaped string built at run time, so no realistic secret sits in the
/// source.
fn aws_key_line() -> String {
    format!("KEY = \"AKIA{}\"\n", "Q7".repeat(8))
}

fn write(dir: &Path, name: &str, body: &[u8]) -> PathBuf {
    let file = dir.join(name);
    std::fs::write(&file, body).expect("write fixture");
    file
}

fn scan(path: &Path) -> Value {
    let report = scan_secrets(path, 4.5, false, None).expect("scan");
    serde_json::to_value(&report).expect("serializes")
}

fn warnings_of(report: &Value) -> Vec<String> {
    report["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|w| w.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn count(report: &Value, key: &str) -> u64 {
    report[key].as_u64().unwrap_or(0)
}

/// Puts a path's mode back on drop, so a failed assertion cannot leave an
/// unreadable entry behind for the tempdir cleanup.
#[cfg(unix)]
struct RestoreMode(PathBuf, u32);

#[cfg(unix)]
impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

#[cfg(unix)]
fn lock(path: &Path, restore_to: u32) -> RestoreMode {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    RestoreMode(path.to_path_buf(), restore_to)
}

/// Nothing skipped: neither key appears (additive, absent when empty).
#[test]
fn a_complete_scan_has_no_skip_keys() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "a.py", aws_key_line().as_bytes());
    let report = scan(tmp.path());
    assert_eq!(count(&report, "files_scanned"), 1, "{report}");
    assert!(report.get("files_skipped").is_none(), "{report}");
    assert!(report.get("warnings").is_none(), "{report}");
}

/// A subfolder the walk cannot read used to vanish from the report.
#[cfg(unix)]
#[test]
fn an_unreadable_subfolder_is_reported() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "good.py", aws_key_line().as_bytes());
    let sub = tmp.path().join("locked");
    std::fs::create_dir(&sub).expect("mkdir");
    write(&sub, "hidden.py", aws_key_line().as_bytes());
    let _restore = lock(&sub, 0o755);
    // Running as root (or on a filesystem that ignores modes) can still read it.
    if std::fs::read_dir(&sub).is_ok() {
        return;
    }
    let report = scan(tmp.path());
    assert_eq!(count(&report, "files_scanned"), 1, "{report}");
    assert_eq!(count(&report, "files_skipped"), 1, "{report}");
    assert!(
        warnings_of(&report).iter().any(|w| w.contains("locked")),
        "the unreadable folder must be named: {report}"
    );
    assert_eq!(
        report["findings"].as_array().map_or(0, Vec::len),
        1,
        "the readable file is still scanned: {report}"
    );
}

/// A scanned-type file that cannot be opened is skipped and named.
#[cfg(unix)]
#[test]
fn an_unreadable_file_is_reported() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "good.py", aws_key_line().as_bytes());
    let locked = write(tmp.path(), "locked.env", aws_key_line().as_bytes());
    let _restore = lock(&locked, 0o644);
    if std::fs::read(&locked).is_ok() {
        return;
    }
    let report = scan(tmp.path());
    assert_eq!(count(&report, "files_scanned"), 1, "{report}");
    assert_eq!(count(&report, "files_skipped"), 1, "{report}");
    assert!(
        warnings_of(&report)
            .iter()
            .any(|w| w.contains("locked.env")),
        "{report}"
    );
}

/// A single named file that cannot be read is no longer a clean empty scan.
#[cfg(unix)]
#[test]
fn a_single_unreadable_file_is_reported() {
    let tmp = TempDir::new().expect("tempdir");
    let locked = write(tmp.path(), "only.py", aws_key_line().as_bytes());
    let _restore = lock(&locked, 0o644);
    if std::fs::read(&locked).is_ok() {
        return;
    }
    let report = scan(&locked);
    assert_eq!(count(&report, "files_scanned"), 0, "{report}");
    assert_eq!(count(&report, "files_skipped"), 1, "{report}");
    assert!(
        warnings_of(&report).iter().any(|w| w.contains("only.py")),
        "{report}"
    );
}

/// Text that is not UTF-8 (a latin-1 source file) cannot be scanned and is named;
/// binary content (a NUL byte) is a deliberate skip and is not listed, and a file
/// of an unscanned type is never a candidate.
#[test]
fn non_utf8_text_is_reported_but_binary_is_not() {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), "good.py", aws_key_line().as_bytes());
    write(tmp.path(), "latin1.py", b"name = \"caf\xe9\"\n");
    write(tmp.path(), "blob.json", b"\x00\xff\xfe\x80 binary");
    write(tmp.path(), "image.png", b"\x89PNG\r\n\x1a\n\x00\x00");
    let report = scan(tmp.path());
    assert_eq!(count(&report, "files_scanned"), 1, "{report}");
    assert_eq!(count(&report, "files_skipped"), 1, "{report}");
    let warnings = warnings_of(&report);
    assert_eq!(warnings.len(), 1, "{report}");
    assert!(warnings[0].contains("latin1.py"), "{report}");
    assert!(warnings[0].contains("UTF-8"), "{report}");
    assert!(
        !warnings
            .iter()
            .any(|w| w.contains("blob.json") || w.contains("image.png")),
        "binary files are not failures: {report}"
    );
}

/// UTF-16 text holds NUL bytes but is not binary: a secret in it goes unseen, so
/// it must be named.
#[test]
fn utf16_text_is_reported() {
    for mark in [[0xFF, 0xFE], [0xFE, 0xFF]] {
        let tmp = TempDir::new().expect("tempdir");
        let mut body = mark.to_vec();
        body.extend(aws_key_line().encode_utf16().flat_map(|unit| {
            if mark[0] == 0xFF {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            }
        }));
        write(tmp.path(), "wide.py", &body);
        let report = scan(tmp.path());
        assert_eq!(count(&report, "files_skipped"), 1, "{report}");
        assert!(warnings_of(&report)[0].contains("wide.py"), "{report}");
    }
}
