//! quality-metrics-and-schema-v1 — regression tests for the P13.AGG13
//! (round C) milestone.
//!
//! TRDD-2U7D9PNS: AGG13-17 was already hermetic (tempdir fixtures). The other tests used
//! to read upstream clones under `/tmp/repos/<repo>` and silently RETURNED when a clone
//! was missing; they now build a small inline fixture in a temp folder with the code shape
//! each bug needed (numeric thresholds scaled to the fixture) and run the binary cargo built.
//!
//! Bugs covered (8 total — 6 implemented, 2 already-fixed and only
//! pinned with regression tests):
//!
//! - **AGG13-6** (MED, judgment): Java `tldr coupling` returned
//!   `total_calls: 0` when the receiver of every `obj.method()` was a
//!   function parameter typed as a class defined in the OTHER module
//!   (`OwnerController.findPaginatedForOwnersLastName(Owner owner)`
//!   then calling `owner.getId()`). Fix: extend the coupling extractor
//!   to record `(param_name, type_name)` per function and a second
//!   call list `(receiver, method)` for object-typed languages
//!   (Java/C#/PHP/Scala). `find_cross_calls` now resolves
//!   parameter-typed receivers against the callee's `defined_names`.
//!
//! - **AGG13-8** (MED): Java `tldr dice` reported corrupt
//!   `tokens2_count: 4` (expected ~452) on first invocation against a
//!   fresh process. **Already-fixed** by an earlier P13 milestone (the
//!   tokenizer cache no longer races); a regression pin verifies the
//!   tokens2 count stays within the expected range across consecutive
//!   invocations.
//!
//! - **AGG13-9** (MED): OCaml `tldr halstead` returned `difficulty =
//!   1000.0` (sentinel cap) for every function whose body had ZERO
//!   distinct operands (`n2 == 0`). That made trivial 1-line lets
//!   like `let node_id { id; _ } = id` appear as the most "difficult"
//!   functions. Fix: when `n2 == 0`, fall back to `n1 / 2` (the
//!   operator-only difficulty component) instead of the 1000.0
//!   sentinel.
//!
//! - **AGG13-11** (MED): OCaml `tldr diff foo.ml foo.mli` reported
//!   `identical: true` (or near-identical with very few changes)
//!   because the diff extractor only knew about `value_definition`
//!   (the `let name ... = body` form) and ignored
//!   `value_specification` (the `val name : type` form found in
//!   .mli interface files). Fix: extend `extract_nodes_recursive`
//!   to extract `value_specification` nodes as functions so .mli
//!   declarations pair against .ml `let` bindings.
//!
//! - **AGG13-14** (LOW): `tldr references <sym> <path>` returned
//!   `definitions: []` even when the AST verifier classified one or
//!   more matches as `kind == "definition"` and listed them under
//!   `references[]`. Affected csharp, ocaml, java (and any language
//!   whose `find_definitions` Python/TS/JS/Go/Rust dispatch returned
//!   `Ok(None)`). Fix: in `find_references`, after building the
//!   reference list, promote every `kind == Definition` reference
//!   into the top-level `definitions[]` array (deduped by file+line)
//!   while keeping the original `references[]` entry intact.
//!
//! - **AGG13-15** (LOW): Java `tldr reaching-defs` flagged imported
//!   class names (`PageRequest`, `Sort`) and method names (`of`,
//!   `findByLastNameStartingWith`) as `uninitialized` variables with
//!   `severity: definite`. Fix: collect `import_declaration` simple
//!   names into the DFG builder; in `is_use_context` reject Java/C#
//!   identifiers that are (a) the `name` field of a
//!   `method_invocation`/`invocation_expression` (those are method
//!   names, not variables) or (b) the `object` field of a method
//!   invocation / field access matching an imported simple name.
//!
//! - **AGG13-17** (LOW): C `tldr smells` returned `summary: null` for
//!   `/tmp/repos/c-sds`. **Already-fixed** by a prior milestone (the
//!   summary now reports `total_smells`, `by_type`,
//!   `avg_smells_per_file`); the regression pin verifies the summary
//!   stays populated across C/cpp/Java/PHP/JS using HERMETIC tempdir
//!   fixtures (the original five-repo `/tmp/repos` gate made the pin
//!   fail spuriously whenever the corpus was absent).
//!
//! - **AGG13-18** (LOW, deferral_elevated): PHP `tldr patterns`
//!   flagged `__construct`, `__invoke`, `__toString` as snake_case
//!   naming violations. Fix: in `find_violations`, allow-list any
//!   identifier matching the strict PHP magic-method dunder shape
//!   (starts with `__` followed by an ASCII letter). Plain leading
//!   underscores (`_helper`) are NOT allow-listed.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn tldr_cmd() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
}

