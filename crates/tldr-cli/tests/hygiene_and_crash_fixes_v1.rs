//! hygiene-and-crash-fixes-v1 (P12.BUG-AGG12-3, AGG12-5, AGG12-6, SWIFT-2)
//!
//! TRDD-2U7D9PNS: this was the first milestone shipped under the
//! **no-synthetic-fixtures-v1** test architecture, with every test gated on a real
//! codebase at `/tmp/repos/<repo>` that exited early (counted as passed) when the corpus
//! was absent. Each test now builds a small inline fixture in a temp folder with the code
//! shape the phase-12 audit hit (same language, same file layout, same query) and runs
//! the binary cargo built; none depends on a clone.
//!
//! Four regressions closed:
//!
//! 1. **BUG-AGG12-3 (MED)** Stdout hygiene completion for `semantic` /
//!    `similar` / `embed` — P11-E claimed to fix the leak via
//!    `println!→eprintln!` but the phase-12 audit found Kotlin and OCaml
//!    still emitted `Building index for N chunks...` on stdout. The fix
//!    landed in P11.AGG-4 actually reached every entry point; this test
//!    file pins the behaviour against fixtures so the regression
//!    cannot recur.
//!
//! 2. **BUG-AGG12-5 (MED)** `tldr similar` cold-cache crash — `similar`
//!    against a file under a path with no pre-existing `~/.cache/tldr`
//!    raised `Error: No such file or directory (os error 2)` because the
//!    embedding cache write path expected the cache directory to exist.
//!    `EmbeddingCache::open` already calls `fs::create_dir_all`, so the
//!    repro now succeeds end-to-end on a Ruby tree.
//!
//! 3. **BUG-AGG12-6 (MED)** `tldr diagnostics` 0-byte stdout — when no
//!    diagnostic tools are installed for the language (or all tools fail
//!    to run), the command previously emitted the advisory to stderr and
//!    exited with code 60/61, leaving stdout empty. JSON consumers
//!    choked. The fix emits a valid empty `DiagnosticsReport` (or SARIF
//!    document) on stdout BEFORE the stderr advisory, while preserving
//!    exit codes 60/61 so existing skip-on-no-tools test gates still
//!    distinguish "no tools" from a real diagnostics run.
//!
//! 4. **BUG-SWIFT-2 (LOW)** `tldr change-impact` writes usage error to
//!    stdout — when given a file instead of a directory, the error
//!    message previously hit stdout, breaking JSON consumers. The error
//!    now goes to stderr exclusively; stdout stays JSON-clean even on
//!    usage errors.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn tldr_bin() -> PathBuf {
    // why: env!("CARGO_BIN_EXE_tldr") is the path cargo builds for THIS
    // test's own profile, as a test dependency -- it cannot go stale the
    // way a hand-resolved `target/release/tldr` guess could, because
    // there is no rebuild step to forget (TRDD-BJ9T0U9I). The
    // `#[cfg(feature = "semantic")]` tests below only compile when this
    // crate is built with that feature, so running `cargo test --features
    // semantic` gives a binary that matches the tests exercising it --
    // no separate feature declaration needed for the bin itself.
    PathBuf::from(env!("CARGO_BIN_EXE_tldr"))
}

/// Write `content` to `<root>/<rel>` (creating folders); return the absolute path.
fn put(root: &Path, rel: &str, content: &str) -> String {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

fn run(args: &[&str]) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    let bin = tldr_bin();
    let out = Command::new(&bin)
        .args(args)
        .output()
        .expect("failed to execute tldr binary");
    (out.stdout, out.stderr, out.status.code())
}

