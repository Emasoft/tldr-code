//! pdg-residue-by-kind-v1 (TRDD-EX9JW9O4): the node kinds the statement-span
//! recording (TRDD-3TCJKGWM) left on the per-line fallback, one decision each.
//!
//! Every fixture below was first reproduced with `tldr slice`. Two groups:
//!
//! - FIXED (a recorded span makes the slice sound or more precise):
//!   wrapped `if`/`while`/`for`/`match` headers, and the clauses of a
//!   `switch`/`when`/`match` (N2). Before the fix the second row of a wrapped
//!   condition belonged to no PDG node, and a multi-line statement inside a
//!   `case` was split into one node per row, so a backward slice DROPPED the
//!   definitions those rows use (the signature line, an earlier `b = g(a)`).
//! - PINNED (behaviour kept on purpose, with the reason): single-row headers,
//!   the Rust `?`, a nested function reached directly (own CFG, no span in the
//!   enclosing function) and one reached through a container (N1: its spans are
//!   recorded in the ENCLOSING function, attributed to the outer block).
//!
//! Every expectation is an exact line set, so a slice that grows is caught as
//! well as one that shrinks. Each fixed case also asserts the lines a sound
//! slice MUST keep (the control: a slice never drops a needed line).
//! Line numbers start at 2: each source begins with a newline.

use std::collections::HashSet;

use tldr_core::pdg::get_slice;
use tldr_core::{Language, SliceDirection};

/// Sorted backward slice of `func` from `line`.
fn back(source: &str, func: &str, line: u32, lang: Language) -> Vec<u32> {
    let set: HashSet<u32> = get_slice(source, func, line, SliceDirection::Backward, None, lang)
        .expect("slice computes");
    let mut lines: Vec<u32> = set.into_iter().collect();
    lines.sort_unstable();
    lines
}

fn assert_has(lines: &[u32], needed: &[u32], what: &str) {
    for n in needed {
        assert!(
            lines.contains(n),
            "{what}: a needed line {n} was dropped from the slice {lines:?}"
        );
    }
}

fn assert_lacks(lines: &[u32], unrelated: &[u32], what: &str) {
    for n in unrelated {
        assert!(
            !lines.contains(n),
            "{what}: unrelated line {n} came along in the slice {lines:?}"
        );
    }
}

// =============================================================================
// Wrapped Branch / LoopHeader conditions (FIXED: header span)
// =============================================================================

/// `if (a and\n b):` — `b` is used on the SECOND row of the condition. The CFG
/// reports the branch block as its first row only, so that row had no node and
/// the data edge from `b = g(a)` ended nowhere: the slice from `return x`
/// dropped line 3.
#[test]
fn wrapped_if_condition_keeps_the_definitions_it_uses() {
    let source = r#"
def f(a):
    b = g(a)
    d = h(a)
    x = 1
    if (a and
            b):
        x = 2
    return x
"#;
    let lines = back(source, "f", 9, Language::Python);
    assert_has(&lines, &[2, 3, 5, 6, 7, 8, 9], "wrapped if");
    assert_lacks(&lines, &[4], "wrapped if");
    assert_eq!(lines, vec![2, 3, 5, 6, 7, 8, 9]);
}

#[test]
fn wrapped_while_condition_keeps_the_definitions_it_uses() {
    let source = r#"
def f(a):
    b = g(a)
    d = h(a)
    x = 1
    while (a and
            b):
        x = x + 1
    return x
"#;
    let lines = back(source, "f", 9, Language::Python);
    assert_has(&lines, &[2, 3, 5, 6, 7, 8, 9], "wrapped while");
    assert_lacks(&lines, &[4], "wrapped while");
    assert_eq!(lines, vec![2, 3, 5, 6, 7, 8, 9]);
}