/// Write `content` to `<root>/<rel>` (creating folders); return the absolute path.
fn put(root: &Path, rel: &str, content: &str) -> String {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

fn run_json(args: &[&str]) -> Value {
    let out = tldr_cmd().args(args).output().expect("spawn tldr");
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&stdout)
        .map_err(|e| {
            format!(
                "parse JSON for `tldr {}`: {}\nstdout: {}\nstderr: {}",
                args.join(" "),
                e,
                stdout,
                String::from_utf8_lossy(&out.stderr)
            )
        })
        .expect("JSON output")
}

const OWNER_JAVA: &str = "package demo;\n\npublic class Owner {\n    private Integer id;\n    private String lastName;\n\n    public Integer getId() { return id; }\n    public void setId(Integer id) { this.id = id; }\n    public String getLastName() { return lastName; }\n}\n";

const OWNER_CONTROLLER_JAVA: &str = "package demo;\n\nimport java.util.List;\nimport org.springframework.data.domain.PageRequest;\nimport org.springframework.data.domain.Sort;\n\npublic class OwnerController {\n    private final OwnerRepository owners;\n\n    public OwnerController(OwnerRepository owners) {\n        this.owners = owners;\n    }\n\n    public String findPaginatedForOwnersLastName(Owner owner, int page) {\n        int pageSize = 5;\n        Sort sort = Sort.by(\"lastName\");\n        PageRequest pageable = PageRequest.of(page - 1, pageSize, sort);\n        owner.setId(page);\n        String last = owner.getLastName();\n        Integer id = owner.getId();\n        List<Owner> found = owners.findByLastNameStartingWith(last, pageable);\n        return found.isEmpty() ? \"none\" : \"list\" + id;\n    }\n}\n";

const VISIT_CONTROLLER_JAVA: &str = "package demo;\n\nimport java.util.Map;\n\npublic class VisitController {\n    private final OwnerRepository owners;\n\n    public VisitController(OwnerRepository owners) {\n        this.owners = owners;\n    }\n\n    public String initNewVisitForm(Map<String, Object> model, int petId) {\n        model.put(\"petId\", petId);\n        String view = \"pets/createOrUpdateVisitForm\";\n        if (petId < 0) {\n            view = \"error\";\n        }\n        return view;\n    }\n\n    public String processNewVisitForm(Map<String, Object> model, int petId, boolean hasErrors) {\n        if (hasErrors) {\n            return \"pets/createOrUpdateVisitForm\";\n        }\n        model.put(\"saved\", petId);\n        return \"redirect:/owners/{ownerId}\";\n    }\n}\n";

/// OCaml module in the shape of opamStd.ml: record-pattern lets (`n2 == 0`: no
/// distinct operands) next to ordinary lets.
const OPAM_STD_ML: &str = "let node_id { id; _ } = id\nlet node_name { name; _ } = name\nlet node_kind { kind; _ } = kind\nlet fatal msg = failwith msg\nlet add a b = a + b\nlet sub a b = a - b\nlet scale k x = k * x + 1\nlet both a b = (a, b)\nlet print_all xs = List.iter print_endline xs\nlet double x = x + x\n";

// =============================================================================
// AGG13-6: Java coupling resolves parameter-typed object method calls
// =============================================================================