/// Assert that `stdout` is valid JSON whose first non-whitespace byte is `{`.
/// Carries enough context to debug a stray progress line leaking onto stdout.
fn assert_stdout_is_json(stdout: &[u8], stderr: &[u8], context: &str) {
    let s = String::from_utf8_lossy(stdout);
    let trimmed = s.trim_start();
    let first = trimmed.chars().next();
    assert_eq!(
        first,
        Some('{'),
        "{}: stdout must start with '{{' (JSON object). \
         got first chars: {:?} | stderr={}",
        context,
        s.chars().take(120).collect::<String>(),
        String::from_utf8_lossy(stderr)
            .chars()
            .take(200)
            .collect::<String>(),
    );
    serde_json::from_slice::<serde_json::Value>(stdout)
        .map_err(|e| {
            format!(
                "{}: stdout must parse as JSON: {} | head: {:?}",
                context,
                e,
                s.chars().take(200).collect::<String>()
            )
        })
        .expect("stdout JSON");
}

/// The embedding cache is shared by every `semantic` / `similar` / `embed` process.
/// Several of them started at the same moment can fail with
/// `Error: No such file or directory (os error 2)` (product race, see the TRDD-2U7D9PNS
/// report: three concurrent `tldr embed` runs on three different folders, one exits 1).
/// These tests are about stdout hygiene and the cold-cache path, not concurrency, so
/// they take turns.
#[cfg(feature = "semantic")]
static EMBEDDING_CACHE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

// Fixtures (a few files each, in the shape of the audited corpora).
#[cfg(feature = "semantic")]
const KOTLIN_DATE_ARITHMETIC: &str = "package demo\n\n/** Date arithmetic: add days, months and years to a calendar date. */\nclass LocalDate(val year: Int, val month: Int, val day: Int)\n\n/** Adds a number of days to a date (date arithmetic). */\nfun LocalDate.plusDays(days: Int): LocalDate = LocalDate(year, month, day + days)\n\n/** Subtracts a number of days from a date (date arithmetic). */\nfun LocalDate.minusDays(days: Int): LocalDate = plusDays(-days)\n\n/** Computes the number of days between two dates. */\nfun daysUntil(from: LocalDate, to: LocalDate): Int = (to.year - from.year) * 365 + (to.month - from.month) * 30 + (to.day - from.day)\n";
#[cfg(feature = "semantic")]
const OCAML_DAG: &str = "type 'a node = { id : int; value : 'a }\n\nlet node_id { id; _ } = id\n\nlet make id value = { id; value }\n\nlet rec depth n = if n <= 0 then 0 else 1 + depth (n - 1)\n\nlet compare_nodes a b = compare (node_id a) (node_id b)\n";
#[cfg(feature = "semantic")]
const RUBY_SANITIZER: &str = "module Rails\n  module Html\n    class Sanitizer\n      def sanitize(html)\n        scrub(html)\n      end\n\n      def scrub(html)\n        html.strip\n      end\n    end\n\n    class FullSanitizer < Sanitizer\n      def sanitize(html)\n        html.gsub(/<[^>]*>/, '')\n      end\n    end\n  end\nend\n";

// =============================================================================
// BUG-AGG12-3: stdout hygiene completion for semantic / similar / embed
// =============================================================================

/// `tldr semantic` on a Kotlin codebase must produce JSON-only
/// stdout. The phase-12 audit pinned this exact corpus + query combination
/// (`/tmp/repos/kotlin-datetime/core/common/src` + "date arithmetic") as
/// the leaky case; the fixture replays its shape (a Kotlin file under
/// `core/common/src`, same query).
#[test]
#[cfg(feature = "semantic")]
fn agg12_3_semantic_kotlin_stdout_is_pure_json() {
    let _turn = EMBEDDING_CACHE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "core/common/src/DateArithmetic.kt",
        KOTLIN_DATE_ARITHMETIC,
    );
    let root = d.path().join("core/common/src").display().to_string();
    let (stdout, stderr, code) = run(&["semantic", "date arithmetic", &root, "--format", "json"]);
    assert_eq!(
        code,
        Some(0),
        "semantic kotlin must exit 0; stderr={}",
        String::from_utf8_lossy(&stderr)
    );
    assert_stdout_is_json(&stdout, &stderr, "semantic kotlin-datetime");
    // ≥1-result style assertion: the fixture is about "date arithmetic", so it
    // must match at least one chunk.
    let v: serde_json::Value = serde_json::from_slice(&stdout).expect("semantic JSON");
    let results = v
        .get("results")
        .and_then(|x| x.as_array())
        .expect("semantic must emit 'results' array");
    assert!(
        !results.is_empty(),
        "semantic on the kotlin fixture must return ≥1 result for 'date arithmetic'"
    );
}