#[test]
fn wrapped_for_header_keeps_the_definitions_it_uses() {
    let source = r#"
def f():
    n = g1()
    m = g2()
    d = h1()
    s = 0
    for i in range(
            n,
            m):
        s = s + i
    return s
"#;
    let lines = back(source, "f", 11, Language::Python);
    assert_has(&lines, &[3, 4, 6, 7, 8, 9, 10, 11], "wrapped for");
    assert_lacks(&lines, &[5], "wrapped for");
    assert_eq!(lines, vec![3, 4, 6, 7, 8, 9, 10, 11]);
}

/// A Rust `match` whose scrutinee is a wrapped call: the signature defines `a`
/// and `b`, used only on rows 6 and 7 of the scrutinee.
#[test]
fn wrapped_match_scrutinee_keeps_the_definitions_it_uses() {
    let source = r#"
fn f(a: i32, b: i32) -> i32 {
    let k = 5;
    let mut r = 0;
    match compute(
        a,
        b,
    ) {
        1 => r = k,
        _ => r = 2,
    }
    r
}
"#;
    let lines = back(source, "f", 12, Language::Rust);
    assert_has(&lines, &[2, 3, 4, 5, 6, 7, 8, 9, 10, 12], "wrapped match");
    assert_eq!(lines, vec![2, 3, 4, 5, 6, 7, 8, 9, 10, 12]);
}

// =============================================================================
// Single-row headers and `?` (PINNED: the per-line node already is the answer)
// =============================================================================

/// A header on one row records no span: the per-line fallback makes exactly the
/// one node a span would, so nothing is gained by a span and the slice is the
/// same set it always was.
#[test]
fn single_row_headers_stay_per_line() {
    let if_source = r#"
def f(a):
    b = g(a)
    d = h(a)
    x = 1
    if (a and b):
        x = 2
    return x
"#;
    let lines = back(if_source, "f", 8, Language::Python);
    assert_eq!(lines, vec![2, 3, 5, 6, 7, 8]);
    assert_lacks(&lines, &[4], "single-row if");

    let for_source = r#"
def f(n):
    s = 0
    for i in range(n):
        s = s + i
    return s
"#;
    assert_eq!(
        back(for_source, "f", 6, Language::Python),
        vec![2, 3, 4, 5, 6]
    );
}

/// Rust `?` records no span. The branch block spans every row of the statement,
/// so the per-line nodes of one `let x = compute(\n a,\n b,\n)?;` stay linked
/// and the slice treats it as one unit (a criterion on a continuation row pulls
/// in the whole statement). A span would add nothing: pinned, not changed.
#[test]
fn rust_question_mark_statement_is_kept_together() {
    let source = r#"
fn f(a: i32, b: i32) -> Result<i32, E> {
    let k = 5;
    let u = 9;
    let x = compute(
        a,
        b,
    )?;
    let y = x + k;
    Ok(y)
}
"#;
    let lines = back(source, "f", 10, Language::Rust);
    assert_has(&lines, &[2, 3, 5, 6, 7, 8, 9, 10], "rust `?`");
    assert_lacks(&lines, &[4], "rust `?`");
    assert_eq!(lines, vec![2, 3, 5, 6, 7, 8, 9, 10]);
    // From a continuation row the whole statement comes along.
    assert_eq!(back(source, "f", 6, Language::Rust), vec![2, 5, 6, 7, 8]);
}

// =============================================================================
// Nested functions (PINNED)
// =============================================================================

/// A nested `def` reached DIRECTLY by `process_statement` gets its own CFG and
/// NO span in the enclosing function: its rows are absent from the outer slice,
/// and slicing the nested function by name gives its own statements.
#[test]
fn nested_function_reached_directly_has_no_span_in_the_outer_function() {
    let source = r#"
def outer(p):
    def inner(a, b):
        c = compute(
            a,
            b)
        return c
    return inner(p, 1)
"#;
    let outer = back(source, "outer", 8, Language::Python);
    assert_eq!(outer, vec![2, 8]);
    assert_lacks(&outer, &[4, 5, 6, 7], "direct nested function");
    // Its own slice keeps the multi-row call whole.
    assert_eq!(
        back(source, "inner", 7, Language::Python),
        vec![3, 4, 5, 6, 7]
    );
}