/// `tldr coupling OwnerController.java Owner.java` MUST detect at
/// least one cross-module call because `OwnerController` calls
/// `owner.getId()`, `owner.getLastName()`, `owner.setId()` on
/// parameters typed as `Owner` (a class defined in `Owner.java`).
/// Pre-fix the result was `total_calls: 0, coupling_score: 0.0,
/// verdict: low`.
#[test]
fn agg13_6_java_coupling_finds_param_typed_calls() {
    let d = TempDir::new().expect("tempdir");
    let owner_ctrl = put(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        OWNER_CONTROLLER_JAVA,
    );
    let owner = put(d.path(), "src/main/java/demo/Owner.java", OWNER_JAVA);
    let report = run_json(&["coupling", &owner_ctrl, &owner, "--format", "json"]);
    let total = report["total_calls"].as_u64().unwrap_or(0);
    assert!(
        total >= 3,
        "expected >= 3 cross-module calls (owner.getId/getLastName/setId), got {}\nreport: {report}",
        total
    );
    // Check the recorded callees include at least one Owner method.
    let calls = report["a_to_b"]["calls"]
        .as_array()
        .expect("a_to_b.calls array");
    let mut owner_methods: Vec<&str> = calls
        .iter()
        .filter_map(|c| c["callee"].as_str())
        .filter(|s| s.starts_with("Owner."))
        .collect();
    owner_methods.sort_unstable();
    assert_eq!(
        owner_methods,
        vec!["Owner.getId", "Owner.getLastName", "Owner.setId"],
        "expected the 3 `Owner.<method>` callees, got: {:?}",
        calls
    );
}

// =============================================================================
// AGG13-8: Java dice tokens2_count is sane (regression pin —
// already-fixed)
// =============================================================================

/// `tldr dice OwnerController.java VisitController.java` must report
/// `tokens2_count` consistent with the file size on the FIRST call.
/// Pre-fix the first-invocation tokens2 was 4 (corrupt) instead of
/// the expected ~452. Already-fixed; this test pins the fix and runs
/// the dice 3 times to catch any reintroduced cache race.
#[test]
fn agg13_8_java_dice_tokens2_consistent_across_calls() {
    let d = TempDir::new().expect("tempdir");
    let a = put(
        d.path(),
        "owner/OwnerController.java",
        OWNER_CONTROLLER_JAVA,
    );
    let b = put(
        d.path(),
        "owner/VisitController.java",
        VISIT_CONTROLLER_JAVA,
    );
    let mut tokens2_seen = Vec::new();
    for _ in 0..3 {
        let report = run_json(&["dice", &a, &b, "--format", "json"]);
        let t2 = report["tokens2_count"].as_u64().unwrap_or(0);
        // VisitController.java is ~27 LOC (133 tokens here); a value < 50
        // indicates the pre-fix tokens2=4 corruption.
        assert!(
            t2 >= 100,
            "tokens2_count={} suggests cache-race corruption; report: {report}",
            t2
        );
        tokens2_seen.push(t2);
    }
    // All three runs should agree (no order-dependent output).
    let first = tokens2_seen[0];
    for t in &tokens2_seen {
        assert_eq!(
            *t, first,
            "tokens2_count varied across runs ({:?}); cache-race regression",
            tokens2_seen
        );
    }
    assert_eq!(
        first, 133,
        "tokens2_count of the fixture VisitController.java"
    );
}

// =============================================================================
// AGG13-9: OCaml halstead drops the difficulty=1000.0 sentinel
// =============================================================================

/// `tldr halstead opamStd.ml` must NOT report `difficulty == 1000.0`
/// for any function. Pre-fix 99 of 195 functions hit the sentinel
/// because n2=0 (no distinct operands) hard-coded difficulty to
/// 1000. Post-fix the n2=0 fallback is `n1/2`, so the sentinel
/// disappears and 99+ functions still get a meaningful (low)
/// difficulty value.
#[test]
fn agg13_9_ocaml_halstead_no_difficulty_sentinel() {
    let d = TempDir::new().expect("tempdir");
    let path = put(d.path(), "vendor/opam/src/core/opamStd.ml", OPAM_STD_ML);
    let report = run_json(&["halstead", &path, "--format", "json"]);
    let funcs = report["functions"].as_array().expect("functions array");
    assert_eq!(
        funcs.len(),
        10,
        "expected the 10 functions of the fixture opamStd.ml, got {}",
        funcs.len()
    );
    let sentinel_count = funcs
        .iter()
        .filter(|f| {
            f["metrics"]["difficulty"]
                .as_f64()
                .map(|d| (d - 1000.0).abs() < f64::EPSILON)
                .unwrap_or(false)
        })
        .count();
    assert_eq!(
        sentinel_count, 0,
        "expected 0 functions hitting the difficulty=1000.0 sentinel, got {}",
        sentinel_count
    );
    // n2=0 functions should now report a low, meaningful difficulty
    // (the "operator-only" component n1/2). At least one such
    // function MUST exist in opamStd.ml (record-pattern lets are
    // common in the file).
    let n2_zero: Vec<&Value> = funcs
        .iter()
        .filter(|f| f["metrics"]["n2"].as_u64() == Some(0))
        .collect();
    assert!(
        !n2_zero.is_empty(),
        "expected at least one n2=0 function in opamStd.ml; the file uses record-pattern lets"
    );
    for f in &n2_zero {
        let diff = f["metrics"]["difficulty"].as_f64().unwrap_or(-1.0);
        assert!(
            (0.0..50.0).contains(&diff),
            "n2=0 function {:?} has difficulty {} outside the expected (0, 50) range",
            f.get("name"),
            diff
        );
    }
}

