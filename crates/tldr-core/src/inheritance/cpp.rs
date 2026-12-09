//! C/C++ class extraction for inheritance analysis.
//!
//! Extracts `class` / `struct` definitions from C/C++ source code using
//! tree-sitter and emits an inheritance edge for each `base_class_clause`
//! entry. Handles:
//!
//! - Public / protected / private inheritance (the access keyword is
//!   stripped — we only emit the base type name).
//! - Multiple inheritance (`class D : public A, public B { ... };`).
//! - `virtual` inheritance (modifier stripped).
//! - Generic / templated bases (e.g. `class D : public Vec<T>`) — we keep
//!   the bare type identifier so the resolver can match across files.
//!
//! Module added by real-repo-fixes-v1 (P9.BUG-R4): `tldr inheritance` was
//! returning zero edges for cpp despite eight obvious public-inheritance
//! relations in `tinyxml2.h`. Tree-sitter-cpp's `class_specifier` carries
//! a `base_class_clause` child with one or more `base_class_clause` entries,
//! and we walk every `class_specifier` / `struct_specifier` in the tree —
//! mirroring `extract_cpp_classes` in `crates/tldr-core/src/ast/extractor.rs`.

use std::path::Path;

use tree_sitter::Node;

use crate::ast::parser::ParserPool;
use crate::types::{InheritanceNode, Language};
use crate::TldrResult;

/// Extract class / struct definitions from C++ source code, including
/// inheritance edges (`base_class_clause`).
pub fn extract_classes(
    source: &str,
    file_path: &Path,
    parser_pool: &ParserPool,
) -> TldrResult<Vec<InheritanceNode>> {
    let tree = parser_pool.parse(source, Language::Cpp)?;
    let mut classes = Vec::new();

    let root = tree.root_node();
    visit_node(&root, source, file_path, &mut classes);

    Ok(classes)
}

/// Same extractor reused for plain C — `struct Foo { ... }` typically has
/// no inheritance, but the walker still surfaces the type as a node so
/// downstream pattern detection can run uniformly.
pub fn extract_classes_c(
    source: &str,
    file_path: &Path,
    parser_pool: &ParserPool,
) -> TldrResult<Vec<InheritanceNode>> {
    let tree = parser_pool.parse(source, Language::C)?;
    let mut classes = Vec::new();

    let root = tree.root_node();
    visit_node_with_lang(&root, source, file_path, &mut classes, Language::C);

    Ok(classes)
}

fn visit_node(node: &Node, source: &str, file_path: &Path, classes: &mut Vec<InheritanceNode>) {
    visit_node_with_lang(node, source, file_path, classes, Language::Cpp);
}

fn visit_node_with_lang(
    node: &Node,
    source: &str,
    file_path: &Path,
    classes: &mut Vec<InheritanceNode>,
    lang: Language,
) {
    match node.kind() {
        "class_specifier" => {
            if let Some(class) = extract_class_specifier(node, source, file_path, lang, false) {
                classes.push(class);
            }
        }
        "struct_specifier" => {
            // structs can also inherit in C++ (default access = public)
            if let Some(class) = extract_class_specifier(node, source, file_path, lang, true) {
                classes.push(class);
            }
        }
        // Tree-sitter-cpp misparses `class MACRO Name : public Base { ... };`
        // as a `function_definition` (or `declaration`) whose `type` field
        // is a `class_specifier` for `class MACRO`, declarator=identifier
        // (the real class name), followed by an `ERROR` node holding
        // `: public Base` and a `compound_statement` body.
        //
        // Recover the real class name and the single-base inheritance edge
        // from this misparse — without this, every macro-prefixed cpp class
        // (the dominant style in tinyxml2.h, Boost, Folly, etc.) collapses
        // to the macro name and inheritance edges vanish entirely.
        // real-repo-fixes-v1 (P9.BUG-R4).
        "function_definition" | "declaration" => {
            if let Some(class) = extract_macro_prefixed_class(node, source, file_path, lang) {
                classes.push(class);
                // review-followup-v1 (Concern 2): when the misparse path
                // recovered the real class, do NOT recurse into the
                // `function_definition` / `declaration` children — the
                // `type` child is a `class_specifier` whose `name` is the
                // macro token (e.g. `TINYXML2_LIB`). Recursing emits that
                // macro name as a phantom `InheritanceNode` with zero
                // bases. The node is fully accounted for by the
                // `extract_macro_prefixed_class` result, so skip the walk.
                return;
            }
        }
        _ => {}
    }

    // Recurse into children — class_specifier nodes may live inside
    // namespaces, preprocessor branches, or even (in real-world parses)
    // misclassified function_definition / ERROR wrappers. Mirrors the
    // walk in `tldr extract`.
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        visit_node_with_lang(&child, source, file_path, classes, lang);
    }
}

