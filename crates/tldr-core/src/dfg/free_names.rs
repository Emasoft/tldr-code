//! Syntax rules for the uninitialized-use report filter (`report_filter.rs`): slot rules that
//! say an identifier can never be a LOCAL variable read, and the names a file binds at file
//! level (imports, top-level functions, constants, types, class fields).
//!
//! reaching-defs-false-alarms-v1 (TRDD-OWNND9E0): `tldr reaching-defs` reported imported
//! modules (`os` in `os.path.join`), scoped path segments (`String` in `String::new`),
//! receivers and bindings as `severity: definite` uninitialized. Every rule here decides by
//! the grammar slot or by a file-level DECLARATION, never by a list of names. The extractor
//! is untouched: these rules only remove rows from the report.

use crate::types::Language;
use std::collections::HashSet;
use tree_sitter::Node;

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    node.utf8_text(source.as_bytes()).unwrap_or("")
}

fn is_field(parent: Node, field: &str, node: Node) -> bool {
    parent
        .child_by_field_name(field)
        .is_some_and(|n| n.id() == node.id())
}

/// True when the grammar slot of `node` can never hold a local variable read: a scoped
/// path segment, a macro name, a constructor in a pattern, a keyword-argument name.
pub(super) fn never_a_variable(node: Node, language: Language) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let kind = parent.kind();
    match language {
        Language::Python => kind == "keyword_argument" && is_field(parent, "name", node),
        Language::Rust => match kind {
            // `a::b::c`: every segment is a module, type, enum or item, never a local.
            "scoped_identifier" | "scoped_type_identifier" => true,
            "macro_invocation" => is_field(parent, "macro", node),
            "tuple_struct_pattern" | "struct_pattern" => is_field(parent, "type", node),
            // Macro arguments are an unparsed token tree: decide by the neighbouring tokens.
            // After a `.` or `::` the identifier is a member or a path segment; before a
            // `::` it is a path head.
            "token_tree" => {
                node.prev_sibling()
                    .is_some_and(|s| !s.is_named() && matches!(s.kind(), "." | "::"))
                    || node
                        .next_sibling()
                        .is_some_and(|s| !s.is_named() && s.kind() == "::")
            }
            _ => false,
        },
        // `Console.WriteLine`: the member name after the dot.
        Language::CSharp => kind == "member_access_expression" && is_field(parent, "name", node),
        // `std::cout`, `std::max`: both sides of `::` are a namespace, a type or an item.
        Language::Cpp => kind == "qualified_identifier",
        // scala infix `0 to n`: the operator word is a method name.
        Language::Scala => kind == "infix_expression" && is_field(parent, "operator", node),
        // kotlin `Exception` in `catch (e: Exception)` / `x: Int`: a type, never a variable.
        Language::Kotlin => kind == "user_type",
        // `json.decode`, `obj:method`: the member name.
        Language::Lua | Language::Luau => {
            (kind == "dot_index_expression" && is_field(parent, "field", node))
                || (kind == "method_index_expression" && is_field(parent, "method", node))
        }
        // reaching-defs-elixir-ocaml-v1 (TRDD-3B555AX7): `Enum.map`, `x.field`: the name after
        // the dot is a function or field name. `helper(n)`, `case x do`: an Elixir call target
        // is never a variable, because a function held in a variable is called as `f.(x)`,
        // where `f` is the LEFT side of the dot and stays a variable read.
        Language::Elixir => {
            (kind == "dot" && is_field(parent, "right", node))
                || (kind == "call" && is_field(parent, "target", node))
        }
        // reaching-defs-elixir-ocaml-v1: `List.length`, `Printf.printf`: a module-qualified
        // value is a module member, never a local (a local cannot be qualified). A bare
        // `value_path` with no `module_path` (`nothere`) is kept.
        Language::Ocaml => {
            let mut cursor = parent.walk();
            kind == "value_path"
                && parent
                    .children(&mut cursor)
                    .any(|c| c.kind() == "module_path")
        }
        _ => false,
    }
}

