//! language-specific-bugs-v1 (P14 follow-up): per-language bug fixes
//! surfaced by the phase-14 audit but not addressed by P14-A
//! (cross-language resolver) or P14-B (sibling-resolver gaps).
//!
//! TRDD-2U7D9PNS: these tests used to be `#[ignore]`d "big-repo audits" over upstream clones
//! under `/tmp/repos`, and each one silently RETURNED when its clone was missing (so
//! `--ignored` counted them as passed). They now build a small inline fixture in a temp
//! folder with the code shape each bug needed (numeric thresholds scaled to the fixture)
//! and run the binary cargo built; none depends on a clone.
//!
//! Bugs covered:
//!
//! - AGG14-2  Java MockMvc fluent assertions in `specs --from-tests`
//! - AGG14-7  TypeScript call graph empty on src/build/ source layouts
//! - AGG14-9  Rust `specs --from-tests` recognising `#[test]` items
//! - AGG14-10 Rust `interface` collecting `pub fn` from impl blocks
//! - AGG14-11 Scala `importers` matching dotted FQCN imports
//! - AGG14-12 Java `reaching-defs` not flagging class-level final fields
//! - AGG14-15 Java `api-check` JV001 excluding `== null` idiom
//! - AGG14-16 Java `explain` callees + caller.line populated
//! - AGG14-17 Java `interface` flattening class methods to functions[]

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn tldr_bin() -> std::path::PathBuf {
    assert_cmd::cargo::cargo_bin!("tldr").to_path_buf()
}

fn run_tldr(args: &[&str]) -> (i32, String) {
    let out = Command::new(tldr_bin())
        .args(args)
        .output()
        .expect("failed to run tldr binary");
    let exit = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    (exit, stdout)
}

fn parse_json(out: &str) -> serde_json::Value {
    serde_json::from_str(out)
        .map_err(|e| format!("tldr output is not JSON: {}\nstdout: {}", e, out))
        .expect("JSON output")
}

/// Write `content` to `<root>/<rel>` (creating folders); return the absolute path.
fn put(root: &Path, rel: &str, content: &str) -> String {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(&path, content).expect("write fixture");
    path.display().to_string()
}

const OWNER_CONTROLLER: &str = "package demo;\n\nimport java.util.List;\n\npublic class OwnerController {\n\n    private final OwnerRepository owners;\n\n    public OwnerController(OwnerRepository owners) {\n        this.owners = owners;\n    }\n\n    public String processFindForm(String lastName, int page) {\n        List<String> results = findPaginatedForOwnersLastName(page, lastName);\n        if (results.isEmpty()) {\n            return \"owners/findOwners\";\n        }\n        return \"owners/ownersList\";\n    }\n\n    private List<String> findPaginatedForOwnersLastName(int page, String lastName) {\n        String key = lastName == null ? \"\" : lastName;\n        if (key != null && page > 0) {\n            return this.owners.findByLastNameStartingWith(key, page);\n        }\n        return this.owners.findAll(page);\n    }\n\n    public String showOwner(int ownerId) {\n        return \"owners/ownerDetails\" + ownerId;\n    }\n\n    public String initFindForm() {\n        return \"owners/findOwners\";\n    }\n\n    public String initCreationForm() {\n        return \"owners/createOrUpdateOwnerForm\";\n    }\n}\n";

const OWNER_REPOSITORY: &str = "package demo;\n\nimport java.util.List;\n\npublic interface OwnerRepository {\n    List<String> findByLastNameStartingWith(String lastName, int page);\n\n    List<String> findAll(int page);\n}\n";

// ============================================================================
// Bug 1 (AGG14-2): Java MockMvc fluent assertions in specs --from-tests
// ============================================================================