/// Recover a `class MACRO Name : public Base { ... }` declaration that
/// tree-sitter-cpp has misparsed as `function_definition` (single base) or
/// `declaration` (multiple bases). Returns `None` for non-misparses (real
/// function definitions / variable declarations).
fn extract_macro_prefixed_class(
    node: &Node,
    source: &str,
    file_path: &Path,
    lang: Language,
) -> Option<InheritanceNode> {
    let class_name = macro_prefixed_class_name(node, source)?;

    let line = node.start_position().row as u32 + 1;
    let mut class_node = InheritanceNode::new(class_name, file_path.to_path_buf(), line, lang);

    // Look for a sibling ERROR node that holds the base clause `: public Foo`.
    // The ERROR node lives as a direct child of the misparsed
    // function_definition / declaration, not of the type's class_specifier.
    class_node.bases = extract_macro_error_base_clause(node, source);

    Some(class_node)
}

/// Real class name of a `class MACRO Name ...` misparse, or `None` when
/// `node` is a genuine function definition / variable declaration.
///
/// cpp-export-macro-class-name-v1: shared with `ast::extract` so `tldr extract`
/// names these classes the same way `tldr inheritance` does. Before, `extract`
/// took the `name` field of the inner `class MACRO` specifier (the export
/// macro) and also listed the misparse as a function.
pub fn macro_prefixed_class_name(node: &Node, source: &str) -> Option<String> {
    // Must have type field that is itself a class_specifier (for `class MACRO`).
    let type_node = node.child_by_field_name("type")?;
    if type_node.kind() != "class_specifier" && type_node.kind() != "struct_specifier" {
        return None;
    }
    // A real misparse leaves the macro specifier bodyless; `struct P { int x; } p;`
    // is a genuine declaration of the variable `p`, not a class named `p`.
    if type_node.child_by_field_name("body").is_some() {
        return None;
    }
    // `class Foo f;` / `struct stat st;` (variable declarations) parse as a
    // `declaration` with an identifier declarator too; the misparse is told
    // apart by the stray body / base-clause nodes tree-sitter leaves behind.
    if node.kind() == "declaration" {
        let mut cursor = node.walk();
        let has_leftover = node.children(&mut cursor).any(|c| {
            matches!(
                c.kind(),
                "ERROR" | "compound_statement" | "field_declaration_list"
            )
        });
        if !has_leftover {
            return None;
        }
    }

    // cpp-export-macro-class-name-v2: the real name is the FIRST name token after
    // the `class MACRO` specifier, wherever tree-sitter put it: the `declarator`
    // identifier (`class EXP A : public B`), or the first identifier of a leading
    // `ERROR` when `final` follows the name (`class EXP A final : public B`, where
    // the `declarator` is the last base, a plain, qualified `ns::B` or templated
    // `B<T>` name, or an `init_declarator` holding it). A declarator with `=` is a
    // variable initialiser (`static struct S s ATTR = {0};`), never a class, and a
    // function declarator (`class Foo bar() {}`) is a function.
    let declarator = node.child_by_field_name("declarator")?;
    let toks = misparse_tokens(node, source);
    let declarator_is_name_like = match declarator.kind() {
        "identifier" => true,
        "qualified_identifier" | "template_function" => {
            toks.iter().any(|t| matches!(t, MisparseTok::Colon))
        }
        "init_declarator" => {
            let mut cursor = declarator.walk();
            let has_assign = declarator.children(&mut cursor).any(|c| c.kind() == "=");
            !has_assign
                && declarator
                    .child_by_field_name("declarator")
                    .is_some_and(|d| {
                        matches!(
                            d.kind(),
                            "identifier" | "qualified_identifier" | "template_function"
                        )
                    })
        }
        _ => false,
    };
    if !declarator_is_name_like {
        return None;
    }
    match toks.into_iter().next() {
        Some(MisparseTok::Atom(class_name)) if !class_name.is_empty() => Some(class_name),
        _ => None,
    }
}