/// The type written in front of the composite literal `T{...}` when `node` is the key of one of
/// its `key: value` elements (`Field` in `T{Field: x}`). An elided literal (no type written)
/// gives `None`: its keys are not decided.
pub(super) fn go_keyed_literal_type(node: Node) -> Option<Node> {
    let parent = node.parent().filter(|p| p.kind() == "literal_element")?;
    let keyed = parent.parent().filter(|k| k.kind() == "keyed_element")?;
    if !is_field(keyed, "key", parent) {
        return None;
    }
    keyed
        .parent()
        .filter(|body| body.kind() == "literal_value")?
        .parent()
        .filter(|lit| lit.kind() == "composite_literal")?
        .child_by_field_name("type")
}

/// Names bound at file level by a declaration: imports, top-level functions, classes,
/// constants and types. Function and class bodies are not entered.
pub(super) fn file_bindings(root: Node, source: &str, language: Language) -> HashSet<String> {
    let mut names = HashSet::new();
    match language {
        Language::Python => python_bindings(root, source, &mut names),
        Language::Rust => rust_bindings(root, source, &mut names),
        Language::Go => go_bindings(root, source, &mut names),
        Language::JavaScript | Language::TypeScript => js_bindings(root, source, &mut names),
        Language::C | Language::Cpp => c_bindings(root, source, &mut names),
        Language::CSharp => csharp_bindings(root, source, &mut names),
        Language::Java => java_bindings(root, source, &mut names),
        Language::Lua | Language::Luau => lua_bindings(root, source, &mut names),
        Language::Kotlin => kotlin_bindings(root, source, &mut names),
        Language::Swift => swift_bindings(root, source, &mut names),
        Language::Ocaml => ocaml_bindings(root, source, &mut names),
        _ => {}
    }
    names.remove("");
    names
}

/// reaching-defs-elixir-ocaml-v1 (TRDD-3B555AX7): the names of the top-level `let`
/// definitions (`let helper v = v`): a call `helper n` in another function reads no local.
fn ocaml_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut cursor = root.walk();
    for item in root.named_children(&mut cursor) {
        if item.kind() != "value_definition" {
            continue;
        }
        let mut inner = item.walk();
        for binding in item.named_children(&mut inner) {
            if binding.kind() != "let_binding" {
                continue;
            }
            if let Some(pattern) = binding.child_by_field_name("pattern") {
                for name in ocaml_pattern_names(pattern) {
                    push(names, name, source);
                }
            }
        }
    }
}

/// reaching-defs-elixir-ocaml-v1: the variables an OCaml pattern binds (`value_name` for a
/// plain `let x`, `value_pattern` inside a tuple, cons or constructor pattern).
pub(super) fn ocaml_pattern_names(node: Node) -> Vec<Node> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(current) = stack.pop() {
        if matches!(current.kind(), "value_name" | "value_pattern") {
            out.push(current);
            continue;
        }
        let mut cursor = current.walk();
        stack.extend(current.children(&mut cursor));
    }
    out
}

fn push(names: &mut HashSet<String>, node: Node, source: &str) {
    names.insert(text(node, source).to_string());
}

fn python_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "import_statement" => {
                for child in node.children_by_field_name("name", &mut node.walk()) {
                    python_import_name(child, source, names);
                }
            }
            "import_from_statement" => {
                for child in node.children_by_field_name("name", &mut node.walk()) {
                    python_import_name(child, source, names);
                }
            }
            "function_definition" | "class_definition" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "assignment" => {
                if let Some(left) = node.child_by_field_name("left") {
                    python_target_names(left, source, names);
                }
            }
            _ => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
        }
    }
}

