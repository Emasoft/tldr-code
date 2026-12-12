//! search-root-v1 (TRDD-J67Z5SR9, the slow half of issue #33)
//!
//! `tldr search ... FILE` must read FILE and nothing around it: not the folder it
//! sits in, not its sibling files. Issue #33 (`tldr search --regex curl ~/.zshrc
//! -k 1000` never returned) pointed at a step that walked the file's parent
//! folder. The folder here holds FIFOs named like source files (`a.py`, `b.rs`,
//! `c.json`, `d.md`, ...) and one in a sub-folder: opening a FIFO for reading
//! blocks until a writer appears, so a search that OPENED any sibling hangs and
//! is killed by the deadline below instead of finishing.
//!
//! This detects opens only. A step that merely lists the folder or stats its
//! entries is not caught here (the code says it does neither: the walk root of a
//! named file is the file itself, see `text::search_collect` and
//! `Bm25Index::from_project_with_skips`).

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tempfile::{NamedTempFile, TempDir};

fn tldr_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tldr"))
}

/// Names of the sibling FIFOs: the extensions the language filters know, and one
/// with none.
const FIFO_SIBLINGS: [&str; 8] = [
    "a.py", "b.rs", "c.json", "d.md", "e.txt", "noext", "f.sh", "g.out",
];

fn mkfifo(path: &Path) {
    let status = Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo must be available on a unix host");
    assert!(status.success(), "mkfifo {} failed", path.display());
}

/// A folder holding the files to search (`.zshrc`, `tool` with a Python
/// shebang, `notes.out`, `script.py`, each with the word `curl`) next to the
/// sibling FIFOs, plus a sub-folder with a FIFO.
fn fixture() -> TempDir {
    let tmp = TempDir::new().expect("temp dir");
    let dir = tmp.path();
    std::fs::write(
        dir.join(".zshrc"),
        "export PATH=curl\ncurl_alias() { echo curl; }\n",
    )
    .expect("write .zshrc");
    std::fs::write(
        dir.join("tool"),
        "#!/usr/bin/env python3\n\ndef curl_tool(x):\n    return x + 1\n",
    )
    .expect("write tool");
    std::fs::write(dir.join("notes.out"), "first line\nthe curl line\n").expect("write notes.out");
    std::fs::write(
        dir.join("script.py"),
        "def curl_mine():\n    return 1\n\ndef caller():\n    return curl_mine()\n",
    )
    .expect("write script.py");
    for name in FIFO_SIBLINGS {
        mkfifo(&dir.join(name));
    }
    std::fs::create_dir(dir.join("sub")).expect("sub dir");
    mkfifo(&dir.join("sub").join("s.py"));
    tmp
}

/// Run tldr and kill it after `limit`. Returns `(exit code, stdout)`; the code is
/// `None` when the run did not finish in time (it was killed).
fn run_with_deadline(args: &[&str], limit: Duration) -> (Option<i32>, String) {
    let out_file = NamedTempFile::new().expect("stdout file");
    let stdout = out_file.reopen().expect("reopen stdout file");
    let mut child = Command::new(tldr_bin())
        .args(args)
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::null())
        .spawn()
        .expect("failed to execute tldr binary");
    let start = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status.code();
        }
        if start.elapsed() > limit {
            child.kill().expect("kill the hung tldr");
            child.wait().expect("reap the killed tldr");
            let out = std::fs::read_to_string(out_file.path()).unwrap_or_default();
            return (None, out);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let out = std::fs::read_to_string(out_file.path()).expect("read stdout file");
    (code, out)
}

fn mode_args(mode: &str) -> Vec<&'static str> {
    match mode {
        "regex" => vec!["search", "--regex", "curl"],
        "hybrid" => vec!["search", "curl", "--hybrid", "curl"],
        _ => vec!["search", "curl"],
    }
}

/// Regression (TRDD-55TNC6W0): a DIRECTORY search with `--lang python` takes the sibling FIFOs
/// named `*.py` by the extension filter; it used to open them and hang. It must now skip every
/// FIFO, finish, and still find the regular `script.py`.
#[test]
fn directory_search_with_lang_skips_the_sibling_fifos() {
    let tmp = fixture();
    let mut args = mode_args("regex");
    args.extend_from_slice(&[
        tmp.path().to_str().unwrap(),
        "--lang",
        "python",
        "-f",
        "json",
    ]);
    let (code, out) = run_with_deadline(&args, Duration::from_secs(60));
    assert_eq!(code, Some(0), "the search must finish, not block on a FIFO");
    assert!(
        out.contains("script.py"),
        "the regular file is searched: {out}"
    );
    assert!(!out.contains("a.py"), "a FIFO is never searched: {out}");
}

/// A file named on the command line is searched without opening any file next to
/// it, in every mode, with the call graph on (the default) and off.
#[test]
fn named_file_search_never_opens_its_siblings() {
    let tmp = fixture();
    for name in [".zshrc", "tool", "notes.out", "script.py"] {
        let target = tmp.path().join(name);
        for (mode, lang) in ["regex", "bm25", "hybrid"]
            .into_iter()
            .flat_map(|m| [(m, None), (m, Some("python"))])
        {
            for no_callgraph in [false, true] {
                let mut args = mode_args(mode);
                args.push(target.to_str().unwrap());
                if let Some(lang) = lang {
                    args.extend_from_slice(&["--lang", lang]);
                }
                args.extend_from_slice(&["-k", "1000", "-f", "json"]);
                if no_callgraph {
                    args.push("--no-callgraph");
                }
                let (code, out) = run_with_deadline(&args, Duration::from_secs(30));
                let ctx = format!("{name} {mode} no_callgraph={no_callgraph}");
                assert_eq!(
                    code,
                    Some(0),
                    "{ctx}: must finish (None = it opened a sibling FIFO and hung)"
                );
                let v: serde_json::Value = serde_json::from_str(&out)
                    .expect("stdout must be a JSON report (see ctx and stdout)");
                assert_eq!(
                    v["total_files_searched"].as_u64(),
                    Some(1),
                    "{ctx}: the named file must be the only file searched; report: {v}"
                );
                assert!(
                    v["total_results"].as_u64().unwrap_or(0) >= 1,
                    "{ctx}: the named file must be searched; report: {v}"
                );
            }
        }
    }
}