#[test]
fn java_mockmvc_specs_from_tests() {
    let d = TempDir::new().expect("tempdir");
    let path = put(
        d.path(),
        "src/test/java/demo/OwnerControllerTests.java",
        "package demo;\n\nimport org.junit.jupiter.api.Test;\n\nclass OwnerControllerTests {\n    private MockMvc mockMvc;\n\n    @Test\n    void testInitCreationForm() throws Exception {\n        mockMvc.perform(get(\"/owners/new\")).andExpect(status().isOk()).andExpect(view().name(\"owners/createOrUpdateOwnerForm\"));\n    }\n\n    @Test\n    void testProcessCreationFormSuccess() throws Exception {\n        mockMvc.perform(post(\"/owners/new\").param(\"firstName\", \"Joe\")).andExpect(status().is3xxRedirection());\n    }\n\n    @Test\n    void testShowOwner() throws Exception {\n        mockMvc.perform(get(\"/owners/{ownerId}\", 1)).andExpect(status().isOk()).andExpect(model().attribute(\"owner\", hasProperty(\"lastName\", is(\"Franklin\"))));\n    }\n}\n",
    );
    let (rc, out) = run_tldr(&["specs", "--from-tests", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr specs --from-tests exited non-zero");
    let v = parse_json(&out);
    let total = v["summary"]["total_specs"].as_u64().unwrap_or(0);
    let scanned = v["summary"]["test_functions_scanned"].as_u64().unwrap_or(0);
    assert_eq!(
        total, 8,
        "java MockMvc specs total ({}) should be 8 across the 3 @Test methods",
        total
    );
    assert_eq!(
        scanned, 3,
        "java test_functions_scanned ({}) should be 3",
        scanned
    );
}

// ============================================================================
// Bug 2 (AGG14-7): TypeScript call graph nodes/edges populated on a repo
// whose source lives under src/build/ (which was previously excluded as a
// build-artifact directory).
// ============================================================================

#[test]
fn typescript_call_graph_under_src_build() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "src/build/emitter.ts",
        "export function quote(s: string): string {\n    return \"\\\"\" + s + \"\\\"\";\n}\nexport function indent(n: number): string {\n    return \" \".repeat(n);\n}\nexport function emitProp(name: string): string {\n    return indent(2) + quote(name);\n}\nexport function emitMethod(name: string): string {\n    return indent(2) + name + \"()\" + emitProp(name);\n}\nexport function emitInterface(name: string): string {\n    return \"interface \" + name + \" {\" + emitMethod(\"a\") + emitProp(\"b\") + \"}\";\n}\nexport function emitAll(names: string[]): string {\n    return names.map(emitInterface).join(\"\\n\");\n}\n",
    );
    let path = d.path().display().to_string();
    let (rc, out) = run_tldr(&["calls", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr calls exited non-zero");
    let v = parse_json(&out);
    let nodes = v["nodes"].as_array().map(|a| a.len()).unwrap_or(0);
    let edges = v["edges"].as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(
        nodes, 6,
        "ts call graph nodes ({}) should be 6 (emitter.ts has 6 functions)",
        nodes
    );
    assert_eq!(
        edges, 6,
        "ts call graph edges ({}) should be 6 (emitter.ts inter-function calls: \
         emitProp->indent/quote, emitMethod->indent/emitProp, emitInterface->emitMethod/emitProp)",
        edges
    );
}

// ============================================================================
// Bug 3 (AGG14-9): Rust specs --from-tests on lib.rs with inline #[test] mod
// ============================================================================

const GLOBSET_LIB: &str = "pub struct GlobSet { n: usize }\n\nimpl GlobSet {\n    pub fn empty() -> GlobSet { GlobSet { n: 0 } }\n    pub fn is_empty(&self) -> bool { self.n == 0 }\n    pub fn len(&self) -> usize { self.n }\n    pub fn is_match(&self, p: &str) -> bool { !p.is_empty() && self.n > 0 }\n    pub fn matches(&self, p: &str) -> Vec<usize> { if self.is_match(p) { vec![0] } else { vec![] } }\n}\n\npub struct Glob { pat: String }\n\nimpl Glob {\n    pub fn new(p: &str) -> Glob { Glob { pat: p.to_string() } }\n    pub fn glob(&self) -> &str { &self.pat }\n    pub fn compile(&self) -> GlobSet { GlobSet { n: self.pat.len() } }\n    pub fn matcher(&self) -> GlobSet { self.compile() }\n    pub fn regex(&self) -> String { self.pat.clone() }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn empty_set_matches_nothing() {\n        let set = GlobSet::empty();\n        assert!(set.is_empty());\n        assert_eq!(set.len(), 0);\n    }\n\n    #[test]\n    fn glob_roundtrip() {\n        let g = Glob::new(\"*.rs\");\n        assert_eq!(g.glob(), \"*.rs\");\n        assert!(g.compile().is_match(\"a.rs\"));\n    }\n}\n";

#[test]
fn rust_specs_inline_test_module() {
    let d = TempDir::new().expect("tempdir");
    let path = put(d.path(), "crates/globset/src/lib.rs", GLOBSET_LIB);
    let (rc, out) = run_tldr(&["specs", "--from-tests", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr specs --from-tests exited non-zero");
    let v = parse_json(&out);
    let total = v["summary"]["total_specs"].as_u64().unwrap_or(0);
    let scanned = v["summary"]["test_functions_scanned"].as_u64().unwrap_or(0);
    assert_eq!(
        total, 2,
        "rust specs total ({}) should be 2 from the 2 #[test] items",
        total
    );
    assert_eq!(
        scanned, 2,
        "rust test_functions_scanned ({}) should be 2",
        scanned
    );
}

// ============================================================================
// Bug 4 (AGG14-10): Rust interface gathers methods from impl blocks
// ============================================================================

#[test]
fn rust_interface_impl_methods() {
    let d = TempDir::new().expect("tempdir");
    let path = put(d.path(), "crates/globset/src/lib.rs", GLOBSET_LIB);
    let (rc, out) = run_tldr(&["interface", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr interface exited non-zero");
    let v = parse_json(&out);
    let classes = v["classes"].as_array().expect("classes array");
    let total_methods: usize = classes
        .iter()
        .map(|c| c["methods"].as_array().map(|m| m.len()).unwrap_or(0))
        .sum();
    assert_eq!(
        total_methods, 10,
        "rust interface total methods across all impl blocks ({}) should be 10",
        total_methods
    );
    // Specifically verify GlobSet has its methods (5 in the fixture impl block;
    // 13 in ripgrep globset/src/lib.rs).
    let glob_set_methods = classes
        .iter()
        .find(|c| c["name"].as_str() == Some("GlobSet"))
        .and_then(|c| c["methods"].as_array().map(|m| m.len()))
        .unwrap_or(0);
    assert_eq!(
        glob_set_methods, 5,
        "GlobSet methods ({})",
        glob_set_methods
    );
}

// ============================================================================
// Bug 5a (AGG14-11): Scala importers FQCN match for dotted import paths
// ============================================================================

#[test]
fn scala_importers_fqcn_subpath() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "core/Main.scala",
        "package demo\nimport cats.effect.kernel.Ref\nobject Main { def run(): Int = 1 }\n",
    );
    put(
        d.path(),
        "core/Other.scala",
        "package demo\nimport scala.collection.mutable\nobject Other { def run(): Int = 2 }\n",
    );
    let path = d.path().display().to_string();
    // The tree has a file importing `cats.effect.kernel.X` — a query for
    // the package prefix `cats.effect` should also match it, and only it.
    let (rc, out) = run_tldr(&["importers", "cats.effect", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr importers exited non-zero");
    let v = parse_json(&out);
    let total = v["total"].as_u64().unwrap_or(0);
    assert_eq!(
        total, 1,
        "scala importers for 'cats.effect' ({}) should be 1; payload={}",
        total, out
    );
}

// ============================================================================
// Bug 6 (AGG14-12): Java reaching-defs does not flag class-level final
// fields (DI-injected `owners`).
// ============================================================================

#[test]
fn java_reaching_defs_no_class_field_fp() {
    let d = TempDir::new().expect("tempdir");
    let path = put(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        OWNER_CONTROLLER,
    );
    let (rc, out) = run_tldr(&[
        "reaching-defs",
        &path,
        "findPaginatedForOwnersLastName",
        "--format",
        "json",
    ]);
    assert_eq!(rc, 0, "tldr reaching-defs exited non-zero");
    let v = parse_json(&out);
    // The function must really have been analysed (it reads `owners` twice).
    assert!(
        v.get("uninitialized").is_some(),
        "reaching-defs must emit an `uninitialized` array; output: {}",
        out
    );
    let uninit = v["uninitialized"].as_array().cloned().unwrap_or_default();
    let owners_flagged = uninit
        .iter()
        .filter(|u| u["var"].as_str() == Some("owners"))
        .count();
    assert_eq!(
        owners_flagged, 0,
        "owners (class-level final field) should NOT be flagged uninitialized"
    );
}

// ============================================================================
// Bug 7 (AGG14-15): Java api-check JV001 excludes `== null` comparisons
// ============================================================================

#[test]
fn java_api_check_no_null_comparison_fp() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        OWNER_CONTROLLER,
    );
    // A real string `==` so the rule is known to fire on this tree.
    put(
        d.path(),
        "src/main/java/demo/Same.java",
        "package demo;\n\npublic class Same {\n    public boolean same(String s) { return s == \"x\"; }\n}\n",
    );
    let path = d.path().join("src/main/java").display().to_string();
    let (rc, out) = run_tldr(&["api-check", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr api-check exited non-zero");
    let v = parse_json(&out);
    let findings = v["findings"].as_array().cloned().unwrap_or_default();
    let jv001: Vec<_> = findings
        .iter()
        .filter(|f| f["rule"]["id"].as_str() == Some("JV001"))
        .collect();
    assert_eq!(
        jv001.len(),
        1,
        "JV001 must still flag the one real string `==` (Same.java); findings: {}",
        out
    );
    let jv001_null_lines: Vec<_> = jv001
        .iter()
        .filter(|f| {
            let ctx = f["code_context"].as_str().unwrap_or("");
            ctx.contains("== null") || ctx.contains("!= null")
        })
        .collect();
    assert_eq!(
        jv001_null_lines.len(),
        0,
        "JV001 should NOT flag `== null` / `!= null`; got {} findings",
        jv001_null_lines.len()
    );
}

// ============================================================================
// Bug 8 (AGG14-16): Java explain populates callees and non-zero caller.line
// ============================================================================

#[test]
fn java_explain_callees_and_caller_line() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "src/main/java/demo/OwnerRepository.java",
        OWNER_REPOSITORY,
    );
    let path = put(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        OWNER_CONTROLLER,
    );
    let (rc, out) = run_tldr(&[
        "explain",
        &path,
        "findPaginatedForOwnersLastName",
        "--format",
        "json",
    ]);
    assert_eq!(rc, 0, "tldr explain exited non-zero");
    let v = parse_json(&out);
    let callees = v["callees"].as_array().cloned().unwrap_or_default();
    let callee_names: Vec<&str> = callees.iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(
        callee_names,
        vec!["findByLastNameStartingWith", "findAll"],
        "java explain callees should be the 2 repository calls; got {}",
        out
    );
    let callers = v["callers"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        callers.len(),
        1,
        "java explain callers ({}) should be 1 (called by processFindForm)",
        callers.len()
    );
    for c in &callers {
        let line = c["line"].as_u64().unwrap_or(0);
        assert_eq!(
            line,
            14,
            "java explain caller.line ({}) should be the callsite line 14 of '{:?}'",
            line,
            c["name"].as_str().unwrap_or("?")
        );
    }
}

// ============================================================================
// Bug 9 (AGG14-17): Java interface flattens class methods to top-level
// functions[] for class-only languages.
// ============================================================================

#[test]
fn java_interface_flattens_methods_to_functions() {
    let d = TempDir::new().expect("tempdir");
    let path = put(
        d.path(),
        "src/main/java/demo/OwnerController.java",
        OWNER_CONTROLLER,
    );
    let (rc, out) = run_tldr(&["interface", &path, "--format", "json"]);
    assert_eq!(rc, 0, "tldr interface exited non-zero");
    let v = parse_json(&out);
    let classes = v["classes"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        classes.len(),
        1,
        "java interface should find OwnerController class"
    );
    let functions = v["functions"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        functions.len(),
        6,
        "java interface should flatten the 6 class methods (constructor included) to functions[] (got {})",
        functions.len()
    );
}

// ============================================================================
// Non-regression checks: P12 / P13 fixes still hold
// ============================================================================

#[test]
fn nonreg_go_specs_still_works() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "router.go",
        "package router\n\ntype Param struct{ Key, Value string }\ntype Params []Param\n\nfunc (ps Params) ByName(name string) string {\n\tfor _, p := range ps {\n\t\tif p.Key == name {\n\t\t\treturn p.Value\n\t\t}\n\t}\n\treturn \"\"\n}\n\ntype Router struct{}\n\nfunc New() *Router { return &Router{} }\n",
    );
    put(
        d.path(),
        "router_test.go",
        "package router\n\nimport \"testing\"\n\nfunc TestParamsByName(t *testing.T) {\n\tps := Params{Param{\"a\", \"1\"}}\n\tif ps.ByName(\"a\") != \"1\" {\n\t\tt.Errorf(\"want 1\")\n\t}\n\tif ps.ByName(\"zz\") != \"\" {\n\t\tt.Errorf(\"want empty\")\n\t}\n}\n\nfunc TestRouterAPI(t *testing.T) {\n\tif New() == nil {\n\t\tt.Fatal(\"nil router\")\n\t}\n}\n",
    );
    let path = d.path().display().to_string();
    let (rc, out) = run_tldr(&["specs", "--from-tests", &path, "--format", "json"]);
    assert_eq!(rc, 0);
    let v = parse_json(&out);
    let total = v["summary"]["total_specs"].as_u64().unwrap_or(0);
    assert_eq!(total, 3, "go specs total ({}) should remain 3", total);
}

#[test]
fn nonreg_php_specs_still_works() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "StringTest.php",
        "<?php\nuse PHPUnit\\Framework\\TestCase;\n\nfinal class StringTest extends TestCase\n{\n    public function testLength(): void\n    {\n        $this->assertSame(3, strlen('abc'));\n    }\n\n    public function testUpper(): void\n    {\n        $this->assertEquals('ABC', strtoupper('abc'));\n        $this->assertTrue(ctype_upper('ABC'));\n    }\n}\n",
    );
    let path = d.path().display().to_string();
    let (rc, out) = run_tldr(&["specs", "--from-tests", &path, "--format", "json"]);
    assert_eq!(rc, 0);
    let v = parse_json(&out);
    let total = v["summary"]["total_specs"].as_u64().unwrap_or(0);
    assert_eq!(total, 3, "php specs total ({}) should remain 3", total);
}