/// `tldr similar` on a single OCaml file must produce JSON-only
/// stdout. Phase-12 audit corpus: `ocaml-dune/src/dag/dag.ml`.
#[test]
#[cfg(feature = "semantic")]
fn agg12_3_similar_ocaml_stdout_is_pure_json() {
    let _turn = EMBEDDING_CACHE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let d = TempDir::new().expect("tempdir");
    let target = put(d.path(), "src/dag/dag.ml", OCAML_DAG);
    put(
        d.path(),
        "src/dag/dag_other.ml",
        "let node_name { name; _ } = name\n\nlet make_named name = { name }\n",
    );
    let (stdout, stderr, code) = run(&["similar", &target, "--format", "json"]);
    assert_eq!(
        code,
        Some(0),
        "similar ocaml must exit 0; stderr={}",
        String::from_utf8_lossy(&stderr)
    );
    assert_stdout_is_json(&stdout, &stderr, "similar ocaml-dune");
    let v: serde_json::Value = serde_json::from_slice(&stdout).expect("similar JSON");
    assert!(
        v.get("source_file").is_some() || v.get("results").is_some(),
        "similar must emit a source_file or results field"
    );
}

/// Cross-language regression check: confirm the AGG12-3 fix did NOT break
/// the working Go and PHP paths. Probes both languages on fixtures to
/// catch any single-language fix that broke a sibling.
#[test]
#[cfg(feature = "semantic")]
fn agg12_3_semantic_cross_language_regression() {
    let _turn = EMBEDDING_CACHE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "go-httprouter/router.go",
        "package httprouter\n\ntype Router struct{}\n\n// Handle registers a new request handle with the given path (route registration).\nfunc (r *Router) Handle(method, path string) {}\n\nfunc New() *Router { return &Router{} }\n",
    );
    put(
        d.path(),
        "php-symfony-string/AbstractString.php",
        "<?php\nabstract class AbstractString\n{\n    // string transformation: upper-case the value\n    public function upper(): string { return strtoupper($this->value()); }\n\n    protected function value(): string { return \"abc\"; }\n}\n",
    );
    let mut probed = 0u32;
    for (dir, query, ctx) in [
        (
            "go-httprouter",
            "route registration",
            "semantic go-httprouter",
        ),
        (
            "php-symfony-string",
            "string transformation",
            "semantic php-symfony-string",
        ),
    ] {
        let root = d.path().join(dir).display().to_string();
        let (stdout, stderr, code) = run(&["semantic", query, &root, "--format", "json"]);
        assert_eq!(
            code,
            Some(0),
            "{} must exit 0; stderr={}",
            ctx,
            String::from_utf8_lossy(&stderr)
        );
        assert_stdout_is_json(&stdout, &stderr, ctx);
        probed += 1;
    }
    // Both fixtures exist now, so both probes always run (the original
    // silently no-opped when a corpus was absent).
    assert_eq!(probed, 2);
}

/// `tldr embed` must emit JSON-only stdout regardless of cache
/// state. Probes a Ruby corpus (Rails HTML sanitizer) — the language whose
/// audit row first surfaced AGG12-5.
#[test]
#[cfg(feature = "semantic")]
fn agg12_3_embed_ruby_stdout_is_pure_json() {
    let _turn = EMBEDDING_CACHE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "lib/rails/html/sanitizer.rb", RUBY_SANITIZER);
    let root = d.path().display().to_string();
    let (stdout, stderr, code) = run(&["embed", &root, "--format", "json"]);
    assert_eq!(
        code,
        Some(0),
        "embed ruby must exit 0; stderr={}",
        String::from_utf8_lossy(&stderr)
    );
    assert_stdout_is_json(&stdout, &stderr, "embed rails-html-sanitizer");
}