// =============================================================================
// AGG13-11: OCaml diff between .ml and .mli reports real changes
// =============================================================================

/// `tldr diff opamFile.ml opamFile.mli` must NOT report
/// `identical: true`. Pre-fix the diff extractor only handled
/// `value_definition` (.ml `let` bindings) and ignored
/// `value_specification` (.mli `val` declarations), so the .mli
/// side extracted ZERO function nodes and the diff collapsed to
/// "identical".
#[test]
fn agg13_11_ocaml_diff_ml_vs_mli_reports_changes() {
    let d = TempDir::new().expect("tempdir");
    // 12 let bindings in the .ml (plus one the interface does not export) and
    // 12 `val` declarations in the .mli.
    let names = [
        "read",
        "write",
        "exists",
        "to_string",
        "of_string",
        "fatal",
        "load",
        "save",
        "parse",
        "print",
        "check",
        "close",
    ];
    let mut ml = String::new();
    let mut mli = String::new();
    for n in names {
        ml.push_str(&format!("let {n} x = x\n"));
        mli.push_str(&format!("val {n} : 'a -> 'a\n"));
    }
    ml.push_str("let internal x = x\n");
    let ml_path = put(d.path(), "vendor/opam/src/format/opamFile.ml", &ml);
    let mli_path = put(d.path(), "vendor/opam/src/format/opamFile.mli", &mli);
    let report = run_json(&["diff", &ml_path, &mli_path, "--format", "json"]);
    assert_eq!(report["identical"], false);
    let changes = report["changes"].as_array().expect("changes array");
    // Exact list (TRDD-EU2KD3SR): the old `>= 10` passed without the fix, because the
    // 12 changes were the 12 `let`s reported as deleted. Each `val` pairs with the
    // `let` of its name (one update each); only the unexported `let` is a delete.
    let of_type = |t: &str| -> Vec<&str> {
        changes
            .iter()
            .filter(|c| c["change_type"].as_str() == Some(t))
            .filter_map(|c| c["name"].as_str())
            .collect()
    };
    let mut updated = of_type("update");
    updated.sort_unstable();
    let mut expected = names.to_vec();
    expected.sort_unstable();
    assert_eq!(updated, expected, "report: {report}");
    assert_eq!(of_type("delete"), ["internal"], "report: {report}");
    assert!(of_type("insert").is_empty(), "report: {report}");
    assert_eq!(changes.len(), 13, "report: {report}");
    assert!(report["fallback_granularity"].is_null(), "report: {report}");
}

/// The claim of AGG13-11 in its own words: `.mli` declarations pair against
/// `.ml` `let` bindings. A `val read` and a `let read` are the same function,
/// so the diff must not report `read` as deleted.
#[test]
fn agg13_11_ocaml_diff_ml_vs_mli_pairs_declarations_with_bindings() {
    let d = TempDir::new().expect("tempdir");
    let ml = put(d.path(), "one.ml", "let read path = path\n");
    let mli = put(d.path(), "one.mli", "val read : string -> string\n");
    let report = run_json(&["diff", &ml, &mli, "--format", "json"]);
    let rows: Vec<String> = report["changes"]
        .as_array()
        .expect("changes array")
        .iter()
        .map(|c| {
            format!(
                "{}:{}",
                c["change_type"].as_str().unwrap_or("?"),
                c["name"].as_str().unwrap_or("?")
            )
        })
        .collect();
    // The pair is one update of `read`: never a delete of `read`, never token rows.
    assert_eq!(rows, ["update:read"], "report: {report}");
    assert!(report["fallback_granularity"].is_null(), "report: {report}");
}