#[test]
fn nonreg_python_interface_still_works() {
    let d = TempDir::new().expect("tempdir");
    let path = put(
        d.path(),
        "src/flask/app.py",
        "class Flask:\n    def __init__(self, name):\n        self.name = name\n\n    def route(self, rule):\n        return rule\n\n    def run(self):\n        return self.name\n\n    def add_url_rule(self, rule):\n        return rule\n\n\nclass Config(dict):\n    def from_object(self, obj):\n        return obj\n\n\ndef create_app(name):\n    return Flask(name)\n\n\ndef make_response(rv):\n    return rv\n",
    );
    let (rc, out) = run_tldr(&["interface", &path, "--format", "json"]);
    assert_eq!(rc, 0);
    let v = parse_json(&out);
    let classes = v["classes"].as_array().map(|a| a.len()).unwrap_or(0);
    let functions = v["functions"].as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(
        classes, 2,
        "python interface app.py should still report its 2 classes (got {})",
        classes
    );
    // python interface puts module-level functions in functions[] but
    // class methods inside class entries — flattening is JV/Kotlin only.
    // Verify we didn't accidentally flatten Python class methods too.
    assert_eq!(
        functions, 2,
        "python interface should list only the 2 module-level functions, not flattened class methods (got {} functions)",
        functions
    );
}