/// N1: a nested function reached INDIRECTLY (inside a `with` body, or a method
/// inside a local `class`) DOES get spans, recorded in the ENCLOSING function
/// and attributed to the outer block. That is kept on purpose: the DFG does not
/// separate scopes, so a `c = compute(\n a,\n b)` inside the nested body is a
/// definition of `c` in the outer function's reaching-definition graph too.
/// With no span its rows would split into one node per row and the slice would
/// keep the row defining `c` and DROP the rows using `a`/`b`. With the span the
/// statement is always whole: all of its rows or none. Pinned as that
/// invariant, not as the (DFG-leaked) line set alone.
#[test]
fn nested_function_in_a_container_keeps_each_statement_whole() {
    let source = r#"
def outer(p, q):
    c = 1
    with open(p) as f:
        def inner(a, b):
            c = compute(
                a,
                b)
            return c
        data = f.read()
    return c + data
"#;
    let outer = back(source, "outer", 11, Language::Python);
    assert_eq!(outer, vec![3, 6, 7, 8, 10, 11]);
    // all-or-none for the nested statement (rows 6-8)
    let rows: Vec<bool> = [6, 7, 8].iter().map(|r| outer.contains(r)).collect();
    assert!(
        rows.iter().all(|&b| b) || rows.iter().all(|&b| !b),
        "the nested multi-row statement was split: {outer:?}"
    );
    // A criterion on a continuation row of the nested statement: the whole statement.
    assert_eq!(back(source, "outer", 7, Language::Python), vec![6, 7, 8]);
    // The nested function's own slice is unchanged.
    assert_eq!(
        back(source, "inner", 9, Language::Python),
        vec![5, 6, 7, 8, 9]
    );

    let class_source = r#"
def outer(p):
    class Local:
        def method(self, a, b):
            c = compute(
                a,
                b)
            return c
    return Local(p)
"#;
    assert_eq!(
        back(class_source, "method", 8, Language::Python),
        vec![4, 5, 6, 7, 8]
    );
    assert_eq!(back(class_source, "outer", 9, Language::Python), vec![2, 9]);
}

// =============================================================================
// N2: the clauses of a switch / when / match (FIXED: containers)
// =============================================================================

/// One fixture per language: `r = compute(\n b,\n c\n)` is the SECOND statement
/// of `case 1`. `log(x)` feeds nothing. A sound slice from `return r` keeps the
/// signature (or earlier definitions) of `b`/`c`, every row of the call and both
/// other definitions of `r`; the three-row split dropped all of them but the first row.
fn check_switch(
    lang: Language,
    func: &str,
    source: &str,
    criterion: u32,
    must_have: &[u32],
    must_lack: &[u32],
    exact: &[u32],
) {
    let lines = back(source, func, criterion, lang);
    assert_has(&lines, must_have, &format!("{lang:?} switch"));
    assert_lacks(&lines, must_lack, &format!("{lang:?} switch"));
    assert_eq!(lines, exact, "{lang:?} switch: exact slice");
}

#[test]
fn javascript_and_typescript_case_with_a_multiline_second_statement() {
    let source = r#"
function h(x) {
  let b = 1;
  let c = 2;
  let r = 0;
  switch (x) {
    case 1:
      log(x);
      r = compute(
        b,
        c
      );
      break;
    case 2:
      r = 5;
      break;
  }
  return r;
}
"#;
    for lang in [Language::JavaScript, Language::TypeScript] {
        check_switch(
            lang,
            "h",
            source,
            18,
            &[3, 4, 5, 9, 10, 11, 12, 15, 18],
            &[8],
            &[3, 4, 5, 9, 10, 11, 12, 15, 18],
        );
    }
}