/// `os` in `import os.path`, `osp` in `import os.path as osp`, `z`/`ww` in `from x import z, w as ww`.
fn python_import_name(node: Node, source: &str, names: &mut HashSet<String>) {
    match node.kind() {
        "dotted_name" => {
            if let Some(first) = node.named_child(0) {
                push(names, first, source);
            }
        }
        "aliased_import" => {
            if let Some(alias) = node.child_by_field_name("alias") {
                push(names, alias, source);
            }
        }
        _ => {}
    }
}

fn python_target_names(node: Node, source: &str, names: &mut HashSet<String>) {
    match node.kind() {
        "identifier" => push(names, node, source),
        "tuple" | "list" | "pattern_list" | "tuple_pattern" | "list_pattern"
        | "list_splat_pattern" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                python_target_names(child, source, names);
            }
        }
        _ => {}
    }
}

fn rust_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "use_declaration" => {
                if let Some(argument) = node.child_by_field_name("argument") {
                    rust_use_leaves(argument, source, names);
                }
            }
            "function_item" | "const_item" | "static_item" | "struct_item" | "enum_item"
            | "type_item" | "union_item" | "trait_item" | "macro_definition" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            // `mod m { .. }` items are in scope of the enclosing file for this purpose;
            // impl and trait bodies hold methods, which are never bare names.
            "mod_item" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    stack.push(body);
                }
            }
            "source_file" | "declaration_list" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
            _ => {}
        }
    }
}

fn rust_use_leaves(node: Node, source: &str, names: &mut HashSet<String>) {
    match node.kind() {
        "identifier" => push(names, node, source),
        "scoped_identifier" => {
            if let Some(name) = node.child_by_field_name("name") {
                push(names, name, source);
            }
        }
        "scoped_use_list" => {
            if let Some(list) = node.child_by_field_name("list") {
                rust_use_leaves(list, source, names);
            }
        }
        "use_list" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                rust_use_leaves(child, source, names);
            }
        }
        "use_as_clause" => {
            if let Some(alias) = node.child_by_field_name("alias") {
                push(names, alias, source);
            }
        }
        _ => {}
    }
}

fn go_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "import_spec" => {
                if let Some(alias) = node.child_by_field_name("name") {
                    let alias_text = text(alias, source);
                    if alias_text != "_" && alias_text != "." {
                        names.insert(alias_text.to_string());
                    }
                } else if let Some(path) = node.child_by_field_name("path") {
                    let literal = text(path, source).trim_matches(|c| c == '"' || c == '`');
                    names.insert(go_package_name(literal));
                }
            }
            "function_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "const_spec" | "var_spec" => {
                let mut cursor = node.walk();
                for name in node.children_by_field_name("name", &mut cursor) {
                    push(names, name, source);
                }
            }
            "type_spec" | "type_alias" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "source_file" | "import_declaration" | "import_spec_list" | "const_declaration"
            | "var_declaration" | "type_declaration" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
            _ => {}
        }
    }
}

/// The default package name of a Go import path: its last element, skipping a `/vN`
/// major-version suffix (`github.com/x/y/v2` -> `y`).
fn go_package_name(path: &str) -> String {
    let mut parts = path.rsplit('/');
    let last = parts.next().unwrap_or("");
    let is_version =
        last.len() > 1 && last.starts_with('v') && last[1..].chars().all(|c| c.is_ascii_digit());
    if is_version {
        if let Some(previous) = parts.next() {
            return previous.to_string();
        }
    }
    last.to_string()
}

fn js_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "import_clause" | "named_imports" | "namespace_import" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    match child.kind() {
                        "identifier" => push(names, child, source),
                        _ => stack.push(child),
                    }
                }
            }
            "import_specifier" => {
                if let Some(alias) = node.child_by_field_name("alias") {
                    push(names, alias, source);
                } else if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "enum_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "variable_declarator" => {
                if let Some(name) = node.child_by_field_name("name") {
                    js_pattern_names(name, source, names);
                }
            }
            "program"
            | "import_statement"
            | "export_statement"
            | "lexical_declaration"
            | "variable_declaration" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
            _ => {}
        }
    }
}