#[test]
fn nonreg_lua_smells_kind_populated() {
    let d = TempDir::new().expect("tempdir");
    put(
        d.path(),
        "script/server.lua",
        "local M = {}\n\nfunction M.handle(a, b, c, d, e, f, g, h)\n    if a then\n        if b then\n            if c then\n                if d then\n                    if e then\n                        return f + g + h\n                    end\n                end\n            end\n        end\n    end\n    return 0\nend\n\nreturn M\n",
    );
    let path = d.path().join("script").display().to_string();
    let (rc, out) = run_tldr(&["smells", &path, "--format", "json"]);
    assert_eq!(rc, 0);
    let v = parse_json(&out);
    let smells = v["smells"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        smells.len(),
        2,
        "lua smells should yield the 2 findings of the fixture (long_parameter_list, deep_nesting)"
    );
    // Each smell entry must have a non-null `smell_type` (the
    // categorical kind discriminator emitted by the lua categorizer).
    let null_kinds = smells
        .iter()
        .filter(|s| s["smell_type"].is_null() || s["smell_type"].as_str() == Some(""))
        .count();
    assert_eq!(
        null_kinds,
        0,
        "lua smells should never have null smell_type (got {} null entries of {} total)",
        null_kinds,
        smells.len()
    );
}

#[test]
fn nonreg_ts_interface_free_functions_still_flat() {
    let d = TempDir::new().expect("tempdir");
    let path = put(
        d.path(),
        "src/build/emitter.ts",
        "export function quote(s: string): string {\n    return \"\\\"\" + s + \"\\\"\";\n}\nexport function indent(n: number): string {\n    return \" \".repeat(n);\n}\nexport function emitProp(name: string): string {\n    return indent(2) + quote(name);\n}\nexport function emitMethod(name: string): string {\n    return indent(2) + name + \"()\" + emitProp(name);\n}\nexport function emitInterface(name: string): string {\n    return \"interface \" + name + \" {\" + emitMethod(\"a\") + emitProp(\"b\") + \"}\";\n}\nexport function emitAll(names: string[]): string {\n    return names.map(emitInterface).join(\"\\n\");\n}\n",
    );
    let (rc, out) = run_tldr(&["interface", &path, "--format", "json"]);
    assert_eq!(rc, 0);
    let v = parse_json(&out);
    // emitter.ts has top-level functions; the ts interface walker
    // should still expose them as flat entries.
    let functions = v["functions"].as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(
        functions, 6,
        "ts interface emitter.ts top-level functions ({}) should be 6",
        functions
    );
}
