//! governor-lane-single-file-v1 (TRDD-H5A8IN11): `tldr structure`, `tldr extract` and `tldr search`
//! on one regular file of at most 2 MiB take the light lane. A folder, a bigger file or a missing
//! path stays on the heavy lane. Each run has its own `TLDR_GOVERNOR_DIR` and its own trace file.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use assert_cmd::Command;
use tempfile::TempDir;

/// Largest regular file (bytes) that a single-file command may run on the light lane.
const LIGHT_MAX_BYTES: usize = 2 * 1024 * 1024;

fn tldr(gov: &Path, trace: &Path) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin!("tldr"));
    cmd.env("TLDR_GOVERNOR_DIR", gov)
        .env("TLDR_GOVERNOR_TRACE", trace)
        .env("TLDR_QUEUE_TIMEOUT", "600")
        .env_remove("TLDR_MAX_WORKERS")
        .env_remove("TLDR_MAX_THREADS_PER_JOB")
        .timeout(Duration::from_secs(120));
    cmd
}

/// Runs `args` under a fresh governor and returns the lane named on the `start` line of the trace.
fn lane_of(args: &[&str]) -> String {
    let gov = TempDir::new().unwrap();
    let trace = gov.path().join("trace.log");
    let out = tldr(gov.path(), &trace).args(args).output().unwrap();
    let text = fs::read_to_string(&trace).unwrap_or_default();
    let lane = text
        .lines()
        .find(|l| l.split_whitespace().next() == Some("start"))
        .and_then(|l| l.split_whitespace().find_map(|p| p.strip_prefix("lane=")))
        .unwrap_or_default();
    assert!(
        !lane.is_empty(),
        "no start line with a lane; exit {:?}; trace {text:?}",
        out.status.code()
    );
    lane.to_string()
}

fn small_file(dir: &Path) -> std::path::PathBuf {
    let file = dir.join("small.py");
    fs::write(&file, "def alpha():\n    return 1\n").unwrap();
    file
}

// (a) `tldr structure` on one small regular file takes the light lane.
#[test]
fn structure_on_a_small_file_takes_the_light_lane() {
    let fx = TempDir::new().unwrap();
    let file = small_file(fx.path());
    assert_eq!(
        lane_of(&["structure", file.to_str().unwrap(), "-f", "json"]),
        "light"
    );
}

// (b) `tldr extract` on one small regular file takes the light lane.
#[test]
fn extract_on_a_small_file_takes_the_light_lane() {
    let fx = TempDir::new().unwrap();
    let file = small_file(fx.path());
    assert_eq!(lane_of(&["extract", file.to_str().unwrap()]), "light");
}

// (b2) `tldr imports` on one small regular file takes the light lane; on a missing path it
// stays heavy.
#[test]
fn imports_on_a_small_file_takes_the_light_lane() {
    let fx = TempDir::new().unwrap();
    let file = small_file(fx.path());
    assert_eq!(lane_of(&["imports", file.to_str().unwrap()]), "light");
    let missing = fx.path().join("missing.py");
    assert_eq!(lane_of(&["imports", missing.to_str().unwrap()]), "heavy");
}

// (c) `tldr search` on one small named file takes the light lane.
#[test]
fn search_on_a_small_named_file_takes_the_light_lane() {
    let fx = TempDir::new().unwrap();
    let file = small_file(fx.path());
    assert_eq!(
        lane_of(&["search", "alpha", file.to_str().unwrap()]),
        "light"
    );
}

// (d) `tldr structure` on a folder stays on the heavy lane.
#[test]
fn structure_on_a_folder_takes_the_heavy_lane() {
    let fx = TempDir::new().unwrap();
    small_file(fx.path());
    let dir = fx.path().to_str().unwrap();
    assert_eq!(lane_of(&["structure", dir, "-f", "json"]), "heavy");
}

// (e) `tldr structure` on a regular file one byte over the light limit stays on the heavy lane.
#[test]
fn structure_on_a_file_over_the_light_limit_takes_the_heavy_lane() {
    let fx = TempDir::new().unwrap();
    let file = fx.path().join("big.py");
    fs::write(&file, "#".repeat(LIGHT_MAX_BYTES + 1)).unwrap();
    assert_eq!(
        lane_of(&["structure", file.to_str().unwrap(), "-f", "json"]),
        "heavy"
    );
}

// (f) `tldr structure` on a path that does not exist stays on the heavy lane.
#[test]
fn structure_on_a_missing_path_takes_the_heavy_lane() {
    let fx = TempDir::new().unwrap();
    let missing = fx.path().join("nope.py");
    assert_eq!(
        lane_of(&["structure", missing.to_str().unwrap(), "-f", "json"]),
        "heavy"
    );
}

// (g) `tldr search` on a folder stays on the heavy lane.
#[test]
fn search_on_a_folder_takes_the_heavy_lane() {
    let fx = TempDir::new().unwrap();
    small_file(fx.path());
    let dir = fx.path().to_str().unwrap();
    assert_eq!(lane_of(&["search", "alpha", dir]), "heavy");
}