/// One significant token of a `class MACRO Name ...` misparse.
///
/// cpp-export-macro-class-name-v2 (WHY): tree-sitter-cpp scatters the name and the
/// base clause of `class MACRO Name [final] : public B, public C {..};` over
/// several sibling shapes depending on the form: the name is the `declarator`
/// identifier, or the first identifier of a leading `ERROR` when `final` or a
/// template precedes it; a second base lands in a later `declarator`
/// (`init_declarator`) with its own nested `ERROR`; body tokens trail after
/// `{`. Reading only the `ERROR` children (v1) therefore lost bases and
/// invented `x` from the body. Flattening to name / `:` / `,` tokens in source
/// order, stopping at the first `{`, is independent of that scattering.
enum MisparseTok {
    Atom(String),
    Colon,
    Comma,
}

/// Flatten a misparse node (everything except its `type` field) into tokens,
/// in source order, up to the start of the body.
fn misparse_tokens(node: &Node, source: &str) -> Vec<MisparseTok> {
    let type_id = node.child_by_field_name("type").map(|t| t.id());
    let mut toks = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if Some(child.id()) == type_id {
            continue;
        }
        if !scan_misparse(&child, source, &mut toks) {
            break;
        }
    }
    toks
}

/// Append `node`s tokens; returns `false` once the body start was reached.
fn scan_misparse(node: &Node, source: &str, toks: &mut Vec<MisparseTok>) -> bool {
    match node.kind() {
        "{" | "compound_statement" | "initializer_list" | "field_declaration_list" => {
            return false;
        }
        ":" => toks.push(MisparseTok::Colon),
        "," => toks.push(MisparseTok::Comma),
        "identifier" | "type_identifier" => {
            if let Ok(text) = node.utf8_text(source.as_bytes()) {
                let text = text.trim();
                if !text.is_empty() {
                    toks.push(MisparseTok::Atom(text.to_string()));
                }
            }
        }
        "qualified_identifier" | "template_type" | "template_function" => {
            if let Some(name) = atom_name(node, source) {
                toks.push(MisparseTok::Atom(name));
            }
        }
        _ => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if !scan_misparse(&child, source, toks) {
                    return false;
                }
            }
        }
    }
    true
}

/// Simple name of a qualified / templated name node, junk-tolerant.
///
/// cpp-export-macro-class-name-v2: in a misparse the base `ns::Bar` or `Foo<T>`
/// can arrive as a `qualified_identifier` whose `name` is a plain `identifier`
/// (which `extract_base_name` does not read), or as a `template_function`
/// (`Foo<T>`); its argument list must not leak `T` as a further name token.
fn atom_name(node: &Node, source: &str) -> Option<String> {
    match node.kind() {
        "identifier" | "type_identifier" | "namespace_identifier" => node
            .utf8_text(source.as_bytes())
            .ok()
            .map(|s| s.trim().to_string()),
        "qualified_identifier" | "template_function" | "template_type" => node
            .child_by_field_name("name")
            .and_then(|n| atom_name(&n, source))
            .or_else(|| extract_base_name(node, source)),
        _ => extract_base_name(node, source),
    }
}

/// Pull base class names out of a misparsed macro-prefixed class declaration.
///
/// Bases are the atoms after the first `:`, split on `,`; per segment the
/// access keywords (`public` / `protected` / `private` / `virtual`) and
/// `final` are skipped and the last remaining atom is the base. Collection
/// ends at the first `{`, so body tokens are never taken for bases.
pub fn extract_macro_error_base_clause(node: &Node, source: &str) -> Vec<String> {
    let mut bases = Vec::new();
    let mut current: Option<String> = None;
    let toks = misparse_tokens(node, source);
    let mut after_colon = toks
        .into_iter()
        .skip_while(|t| !matches!(t, MisparseTok::Colon))
        .skip(1);
    for tok in &mut after_colon {
        match tok {
            MisparseTok::Atom(name) => {
                if !matches!(
                    name.as_str(),
                    "public" | "protected" | "private" | "virtual" | "final"
                ) {
                    current = Some(name);
                }
            }
            MisparseTok::Comma => bases.extend(current.take()),
            MisparseTok::Colon => {}
        }
    }
    bases.extend(current.take());
    bases
}