// =============================================================================
// AGG13-14: references definitions[] is populated for csharp/ocaml/java
// =============================================================================

/// `tldr references findOwner spring-petclinic` must populate
/// `definitions[]` (not just leave it empty while the definition
/// hides under `references[]`). Pre-fix Java/C#/OCaml had
/// `definitions: []` because `find_definitions` only implemented
/// per-language detection for python/ts/js/go/rust.
#[test]
fn agg13_14_references_definitions_populated_java() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "src/main/java/demo/OwnerRepository.java",
        "package demo;\n\npublic interface OwnerRepository {\n    Owner findOwner(int id);\n}\n",
    );
    put(
        d.path(),
        "src/main/java/demo/OwnerService.java",
        "package demo;\n\npublic class OwnerService {\n    private final OwnerRepository repo;\n    public OwnerService(OwnerRepository repo) { this.repo = repo; }\n    public Owner findOwner(int id) {\n        return repo.findOwner(id);\n    }\n    public Owner other(int id) {\n        return findOwner(id);\n    }\n}\n",
    );
    let root = d.path().join("src/main/java").display().to_string();
    let report = run_json(&["references", "findOwner", &root, "--format", "json"]);
    let defs = report["definitions"].as_array().expect("definitions array");
    assert_eq!(
        defs.len(),
        2,
        "expected the 2 definitions of findOwner (interface + class), got {}\nreport: {report}",
        defs.len()
    );
    // Schema invariant: every definition recorded under
    // references[] (kind=definition) appears in definitions[] too.
    let ref_def_locs: Vec<(String, u64)> = report["references"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .filter(|r| r["kind"].as_str() == Some("definition"))
        .filter_map(|r| {
            let f = r["file"].as_str()?.to_string();
            let l = r["line"].as_u64()?;
            Some((f, l))
        })
        .collect();
    assert_eq!(
        ref_def_locs.len(),
        2,
        "references[] must carry the 2 kind=definition entries; report: {report}"
    );
    for (f, l) in &ref_def_locs {
        let promoted = defs
            .iter()
            .any(|d| d["file"].as_str() == Some(f.as_str()) && d["line"].as_u64() == Some(*l));
        assert!(
            promoted,
            "definition at {}:{} present in references[] but missing from definitions[]",
            f, l
        );
    }
}

/// Same schema invariant on OCaml (`find_definitions` returns Ok(None)
/// for OCaml; the promotion path supplies the definitions).
#[test]
fn agg13_14_references_definitions_populated_ocaml() {
    let d = TempDir::new().expect("tempdir");
    let path = put(d.path(), "vendor/opam/src/core/opamStd.ml", OPAM_STD_ML);
    let report = run_json(&["references", "fatal", &path, "--format", "json"]);
    let defs = report["definitions"].as_array().expect("definitions array");
    let refs = report["references"].as_array().expect("references array");
    let ref_defs: Vec<&Value> = refs
        .iter()
        .filter(|r| r["kind"].as_str() == Some("definition"))
        .collect();
    // The original only checked the promotion `if` references[] held a definition;
    // with this fixture it does, so the check always runs.
    assert_eq!(ref_defs.len(), 1, "fixture defines `fatal` once: {report}");
    assert!(
        !defs.is_empty(),
        "ocaml: references[] contains kind=definition entries but definitions[] is empty"
    );
}