pub(super) fn js_pattern_names(node: Node, source: &str, names: &mut HashSet<String>) {
    match node.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => push(names, node, source),
        "object_pattern" | "array_pattern" | "rest_pattern" | "assignment_pattern" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                js_pattern_names(child, source, names);
            }
        }
        "required_parameter" | "optional_parameter" => {
            if let Some(pattern) = node.child_by_field_name("pattern") {
                js_pattern_names(pattern, source, names);
            }
        }
        "pair_pattern" => {
            if let Some(value) = node.child_by_field_name("value") {
                js_pattern_names(value, source, names);
            }
        }
        _ => {}
    }
}

/// C# class-level names: fields and properties of every class (visible by bare name).
fn csharp_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "field_declaration" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.kind() == "variable_declaration" {
                        let mut inner = child.walk();
                        for declarator in child.named_children(&mut inner) {
                            if declarator.kind() == "variable_declarator" {
                                if let Some(name) = declarator.child_by_field_name("name") {
                                    push(names, name, source);
                                }
                            }
                        }
                    }
                }
            }
            "property_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            // A method of the class is callable by its bare name from the other methods.
            "method_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "constructor_declaration" => {}
            _ => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
        }
    }
}

/// Java file-level names: the simple name of every import and the fields of every class
/// (visible by their bare name inside the methods). Method bodies are not entered.
fn java_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "import_declaration" => {
                let mut last = None;
                let mut inner = vec![node];
                while let Some(n) = inner.pop() {
                    if n.kind() == "identifier" {
                        last = Some(n);
                    }
                    let mut cursor = n.walk();
                    let mut children: Vec<Node> = n.children(&mut cursor).collect();
                    children.reverse();
                    inner.extend(children);
                }
                if let Some(last) = last {
                    push(names, last, source);
                }
            }
            "field_declaration" => {
                let mut cursor = node.walk();
                for declarator in node.children_by_field_name("declarator", &mut cursor) {
                    if let Some(name) = declarator.child_by_field_name("name") {
                        push(names, name, source);
                    }
                }
            }
            "method_declaration" | "constructor_declaration" => {}
            _ => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
        }
    }
}

/// C / C++ file-level names: `#define` macros, functions, variables and constants declared
/// outside a function body, enumerators. Function bodies are not entered.
fn c_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "preproc_def" | "preproc_function_def" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "function_definition" => {
                if let Some(name) = node
                    .child_by_field_name("declarator")
                    .and_then(c_declarator_name)
                {
                    push(names, name, source);
                }
            }
            "declaration" => {
                let mut cursor = node.walk();
                for declarator in node.children_by_field_name("declarator", &mut cursor) {
                    if let Some(name) = c_declarator_name(declarator) {
                        push(names, name, source);
                    }
                }
            }
            "enumerator" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "translation_unit"
            | "preproc_ifdef"
            | "preproc_if"
            | "preproc_else"
            | "preproc_elif"
            | "linkage_specification"
            | "declaration_list"
            | "namespace_definition"
            | "enum_specifier"
            | "enumerator_list"
            | "type_definition" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
            _ => {}
        }
    }
}

/// The declared identifier inside a C declarator chain (`*p`, `f(int)`, `x = 3`).
pub(super) fn c_declarator_name(node: Node) -> Option<Node> {
    if matches!(node.kind(), "identifier" | "field_identifier") {
        return Some(node);
    }
    if let Some(inner) = node.child_by_field_name("declarator") {
        return c_declarator_name(inner);
    }
    None
}