#[test]
fn go_case_with_a_multiline_second_statement() {
    let source = r#"
package main

func h(x int, b int, c int) int {
	r := 0
	switch x {
	case 1:
		log(x)
		r = compute(
			b,
			c,
		)
	case 2:
		r = 5
	}
	return r
}
"#;
    check_switch(
        Language::Go,
        "h",
        source,
        16,
        &[4, 5, 9, 10, 11, 12, 14, 16],
        &[8],
        &[4, 5, 9, 10, 11, 12, 14, 16],
    );
}

#[test]
fn c_family_case_with_a_multiline_second_statement() {
    let c = r#"
int h(int x, int b, int c) {
  int r = 0;
  switch (x) {
    case 1:
      log(x);
      r = compute(
        b,
        c
      );
      break;
    case 2:
      r = 5;
      break;
  }
  return r;
}
"#;
    check_switch(
        Language::C,
        "h",
        c,
        16,
        &[2, 3, 7, 8, 9, 10, 13, 16],
        &[6],
        &[2, 3, 7, 8, 9, 10, 13, 16],
    );

    let java = r#"
class Sw {
  int h(int x, int b, int c) {
    int r = 0;
    switch (x) {
      case 1:
        log(x);
        r = compute(
          b,
          c
        );
        break;
      case 2:
        r = 5;
        break;
    }
    return r;
  }
}
"#;
    check_switch(
        Language::Java,
        "h",
        java,
        17,
        &[3, 4, 8, 9, 10, 11, 14, 17],
        &[7],
        &[3, 4, 8, 9, 10, 11, 14, 17],
    );

    let csharp = r#"
class Sw {
  int H(int x, int b, int c) {
    int r = 0;
    switch (x) {
      case 1:
        Log(x);
        r = Compute(
          b,
          c
        );
        break;
      case 2:
        r = 5;
        break;
    }
    return r;
  }
}
"#;
    check_switch(
        Language::CSharp,
        "H",
        csharp,
        17,
        &[3, 4, 8, 9, 10, 11, 14, 17],
        &[7],
        &[3, 4, 8, 9, 10, 11, 14, 17],
    );

    let php = r#"
<?php
function h($x, $b, $c) {
  $r = 0;
  switch ($x) {
    case 1:
      log($x);
      $r = compute(
        $b,
        $c
      );
      break;
    case 2:
      $r = 5;
      break;
  }
  return $r;
}
"#;
    check_switch(
        Language::Php,
        "h",
        php,
        17,
        &[3, 4, 8, 9, 10, 11, 14, 17],
        &[7],
        &[3, 4, 8, 9, 10, 11, 14, 17],
    );
}

#[test]
fn kotlin_and_swift_entries_with_a_multiline_second_statement() {
    let kotlin = r#"
fun h(x: Int, b: Int, c: Int): Int {
    var r = 0
    when (x) {
        1 -> {
            log(x)
            r = compute(
                b,
                c
            )
        }
        2 -> r = 5
    }
    return r
}
"#;
    check_switch(
        Language::Kotlin,
        "h",
        kotlin,
        14,
        &[2, 3, 7, 8, 9, 10, 12, 14],
        &[6],
        &[2, 3, 7, 8, 9, 10, 12, 14],
    );

    let swift = r#"
func h(x: Int, b: Int, c: Int) -> Int {
    var r = 0
    switch x {
    case 1:
        log(x)
        r = compute(
            b,
            c
        )
    case 2:
        r = 5
    default:
        break
    }
    return r
}
"#;
    check_switch(
        Language::Swift,
        "h",
        swift,
        16,
        &[2, 3, 7, 8, 9, 10, 12, 16],
        &[6],
        &[2, 3, 7, 8, 9, 10, 12, 16],
    );
}

#[test]
fn python_match_case_with_a_multiline_second_statement() {
    let source = r#"
def f(x, b, c):
    r = 0
    match x:
        case 1:
            log(x)
            r = compute(
                b,
                c)
        case _:
            r = 2
    return r
"#;
    check_switch(
        Language::Python,
        "f",
        source,
        12,
        &[2, 3, 7, 8, 9, 11, 12],
        &[6],
        &[2, 3, 7, 8, 9, 11, 12],
    );
}