/// Extract a `class_specifier` (or `struct_specifier`) node.
///
/// Tree-sitter-cpp grammar:
/// * `name` field — `type_identifier` for the class name
/// * `body` field — `field_declaration_list` with members
/// * a child of kind `base_class_clause` holds `:` then one or more
///   base specifiers separated by commas. Each base specifier consists
///   of optional access modifiers (`public`/`protected`/`private`/`virtual`)
///   followed by a `type_identifier`, `qualified_identifier`, or
///   `template_type` for the base.
///
/// Forward declarations (`class Foo;`) have no body and no base clause.
/// We still emit them as nodes (zero bases) so they appear in the
/// inheritance graph as roots/leaves consistently with other languages.
fn extract_class_specifier(
    node: &Node,
    source: &str,
    file_path: &Path,
    lang: Language,
    is_struct: bool,
) -> Option<InheritanceNode> {
    // cpp-export-macro-members-v1 (TRDD-EVR9DZBA): `struct timeval tv;` names a type
    // for a variable; it declares no class (see `is_variable_type_specifier`).
    if is_variable_type_specifier(node) {
        return None;
    }
    let name_node = node.child_by_field_name("name")?;
    let name = name_node.utf8_text(source.as_bytes()).ok()?.to_string();

    if name.is_empty() {
        return None;
    }

    let line = node.start_position().row as u32 + 1;
    let mut class_node = InheritanceNode::new(name, file_path.to_path_buf(), line, lang);

    class_node.bases = extract_base_class_clause(node, source);

    // For pattern detection structs and classes are equivalent; we don't
    // tag them separately because `InheritanceNode` doesn't carry a kind
    // discriminator. The `is_struct` flag is reserved for future use.
    let _ = is_struct;

    Some(class_node)
}

/// True when `node` is the bodyless `class` / `struct` specifier that is the `type`
/// of a variable `declaration` (`struct timeval tv;`, `class Foo f;`), at file scope
/// or inside a function body.
///
/// cpp-export-macro-members-v1 (TRDD-EVR9DZBA) WHY: `inheritance` and `extract` took
/// every named specifier for a class declared there, so each variable of a struct
/// type became a zero-base class node named after the type. A specifier with a body
/// (`struct P { .. } p;`) does declare the class and stays; a forward declaration
/// (`struct Foo;`) has no `declaration` parent with a `declarator` and stays too.
/// Fields and parameters (`field_declaration`, `parameter_declaration`) are not
/// covered here.
pub(crate) fn is_variable_type_specifier(node: &Node) -> bool {
    matches!(node.kind(), "class_specifier" | "struct_specifier")
        && node.child_by_field_name("body").is_none()
        && node.parent().is_some_and(|p| {
            p.kind() == "declaration"
                && p.child_by_field_name("declarator").is_some()
                && p.child_by_field_name("type")
                    .is_some_and(|t| t.id() == node.id())
        })
}

/// Walk a `class_specifier`'s children for a `base_class_clause` and
/// extract every base type name.
///
/// cpp-export-macro-members-v1 (TRDD-EVR9DZBA): public so `interface` reads plain
/// C++ bases with the same rule as `inheritance`.
pub fn extract_base_class_clause(node: &Node, source: &str) -> Vec<String> {
    let mut bases = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "base_class_clause" {
            let mut sub_cursor = child.walk();
            for sub in child.children(&mut sub_cursor) {
                if let Some(name) = extract_base_name(&sub, source) {
                    if !name.is_empty() {
                        bases.push(name);
                    }
                }
            }
        }
    }
    bases
}