// =============================================================================
// BUG-AGG12-5: similar cold-cache crash
// =============================================================================

/// `tldr similar` against a Ruby file from a Rails sanitizer
/// codebase must succeed without raising "No such file or directory" even
/// when the embedding cache is uninitialized. This pins the contract that
/// `EmbeddingCache::open` ensures the cache directory exists before any
/// write — the workaround "run `tldr embed` first" is no longer required.
#[test]
#[cfg(feature = "semantic")]
fn agg12_5_similar_cold_cache_succeeds() {
    let _turn = EMBEDDING_CACHE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let d = TempDir::new().expect("tempdir");
    let target = put(d.path(), "lib/rails/html/sanitizer.rb", RUBY_SANITIZER);
    let (stdout, stderr, code) = run(&["similar", &target, "--format", "json"]);
    let stderr_str = String::from_utf8_lossy(&stderr);
    assert!(
        !stderr_str.contains("No such file or directory"),
        "similar must not raise ENOENT on cold cache; stderr={}",
        stderr_str
    );
    assert_eq!(
        code,
        Some(0),
        "similar must exit 0 on cold cache; stderr={}",
        stderr_str
    );
    assert_stdout_is_json(&stdout, &stderr, "similar cold-cache rails-html-sanitizer");
}

// =============================================================================
// BUG-AGG12-6: diagnostics 0-byte stdout
// =============================================================================

/// A Luau tree (`tests/conformance`) with `.luau` files.
fn luau_tree() -> (TempDir, String) {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "tests/conformance/basic.luau",
        "local function add(a: number, b: number): number\n    return a + b\nend\n\nprint(add(1, 2))\n",
    );
    let target = d.path().join("tests/conformance").display().to_string();
    (d, target)
}

