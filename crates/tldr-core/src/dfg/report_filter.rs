//! Report-only filter for the rows of `ReachingDefsReport::uninitialized`.
//!
//! reaching-defs-false-alarms-v1 (TRDD-OWNND9E0, report-only rework): the DFG extractor emits
//! reads of names that are not local variables (a module in `os.path.join`, a path segment in
//! `String::new`, a loop or catch variable, a lambda parameter, ...), and `detect_uninitialized`
//! reports them as uninitialized. The extractor output feeds slices, chops, SSA and taint and
//! must not change, so the rows are removed HERE, at report time, deciding from the syntax at
//! the use site: the file is parsed again, the row's `(line, column)` is mapped to its syntax
//! node, and the row is dropped only when
//!
//! 1. the node's slot can never hold a local variable (a keyword-argument name, a path
//!    segment, a macro name, a pattern constructor, a member name after a `.` or `::`), or
//! 2. the name has NO definition or update anywhere in the function (so it is not a local) and
//!    the file binds it at file level (an import, a top-level function, constant, type or
//!    class field) or the function declares it (a nested definition, an import, a walrus
//!    target, a `global` name), or
//! 3. an enclosing construct binds the name for the use (a lambda or closure parameter, a loop
//!    variable, a catch or `except as` variable, an `if let` or `match` arm pattern, a
//!    comprehension target, a Go receiver), or an earlier statement of an enclosing block
//!    destructures it (`(a, b) = ..`, `let Some(x) = ..`, `const { a } = ..`).
//!
//! Everything else stays: a name that is a real local (assigned on one branch only, used
//! before its assignment in a loop) and a name that is only CALLED or used as a member object
//! without any binding (`foo()`, `foo.bar()`: the grammar cannot tell it from a builtin or a
//! global, so it is still reported). Any failure (unknown language, unreadable file, parse
//! error, function not found, node not found) keeps the row.

use std::collections::HashSet;
use std::path::Path;

use tree_sitter::{Node, Point};

use crate::ast::function_finder::find_function_node;
use crate::ast::parser::parse;
use crate::dfg::chains::UninitializedUse;
use crate::dfg::free_names;
use crate::types::{Language, RefType, VarRef};

/// Remove the rows that are false alarms from `rows`. `refs` are the references the report was
/// computed from; `file` and `function` locate the code the rows are about.
pub(super) fn filter_uninitialized(
    rows: &mut Vec<UninitializedUse>,
    refs: &[VarRef],
    file: &Path,
    function: &str,
) {
    if rows.is_empty() {
        return;
    }
    let Some(language) = Language::from_path(file) else {
        return;
    };
    if !supported(language) {
        return;
    }
    let Ok(source) = std::fs::read_to_string(file) else {
        return;
    };
    let Ok(tree) = parse(&source, language) else {
        return;
    };
    let root = tree.root_node();
    let Some(func) = find_function_node(root, function, language, &source) else {
        return;
    };
    let bound: HashSet<&str> = refs
        .iter()
        .filter(|r| matches!(r.ref_type, RefType::Definition | RefType::Update))
        .map(|r| r.name.as_str())
        .collect();
    let ctx = Ctx {
        source: &source,
        language,
        root,
        func,
        bound,
        file_names: free_names::file_bindings(root, &source, language),
        function_names: function_declared_names(func, &source, language),
    };
    rows.retain(|row| !ctx.is_false_alarm(row));
}

fn supported(language: Language) -> bool {
    matches!(
        language,
        Language::Python
            | Language::Rust
            | Language::Go
            | Language::JavaScript
            | Language::TypeScript
            | Language::Java
            | Language::C
            | Language::Cpp
            | Language::CSharp
            | Language::Ruby
            | Language::Php
            | Language::Kotlin
            | Language::Swift
            | Language::Lua
            | Language::Luau
            | Language::Scala
            // reaching-defs-elixir-ocaml-v1 (TRDD-3B555AX7): without these two the filter never
            // ran, and called names and pattern bindings were reported as uninitialized.
            | Language::Elixir
            | Language::Ocaml
    )
}