/// Same schema invariant on C# (also has `find_definitions` ->
/// Ok(None)).
#[test]
fn agg13_14_references_definitions_populated_csharp() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "Src/Newtonsoft.Json.Bson/BsonReader.cs",
        "namespace Demo\n{\n    public class BsonReader\n    {\n        public int Read() { return 1; }\n        public int ReadAsync() { return Read(); }\n        public int Other() { return ReadAsync(); }\n    }\n}\n",
    );
    let root = d
        .path()
        .join("Src/Newtonsoft.Json.Bson")
        .display()
        .to_string();
    let report = run_json(&["references", "ReadAsync", &root, "--format", "json"]);
    let defs = report["definitions"].as_array().expect("definitions array");
    let refs = report["references"].as_array().expect("references array");
    let ref_defs: Vec<&Value> = refs
        .iter()
        .filter(|r| r["kind"].as_str() == Some("definition"))
        .collect();
    assert_eq!(
        ref_defs.len(),
        1,
        "fixture defines `ReadAsync` once: {report}"
    );
    assert!(
        !defs.is_empty(),
        "csharp: references[] has kind=definition but definitions[] is empty"
    );
}

// =============================================================================
// AGG13-15: Java reaching-defs no longer flags imported types / method names
// =============================================================================

/// `tldr reaching-defs OwnerController.java findPaginatedForOwnersLastName`
/// must NOT flag `PageRequest`, `Sort`, `of`, or
/// `findByLastNameStartingWith` as uninitialized. Pre-fix all four
/// were emitted with `severity: definite` even though they are
/// imported class names + the `name` field of a method invocation.
#[test]
fn agg13_15_java_reaching_defs_no_import_or_method_fps() {
    let d = TempDir::new().expect("tempdir");
    let path = put(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        OWNER_CONTROLLER_JAVA,
    );
    let report = run_json(&[
        "reaching-defs",
        &path,
        "findPaginatedForOwnersLastName",
        "--format",
        "json",
    ]);
    let uninit = report["uninitialized"]
        .as_array()
        .expect("uninitialized array");
    let fps: Vec<&str> = uninit
        .iter()
        .filter_map(|u| u["var"].as_str())
        .filter(|n| {
            matches!(
                *n,
                "PageRequest" | "Sort" | "of" | "findByLastNameStartingWith"
            )
        })
        .collect();
    assert!(
        fps.is_empty(),
        "expected zero false-positive uninitialized flags for imports / method names, got {:?}",
        fps
    );
    // Control: the function was really analysed. The same source WITHOUT its
    // `import` lines makes `Sort` and `PageRequest` show up as uninitialized.
    let no_imports: String = OWNER_CONTROLLER_JAVA
        .lines()
        .filter(|l| !l.starts_with("import "))
        .map(|l| format!("{l}\n"))
        .collect();
    let path2 = put(d.path(), "noimports/OwnerController.java", &no_imports);
    let report2 = run_json(&[
        "reaching-defs",
        &path2,
        "findPaginatedForOwnersLastName",
        "--format",
        "json",
    ]);
    let mut flagged: Vec<&str> = report2["uninitialized"]
        .as_array()
        .expect("uninitialized array")
        .iter()
        .filter_map(|u| u["var"].as_str())
        .collect();
    flagged.sort_unstable();
    assert_eq!(
        flagged,
        vec!["PageRequest", "Sort"],
        "without imports the two types are free names; report: {report2}"
    );
}

// =============================================================================
// AGG13-17: smells summary populated across languages (regression pin —
// already-fixed; HERMETIC — tempdir fixtures, no /tmp/repos dependency)
// =============================================================================

// Minimal per-language smell fixtures for the hermetic AGG13-17 pin. Each
// file carries an 8-parameter function plus a 12-branch classifier — enough
// to trip the LongParameterList / LongMethod detectors under the default
// threshold preset in every language below (verified per language), so the
// `total_smells >= 1` assertion is meaningful rather than vacuous.
const FIXTURE_C: &str = r#"#include <stdlib.h>

int store_put(int a1, int a2, int a3, int a4, int a5, int a6, int a7, int a8) {
    return a1 + a2 + a3 + a4 + a5 + a6 + a7 + a8;
}

int store_classify(int value) {
    if (value == 1) return 1;
    if (value == 2) return 2;
    if (value == 3) return 3;
    if (value == 4) return 4;
    if (value == 5) return 5;
    if (value == 6) return 6;
    if (value == 7) return 7;
    if (value == 8) return 8;
    if (value == 9) return 9;
    if (value == 10) return 10;
    if (value == 11) return 11;
    if (value == 12) return 12;
    return 0;
}
"#;