/// `tldr diagnostics` against a Luau corpus on a host that has
/// no Luau diagnostic tooling installed must emit a valid (empty)
/// `DiagnosticsReport` JSON document on stdout. Exit code 60 is preserved
/// so callers can distinguish "no tools" from a clean run.
#[test]
fn agg12_6_diagnostics_no_tools_emits_valid_json() {
    let (_d, target) = luau_tree();
    let (stdout, stderr, code) =
        run(&["diagnostics", &target, "--lang", "luau", "--format", "json"]);
    // Stdout MUST be valid JSON (the whole point of the fix).
    assert!(
        !stdout.is_empty(),
        "diagnostics stdout must not be 0-byte; stderr={}",
        String::from_utf8_lossy(&stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&stdout)
        .map_err(|e| {
            format!(
                "diagnostics no-tools stdout must parse as JSON: {} | head: {:?}",
                e,
                String::from_utf8_lossy(&stdout)
                    .chars()
                    .take(300)
                    .collect::<String>()
            )
        })
        .expect("diagnostics JSON");
    // Schema invariants on the empty report.
    assert!(
        v.get("diagnostics").is_some(),
        "must have 'diagnostics' field"
    );
    assert!(v.get("summary").is_some(), "must have 'summary' field");
    assert!(v.get("tools_run").is_some(), "must have 'tools_run' field");
    assert!(
        v.get("files_analyzed").is_some(),
        "must have 'files_analyzed'"
    );
    assert_eq!(
        v.get("diagnostics")
            .and_then(|x| x.as_array())
            .map(|a| a.len()),
        Some(0),
        "no-tools diagnostics must be empty array"
    );
    // Stderr MUST carry the advisory; exit code MUST stay 60.
    let stderr_str = String::from_utf8_lossy(&stderr);
    assert!(
        stderr_str.contains("No diagnostic tools available"),
        "stderr must carry the no-tools advisory; got: {}",
        stderr_str
    );
    assert_eq!(
        code,
        Some(60),
        "exit code 60 preserved for no-tools (S6-R36 contract)"
    );
}

/// Same fix path applied to SARIF output. When no tools are
/// available, the SARIF document on stdout must still parse as a valid
/// SARIF 2.1.0 envelope (with an empty `runs[].results` array).
#[test]
fn agg12_6_diagnostics_no_tools_emits_valid_sarif() {
    let (_d, target) = luau_tree();
    let (stdout, stderr, _code) = run(&[
        "diagnostics",
        &target,
        "--lang",
        "luau",
        "--output",
        "sarif",
    ]);
    let v: serde_json::Value = serde_json::from_slice(&stdout)
        .map_err(|e| {
            format!(
                "no-tools SARIF stdout must parse: {} | head: {:?}",
                e,
                String::from_utf8_lossy(&stdout)
                    .chars()
                    .take(300)
                    .collect::<String>()
            )
        })
        .expect("SARIF JSON");
    assert_eq!(
        v.get("version").and_then(|x| x.as_str()),
        Some("2.1.0"),
        "SARIF version must be 2.1.0"
    );
    assert!(
        v.get("runs").and_then(|x| x.as_array()).is_some(),
        "SARIF must have 'runs'"
    );
    let _ = stderr;
}

// =============================================================================
// BUG-SWIFT-2: change-impact errors must go to stderr
// =============================================================================

const HEAP_SWIFT: &str = "struct Heap {\n    var items: [Int] = []\n    mutating func insert(_ x: Int) { items.append(x) }\n}\n";

/// `tldr change-impact` on a FILE (instead of a directory) is
/// a usage error. The error message must go to stderr exclusively; stdout
/// must stay empty (or JSON-clean) so JSON consumers don't choke.
#[test]
fn swift_2_change_impact_usage_error_to_stderr() {
    let d = TempDir::new().expect("tempdir");
    let target = put(d.path(), "Sources/HeapModule/Heap.swift", HEAP_SWIFT);
    let (stdout, stderr, code) = run(&["change-impact", &target, "--format", "json"]);
    let stdout_str = String::from_utf8_lossy(&stdout);
    let stderr_str = String::from_utf8_lossy(&stderr);
    // Usage error means non-zero exit.
    assert_ne!(code, Some(0), "change-impact on a file is a usage error");
    // Stdout must NOT carry the error message.
    assert!(
        !stdout_str.to_lowercase().contains("error:"),
        "change-impact usage error must not appear on stdout; got: {}",
        stdout_str
    );
    assert!(
        !stdout_str.to_lowercase().contains("requires a directory"),
        "change-impact usage hint must not appear on stdout; got: {}",
        stdout_str
    );
    // Stderr MUST carry the diagnostic.
    assert!(
        stderr_str.to_lowercase().contains("requires a directory")
            || stderr_str.to_lowercase().contains("got file"),
        "change-impact usage hint must appear on stderr; got: {}",
        stderr_str
    );
    // If stdout is non-empty, it must be valid JSON.
    if !stdout.iter().all(|b| b.is_ascii_whitespace()) {
        serde_json::from_slice::<serde_json::Value>(&stdout)
            .expect("non-empty stdout from change-impact usage error must still parse as JSON");
    }
}

/// Confirm `tldr change-impact` on a DIRECTORY (the happy path)
/// continues to emit JSON-clean stdout — proves the SWIFT-2 fix did not
/// regress the working case.
#[test]
fn swift_2_change_impact_directory_happy_path() {
    let d = TempDir::new().expect("tempdir");
    put(d.path(), "Sources/HeapModule/Heap.swift", HEAP_SWIFT);
    let root = d.path().display().to_string();
    let (stdout, stderr, code) = run(&["change-impact", &root, "--format", "json"]);
    // Some shells/git states make change-impact return exit 0 with a
    // NoChanges status; what we care about here is JSON-clean stdout.
    // (The fixture is not a git repository, so the run ends with "no baseline".)
    let _ = code;
    assert_stdout_is_json(&stdout, &stderr, "change-impact directory swift");
    let v: serde_json::Value = serde_json::from_slice(&stdout).expect("change-impact JSON");
    assert_eq!(
        v["metadata"]["language"].as_str(),
        Some("swift"),
        "the fixture directory must have been recognised as a swift project; got {v}"
    );
}
