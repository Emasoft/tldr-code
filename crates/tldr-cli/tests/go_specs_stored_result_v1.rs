//! go-specs-stored-result-v1 (TRDD-7ZUNHAHA): `tldr specs --from-tests` on a Go test
//! whose `if` condition calls a builtin or assertion helper (`len`, `reflect.DeepEqual`,
//! `errors.Is`, ...) on a variable that holds the result of the function under test.
//! The helper used to be named as the function under test; the call that assigned the
//! variable must be named instead.

use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use tempfile::TempDir;

const GO_TEST: &str = "package parse\n\nimport (\n\t\"errors\"\n\t\"reflect\"\n\t\"testing\"\n)\n\nfunc TestStoredLen(t *testing.T) {\n\tgot := Parse(\"a\")\n\tif len(got) != 2 {\n\t\tt.Errorf(\"bad len %d\", len(got))\n\t}\n}\n\nfunc TestStoredDeepEqual(t *testing.T) {\n\tgot := Parse(\"a\")\n\twant := []string{\"a\", \"a\"}\n\tif !reflect.DeepEqual(got, want) {\n\t\tt.Errorf(\"got %v want %v\", got, want)\n\t}\n}\n\nfunc TestStoredErrorsIs(t *testing.T) {\n\t_, err := Parse2(\"a\")\n\tif !errors.Is(err, ErrBad) {\n\t\tt.Errorf(\"wrong error %v\", err)\n\t}\n}\n\nfunc TestControlDirect(t *testing.T) {\n\tif Parse(\"a\") == nil {\n\t\tt.Errorf(\"nil\")\n\t}\n}\n\nfunc TestNestedLen(t *testing.T) {\n\tif len(Parse(\"a\")) != 2 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";

fn futs_of(report: &Value, test_fn: &str) -> Vec<String> {
    let mut names = Vec::new();
    for f in report["functions"].as_array().expect("functions array") {
        for p in f["property_specs"].as_array().expect("property_specs") {
            if p["test_function"] == test_fn {
                names.push(p["function"].as_str().expect("function").to_string());
            }
        }
    }
    names
}

fn report() -> Value {
    report_of(GO_TEST)
}

fn report_of(src: &str) -> Value {
    let d = TempDir::new().expect("tempdir");
    let file = d.path().join("parse_test.go");
    fs::write(&file, src).expect("write fixture");
    let out = Command::new(assert_cmd::cargo::cargo_bin!("tldr"))
        .args(["specs", "--from-tests"])
        .arg(&file)
        .args(["--format", "json"])
        .output()
        .expect("spawn tldr");
    serde_json::from_slice(&out.stdout).expect("JSON output")
}

#[test]
fn go_stored_result_len_names_the_producing_call() {
    assert_eq!(futs_of(&report(), "TestStoredLen"), vec!["Parse"]);
}

#[test]
fn go_stored_result_deep_equal_names_the_producing_call() {
    assert_eq!(futs_of(&report(), "TestStoredDeepEqual"), vec!["Parse"]);
}

#[test]
fn go_stored_result_errors_is_names_the_producing_call() {
    assert_eq!(futs_of(&report(), "TestStoredErrorsIs"), vec!["Parse2"]);
}

#[test]
fn go_direct_call_in_if_is_unchanged() {
    assert_eq!(futs_of(&report(), "TestControlDirect"), vec!["Parse"]);
}

#[test]
fn go_helper_wrapping_the_call_names_the_inner_call() {
    assert_eq!(futs_of(&report(), "TestNestedLen"), vec!["Parse"]);
}

#[test]
fn go_error_text_check_names_the_producing_call() {
    let src = "package parse\n\nfunc TestErrText(t *testing.T) {\n\t_, err := Parse2(\"a\")\n\tif !strings.Contains(err.Error(), \"bad\") {\n\t\tt.Errorf(\"wrong error\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestErrText"), vec!["Parse2"]);
}

#[test]
fn go_project_method_named_like_a_helper_is_not_skipped() {
    let src = "package parse\n\nfunc TestOwnContains(t *testing.T) {\n\ts := New()\n\tif !s.Contains(\"x\") {\n\t\tt.Errorf(\"missing\")\n\t}\n}\n";
    assert_eq!(
        futs_of(&report_of(src), "TestOwnContains"),
        vec!["Contains"]
    );
}

#[test]
fn go_stored_result_checked_inside_a_subtest_closure() {
    let src = "package parse\n\nfunc TestSub(t *testing.T) {\n\tgot := Parse(\"a\")\n\tt.Run(\"x\", func(t *testing.T) {\n\t\tif len(got) != 2 {\n\t\t\tt.Errorf(\"bad\")\n\t\t}\n\t})\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestSub"), vec!["Parse"]);
}

#[test]
fn go_expected_side_builder_is_not_the_function_under_test() {
    let src = "package parse\n\nfunc TestBuilder(t *testing.T) {\n\tgot := Parse(\"a\")\n\tif !reflect.DeepEqual(got, Build()) {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestBuilder"), vec!["Parse"]);
}

#[test]
fn go_nested_call_argument_is_not_traced_to_a_setup_call() {
    let src = "package parse\n\nfunc TestNestedSetup(t *testing.T) {\n\tx := Setup()\n\tif len(Parse(x)) != 2 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestNestedSetup"), vec!["Parse"]);
}