const FIXTURE_CPP: &str = r#"class Store {
public:
    int put(int a1, int a2, int a3, int a4, int a5, int a6, int a7, int a8) {
        return a1 + a2 + a3 + a4 + a5 + a6 + a7 + a8;
    }
    int classify(int value) {
        if (value == 1) return 1;
        if (value == 2) return 2;
        if (value == 3) return 3;
        if (value == 4) return 4;
        if (value == 5) return 5;
        if (value == 6) return 6;
        if (value == 7) return 7;
        if (value == 8) return 8;
        if (value == 9) return 9;
        if (value == 10) return 10;
        if (value == 11) return 11;
        if (value == 12) return 12;
        return 0;
    }
};
"#;

const FIXTURE_JAVA: &str = r#"public class Store {
    public int put(int a1, int a2, int a3, int a4, int a5, int a6, int a7, int a8) {
        return a1 + a2 + a3 + a4 + a5 + a6 + a7 + a8;
    }

    public int classify(int value) {
        if (value == 1) return 1;
        if (value == 2) return 2;
        if (value == 3) return 3;
        if (value == 4) return 4;
        if (value == 5) return 5;
        if (value == 6) return 6;
        if (value == 7) return 7;
        if (value == 8) return 8;
        if (value == 9) return 9;
        if (value == 10) return 10;
        if (value == 11) return 11;
        if (value == 12) return 12;
        return 0;
    }
}
"#;

const FIXTURE_PHP: &str = r#"<?php
function store_put($a1, $a2, $a3, $a4, $a5, $a6, $a7, $a8) {
    return $a1 + $a2 + $a3 + $a4 + $a5 + $a6 + $a7 + $a8;
}

function store_classify($value) {
    if ($value == 1) return 1;
    if ($value == 2) return 2;
    if ($value == 3) return 3;
    if ($value == 4) return 4;
    if ($value == 5) return 5;
    if ($value == 6) return 6;
    if ($value == 7) return 7;
    if ($value == 8) return 8;
    if ($value == 9) return 9;
    if ($value == 10) return 10;
    if ($value == 11) return 11;
    if ($value == 12) return 12;
    return 0;
}
"#;

const FIXTURE_JS: &str = r#"function storePut(a1, a2, a3, a4, a5, a6, a7, a8) {
  return a1 + a2 + a3 + a4 + a5 + a6 + a7 + a8;
}

function storeClassify(value) {
  if (value === 1) return 1;
  if (value === 2) return 2;
  if (value === 3) return 3;
  if (value === 4) return 4;
  if (value === 5) return 5;
  if (value === 6) return 6;
  if (value === 7) return 7;
  if (value === 8) return 8;
  if (value === 9) return 9;
  if (value === 10) return 10;
  if (value === 11) return 11;
  if (value === 12) return 12;
  return 0;
}
"#;