/// Lua chunk-level names: `local x = ..`, `local function f` and `function f`.
fn lua_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut cursor = root.walk();
    for node in root.children(&mut cursor) {
        match node.kind() {
            "function_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    if name.kind() == "identifier" {
                        push(names, name, source);
                    }
                }
            }
            "variable_declaration" => {
                let mut inner = node.walk();
                for assignment in node.children(&mut inner) {
                    let mut lists = assignment.walk();
                    for list in assignment.children(&mut lists) {
                        if list.kind() == "variable_list" {
                            let mut names_cursor = list.walk();
                            for name in list.children_by_field_name("name", &mut names_cursor) {
                                push(names, name, source);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Kotlin file-level names: imports, top-level functions and properties, and the
/// properties of every class body (visible by their bare name inside the methods).
fn kotlin_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "import" => {
                if let Some(path) = node.named_child(0) {
                    if let Some(last) = path.named_child(path.named_child_count().saturating_sub(1))
                    {
                        push(names, last, source);
                    }
                }
            }
            "function_declaration" | "class_declaration" | "object_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
                if node.kind() != "function_declaration" {
                    let mut cursor = node.walk();
                    for child in node.children(&mut cursor) {
                        if matches!(child.kind(), "class_body" | "enum_class_body") {
                            stack.push(child);
                        }
                    }
                }
            }
            "property_declaration" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.kind() == "variable_declaration" {
                        if let Some(name) = child.named_child(0) {
                            push(names, name, source);
                        }
                    }
                }
            }
            "source_file" | "class_body" | "enum_class_body" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
            _ => {}
        }
    }
}

/// Swift file-level names: top-level functions, properties and types, and the properties and
/// methods of every type body (visible by their bare name inside the methods).
fn swift_bindings(root: Node, source: &str, names: &mut HashSet<String>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "function_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
            }
            "property_declaration" => {
                let mut cursor = node.walk();
                for pattern in node.children_by_field_name("name", &mut cursor) {
                    swift_pattern_names(pattern, source, names);
                }
            }
            "class_declaration" | "protocol_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    push(names, name, source);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    stack.push(body);
                }
            }
            "source_file" | "class_body" | "enum_class_body" | "protocol_body" => {
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    stack.push(child);
                }
            }
            _ => {}
        }
    }
}

fn swift_pattern_names(node: Node, source: &str, names: &mut HashSet<String>) {
    if node.kind() == "simple_identifier" {
        push(names, node, source);
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if matches!(
            child.kind(),
            "pattern" | "simple_identifier" | "tuple_pattern"
        ) {
            swift_pattern_names(child, source, names);
        }
    }
}

/// The identifiers a Rust pattern binds: `z` in `Some(z)`, `a` and `b` in `(a, b)`,
/// both fields of `S { a, b: c }`. The constructor of a pattern and scoped paths bind
/// nothing; a match guard is an expression, not a binding.
pub(super) fn rust_pattern_bindings<'t>(node: Node<'t>, out: &mut Vec<Node<'t>>) {
    match node.kind() {
        "identifier" | "shorthand_field_identifier" => out.push(node),
        "tuple_struct_pattern" | "struct_pattern" => {
            let ctor = node.child_by_field_name("type");
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if ctor.is_some_and(|c| c.id() == child.id()) {
                    continue;
                }
                rust_pattern_bindings(child, out);
            }
        }
        "field_pattern" => {
            if let Some(pattern) = node.child_by_field_name("pattern") {
                rust_pattern_bindings(pattern, out);
            } else if let Some(name) = node.child_by_field_name("name") {
                out.push(name);
            }
        }
        "match_pattern" => {
            let guard = node.child_by_field_name("condition");
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if guard.is_some_and(|g| g.id() == child.id()) {
                    continue;
                }
                rust_pattern_bindings(child, out);
            }
        }
        "scoped_identifier"
        | "scoped_type_identifier"
        | "type_identifier"
        | "primitive_type"
        | "generic_type" => {}
        _ => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                rust_pattern_bindings(child, out);
            }
        }
    }
}