struct Ctx<'t, 'r> {
    source: &'t str,
    language: Language,
    root: Node<'t>,
    func: Node<'t>,
    /// Names with a definition or update in the function (real locals).
    bound: HashSet<&'r str>,
    /// Names bound at file level.
    file_names: HashSet<String>,
    /// Names the function itself declares without a definition (imports, nested definitions).
    function_names: HashSet<String>,
}

impl<'t, 'r> Ctx<'t, 'r> {
    fn text(&self, node: Node) -> &'t str {
        node.utf8_text(self.source.as_bytes()).unwrap_or("")
    }

    fn is_false_alarm(&self, row: &UninitializedUse) -> bool {
        let Some(node) = self.use_node(row) else {
            return false;
        };
        if free_names::never_a_variable(node, self.language) {
            return true;
        }
        if matches!(self.language, Language::Go) && self.go_struct_field_key(node) {
            return true;
        }
        let name = row.var.as_str();
        if !self.bound.contains(name)
            && (self.file_names.contains(name) || self.function_names.contains(name))
        {
            return true;
        }
        self.bound_by_scope(node, name)
    }

    /// True when `node` is a field name in `T{Field: x}` and `T` is a struct. A type of another
    /// package or a generic type is assumed to be a struct; a type this file declares as a
    /// map, slice or array is not (its keys may be variables); a type declared in another file
    /// of the package is assumed to be a struct.
    fn go_struct_field_key(&self, node: Node<'t>) -> bool {
        let Some(ty) = free_names::go_keyed_literal_type(node) else {
            return false;
        };
        match ty.kind() {
            "qualified_type" | "generic_type" => true,
            "type_identifier" => !self.go_declared_non_struct(self.text(ty)),
            _ => false,
        }
    }

    /// True when this file declares the type `name` as something other than a struct.
    fn go_declared_non_struct(&self, name: &str) -> bool {
        for declaration in named_children(self.root) {
            if declaration.kind() != "type_declaration" {
                continue;
            }
            for spec in named_children(declaration) {
                if !matches!(spec.kind(), "type_spec" | "type_alias") {
                    continue;
                }
                let named = spec
                    .child_by_field_name("name")
                    .is_some_and(|n| self.text(n) == name);
                let not_struct = spec
                    .child_by_field_name("type")
                    .is_some_and(|t| t.kind() != "struct_type");
                if named && not_struct {
                    return true;
                }
            }
        }
        false
    }

    /// The syntax node of the name a row is about.
    fn use_node(&self, row: &UninitializedUse) -> Option<Node<'t>> {
        let line = (row.line as usize).checked_sub(1)?;
        let column = row.column? as usize;
        let start = Point { row: line, column };
        let end = Point {
            row: line,
            column: column + row.var.len(),
        };
        let mut node = self.root.descendant_for_point_range(start, end)?;
        for _ in 0..3 {
            // reaching-defs-elixir-ocaml-v1 (TRDD-3B555AX7): an OCaml name is a `value_name`
            // leaf; it is accepted for OCaml only, so no other grammar is affected.
            let ocaml_name =
                matches!(self.language, Language::Ocaml) && node.kind() == "value_name";
            if self.text(node) == row.var && (is_name_kind(node.kind()) || ocaml_name) {
                return Some(node);
            }
            node = node.parent()?;
        }
        None
    }

    /// True when an enclosing construct binds `name` for the use, or an earlier statement of an
    /// enclosing block destructures it.
    fn bound_by_scope(&self, node: Node<'t>, name: &str) -> bool {
        let mut current = node;
        loop {
            if self.destructured_before(current, name) {
                return true;
            }
            let Some(parent) = current.parent() else {
                return false;
            };
            if self.scope_binds(parent, current, name) {
                return true;
            }
            if parent.id() == self.func.id() {
                return false;
            }
            current = parent;
        }
    }

    fn destructured_before(&self, node: Node<'t>, name: &str) -> bool {
        let mut previous = node.prev_sibling();
        while let Some(sibling) = previous {
            if self.destructured_names(sibling).iter().any(|n| n == name) {
                return true;
            }
            previous = sibling.prev_sibling();
        }
        false
    }

    // -------------------------------------------------------------------------------------
    // names
    // -------------------------------------------------------------------------------------

    /// Every identifier-like leaf below `node`.
    fn leaf_names(&self, node: Node<'t>, out: &mut Vec<String>) {
        if is_name_kind(node.kind()) {
            out.push(self.text(node).to_string());
            if node.kind() != "identifier" || node.child_count() == 0 {
                return;
            }
        }
        for child in children(node) {
            self.leaf_names(child, out);
        }
    }

    fn leaves(&self, node: Node<'t>) -> Vec<String> {
        let mut out = Vec::new();
        self.leaf_names(node, &mut out);
        out
    }

    fn field_leaves(&self, node: Node<'t>, field: &str) -> Vec<String> {
        let mut out = Vec::new();
        for child in field_children(node, field) {
            self.leaf_names(child, &mut out);
        }
        out
    }

    fn js_names(&self, node: Node<'t>) -> Vec<String> {
        let mut set = HashSet::new();
        free_names::js_pattern_names(node, self.source, &mut set);
        set.into_iter().collect()
    }

    fn rust_names(&self, node: Node<'t>) -> Vec<String> {
        let mut nodes = Vec::new();
        free_names::rust_pattern_bindings(node, &mut nodes);
        nodes
            .into_iter()
            .map(|n| self.text(n).to_string())
            .collect()
    }

    /// The names of the `variable_declarator`s below `node` (Java, C#).
    fn declarator_names(&self, node: Node<'t>, out: &mut Vec<String>) {
        if node.kind() == "variable_declarator" {
            if let Some(name) = node.child_by_field_name("name") {
                out.push(self.text(name).to_string());
            } else if let Some(first) = node.named_child(0) {
                out.push(self.text(first).to_string());
            }
            return;
        }
        for child in children(node) {
            self.declarator_names(child, out);
        }
    }

    /// The names a C / C++ declaration declares.
    fn c_declaration_names(&self, node: Node<'t>) -> Vec<String> {
        field_children(node, "declarator")
            .into_iter()
            .filter_map(free_names::c_declarator_name)
            .map(|n| self.text(n).to_string())
            .collect()
    }

    // -------------------------------------------------------------------------------------
    // scopes
    // -------------------------------------------------------------------------------------

    /// True when `anc` binds `name` for a use inside its child `child`.
    fn scope_binds(&self, anc: Node<'t>, child: Node<'t>, name: &str) -> bool {
        let names = self.scope_names(anc, child);
        names.iter().any(|n| n == name)
    }

    fn is_field_child(&self, anc: Node<'t>, field: &str, child: Node<'t>) -> bool {
        anc.child_by_field_name(field)
            .is_some_and(|n| n.id() == child.id())
    }

    fn scope_names(&self, anc: Node<'t>, child: Node<'t>) -> Vec<String> {
        let kind = anc.kind();
        match self.language {
            Language::Python => self.python_scope(anc, child, kind),
            Language::Rust => self.rust_scope(anc, child, kind),
            Language::Go => self.go_scope(anc, kind),
            Language::JavaScript | Language::TypeScript => self.js_scope(anc, child, kind),
            Language::Java => self.java_scope(anc, child, kind),
            Language::CSharp => self.csharp_scope(anc, child, kind),
            Language::C | Language::Cpp => self.c_scope(anc, kind),
            Language::Ruby => self.ruby_scope(anc, child, kind),
            Language::Php => self.php_scope(anc, kind),
            Language::Kotlin => self.kotlin_scope(anc, kind),
            Language::Swift => self.swift_scope(anc, kind),
            Language::Lua | Language::Luau => self.lua_scope(anc, kind),
            Language::Scala => self.scala_scope(anc, kind),
            // reaching-defs-elixir-ocaml-v1 (TRDD-3B555AX7)
            Language::Elixir => self.elixir_scope(anc, kind),
            Language::Ocaml => self.ocaml_scope(anc, child, kind),
            _ => Vec::new(),
        }
    }

    fn python_scope(&self, anc: Node<'t>, child: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "lambda" | "function_definition" => self.field_leaves(anc, "parameters"),
            "list_comprehension"
            | "set_comprehension"
            | "dictionary_comprehension"
            | "generator_expression" => {
                let mut out = Vec::new();
                for clause in children(anc) {
                    if clause.kind() == "for_in_clause" {
                        out.extend(self.field_leaves(clause, "left"));
                    }
                }
                out
            }
            "for_statement" if !self.is_field_child(anc, "right", child) => {
                self.field_leaves(anc, "left")
            }
            "except_clause" => {
                let mut out = self.field_leaves(anc, "name");
                for part in children(anc) {
                    if part.kind() == "as_pattern" {
                        out.extend(self.field_leaves(part, "alias"));
                    }
                }
                out
            }
            "with_statement" => {
                let mut out = Vec::new();
                let body = anc.child_by_field_name("body");
                let mut stack: Vec<Node> = children(anc)
                    .into_iter()
                    .filter(|c| body.is_none_or(|b| b.id() != c.id()))
                    .collect();
                while let Some(node) = stack.pop() {
                    if node.kind() == "as_pattern" || node.kind() == "with_item" {
                        out.extend(self.field_leaves(node, "alias"));
                    }
                    stack.extend(children(node));
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn rust_scope(&self, anc: Node<'t>, child: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "closure_expression" => {
                let mut out = Vec::new();
                if let Some(params) = anc.child_by_field_name("parameters") {
                    for param in named_children(params) {
                        out.extend(self.rust_names(param));
                    }
                }
                out
            }
            "match_arm" => anc
                .child_by_field_name("pattern")
                .map(|p| self.rust_names(p))
                .unwrap_or_default(),
            "if_expression" | "while_expression"
                if !self.is_field_child(anc, "alternative", child) =>
            {
                let mut out = Vec::new();
                if let Some(condition) = anc.child_by_field_name("condition") {
                    let mut stack = vec![condition];
                    while let Some(node) = stack.pop() {
                        if node.kind() == "let_condition" {
                            if let Some(pattern) = node.child_by_field_name("pattern") {
                                out.extend(self.rust_names(pattern));
                            }
                        } else if node.kind() != "block" {
                            stack.extend(children(node));
                        }
                    }
                }
                out
            }
            "for_expression" if !self.is_field_child(anc, "value", child) => anc
                .child_by_field_name("pattern")
                .map(|p| self.rust_names(p))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn go_scope(&self, anc: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "func_literal" => self.go_parameter_names(anc, "parameters"),
            "method_declaration" | "function_declaration" => {
                self.go_parameter_names(anc, "receiver")
            }
            "for_statement" => {
                let mut out = Vec::new();
                for part in children(anc) {
                    match part.kind() {
                        "range_clause" => out.extend(self.field_leaves(part, "left")),
                        "for_clause" => {
                            if let Some(init) = part.child_by_field_name("initializer") {
                                out.extend(self.field_leaves(init, "left"));
                            }
                        }
                        _ => {}
                    }
                }
                out
            }
            "if_statement"
            | "switch_statement"
            | "expression_switch_statement"
            | "type_switch_statement"
            | "select_statement" => {
                let mut out = Vec::new();
                if let Some(init) = anc.child_by_field_name("initializer") {
                    out.extend(self.field_leaves(init, "left"));
                }
                out.extend(self.field_leaves(anc, "alias"));
                out
            }
            _ => Vec::new(),
        }
    }

    fn go_parameter_names(&self, anc: Node<'t>, field: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(params) = anc.child_by_field_name(field) {
            for declaration in named_children(params) {
                for name in field_children(declaration, "name") {
                    out.push(self.text(name).to_string());
                }
            }
        }
        out
    }

    fn js_scope(&self, anc: Node<'t>, child: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "arrow_function"
            | "function_expression"
            | "function"
            | "generator_function"
            | "function_declaration"
            | "generator_function_declaration"
            | "method_definition" => {
                let mut out = Vec::new();
                if let Some(param) = anc.child_by_field_name("parameter") {
                    out.extend(self.js_names(param));
                }
                if let Some(params) = anc.child_by_field_name("parameters") {
                    for param in named_children(params) {
                        out.extend(self.js_names(param));
                    }
                }
                out
            }
            "for_statement" => {
                let mut out = Vec::new();
                if let Some(init) = anc.child_by_field_name("initializer") {
                    for declarator in children(init) {
                        if declarator.kind() == "variable_declarator" {
                            if let Some(name) = declarator.child_by_field_name("name") {
                                out.extend(self.js_names(name));
                            }
                        }
                    }
                }
                out
            }
            "for_in_statement" if !self.is_field_child(anc, "right", child) => anc
                .child_by_field_name("left")
                .map(|l| self.js_names(l))
                .unwrap_or_default(),
            "catch_clause" => anc
                .child_by_field_name("parameter")
                .map(|p| self.js_names(p))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn java_scope(&self, anc: Node<'t>, child: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "lambda_expression" => self.field_leaves(anc, "parameters"),
            "enhanced_for_statement" if !self.is_field_child(anc, "value", child) => {
                self.field_leaves(anc, "name")
            }
            "for_statement" => {
                let mut out = Vec::new();
                for init in field_children(anc, "init") {
                    self.declarator_names(init, &mut out);
                }
                out
            }
            "catch_clause" => {
                let mut out = Vec::new();
                for part in children(anc) {
                    if part.kind() == "catch_formal_parameter" {
                        out.extend(self.field_leaves(part, "name"));
                    }
                }
                out
            }
            // `try (Connection c = ...) { ... }`: the resource variables are in scope in the
            // resource list and the body, not in the catch and finally clauses.
            "try_with_resources_statement"
                if !matches!(child.kind(), "catch_clause" | "finally_clause") =>
            {
                let mut out = Vec::new();
                for spec in field_children(anc, "resources") {
                    for resource in named_children(spec) {
                        out.extend(self.field_leaves(resource, "name"));
                    }
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn csharp_scope(&self, anc: Node<'t>, child: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "lambda_expression" => {
                let mut out = self.field_leaves(anc, "parameters");
                out.extend(self.field_leaves(anc, "parameter"));
                out
            }
            "foreach_statement" if !self.is_field_child(anc, "right", child) => {
                self.field_leaves(anc, "left")
            }
            "for_statement" => {
                let mut out = Vec::new();
                for init in field_children(anc, "initializer") {
                    self.declarator_names(init, &mut out);
                }
                out
            }
            "catch_clause" => {
                let mut out = Vec::new();
                for part in children(anc) {
                    if part.kind() == "catch_declaration" {
                        out.extend(self.field_leaves(part, "name"));
                    }
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn c_scope(&self, anc: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "for_statement" => {
                let mut out = Vec::new();
                for init in field_children(anc, "initializer") {
                    if init.kind() == "declaration" {
                        out.extend(self.c_declaration_names(init));
                    }
                }
                out
            }
            "for_range_loop" => self.field_leaves(anc, "declarator"),
            "lambda_expression" => {
                let mut out = Vec::new();
                if let Some(params) = anc
                    .child_by_field_name("declarator")
                    .and_then(|d| d.child_by_field_name("parameters"))
                {
                    for declaration in named_children(params) {
                        if let Some(name) = declaration
                            .child_by_field_name("declarator")
                            .and_then(free_names::c_declarator_name)
                        {
                            out.push(self.text(name).to_string());
                        }
                    }
                }
                out
            }
            // The parameters of the enclosing function: always initialised. HEAD's own
            // parameter detection misses array declarators (`uint8_t ivec[16]`).
            "function_definition" => {
                let mut out = Vec::new();
                let mut declarator = anc.child_by_field_name("declarator");
                while let Some(d) = declarator {
                    if d.kind() == "function_declarator" {
                        if let Some(params) = d.child_by_field_name("parameters") {
                            for declaration in named_children(params) {
                                if let Some(name) = declaration
                                    .child_by_field_name("declarator")
                                    .and_then(free_names::c_declarator_name)
                                {
                                    out.push(self.text(name).to_string());
                                }
                            }
                        }
                        break;
                    }
                    declarator = d.child_by_field_name("declarator");
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn ruby_scope(&self, anc: Node<'t>, child: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "block" | "do_block" => self.field_leaves(anc, "parameters"),
            "for" if !self.is_field_child(anc, "value", child) => self.field_leaves(anc, "pattern"),
            "rescue" => self.field_leaves(anc, "variable"),
            _ => Vec::new(),
        }
    }

    fn php_scope(&self, anc: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "anonymous_function" | "arrow_function" => self.field_leaves(anc, "parameters"),
            "foreach_statement" => {
                let body = anc.child_by_field_name("body");
                let mut out = Vec::new();
                for part in named_children(anc).into_iter().skip(1) {
                    if body.is_none_or(|b| b.id() != part.id()) {
                        out.extend(self.leaves(part));
                    }
                }
                out
            }
            "catch_clause" => self.field_leaves(anc, "name"),
            _ => Vec::new(),
        }
    }

    fn kotlin_scope(&self, anc: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "lambda_literal" => {
                let mut out = Vec::new();
                for part in children(anc) {
                    if part.kind() == "lambda_parameters" {
                        out.extend(self.leaves(part));
                    }
                }
                out
            }
            "catch_block" => children(anc)
                .into_iter()
                .filter(|c| c.kind() == "identifier")
                .map(|c| self.text(c).to_string())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn swift_scope(&self, anc: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "lambda_literal" => {
                let mut out = Vec::new();
                let mut stack = vec![anc];
                while let Some(node) = stack.pop() {
                    if node.kind() == "lambda_parameter" {
                        for name in field_children(node, "name") {
                            if name.kind() == "simple_identifier" {
                                out.push(self.text(name).to_string());
                            }
                        }
                    } else {
                        stack.extend(children(node));
                    }
                }
                out
            }
            "catch_block" => {
                let has_pattern = named_children(anc)
                    .iter()
                    .any(|c| !matches!(c.kind(), "statements" | "catch_keyword"));
                if has_pattern {
                    Vec::new()
                } else {
                    vec!["error".to_string()]
                }
            }
            "for_statement" => self.field_leaves(anc, "item"),
            _ => Vec::new(),
        }
    }

    fn lua_scope(&self, anc: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "for_statement" => {
                let mut out = Vec::new();
                if let Some(clause) = anc.child_by_field_name("clause") {
                    out.extend(self.field_leaves(clause, "name"));
                    for part in children(clause) {
                        if part.kind() == "variable_list" {
                            out.extend(self.leaves(part));
                        }
                    }
                }
                out
            }
            "function_definition" | "function_declaration" => {
                let mut out = Vec::new();
                if let Some(params) = anc.child_by_field_name("parameters") {
                    for name in field_children(params, "name") {
                        out.push(self.text(name).to_string());
                    }
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn scala_scope(&self, anc: Node<'t>, kind: &str) -> Vec<String> {
        match kind {
            "for_expression" => {
                let mut out = Vec::new();
                for part in children(anc) {
                    if part.kind() == "enumerators" {
                        for enumerator in named_children(part) {
                            if let Some(first) = enumerator.named_child(0) {
                                if first.kind() == "identifier" {
                                    out.push(self.text(first).to_string());
                                }
                            }
                        }
                    }
                }
                out
            }
            "lambda_expression" => {
                let mut out = Vec::new();
                if let Some(params) = anc.child_by_field_name("parameters") {
                    if params.kind() == "identifier" {
                        out.push(self.text(params).to_string());
                    }
                    for binding in named_children(params) {
                        if binding.kind() == "identifier" {
                            out.push(self.text(binding).to_string());
                        } else {
                            out.extend(self.field_leaves(binding, "name"));
                        }
                    }
                }
                out
            }
            _ => Vec::new(),
        }
    }

    /// reaching-defs-elixir-ocaml-v1 (TRDD-3B555AX7): a `stab_clause` (`fn x -> ..`, a `case`
    /// arm `[h | _] -> ..`) binds the variables of its pattern for the pattern itself, its
    /// guard and its body. The guard after `when` binds nothing, and a `cond` clause binds
    /// nothing: its left side is a condition, not a pattern.
    fn elixir_scope(&self, anc: Node<'t>, kind: &str) -> Vec<String> {
        if kind != "stab_clause" || self.elixir_in_cond(anc) {
            return Vec::new();
        }
        let Some(mut pattern) = anc.child_by_field_name("left") else {
            return Vec::new();
        };
        if pattern.kind() == "binary_operator" && self.elixir_operator(pattern) == "when" {
            match pattern.child_by_field_name("left") {
                Some(left) => pattern = left,
                None => return Vec::new(),
            }
        }
        let mut out = Vec::new();
        self.elixir_pattern_names(pattern, &mut out);
        out
    }

    /// True when the `stab_clause` is a clause of `cond do .. end`.
    fn elixir_in_cond(&self, clause: Node<'t>) -> bool {
        clause
            .parent()
            .filter(|p| p.kind() == "do_block")
            .and_then(|block| block.parent())
            .filter(|call| call.kind() == "call")
            .and_then(|call| call.child_by_field_name("target"))
            .is_some_and(|target| self.text(target) == "cond")
    }

    /// The operator token of an Elixir `binary_operator` / `unary_operator`.
    fn elixir_operator(&self, node: Node<'t>) -> &'t str {
        node.child_by_field_name("operator")
            .map(|op| self.text(op))
            .unwrap_or("")
    }

    /// The variables an Elixir pattern binds. A pinned `^x` is a read of an existing
    /// variable, so it binds nothing.
    fn elixir_pattern_names(&self, node: Node<'t>, out: &mut Vec<String>) {
        if node.kind() == "unary_operator" && self.elixir_operator(node) == "^" {
            return;
        }
        if node.kind() == "identifier" {
            out.push(self.text(node).to_string());
            return;
        }
        for child in children(node) {
            self.elixir_pattern_names(child, out);
        }
    }

    /// reaching-defs-elixir-ocaml-v1: a `match_case` binds the variables of its pattern for
    /// its guard and body; a `fun` binds its parameters; `let .. in` binds the variables of
    /// its patterns for its body only (`let (a, b) = .. in body`).
    fn ocaml_scope(&self, anc: Node<'t>, child: Node<'t>, kind: &str) -> Vec<String> {
        let mut patterns = Vec::new();
        match kind {
            "match_case" => patterns.extend(anc.child_by_field_name("pattern")),
            "fun_expression" => {
                let body = anc.child_by_field_name("body");
                patterns.extend(
                    named_children(anc)
                        .into_iter()
                        .filter(|c| body.is_none_or(|b| b.id() != c.id())),
                );
            }
            "let_expression" if self.is_field_child(anc, "body", child) => {
                for definition in named_children(anc) {
                    if definition.kind() != "value_definition" {
                        continue;
                    }
                    for binding in named_children(definition) {
                        if binding.kind() == "let_binding" {
                            patterns.extend(binding.child_by_field_name("pattern"));
                        }
                    }
                }
            }
            _ => {}
        }
        patterns
            .into_iter()
            .flat_map(free_names::ocaml_pattern_names)
            .map(|n| self.text(n).to_string())
            .collect()
    }

    // -------------------------------------------------------------------------------------
    // destructuring statements
    // -------------------------------------------------------------------------------------

    /// The names a statement binds through a destructuring pattern the extractor does not
    /// define (`(a, b) = ..`, `let Some(x) = ..`, `const { a: b } = ..`).
    fn destructured_names(&self, statement: Node<'t>) -> Vec<String> {
        let kind = statement.kind();
        match self.language {
            Language::Python => {
                let assignment = if kind == "expression_statement" {
                    statement
                        .named_child(0)
                        .filter(|n| n.kind() == "assignment")
                } else if kind == "assignment" {
                    Some(statement)
                } else {
                    None
                };
                assignment
                    .and_then(|a| a.child_by_field_name("left"))
                    .filter(|l| matches!(l.kind(), "tuple_pattern" | "list_pattern"))
                    .map(|l| self.leaves(l))
                    .unwrap_or_default()
            }
            Language::Ruby if kind == "assignment" => statement
                .child_by_field_name("left")
                .filter(|l| l.kind() == "left_assignment_list")
                .map(|l| self.leaves(l))
                .unwrap_or_default(),
            Language::Php => {
                let assignment = if kind == "expression_statement" {
                    statement
                        .named_child(0)
                        .filter(|n| n.kind() == "assignment_expression")
                } else {
                    None
                };
                assignment
                    .and_then(|a| a.child_by_field_name("left"))
                    .filter(|l| matches!(l.kind(), "array_creation_expression" | "list_literal"))
                    .map(|l| self.leaves(l))
                    .unwrap_or_default()
            }
            Language::Rust if kind == "let_declaration" => {
                let simple = statement.child_by_field_name("pattern").is_none_or(|p| {
                    matches!(p.kind(), "identifier" | "mut_pattern" | "tuple_pattern")
                });
                if simple || statement.child_by_field_name("value").is_none() {
                    Vec::new()
                } else {
                    statement
                        .child_by_field_name("pattern")
                        .map(|p| self.rust_names(p))
                        .unwrap_or_default()
                }
            }
            Language::JavaScript | Language::TypeScript
                if matches!(kind, "lexical_declaration" | "variable_declaration") =>
            {
                let mut out = Vec::new();
                for declarator in children(statement) {
                    if declarator.kind() != "variable_declarator"
                        || declarator.child_by_field_name("value").is_none()
                    {
                        continue;
                    }
                    if let Some(name) = declarator
                        .child_by_field_name("name")
                        .filter(|n| matches!(n.kind(), "object_pattern" | "array_pattern"))
                    {
                        out.extend(self.js_names(name));
                    }
                }
                out
            }
            Language::Kotlin if kind == "property_declaration" => {
                let mut out = Vec::new();
                for part in children(statement) {
                    if part.kind() == "multi_variable_declaration" {
                        out.extend(self.leaves(part));
                    }
                }
                out
            }
            Language::Swift if kind == "property_declaration" => {
                let mut out = Vec::new();
                for pattern in field_children(statement, "name") {
                    if pattern.named_child_count() > 1 {
                        out.extend(self.leaves(pattern));
                    }
                }
                out
            }
            Language::Scala if matches!(kind, "val_definition" | "var_definition") => statement
                .child_by_field_name("pattern")
                .filter(|p| p.kind() == "tuple_pattern")
                .map(|p| self.leaves(p))
                .unwrap_or_default(),
            // reaching-defs-elixir-ocaml-v1 (TRDD-3B555AX7): `{a, b} = {n, m}`: a match whose
            // left side is a pattern, not a plain name, binds the pattern variables.
            Language::Elixir
                if kind == "binary_operator" && self.elixir_operator(statement) == "=" =>
            {
                let mut out = Vec::new();
                if let Some(left) = statement
                    .child_by_field_name("left")
                    .filter(|l| l.kind() != "identifier")
                {
                    self.elixir_pattern_names(left, &mut out);
                }
                out
            }
            _ => Vec::new(),
        }
    }
}

// -----------------------------------------------------------------------------------------
// helpers
// -----------------------------------------------------------------------------------------

fn is_name_kind(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "simple_identifier"
            | "variable_name"
            | "implicit_parameter"
            | "shorthand_property_identifier_pattern"
    )
}

fn children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

fn named_children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn field_children<'t>(node: Node<'t>, field: &str) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor).collect()
}

/// Names the function declares itself without a definition the extractor records: imports and
/// nested definitions (Python), `global` / `nonlocal` names, walrus targets, nested items
/// (Rust) and nested function or class declarations (JS, TS).
fn function_declared_names(func: Node, source: &str, language: Language) -> HashSet<String> {
    let text = |n: Node| n.utf8_text(source.as_bytes()).unwrap_or("").to_string();
    let mut names = HashSet::new();
    let mut stack = children(func);
    while let Some(node) = stack.pop() {
        match (language, node.kind()) {
            (Language::Python, "named_expression") => {
                if let Some(name) = node.child_by_field_name("name") {
                    names.insert(text(name));
                }
            }
            (Language::Python, "import_statement" | "import_from_statement") => {
                for part in field_children(node, "name") {
                    match part.kind() {
                        "dotted_name" => {
                            if let Some(first) = part.named_child(0) {
                                names.insert(text(first));
                            }
                        }
                        "aliased_import" => {
                            if let Some(alias) = part.child_by_field_name("alias") {
                                names.insert(text(alias));
                            }
                        }
                        _ => {}
                    }
                }
            }
            (Language::Python, "global_statement" | "nonlocal_statement") => {
                for part in named_children(node) {
                    names.insert(text(part));
                }
            }
            (Language::Python, "function_definition" | "class_definition")
            | (Language::Rust, "function_item" | "const_item" | "static_item")
            | (
                Language::JavaScript | Language::TypeScript,
                "function_declaration" | "generator_function_declaration" | "class_declaration",
            ) => {
                if let Some(name) = node.child_by_field_name("name") {
                    names.insert(text(name));
                }
            }
            _ => {}
        }
        stack.extend(children(node));
    }
    names.remove("");
    names
}