/// `tldr smells <project>` must emit a non-null `summary` object with
/// `total_smells` and `by_type` populated. Pre-fix C returned
/// `summary: null`. Already-fixed; this regression pin also verifies
/// cpp/java/php/js to catch any future reintroduction.
///
/// Hermetic by construction (val003-adjacent hardening): the original pin
/// iterated five real checkouts under `/tmp/repos/*` and FAILED whenever
/// none of them was checked out (`tested >= 1`), so the suite broke
/// spuriously on every machine without the corpus. The intent — the summary
/// SHAPE the AGG13-17 fix guarantees, across the same five languages — is
/// fully served by minimal tempdir projects, so the fixture is generated
/// in-test and the external-repo dependency is gone.
#[test]
fn agg13_17_smells_summary_populated_multi_lang() {
    let fixtures: &[(&str, &str, &str)] = &[
        ("c", "store.c", FIXTURE_C),
        ("cpp", "store.cpp", FIXTURE_CPP),
        ("java", "Store.java", FIXTURE_JAVA),
        ("php", "store.php", FIXTURE_PHP),
        ("js", "store.js", FIXTURE_JS),
    ];
    for (lang, filename, source) in fixtures {
        let dir = tempfile::Builder::new()
            .prefix(&format!("agg13-17-{lang}-"))
            .tempdir()
            .expect("tempdir fixture project");
        std::fs::write(dir.path().join(filename), source).expect("write fixture file");

        let out = tldr_cmd()
            .arg("smells")
            .arg(dir.path())
            .args(["--format", "json"])
            .output()
            .expect("spawn tldr smells");
        assert!(
            out.status.success(),
            "{lang}: tldr smells exited non-zero: stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        let report: Value = serde_json::from_str(&stdout)
            .map_err(|e| format!("{lang}: parse smells JSON: {e}\nstdout: {stdout}"))
            .expect("smells JSON");

        let summary = &report["summary"];
        assert!(
            !summary.is_null(),
            "{lang}: summary is null (AGG13-17 regression)"
        );
        assert!(
            summary.get("total_smells").is_some(),
            "{lang}: summary missing total_smells field"
        );
        assert!(
            summary.get("by_type").is_some(),
            "{lang}: summary missing by_type field"
        );
        // Non-vacuous (the d09c63e1 lesson): the fixture must actually scan
        // a file and trip the detectors, so the summary carries real
        // content — a shape-only assert over an empty scan proves nothing.
        let total = summary["total_smells"].as_u64().unwrap_or(0);
        assert!(
            total >= 1,
            "{lang}: total_smells ({total}) must be >= 1 — the fixture is \
             designed to produce LongParameterList/LongMethod findings"
        );
        assert!(
            report["files_scanned"].as_u64().unwrap_or(0) >= 1,
            "{lang}: files_scanned must be >= 1"
        );
    }
}

// =============================================================================
// AGG13-18: PHP magic methods are not flagged as snake_case violations
// =============================================================================

/// `tldr patterns php-symfony-string` must NOT flag any function
/// whose name starts with `__` followed by an ASCII letter
/// (PHP magic methods: `__construct`, `__invoke`, `__toString`,
/// etc.). Pre-fix the audit reported 5 such false positives.
#[test]
fn agg13_18_php_patterns_allows_magic_methods() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "Str.php",
        "<?php\nclass Str\n{\n    public function __construct(private string $v = '') {}\n\n    public function __invoke(): string { return $this->v; }\n\n    public function __toString(): string { return $this->v; }\n\n    public function upper_case(): string { return strtoupper($this->v); }\n\n    public function lowerCase(): string { return strtolower($this->v); }\n\n    public function trimAll(): string { return trim($this->v); }\n\n    public function _helper(): string { return $this->v; }\n}\n",
    );
    let path = d.path().display().to_string();
    let report = run_json(&["patterns", &path, "--format", "json"]);
    // Post-fix `naming.violations` may be omitted entirely when there
    // are no violations (default-skipped Vec serializer). Pre-fix the
    // array was always present and contained 5 dunder false positives.
    // Either shape is acceptable as long as zero dunders are flagged.
    let empty_arr = Vec::<Value>::new();
    let violations = report["naming"]["violations"]
        .as_array()
        .unwrap_or(&empty_arr);
    let dunder_violations: Vec<&str> = violations
        .iter()
        .filter_map(|v| v["name"].as_str())
        .filter(|n| {
            // PHP magic-method shape: starts with `__` + ASCII letter.
            let bytes = n.as_bytes();
            bytes.len() > 2
                && bytes[0] == b'_'
                && bytes[1] == b'_'
                && bytes[2].is_ascii_alphabetic()
        })
        .collect();
    assert!(
        dunder_violations.is_empty(),
        "expected zero dunder violations, got {:?}",
        dunder_violations
    );
    // The violation list is really computed on this fixture: the two camelCase
    // methods are flagged, the three magic methods and `_helper` are not.
    let mut flagged: Vec<&str> = violations
        .iter()
        .filter_map(|v| v["name"].as_str())
        .collect();
    flagged.sort_unstable();
    assert_eq!(
        flagged,
        vec!["lowerCase", "trimAll"],
        "violations: {report}"
    );
    // Sanity check: the patterns scan still ran (naming object
    // present with at least the `functions` field). Pre-fix this was
    // always populated; we keep it as a presence check.
    assert!(
        report["naming"]["functions"].is_string(),
        "expected naming.functions to be a string, got: {}",
        report["naming"]
    );
}