#[test]
fn go_call_argument_wins_over_a_later_identifier_argument() {
    let src = "package parse\n\nfunc TestContainsCall(t *testing.T) {\n\tprefix := Make()\n\tif !strings.Contains(Name(), prefix) {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestContainsCall"), vec!["Name"]);
}

#[test]
fn go_helper_nested_in_a_helper_names_the_inner_call() {
    let src = "package parse\n\nfunc TestNestedHelperCall(t *testing.T) {\n\tif len(strings.Fields(Parse(\"a\"))) != 2 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(
        futs_of(&report_of(src), "TestNestedHelperCall"),
        vec!["Parse"]
    );
}

#[test]
fn go_helper_nested_in_a_helper_traces_its_identifier_argument() {
    let src = "package parse\n\nfunc TestNestedHelperIdent(t *testing.T) {\n\tgot := Parse(\"a\")\n\tif len(strings.Split(got, \",\")) != 2 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(
        futs_of(&report_of(src), "TestNestedHelperIdent"),
        vec!["Parse"]
    );
}

#[test]
fn go_field_access_argument_traces_the_stored_result() {
    let src = "package parse\n\nfunc TestFieldArg(t *testing.T) {\n\tgot := Parse(\"a\")\n\tif !reflect.DeepEqual(got.Items, want) {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestFieldArg"), vec!["Parse"]);
}

#[test]
fn go_index_argument_traces_the_stored_result() {
    let src = "package parse\n\nfunc TestIndexArg(t *testing.T) {\n\tgot := Parse(\"a\")\n\tif len(got[0]) != 1 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestIndexArg"), vec!["Parse"]);
}

#[test]
fn go_arithmetic_argument_traces_the_stored_result() {
    let src = "package parse\n\nfunc TestArithArg(t *testing.T) {\n\tgot := Parse(\"a\")\n\tif math.Abs(got-want) > 0.1 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestArithArg"), vec!["Parse"]);
}

#[test]
fn go_nearer_inner_binding_wins_over_outer_one() {
    let src = "package parse\n\nfunc TestShadow(t *testing.T) {\n\tgot := Outer(\"a\")\n\tt.Run(\"x\", func(t *testing.T) {\n\t\tgot := Inner(\"a\")\n\t\tif len(got) != 2 {\n\t\t\tt.Errorf(\"bad\")\n\t\t}\n\t})\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestShadow"), vec!["Inner"]);
}

#[test]
fn go_expected_side_identifier_first_still_names_the_actual_producer() {
    let src = "package parse\n\nfunc TestWantFirst(t *testing.T) {\n\twant := Build()\n\tgot := Parse(\"a\")\n\tif !reflect.DeepEqual(want, got) {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestWantFirst"), vec!["Parse"]);
}

#[test]
fn go_outer_binding_is_found_for_a_plain_comparison_in_a_closure() {
    let src = "package parse\n\nfunc TestOuterPlain(t *testing.T) {\n\tgot := Parse(\"a\")\n\tt.Run(\"x\", func(t *testing.T) {\n\t\tif got != nil {\n\t\t\tt.Errorf(\"bad\")\n\t\t}\n\t})\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestOuterPlain"), vec!["Parse"]);
}

#[test]
fn go_setup_call_error_checked_through_a_helper_names_the_setup_call() {
    // Pins the disclosed trade-off: with a helper, `err` is traced.
    let src = "package parse\n\nfunc TestSetupErr(t *testing.T) {\n\t_, err := Open(\"a\")\n\tif !errors.Is(err, ErrBad) {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestSetupErr"), vec!["Open"]);
}

#[test]
fn go_arithmetic_argument_with_a_call_names_that_call() {
    let src = "package parse\n\nfunc TestArithCall(t *testing.T) {\n\tx := Setup()\n\tif math.Abs(Compute(x)-1) > 0.1 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestArithCall"), vec!["Compute"]);
}

#[test]
fn go_type_conversion_is_a_wrapper_not_the_function_under_test() {
    let src = "package parse\n\nfunc TestConv(t *testing.T) {\n\tout := Parse(\"a\")\n\tif !strings.Contains(string(out), \"x\") {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestConv"), vec!["Parse"]);
}

#[test]
fn go_len_of_expected_field_against_len_of_result_names_the_result_producer() {
    let src = "package parse\n\nfunc TestLenBoth(t *testing.T) {\n\ttt := struct{ want []byte }{}\n\tgot := Parse(\"a\")\n\tif len(tt.want) != len(got) {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestLenBoth"), vec!["Parse"]);
}

#[test]
fn go_expected_named_field_of_the_result_still_traces_the_result() {
    let src = "package parse\n\nfunc TestExpectedField(t *testing.T) {\n\tgot := Parse(\"a\")\n\tif len(got.expectedLen) != 1 {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestExpectedField"), vec!["Parse"]);
}

#[test]
fn go_byte_slice_conversion_is_a_wrapper_not_the_function_under_test() {
    let src = "package parse\n\nfunc TestByteConv(t *testing.T) {\n\tout := Parse(\"a\")\n\tif !bytes.Equal([]byte(out), want) {\n\t\tt.Errorf(\"bad\")\n\t}\n}\n";
    assert_eq!(futs_of(&report_of(src), "TestByteConv"), vec!["Parse"]);
}