/// Pull a base type name out of a child of `base_class_clause`.
///
/// Children may be:
/// * literal tokens (`:`, `,`, `public`, `protected`, `private`, `virtual`) —
///   skip these.
/// * `type_identifier` — direct match (`public Base` → `Base`).
/// * `qualified_identifier` — keep last segment for cross-file resolution
///   (the `resolve` module already understands fully-qualified names but
///   the pattern detectors compare on the simple name).
/// * `template_type` — strip template arguments, keep the bare identifier.
fn extract_base_name(node: &Node, source: &str) -> Option<String> {
    match node.kind() {
        "type_identifier" => node
            .utf8_text(source.as_bytes())
            .ok()
            .map(|s| s.trim().to_string()),
        "qualified_identifier" => {
            // Find the right-most type_identifier child (the simple name).
            let mut cursor = node.walk();
            let mut last_simple: Option<String> = None;
            for child in node.children(&mut cursor) {
                if child.kind() == "type_identifier" {
                    if let Ok(text) = child.utf8_text(source.as_bytes()) {
                        last_simple = Some(text.trim().to_string());
                    }
                } else if child.kind() == "qualified_identifier" || child.kind() == "template_type"
                {
                    if let Some(nested) = extract_base_name(&child, source) {
                        last_simple = Some(nested);
                    }
                }
            }
            last_simple
        }
        "template_type" => {
            // `Foo<Bar>` → keep `Foo` (simple name) for cross-file matching.
            if let Some(name) = node.child_by_field_name("name") {
                return name
                    .utf8_text(source.as_bytes())
                    .ok()
                    .map(|s| s.trim().to_string());
            }
            // Fallback: first type_identifier child.
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "type_identifier" {
                    return child
                        .utf8_text(source.as_bytes())
                        .ok()
                        .map(|s| s.trim().to_string());
                }
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_and_extract(source: &str) -> Vec<InheritanceNode> {
        let pool = ParserPool::new();
        extract_classes(source, Path::new("test.cpp"), &pool).unwrap()
    }

    #[test]
    fn test_simple_class() {
        let source = "class Foo { public: int x; };";
        let nodes = parse_and_extract(source);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].name, "Foo");
        assert!(nodes[0].bases.is_empty());
    }

    #[test]
    fn test_single_inheritance() {
        let source = "class Base {}; class Derived : public Base {};";
        let nodes = parse_and_extract(source);
        let derived = nodes.iter().find(|n| n.name == "Derived").unwrap();
        assert_eq!(derived.bases, vec!["Base"]);
    }

    #[test]
    fn test_multiple_inheritance() {
        let source = "class A {}; class B {}; class C : public A, public B {};";
        let nodes = parse_and_extract(source);
        let c = nodes.iter().find(|n| n.name == "C").unwrap();
        assert_eq!(c.bases, vec!["A", "B"]);
    }

    #[test]
    fn test_virtual_inheritance() {
        let source = "class Base {}; class Derived : virtual public Base {};";
        let nodes = parse_and_extract(source);
        let derived = nodes.iter().find(|n| n.name == "Derived").unwrap();
        assert_eq!(derived.bases, vec!["Base"]);
    }

    #[test]
    fn test_namespace_class() {
        let source = "namespace foo { class Base {}; class D : public Base {}; }";
        let nodes = parse_and_extract(source);
        let d = nodes.iter().find(|n| n.name == "D").unwrap();
        assert_eq!(d.bases, vec!["Base"]);
    }

    #[test]
    fn test_template_base() {
        let source = "template<typename T> class Vec {}; class IntVec : public Vec<int> {};";
        let nodes = parse_and_extract(source);
        let iv = nodes.iter().find(|n| n.name == "IntVec").unwrap();
        assert_eq!(iv.bases, vec!["Vec"]);
    }

    #[test]
    fn test_macro_prefixed_class_inheritance() {
        // Real-world cpp headers use `class TINYXML2_LIB Name : public Base`
        // where the macro confuses tree-sitter into a function_definition
        // wrapper. Verify our walker recovers the inheritance edge.
        let source = "class MACRO XMLText : public XMLNode {\npublic:\n    int x;\n};";
        let nodes = parse_and_extract(source);
        let xt = nodes.iter().find(|n| n.name == "XMLText");
        assert!(
            xt.is_some(),
            "Expected to recover XMLText class from macro-prefixed declaration; got {:?}",
            nodes.iter().map(|n| &n.name).collect::<Vec<_>>()
        );
        assert_eq!(xt.unwrap().bases, vec!["XMLNode"]);
    }

    #[test]
    fn test_variable_declarations_are_not_macro_prefixed_classes() {
        // cpp-export-macro-class-name-v1: `struct stat st;`, `class Foo f;` and
        // `struct P { int x; } p;` declare variables; the variable name must not
        // be taken for a class name by the macro-misparse recovery.
        // cpp-export-macro-class-name-v2: initialised variables with an attribute macro
        // leave an ERROR node too; `=` tells them from a class (`init_declarator`).
        let source = "struct stat st;\nclass Foo f;\nstruct P { int x; } p;\nstruct Cfg ATTR cfg = { 1 };\nstatic struct Drv drv ATTR = { 0 };\n";
        let nodes = parse_and_extract(source);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        for var in ["st", "f", "p", "cfg", "drv"] {
            assert!(
                !names.contains(&var),
                "variable {var} became a class: {names:?}"
            );
        }
        // cpp-export-macro-members-v1 (TRDD-EVR9DZBA): the bodyless type of a variable
        // declaration only names a type; it is not a class declared here. A type with a
        // body (`struct P { .. } p;`) is.
        for ty in ["stat", "Foo"] {
            assert!(
                !names.contains(&ty),
                "variable type {ty} became a class: {names:?}"
            );
        }
        assert!(names.contains(&"P"), "struct P with a body lost: {names:?}");
    }

    #[test]
    fn test_function_local_variable_types_are_not_classes() {
        // cpp-export-macro-members-v1 (TRDD-EVR9DZBA): `struct timeval tv;` inside a
        // function body declares a local variable, not a class.
        let source = "void f() {\n    struct timeval tv;\n    class Foo g;\n    int n = 0;\n}\n";
        let nodes = parse_and_extract(source);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        assert!(names.is_empty(), "locals became classes: {names:?}");
    }

    #[test]
    fn test_attribute_macro_variable_types_are_not_classes() {
        // cpp-export-macro-members-v1 (TRDD-EVR9DZBA): probe for the ERROR-shaped
        // initialised variables; their types are not classes either.
        let source = "struct Cfg ATTR cfg = { 1 };\nstatic struct Drv drv ATTR = { 0 };\n";
        let nodes = parse_and_extract(source);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        for ty in ["Cfg", "Drv"] {
            assert!(
                !names.contains(&ty),
                "variable type {ty} became a class: {names:?}"
            );
        }
    }

    #[test]
    fn test_forward_declarations_stay_nodes() {
        // cpp-export-macro-members-v1 (TRDD-EVR9DZBA): a forward declaration with no
        // declarator (`struct Foo;`, `class Bar;`) keeps its zero-base node, as before.
        let source = "struct Foo;\nclass Bar;\n";
        let nodes = parse_and_extract(source);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["Foo", "Bar"]);
        assert!(nodes.iter().all(|n| n.bases.is_empty()));
    }

    #[test]
    fn test_plain_class_methods_with_locals_emit_only_the_class() {
        // cpp-export-macro-members-v1 (TRDD-EVR9DZBA), negative: a plain class whose
        // inline methods declare locals yields the class only; the misparse recovery
        // stays silent.
        let source = "class Widget {\npublic:\n    void Run() { struct timeval tv; Helper(); }\n    void Stop() { int n = 0; Util(); }\n};\n";
        let nodes = parse_and_extract(source);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["Widget"]);
    }

    #[test]
    fn test_macro_class_name_and_bases_in_every_misparse_shape() {
        // cpp-export-macro-class-name-v2: name and bases are recovered whichever sibling
        // node tree-sitter put them in (declarator, leading ERROR, init_declarator),
        // and body tokens never become bases.
        let source = "class B {};\nclass C {};\nclass EXP A final : public B { int x; };\n\
                      template <class T> class EXP TA : public B, public C { int y; };\n\
                      class EXP M : public B, public C { int z; };\n\
                      class EXP Q : public ns::B { int w; };\n\
                      class EXP R : public B<int> { int v; };\n";
        let nodes = parse_and_extract(source);
        let get = |name: &str| {
            nodes
                .iter()
                .find(|n| n.name == name)
                .map(|n| n.bases.clone())
        };
        assert_eq!(get("A"), Some(vec!["B".to_string()]));
        assert_eq!(get("TA"), Some(vec!["B".to_string(), "C".to_string()]));
        assert_eq!(get("M"), Some(vec!["B".to_string(), "C".to_string()]));
        assert_eq!(get("Q"), Some(vec!["B".to_string()]));
        assert_eq!(get("R"), Some(vec!["B".to_string()]));
        assert!(get("EXP").is_none(), "macro leaked as a class: {:?}", nodes);
    }
}
