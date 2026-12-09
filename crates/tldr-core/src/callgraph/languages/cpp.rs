//! C++ language handler for call graph analysis.
//!
//! This module provides C++-specific call graph support using tree-sitter-cpp.
//!
//! # Import Patterns Supported
//!
//! | Pattern | ImportDef |
//! |---------|-----------|
//! | `#include <header.h>` | `{module: "header.h", is_namespace: true}` (system) |
//! | `#include "header.h"` | `{module: "header.h", is_namespace: false}` (local) |
//!
//! # Call Extraction
//!
//! - Direct calls: `func()` -> CallType::Direct or CallType::Intra
//! - Member calls: `obj.method()` / `ptr->method()` -> CallType::Attr
//! - Qualified calls: `ns::func()` / `Class::staticMethod()` -> CallType::Static
//! - Template calls: `func<T>()` -> target includes template args
//! - Constructor calls: indexed and tracked
//!
//! # C++ Specific Features
//!
//! - Namespace resolution: `ns::func()`
//! - Templates: `func<T>()`
//! - Constructors/destructors
//! - `ptr->method()` and `obj.method()`
//!
//! # Spec Reference
//!
//! See `migration/spec/callgraph-spec.md` Section 9.6 for C/C++-specific details.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use tree_sitter::{Node, Tree};

use super::base::{get_node_text, walk_tree};
use super::common::extend_calls_if_any;
use super::{CallGraphLanguageSupport, ParseError};
use crate::callgraph::cross_file_types::{CallSite, CallType, ClassDef, FuncDef, ImportDef};

// =============================================================================
// C++ Handler
// =============================================================================

/// C++ language handler using tree-sitter-cpp.
///
/// Extends C support with:
/// - Namespaces and qualified names
/// - Classes and methods
/// - Templates
/// - Constructors and destructors
#[derive(Debug, Default)]
pub struct CppHandler;

impl CppHandler {
    /// Creates a new CppHandler.
    pub fn new() -> Self {
        Self
    }

    /// Get the function/method name from a function_definition node.
    ///
    /// Handles:
    /// - Regular functions: `void foo() {}`
    /// - Class methods: `void method() {}` inside class
    /// - Pointer return types: `int* func()`
    /// - Qualified names: `void Class::method() {}`
    fn get_function_name(&self, node: &Node, source: &[u8]) -> Option<String> {
        for i in 0..node.child_count() {
            if let Some(child) = node.child(i) {
                match child.kind() {
                    "function_declarator" => {
                        // Look for identifier, field_identifier, or qualified_identifier
                        for j in 0..child.child_count() {
                            if let Some(dc) = child.child(j) {
                                match dc.kind() {
                                    "identifier" | "field_identifier" => {
                                        return Some(get_node_text(&dc, source).to_string());
                                    }
                                    "qualified_identifier" => {
                                        // Handle Class::method() or ns::func()
                                        return Some(get_node_text(&dc, source).to_string());
                                    }
                                    "destructor_name" => {
                                        // Handle ~ClassName()
                                        return Some(get_node_text(&dc, source).to_string());
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    "pointer_declarator" => {
                        // Pointer return type like int* func()
                        for j in 0..child.child_count() {
                            if let Some(pc) = child.child(j) {
                                if pc.kind() == "function_declarator" {
                                    for k in 0..pc.child_count() {
                                        if let Some(dc) = pc.child(k) {
                                            match dc.kind() {
                                                "identifier" | "field_identifier" => {
                                                    return Some(
                                                        get_node_text(&dc, source).to_string(),
                                                    );
                                                }
                                                "qualified_identifier" => {
                                                    return Some(
                                                        get_node_text(&dc, source).to_string(),
                                                    );
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    "reference_declarator" => {
                        // Reference return type like int& func()
                        for j in 0..child.child_count() {
                            if let Some(rc) = child.child(j) {
                                if rc.kind() == "function_declarator" {
                                    for k in 0..rc.child_count() {
                                        if let Some(dc) = rc.child(k) {
                                            match dc.kind() {
                                                "identifier" | "field_identifier" => {
                                                    return Some(
                                                        get_node_text(&dc, source).to_string(),
                                                    );
                                                }
                                                "qualified_identifier" => {
                                                    return Some(
                                                        get_node_text(&dc, source).to_string(),
                                                    );
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        None
    }

    /// Real class name when `node` is the tree-sitter-cpp misparse of
    /// `class MACRO Name [: public Base] { ... };` (a `function_definition` /
    /// `declaration` whose `type` is the bodyless `class MACRO` specifier).
    ///
    /// cpp-export-macro-class-name-v2 (WHY): the three walkers below took the
    /// first `type_identifier` of the `class MACRO` specifier (the export macro)
    /// as the class, and `get_function_name` finds no function name on the
    /// misparse node, so the walkers returned without ever visiting the body:
    /// every inline method of an export-macro class was missing from the call
    /// graph and its definitions. Shared helper with `inheritance`/`extract`.
    fn macro_class_name(node: &Node, source: &[u8]) -> Option<String> {
        if !matches!(node.kind(), "function_definition" | "declaration") {
            return None;
        }
        // Cheap structural pre-check first: the UTF-8 view of the whole file is
        // only built for the rare node whose `type` is a class/struct specifier.
        let type_node = node.child_by_field_name("type")?;
        if !matches!(type_node.kind(), "class_specifier" | "struct_specifier") {
            return None;
        }
        let text = std::str::from_utf8(source).ok()?;
        crate::inheritance::cpp::macro_prefixed_class_name(node, text)
    }

    /// An inline method of a misparsed macro class: tree-sitter reads the FIRST member
    /// with a body after an access label, `public:\n  void Run() { Helper(); }`, as a
    /// `declaration` whose declarator is an `init_declarator` over a `function_declarator`,
    /// with the body as its `initializer_list` value. Returns the method name and that body.
    ///
    /// cpp-export-macro-class-name-v2 (WHY): the data is in the tree, only misshapen; without
    /// this the first inline method of an export-macro class had no call-graph node. Later
    /// members escape the misparse body entirely (the first `}` closes it) and become
    /// top-level siblings; `macro_class_later_members` recovers them.
    pub(crate) fn misparse_inline_method<'a>(
        node: &Node<'a>,
        source: &[u8],
    ) -> Option<(String, Node<'a>)> {
        if node.kind() != "declaration" {
            return None;
        }
        let init = node.child_by_field_name("declarator")?;
        if init.kind() != "init_declarator" {
            return None;
        }
        let func_decl = init.child_by_field_name("declarator")?;
        if func_decl.kind() != "function_declarator" {
            return None;
        }
        let value = init.child_by_field_name("value")?;
        if value.kind() != "initializer_list" {
            return None;
        }
        let name_node = func_decl.child_by_field_name("declarator")?;
        if !matches!(
            name_node.kind(),
            "identifier" | "field_identifier" | "qualified_identifier"
        ) {
            return None;
        }
        Some((get_node_text(&name_node, source).to_string(), value))
    }

    /// Inline members of a misparsed macro class that tree-sitter cut out of the misparse
    /// body. When the FIRST member with a body follows an access label
    /// (`public: void Run() { .. } void Stop() { .. } };`), its `}` closes the misparse
    /// node and every later member becomes a top-level `function_definition` sibling, up
    /// to an `ERROR` node holding the class `}`. Returns those siblings, or nothing when
    /// the run of `function_definition` (and `comment`) siblings is not closed by that
    /// `}` `ERROR`, so a free function after a complete class (whose `};` leaves an
    /// `expression_statement` first) is never taken in.
    ///
    /// cpp-export-macro-members-v1 (TRDD-EVR9DZBA) WHY: only the first such member was
    /// recovered (`misparse_inline_method`); `Stop` came out as a free function.
    pub(crate) fn macro_class_later_members<'a>(node: &Node<'a>, source: &[u8]) -> Vec<Node<'a>> {
        let mut members = Vec::new();
        let mut next = node.next_sibling();
        while let Some(sib) = next {
            match sib.kind() {
                "function_definition" => members.push(sib),
                "comment" => {}
                "ERROR" if get_node_text(&sib, source).trim_start().starts_with('}') => {
                    return members;
                }
                _ => break,
            }
            next = sib.next_sibling();
        }
        Vec::new()
    }

    /// Collect all function, method, and class definitions.
    fn collect_definitions(
        &self,
        tree: &Tree,
        source: &[u8],
    ) -> (HashSet<String>, HashSet<String>) {
        let mut functions = HashSet::new();
        let mut classes = HashSet::new();

        struct Walker<'a> {
            functions: &'a mut HashSet<String>,
            classes: &'a mut HashSet<String>,
            current_class: Option<String>,
            current_namespace: Option<String>,
            // cpp-export-macro-members-v1: ids of later members already walked.
            claimed: HashSet<usize>,
        }

        fn walk_node(walker: &mut Walker, node: Node, source: &[u8], handler: &CppHandler) {
            // cpp-export-macro-members-v1: already walked as a member of the macro class
            // before it (see `CppHandler::macro_class_later_members`).
            if !walker.claimed.is_empty() && walker.claimed.contains(&node.id()) {
                return;
            }
            // cpp-export-macro-class-name-v2: first inline method of a misparsed macro
            // class (see `misparse_inline_method`).
            if walker.current_class.is_some() {
                if let Some((name, _)) = CppHandler::misparse_inline_method(&node, source) {
                    walker.functions.insert(name.clone());
                    if let Some(ref class) = walker.current_class {
                        walker.functions.insert(format!("{}::{}", class, name));
                    }
                    return;
                }
            }
            // cpp-export-macro-class-name-v2: a misparsed `class MACRO Name {..};` is
            // the class `Name`; its methods sit in the misparse body. Walk every
            // child but the `class MACRO` specifier (the `type` field), which would
            // register the export macro as a class.
            if let Some(name) = CppHandler::macro_class_name(&node, source) {
                walker.classes.insert(name.clone());
                if let Some(ref ns) = walker.current_namespace {
                    walker.classes.insert(format!("{}::{}", ns, name));
                }
                let old_class = walker.current_class.replace(name);
                let type_id = node.child_by_field_name("type").map(|t| t.id());
                for i in 0..node.child_count() {
                    if let Some(child) = node.child(i) {
                        if Some(child.id()) != type_id {
                            walk_node(walker, child, source, handler);
                        }
                    }
                }
                // cpp-export-macro-members-v1: members cut out of the misparse body.
                for member in CppHandler::macro_class_later_members(&node, source) {
                    walk_node(walker, member, source, handler);
                    walker.claimed.insert(member.id());
                }
                walker.current_class = old_class;
                return;
            }
            match node.kind() {
                "namespace_definition" => {
                    // Get namespace name
                    let mut ns_name = None;
                    for i in 0..node.child_count() {
                        if let Some(child) = node.child(i) {
                            if child.kind() == "namespace_identifier" {
                                ns_name = Some(get_node_text(&child, source).to_string());
                                break;
                            }
                        }
                    }

                    if let Some(ns) = ns_name {
                        let old_ns = walker.current_namespace.clone();
                        walker.current_namespace = Some(if let Some(ref old) = old_ns {
                            format!("{}::{}", old, ns)
                        } else {
                            ns
                        });

                        for i in 0..node.child_count() {
                            if let Some(child) = node.child(i) {
                                walk_node(walker, child, source, handler);
                            }
                        }

                        walker.current_namespace = old_ns;
                        return;
                    }
                }
                "class_specifier" | "struct_specifier" => {
                    // Get class/struct name
                    let mut class_name = None;
                    for i in 0..node.child_count() {
                        if let Some(child) = node.child(i) {
                            if child.kind() == "type_identifier" {
                                class_name = Some(get_node_text(&child, source).to_string());
                                break;
                            }
                        }
                    }

                    if let Some(name) = class_name {
                        // Add class to index
                        walker.classes.insert(name.clone());
                        if let Some(ref ns) = walker.current_namespace {
                            walker.classes.insert(format!("{}::{}", ns, name));
                        }

                        let old_class = walker.current_class.clone();
                        walker.current_class = Some(name);

                        for i in 0..node.child_count() {
                            if let Some(child) = node.child(i) {
                                walk_node(walker, child, source, handler);
                            }
                        }

                        walker.current_class = old_class;
                        return;
                    }
                }
                "function_definition" => {
                    if let Some(name) = handler.get_function_name(&node, source) {
                        // Add the base name
                        walker.functions.insert(name.clone());

                        // Add with class prefix if inside a class
                        if let Some(ref class) = walker.current_class {
                            walker.functions.insert(format!("{}::{}", class, name));
                        }

                        // Add with namespace prefix
                        if let Some(ref ns) = walker.current_namespace {
                            walker.functions.insert(format!("{}::{}", ns, name));
                            if let Some(ref class) = walker.current_class {
                                walker
                                    .functions
                                    .insert(format!("{}::{}::{}", ns, class, name));
                            }
                        }
                    }
                }
                _ => {}
            }

            for i in 0..node.child_count() {
                if let Some(child) = node.child(i) {
                    walk_node(walker, child, source, handler);
                }
            }
        }

        let mut walker = Walker {
            functions: &mut functions,
            classes: &mut classes,
            current_class: None,
            current_namespace: None,
            claimed: HashSet::new(),
        };

        walk_node(&mut walker, tree.root_node(), source, self);

        (functions, classes)
    }

    /// Extract calls from a function body.
    fn extract_calls_from_func(
        &self,
        node: &Node,
        source: &[u8],
        defined_funcs: &HashSet<String>,
        _defined_classes: &HashSet<String>,
        caller: &str,
    ) -> Vec<CallSite> {
        let mut calls = Vec::new();

        for child in walk_tree(*node) {
            if child.kind() == "call_expression" {
                let line = child.start_position().row as u32 + 1;

                // Get the callee (what's being called)
                if let Some(func_node) = child.child(0) {
                    match func_node.kind() {
                        "identifier" => {
                            // Direct call: func()
                            let target = get_node_text(&func_node, source).to_string();
                            let call_type = if defined_funcs.contains(&target) {
                                CallType::Intra
                            } else {
                                CallType::Direct
                            };
                            calls.push(CallSite::new(
                                caller.to_string(),
                                target,
                                call_type,
                                Some(line),
                                None,
                                None,
                                None,
                            ));
                        }
                        "field_expression" => {
                            // Member call: obj.method() or ptr->method()
                            let mut obj_name: Option<String> = None;
                            let mut method_name: Option<String> = None;

                            for i in 0..func_node.child_count() {
                                if let Some(fc) = func_node.child(i) {
                                    match fc.kind() {
                                        "identifier" => {
                                            if obj_name.is_none() {
                                                obj_name =
                                                    Some(get_node_text(&fc, source).to_string());
                                            }
                                        }
                                        "field_identifier" => {
                                            method_name =
                                                Some(get_node_text(&fc, source).to_string());
                                        }
                                        "this" => {
                                            obj_name = Some("this".to_string());
                                        }
                                        _ => {}
                                    }
                                }
                            }

                            if let Some(method) = method_name {
                                let target = if let Some(ref obj) = obj_name {
                                    format!("{}.{}", obj, method)
                                } else {
                                    method.clone()
                                };

                                calls.push(CallSite::new(
                                    caller.to_string(),
                                    target,
                                    CallType::Attr,
                                    Some(line),
                                    None,
                                    obj_name,
                                    None,
                                ));
                            }
                        }
                        "qualified_identifier" => {
                            // Qualified call: ns::func() or Class::staticMethod()
                            let full_name = get_node_text(&func_node, source).to_string();

                            // Check if it's a known local function
                            let call_type = if defined_funcs.contains(&full_name) {
                                CallType::Intra
                            } else {
                                // Extract the last component to check
                                let last_part = full_name.rsplit("::").next().unwrap_or(&full_name);
                                if defined_funcs.contains(last_part) {
                                    CallType::Intra
                                } else {
                                    // Use Static for qualified calls (Class::method or ns::func)
                                    CallType::Static
                                }
                            };

                            calls.push(CallSite::new(
                                caller.to_string(),
                                full_name,
                                call_type,
                                Some(line),
                                None,
                                None,
                                None,
                            ));
                        }
                        "template_function" => {
                            // Template call: func<T>()
                            let target = get_node_text(&func_node, source).to_string();

                            // Extract the base name without template args for lookup
                            let base_name = target.split('<').next().unwrap_or(&target).to_string();

                            let call_type = if defined_funcs.contains(&base_name) {
                                CallType::Intra
                            } else {
                                CallType::Direct
                            };

                            calls.push(CallSite::new(
                                caller.to_string(),
                                target, // Keep full name with template args
                                call_type,
                                Some(line),
                                None,
                                None,
                                None,
                            ));
                        }
                        "parenthesized_expression" => {
                            // Function pointer call: (*func_ptr)() or (func_ptr)()
                            let inner_text = get_node_text(&func_node, source).to_string();
                            let target = inner_text
                                .trim_matches(|c| c == '(' || c == ')' || c == '*')
                                .to_string();
                            if !target.is_empty() {
                                calls.push(CallSite::new(
                                    caller.to_string(),
                                    target,
                                    CallType::Direct,
                                    Some(line),
                                    None,
                                    None,
                                    None,
                                ));
                            }
                        }
                        _ => {
                            // Other patterns - try to extract text
                            let target = get_node_text(&func_node, source).to_string();
                            if !target.is_empty() && !target.contains(' ') {
                                calls.push(CallSite::new(
                                    caller.to_string(),
                                    target,
                                    CallType::Direct,
                                    Some(line),
                                    None,
                                    None,
                                    None,
                                ));
                            }
                        }
                    }
                }
            }
        }

        calls
    }
}

impl CallGraphLanguageSupport for CppHandler {
    fn name(&self) -> &str {
        "cpp"
    }

    fn extensions(&self) -> &[&str] {
        &[".cpp", ".cc", ".cxx", ".hpp", ".hh", ".hxx", ".h"]
    }

    fn parse_imports(&self, source: &str, _path: &Path) -> Result<Vec<ImportDef>, ParseError> {
        let tree = super::c_common::parse_source_with_language(
            source,
            tree_sitter_cpp::LANGUAGE.into(),
            "C++",
        )?;
        Ok(super::c_common::parse_preproc_imports(&tree, source))
    }

    fn extract_calls(
        &self,
        _path: &Path,
        source: &str,
        tree: &Tree,
    ) -> Result<HashMap<String, Vec<CallSite>>, ParseError> {
        let source_bytes = source.as_bytes();
        let (defined_funcs, defined_classes) = self.collect_definitions(tree, source_bytes);
        let mut calls_by_func: HashMap<String, Vec<CallSite>> = HashMap::new();

        struct FuncWalker<'a> {
            handler: &'a CppHandler,
            source: &'a [u8],
            defined_funcs: &'a HashSet<String>,
            defined_classes: &'a HashSet<String>,
            calls_by_func: &'a mut HashMap<String, Vec<CallSite>>,
            current_class: Option<String>,
            // cpp-export-macro-members-v1: ids of later members already walked.
            claimed: HashSet<usize>,
        }

        fn walk_for_calls(walker: &mut FuncWalker, node: Node) {
            // cpp-export-macro-members-v1: already walked as a member of the macro class
            // before it (see `CppHandler::macro_class_later_members`).
            if !walker.claimed.is_empty() && walker.claimed.contains(&node.id()) {
                return;
            }
            // cpp-export-macro-class-name-v2: first inline method of a misparsed macro
            // class (see `misparse_inline_method`): its calls live in the initializer list.
            if walker.current_class.is_some() {
                if let Some((func_name, body)) =
                    CppHandler::misparse_inline_method(&node, walker.source)
                {
                    let full_name = match walker.current_class {
                        Some(ref class) if !func_name.contains("::") => {
                            format!("{}::{}", class, func_name)
                        }
                        _ => func_name.clone(),
                    };
                    let calls = walker.handler.extract_calls_from_func(
                        &body,
                        walker.source,
                        walker.defined_funcs,
                        walker.defined_classes,
                        &full_name,
                    );
                    if !calls.is_empty() {
                        walker
                            .calls_by_func
                            .insert(full_name.clone(), calls.clone());
                        if full_name != func_name {
                            walker.calls_by_func.insert(func_name, calls);
                        }
                    }
                    return;
                }
            }
            // cpp-export-macro-class-name-v2: see `CppHandler::macro_class_name`.
            if let Some(name) = CppHandler::macro_class_name(&node, walker.source) {
                let old_class = walker.current_class.replace(name);
                let type_id = node.child_by_field_name("type").map(|t| t.id());
                for i in 0..node.child_count() {
                    if let Some(child) = node.child(i) {
                        if Some(child.id()) != type_id {
                            walk_for_calls(walker, child);
                        }
                    }
                }
                // cpp-export-macro-members-v1: members cut out of the misparse body.
                for member in CppHandler::macro_class_later_members(&node, walker.source) {
                    walk_for_calls(walker, member);
                    walker.claimed.insert(member.id());
                }
                walker.current_class = old_class;
                return;
            }
            match node.kind() {
                "class_specifier" | "struct_specifier" => {
                    // Get class name
                    let mut class_name = None;
                    for i in 0..node.child_count() {
                        if let Some(child) = node.child(i) {
                            if child.kind() == "type_identifier" {
                                class_name = Some(get_node_text(&child, walker.source).to_string());
                                break;
                            }
                        }
                    }

                    if class_name.is_some() {
                        let old_class = walker.current_class.clone();
                        walker.current_class = class_name;

                        for i in 0..node.child_count() {
                            if let Some(child) = node.child(i) {
                                walk_for_calls(walker, child);
                            }
                        }

                        walker.current_class = old_class;
                        return;
                    }
                }
                "function_definition" => {
                    if let Some(func_name) = walker.handler.get_function_name(&node, walker.source)
                    {
                        // Build full name with class prefix if applicable
                        let full_name = if let Some(ref class) = walker.current_class {
                            // Only add prefix if not already qualified
                            if func_name.contains("::") {
                                func_name.clone()
                            } else {
                                format!("{}::{}", class, func_name)
                            }
                        } else {
                            func_name.clone()
                        };

                        let mut all_calls = Vec::new();

                        for i in 0..node.child_count() {
                            if let Some(child) = node.child(i) {
                                match child.kind() {
                                    // Pattern #1: Function body calls
                                    "compound_statement" => {
                                        let calls = walker.handler.extract_calls_from_func(
                                            &child,
                                            walker.source,
                                            walker.defined_funcs,
                                            walker.defined_classes,
                                            &full_name,
                                        );
                                        all_calls.extend(calls);
                                    }
                                    // Pattern #11: Constructor member initializer list
                                    // e.g. Child(int a) : Parent(compute(a)), x_(transform(a)) { ... }
                                    "field_initializer_list" => {
                                        let calls = walker.handler.extract_calls_from_func(
                                            &child,
                                            walker.source,
                                            walker.defined_funcs,
                                            walker.defined_classes,
                                            &full_name,
                                        );
                                        all_calls.extend(calls);
                                    }
                                    // Pattern #6/#7: Default parameter calls
                                    // e.g. void foo(int x = compute()) or Klass(int x = default_val())
                                    "function_declarator" => {
                                        let calls = extract_default_param_calls(
                                            walker.handler,
                                            &child,
                                            walker.source,
                                            walker.defined_funcs,
                                            walker.defined_classes,
                                            &full_name,
                                        );
                                        all_calls.extend(calls);
                                    }
                                    _ => {}
                                }
                            }
                        }

                        if !all_calls.is_empty() {
                            walker
                                .calls_by_func
                                .insert(full_name.clone(), all_calls.clone());
                            // Also store with just the base name
                            if full_name != func_name {
                                walker.calls_by_func.insert(func_name.clone(), all_calls);
                            }
                        }
                    }
                    return; // Don't recurse into function bodies again
                }
                // Pattern #3: NSDMI (non-static data member initializers)
                // e.g. class Config { int timeout = compute_default(); };
                // Instance fields -> ClassName.<init>, static fields -> ClassName.<clinit>
                "field_declaration" => {
                    if let Some(ref class) = walker.current_class {
                        // Check if this field_declaration contains a call_expression
                        // (indicating a field initializer with a function call)
                        let has_call = walk_tree(node).any(|n| n.kind() == "call_expression");
                        if has_call {
                            // Check if static
                            let is_static = (0..node.child_count()).any(|i| {
                                node.child(i).is_some_and(|c| {
                                    c.kind() == "storage_class_specifier"
                                        && get_node_text(&c, walker.source) == "static"
                                })
                            });

                            let caller = if is_static {
                                format!("{}.<clinit>", class)
                            } else {
                                format!("{}.<init>", class)
                            };

                            let calls = walker.handler.extract_calls_from_func(
                                &node,
                                walker.source,
                                walker.defined_funcs,
                                walker.defined_classes,
                                &caller,
                            );

                            // why: shared with the other language handlers via
                            // common::extend_calls_if_any instead of re-implementing the
                            // entry/or_default/extend dance here.
                            extend_calls_if_any(walker.calls_by_func, caller, calls);
                        }
                    }
                    // Don't recurse further - we've handled this node
                    return;
                }
                // Pattern #10/#22: Global/namespace-level variable initializers
                // e.g. auto global_var = compute_global();
                // e.g. const auto config = create_config();
                // These are `declaration` nodes at translation_unit or namespace level
                "declaration" => {
                    // Only handle if NOT inside a function (i.e., at module/namespace level)
                    // We know we're at module level if current_class is None and we're
                    // being called from top-level walk (not inside a function_definition)
                    if walker.current_class.is_none() {
                        let has_call = walk_tree(node).any(|n| n.kind() == "call_expression");
                        if has_call {
                            let calls = walker.handler.extract_calls_from_func(
                                &node,
                                walker.source,
                                walker.defined_funcs,
                                walker.defined_classes,
                                "<module>",
                            );
                            extend_calls_if_any(walker.calls_by_func, "<module>", calls);
                        }
                    }
                    return;
                }
                _ => {}
            }

            for i in 0..node.child_count() {
                if let Some(child) = node.child(i) {
                    walk_for_calls(walker, child);
                }
            }
        }

        /// Extract calls from default parameter values in a function_declarator.
        /// Handles pattern #6 (constructor default params) and #7 (function default params).
        /// e.g. void foo(int x = compute(), string s = create("test"))
        fn extract_default_param_calls(
            handler: &CppHandler,
            func_declarator: &Node,
            source: &[u8],
            defined_funcs: &HashSet<String>,
            defined_classes: &HashSet<String>,
            caller: &str,
        ) -> Vec<CallSite> {
            let mut calls = Vec::new();
            for child in walk_tree(*func_declarator) {
                if child.kind() == "optional_parameter_declaration" {
                    // Extract calls from the default value expression
                    let param_calls = handler.extract_calls_from_func(
                        &child,
                        source,
                        defined_funcs,
                        defined_classes,
                        caller,
                    );
                    calls.extend(param_calls);
                }
            }
            calls
        }

        let mut walker = FuncWalker {
            handler: self,
            source: source_bytes,
            defined_funcs: &defined_funcs,
            defined_classes: &defined_classes,
            calls_by_func: &mut calls_by_func,
            current_class: None,
            claimed: HashSet::new(),
        };

        walk_for_calls(&mut walker, tree.root_node());

        Ok(calls_by_func)
    }

    fn extract_definitions(
        &self,
        source: &str,
        _path: &Path,
        tree: &Tree,
    ) -> Result<(Vec<FuncDef>, Vec<ClassDef>), super::ParseError> {
        let source_bytes = source.as_bytes();
        let mut funcs = Vec::new();
        let mut classes = Vec::new();

        // Use a recursive walker to track class/namespace context
        struct DefWalker<'a> {
            funcs: &'a mut Vec<FuncDef>,
            classes: &'a mut Vec<ClassDef>,
            current_class: Option<String>,
            // cpp-export-macro-members-v1: ids of later members already walked.
            claimed: HashSet<usize>,
        }

        fn walk_for_defs(walker: &mut DefWalker, node: Node, source: &[u8], handler: &CppHandler) {
            // cpp-export-macro-members-v1: already walked as a member of the macro class
            // before it (see `CppHandler::macro_class_later_members`).
            if !walker.claimed.is_empty() && walker.claimed.contains(&node.id()) {
                return;
            }
            // cpp-export-macro-class-name-v2: first inline method of a misparsed macro
            // class (see `misparse_inline_method`).
            if let Some(ref class_name) = walker.current_class {
                if let Some((name, _)) = CppHandler::misparse_inline_method(&node, source) {
                    walker.funcs.push(FuncDef::method(
                        name,
                        class_name.clone(),
                        node.start_position().row as u32 + 1,
                        node.end_position().row as u32 + 1,
                    ));
                    return;
                }
            }
            // cpp-export-macro-class-name-v2: a misparsed `class MACRO Name : public B
            // {..};` is the class `Name` (name and bases from the shared helper); its
            // methods sit in the misparse `compound_statement`. The `class MACRO`
            // specifier (the `type` field) is not walked: it is not a class.
            if let Some(name) = CppHandler::macro_class_name(&node, source) {
                let mut methods = Vec::new();
                for i in 0..node.child_count() {
                    if let Some(body) = node.child(i) {
                        if body.kind() == "compound_statement" {
                            for j in 0..body.child_count() {
                                if let Some(member) = body.child(j) {
                                    if member.kind() == "function_definition" {
                                        if let Some(fn_name) =
                                            handler.get_function_name(&member, source)
                                        {
                                            methods.push(fn_name);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // cpp-export-macro-members-v1: members cut out of the misparse body.
                let later = CppHandler::macro_class_later_members(&node, source);
                for member in &later {
                    if let Some(fn_name) = handler.get_function_name(member, source) {
                        methods.push(fn_name);
                    }
                }
                let bases = match std::str::from_utf8(source) {
                    Ok(text) => {
                        crate::inheritance::cpp::extract_macro_error_base_clause(&node, text)
                    }
                    Err(_) => Vec::new(),
                };
                walker.classes.push(ClassDef::new(
                    name.clone(),
                    node.start_position().row as u32 + 1,
                    node.end_position().row as u32 + 1,
                    methods,
                    bases,
                ));
                let old_class = walker.current_class.replace(name);
                let type_id = node.child_by_field_name("type").map(|t| t.id());
                for i in 0..node.child_count() {
                    if let Some(child) = node.child(i) {
                        if Some(child.id()) != type_id {
                            walk_for_defs(walker, child, source, handler);
                        }
                    }
                }
                for member in later {
                    walk_for_defs(walker, member, source, handler);
                    walker.claimed.insert(member.id());
                }
                walker.current_class = old_class;
                return;
            }
            match node.kind() {
                "class_specifier" | "struct_specifier" => {
                    let mut class_name = None;
                    for i in 0..node.child_count() {
                        if let Some(child) = node.child(i) {
                            if child.kind() == "type_identifier" {
                                class_name = Some(get_node_text(&child, source).to_string());
                                break;
                            }
                        }
                    }

                    if let Some(name) = class_name {
                        let line = node.start_position().row as u32 + 1;
                        let end_line = node.end_position().row as u32 + 1;

                        // Collect methods
                        let mut methods = Vec::new();
                        let old_class = walker.current_class.clone();
                        walker.current_class = Some(name.clone());

                        for i in 0..node.child_count() {
                            if let Some(child) = node.child(i) {
                                if child.kind() == "field_declaration_list" {
                                    for j in 0..child.child_count() {
                                        if let Some(member) = child.child(j) {
                                            if member.kind() == "function_definition" {
                                                if let Some(fn_name) =
                                                    handler.get_function_name(&member, source)
                                                {
                                                    methods.push(fn_name.clone());
                                                    let m_line =
                                                        member.start_position().row as u32 + 1;
                                                    let m_end =
                                                        member.end_position().row as u32 + 1;
                                                    walker.funcs.push(FuncDef::method(
                                                        fn_name, &name, m_line, m_end,
                                                    ));
                                                }
                                            }
                                            // Recurse into nested classes
                                            walk_for_defs(walker, member, source, handler);
                                        }
                                    }
                                }
                            }
                        }

                        // Collect base classes
                        let mut bases = Vec::new();
                        for i in 0..node.child_count() {
                            if let Some(child) = node.child(i) {
                                if child.kind() == "base_class_clause" {
                                    for j in 0..child.child_count() {
                                        if let Some(base) = child.child(j) {
                                            if base.kind() == "type_identifier" {
                                                bases
                                                    .push(get_node_text(&base, source).to_string());
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        walker
                            .classes
                            .push(ClassDef::new(name, line, end_line, methods, bases));
                        walker.current_class = old_class;
                        return; // Already recursed into children above
                    }
                }
                "function_definition" => {
                    if let Some(name) = handler.get_function_name(&node, source) {
                        let line = node.start_position().row as u32 + 1;
                        let end_line = node.end_position().row as u32 + 1;

                        if let Some(ref class_name) = walker.current_class {
                            walker.funcs.push(FuncDef::method(
                                name,
                                class_name.clone(),
                                line,
                                end_line,
                            ));
                        } else {
                            walker.funcs.push(FuncDef::function(name, line, end_line));
                        }
                    }
                }
                _ => {}
            }

            for i in 0..node.child_count() {
                if let Some(child) = node.child(i) {
                    walk_for_defs(walker, child, source, handler);
                }
            }
        }

        let mut walker = DefWalker {
            funcs: &mut funcs,
            classes: &mut classes,
            current_class: None,
            claimed: HashSet::new(),
        };

        walk_for_defs(&mut walker, tree.root_node(), source_bytes, self);

        Ok((funcs, classes))
    }
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_imports(source: &str) -> Vec<ImportDef> {
        let handler = CppHandler::new();
        handler
            .parse_imports(source, Path::new("test.cpp"))
            .unwrap()
    }

    fn extract_calls(source: &str) -> HashMap<String, Vec<CallSite>> {
        let handler = CppHandler::new();
        let tree = crate::callgraph::languages::c_common::parse_source_with_language(
            source,
            tree_sitter_cpp::LANGUAGE.into(),
            "C++",
        )
        .unwrap();
        handler
            .extract_calls(Path::new("test.cpp"), source, &tree)
            .unwrap()
    }

    // -------------------------------------------------------------------------
    // Import Parsing Tests
    // -------------------------------------------------------------------------

    mod import_tests {
        use super::*;

        #[test]
        fn test_parse_include_system() {
            let imports = parse_imports("#include <iostream>");
            assert_eq!(imports.len(), 1);
            assert_eq!(imports[0].module, "iostream");
            assert!(imports[0].is_namespace); // System include
        }

        #[test]
        fn test_parse_include_local() {
            let imports = parse_imports(r#"#include "myheader.h""#);
            assert_eq!(imports.len(), 1);
            assert_eq!(imports[0].module, "myheader.h");
            assert!(!imports[0].is_namespace); // Local include
        }

        #[test]
        fn test_parse_include_path() {
            let imports = parse_imports("#include <boost/asio.hpp>");
            assert_eq!(imports.len(), 1);
            assert_eq!(imports[0].module, "boost/asio.hpp");
        }

        #[test]
        fn test_parse_include_multiple() {
            let source = r#"
#include <iostream>
#include <vector>
#include "local.h"
"#;
            let imports = parse_imports(source);
            assert_eq!(imports.len(), 3);
            assert!(imports.iter().any(|i| i.module == "iostream"));
            assert!(imports.iter().any(|i| i.module == "vector"));
            assert!(imports.iter().any(|i| i.module == "local.h"));
        }

        #[test]
        fn test_parse_include_cpp_headers() {
            let source = r#"
#include <string>
#include <map>
#include <memory>
"#;
            let imports = parse_imports(source);
            assert_eq!(imports.len(), 3);
            // C++ standard headers don't have .h extension
            assert!(imports.iter().any(|i| i.module == "string"));
            assert!(imports.iter().any(|i| i.module == "map"));
            assert!(imports.iter().any(|i| i.module == "memory"));
        }

        #[test]
        fn test_parse_include_with_comment() {
            let source = r#"
// This is a comment
#include <iostream>  /* inline comment */
"#;
            let imports = parse_imports(source);
            assert_eq!(imports.len(), 1);
            assert_eq!(imports[0].module, "iostream");
        }
    }

    // -------------------------------------------------------------------------
    // Call Extraction Tests
    // -------------------------------------------------------------------------

    mod call_tests {
        use super::*;

        #[test]
        fn test_extract_calls_direct() {
            let source = r#"
void main() {
    printf("hello");
    exit(0);
}
"#;
            let calls = extract_calls(source);
            let main_calls = calls.get("main").unwrap();
            assert!(main_calls.iter().any(|c| c.target == "printf"));
            assert!(main_calls.iter().any(|c| c.target == "exit"));
        }

        #[test]
        fn test_extract_calls_intra_file() {
            let source = r#"
void helper() {}

void main() {
    helper();
}
"#;
            let calls = extract_calls(source);
            let main_calls = calls.get("main").unwrap();
            let helper_call = main_calls.iter().find(|c| c.target == "helper").unwrap();
            assert_eq!(helper_call.call_type, CallType::Intra);
        }

        #[test]
        fn test_extract_calls_external() {
            let source = r#"
void main() {
    some_external_func();
}
"#;
            let calls = extract_calls(source);
            let main_calls = calls.get("main").unwrap();
            let ext_call = main_calls
                .iter()
                .find(|c| c.target == "some_external_func")
                .unwrap();
            assert_eq!(ext_call.call_type, CallType::Direct);
        }

        #[test]
        fn test_extract_calls_member_dot() {
            let source = r#"
void process() {
    obj.method();
    obj.another_method();
}
"#;
            let calls = extract_calls(source);
            let process_calls = calls.get("process").unwrap();
            let method_call = process_calls
                .iter()
                .find(|c| c.target == "obj.method")
                .unwrap();
            assert_eq!(method_call.call_type, CallType::Attr);
            assert_eq!(method_call.receiver, Some("obj".to_string()));
        }

        #[test]
        fn test_extract_calls_member_arrow() {
            let source = r#"
void process(MyClass* ptr) {
    ptr->method();
}
"#;
            let calls = extract_calls(source);
            let process_calls = calls.get("process").unwrap();
            assert!(process_calls.iter().any(|c| c.target.contains("method")));
        }

        #[test]
        fn test_extract_calls_qualified_namespace() {
            let source = r#"
void main() {
    std::cout << "hello";
    std::vector<int> v;
}
"#;
            let calls = extract_calls(source);
            // Note: << is an operator, not a function call in most tree-sitter parses
            // But std::vector construction might be tracked
            assert!(calls.contains_key("main") || calls.is_empty());
        }

        #[test]
        fn test_extract_calls_qualified_static() {
            let source = r#"
void main() {
    MyClass::staticMethod();
}
"#;
            let calls = extract_calls(source);
            let main_calls = calls.get("main").unwrap();
            let static_call = main_calls
                .iter()
                .find(|c| c.target == "MyClass::staticMethod")
                .unwrap();
            assert_eq!(static_call.call_type, CallType::Static);
        }

        #[test]
        fn test_extract_calls_class_method() {
            let source = r#"
class MyClass {
public:
    void method() {
        helper();
    }

    void helper() {}
};
"#;
            let calls = extract_calls(source);
            // Should have MyClass::method making a call
            let method_calls = calls.get("MyClass::method").or_else(|| calls.get("method"));
            assert!(method_calls.is_some());
            let method_calls = method_calls.unwrap();
            assert!(method_calls.iter().any(|c| c.target == "helper"));
        }

        #[test]
        fn test_extract_calls_export_macro_class_methods() {
            // cpp-export-macro-class-name-v2: `class API Widget : public Base { .. };` is a
            // misparse; its first inline method (`declaration` over an `init_declarator`) and
            // later inline methods (function_definitions in the misparse body) must be keyed
            // under the real class name, never the macro.
            let source = "class Base {};\nclass API Widget : public Base {\npublic:\n    void Stub();\n    void Run() { Helper(); }\n};\nvoid Helper() {}\n";
            let calls = extract_calls(source);
            let run = calls
                .get("Widget::Run")
                .expect("Widget::Run should have calls");
            assert!(run.iter().any(|c| c.target == "Helper"));
            assert!(
                calls.keys().all(|k| !k.contains("API")),
                "macro leaked: {:?}",
                calls.keys()
            );

            let first = "class API Widget2 : public Base {\npublic:\n    void Go() { Helper(); }\n};\nvoid Helper() {}\n";
            let calls = extract_calls(first);
            let go = calls
                .get("Widget2::Go")
                .expect("Widget2::Go should have calls");
            assert!(go.iter().any(|c| c.target == "Helper"));
        }

        #[test]
        fn test_extract_calls_every_inline_member_of_macro_class() {
            // cpp-export-macro-members-v1 (TRDD-EVR9DZBA): every inline member of an
            // export-macro class is keyed under the class, not only the first one after
            // `public:`; a free function after the class stays bare.
            let source = "class Base {};\nclass API Widget : public Base {\npublic:\n    void Run() { Helper(); }\n    void Stop() { Util(); }\n};\nvoid Helper() {}\nvoid Util() {}\nvoid free_fn() { Helper(); }\n";
            let calls = extract_calls(source);
            let mut keys: Vec<&String> = calls.keys().collect();
            keys.sort();
            let run = calls.get("Widget::Run").expect("Widget::Run has calls");
            assert!(run.iter().any(|c| c.target == "Helper"), "keys: {keys:?}");
            let stop = calls
                .get("Widget::Stop")
                .unwrap_or_else(|| panic!("Widget::Stop has no calls; keys: {keys:?}"));
            assert!(stop.iter().any(|c| c.target == "Util"), "keys: {keys:?}");
            // The bare `Stop` key is the alias every class method also gets (as `Run`).
            assert!(calls.contains_key("free_fn"), "free_fn lost: {keys:?}");
            assert!(
                keys.iter().all(|k| !k.contains("Widget::free_fn")),
                "free function taken into the class: {keys:?}"
            );
        }

        #[test]
        fn test_extract_calls_plain_class_locals_stay_silent() {
            // cpp-export-macro-members-v1 (TRDD-EVR9DZBA), negative: a plain class and a
            // function with local declarations produce no key for the locals.
            let source = "class Widget {\npublic:\n    void Run() { struct timeval tv; Helper(); }\n    void Stop() { int n = 0; Util(); }\n};\nvoid g() { struct timeval tv; Helper(); }\n";
            let calls = extract_calls(source);
            let mut keys: Vec<&String> = calls.keys().collect();
            keys.sort();
            assert!(calls.contains_key("Widget::Run"), "keys: {keys:?}");
            assert!(calls.contains_key("Widget::Stop"), "keys: {keys:?}");
            assert!(calls.contains_key("g"), "keys: {keys:?}");
            assert!(
                keys.iter()
                    .all(|k| !k.contains("timeval") && !k.ends_with("tv") && !k.ends_with("::n")),
                "a local became a key: {keys:?}"
            );
        }

        #[test]
        fn test_extract_calls_constructor() {
            let source = r#"
class Widget {
public:
    Widget() {
        init();
    }
    void init() {}
};
"#;
            let calls = extract_calls(source);
            // Constructor should be named Widget::Widget or just Widget
            let ctor_calls = calls.get("Widget::Widget").or_else(|| calls.get("Widget"));
            assert!(ctor_calls.is_some());
        }

        #[test]
        fn test_extract_calls_pointer_return() {
            let source = r#"
int* create_array(int size) {
    return malloc(size * sizeof(int));
}
"#;
            let calls = extract_calls(source);
            let create_calls = calls.get("create_array").unwrap();
            assert!(create_calls.iter().any(|c| c.target == "malloc"));
        }

        #[test]
        fn test_extract_calls_with_line_numbers() {
            let source = r#"void main() {
    first_call();
    second_call();
}
"#;
            let calls = extract_calls(source);
            let main_calls = calls.get("main").unwrap();

            let first = main_calls
                .iter()
                .find(|c| c.target == "first_call")
                .unwrap();
            let second = main_calls
                .iter()
                .find(|c| c.target == "second_call")
                .unwrap();

            assert!(first.line.is_some());
            assert!(second.line.is_some());
            assert!(second.line.unwrap() > first.line.unwrap());
        }

        #[test]
        fn test_extract_calls_template_function() {
            let source = r#"
template<typename T>
T max_val(T a, T b) {
    return (a > b) ? a : b;
}

void main() {
    max_val<int>(1, 2);
}
"#;
            let calls = extract_calls(source);
            let main_calls = calls.get("main");
            // Template call might be tracked with or without template args
            assert!(main_calls.is_some() || calls.is_empty());
        }

        #[test]
        fn test_extract_calls_this_pointer() {
            let source = r#"
class Counter {
    int count;
public:
    void increment() {
        this->update(1);
    }
    void update(int n) {}
};
"#;
            let calls = extract_calls(source);
            let inc_calls = calls
                .get("Counter::increment")
                .or_else(|| calls.get("increment"));
            assert!(inc_calls.is_some());
            let inc_calls = inc_calls.unwrap();
            assert!(inc_calls.iter().any(|c| c.target.contains("update")));
        }
    }

    // -------------------------------------------------------------------------
    // Cross-Scope Intra-File Call Tests (Method to Top-Level)
    // -------------------------------------------------------------------------

    mod cross_scope_tests {
        use super::*;

        #[test]
        fn test_extract_calls_method_to_toplevel() {
            let source = r#"
void helper_func() {}

class MyClass {
public:
    void method() {
        helper_func();
    }
};
"#;
            let calls = extract_calls(source);

            // The method should have a call to helper_func marked as Intra
            // The caller name is qualified as "MyClass::method"
            let method_calls = calls
                .get("MyClass::method")
                .expect("MyClass::method should have calls");
            let helper_call = method_calls.iter().find(|c| c.target == "helper_func");

            assert!(
                helper_call.is_some(),
                "Should find call from method to top-level helper_func. Got: {:?}",
                method_calls
            );

            let call = helper_call.unwrap();
            assert_eq!(
                call.call_type,
                CallType::Intra,
                "Call to same-file top-level function should be Intra"
            );
        }
    }

    // -------------------------------------------------------------------------
    // Handler Trait Tests
    // -------------------------------------------------------------------------

    mod trait_tests {
        use super::*;

        #[test]
        fn test_handler_name() {
            let handler = CppHandler::new();
            assert_eq!(handler.name(), "cpp");
        }

        #[test]
        fn test_handler_extensions() {
            let handler = CppHandler::new();
            let exts = handler.extensions();
            assert!(exts.contains(&".cpp"));
            assert!(exts.contains(&".cc"));
            assert!(exts.contains(&".cxx"));
            assert!(exts.contains(&".hpp"));
            assert!(exts.contains(&".hh"));
            assert!(exts.contains(&".hxx"));
            assert!(exts.contains(&".h")); // C++ can use .h too
        }

        #[test]
        fn test_handler_supports() {
            let handler = CppHandler::new();
            assert!(handler.supports("cpp"));
            assert!(handler.supports("CPP"));
            assert!(handler.supports("Cpp"));
            assert!(!handler.supports("c")); // C is separate
            assert!(!handler.supports("python"));
        }

        #[test]
        fn test_handler_supports_extension() {
            let handler = CppHandler::new();
            assert!(handler.supports_extension(".cpp"));
            assert!(handler.supports_extension(".CPP"));
            assert!(handler.supports_extension(".hpp"));
            assert!(handler.supports_extension(".cc"));
            assert!(handler.supports_extension(".cxx"));
        }
    }

    // -------------------------------------------------------------------------
    // Namespace Tests
    // -------------------------------------------------------------------------

    mod namespace_tests {
        use super::*;

        #[test]
        fn test_namespace_function_definition() {
            let source = r#"
namespace myns {
    void helper() {}
}

void main() {
    myns::helper();
}
"#;
            let calls = extract_calls(source);
            let main_calls = calls.get("main").unwrap();
            let ns_call = main_calls
                .iter()
                .find(|c| c.target == "myns::helper")
                .unwrap();
            // Should be Intra since myns::helper is defined in the file
            assert_eq!(ns_call.call_type, CallType::Intra);
        }

        #[test]
        fn test_nested_namespace() {
            let source = r#"
namespace outer {
    namespace inner {
        void func() {}
    }
}

void main() {
    outer::inner::func();
}
"#;
            let calls = extract_calls(source);
            let main_calls = calls.get("main").unwrap();
            assert!(main_calls.iter().any(|c| c.target == "outer::inner::func"));
        }
    }

    // -------------------------------------------------------------------------
    // Pattern Gap Tests: member initializer lists (#11)
    // -------------------------------------------------------------------------

    mod member_initializer_tests {
        use super::*;

        #[test]
        fn test_constructor_member_initializer_list() {
            // #11: Constructor member initializer list calls
            // Child() : Parent(compute(a)), x_(transform(a)), name_(create_name()) { body_call(); }
            let source = r#"
class Child : public Parent {
    int x_;
public:
    Child(int a) : Parent(compute(a)), x_(transform(a)) {
        body_call();
    }
};
"#;
            let calls = extract_calls(source);
            let ctor_calls = calls
                .get("Child::Child")
                .or_else(|| calls.get("Child"))
                .expect("Constructor should have calls");
            // body_call is already extracted (inside compound_statement)
            assert!(
                ctor_calls.iter().any(|c| c.target == "body_call"),
                "body_call should be extracted from ctor body"
            );
            // compute and transform are in field_initializer_list (NOT compound_statement)
            assert!(
                ctor_calls.iter().any(|c| c.target == "compute"),
                "compute() from member initializer list should be extracted"
            );
            assert!(
                ctor_calls.iter().any(|c| c.target == "transform"),
                "transform() from member initializer list should be extracted"
            );
        }

        #[test]
        fn test_member_initializer_with_qualified_call() {
            // Member initializer with qualified/static call
            let source = r#"
class Service {
    Config config_;
public:
    Service() : config_(Config::create()) {
        start();
    }
};
"#;
            let calls = extract_calls(source);
            let ctor_calls = calls
                .get("Service::Service")
                .or_else(|| calls.get("Service"))
                .expect("Constructor should have calls");
            assert!(
                ctor_calls.iter().any(|c| c.target == "Config::create"),
                "Config::create() from member initializer should be extracted"
            );
        }

        #[test]
        fn test_member_initializer_with_nested_calls() {
            // Nested calls in member initializer: x_(outer(inner()))
            let source = r#"
class Foo {
    int x_;
public:
    Foo() : x_(outer(inner())) {}
};
"#;
            let calls = extract_calls(source);
            let ctor_calls = calls
                .get("Foo::Foo")
                .or_else(|| calls.get("Foo"))
                .expect("Constructor should have calls");
            assert!(
                ctor_calls.iter().any(|c| c.target == "outer"),
                "outer() from nested member initializer should be extracted"
            );
            assert!(
                ctor_calls.iter().any(|c| c.target == "inner"),
                "inner() from nested member initializer should be extracted"
            );
        }
    }

    // -------------------------------------------------------------------------
    // Pattern Gap Tests: NSDMI (#3)
    // -------------------------------------------------------------------------

    mod nsdmi_tests {
        use super::*;

        #[test]
        fn test_nsdmi_field_initializer() {
            // #3: Non-static data member initializers (C++11)
            // class Config { int timeout = compute_default(); };
            let source = r#"
class Config {
    int timeout = compute_default();
    int port = get_port();
};
"#;
            let calls = extract_calls(source);
            // NSDMI calls should be attributed to Config.<init> (like Java convention)
            let init_calls = calls
                .get("Config.<init>")
                .expect("Config.<init> should have NSDMI calls");
            assert!(
                init_calls.iter().any(|c| c.target == "compute_default"),
                "compute_default() from NSDMI should be extracted"
            );
            assert!(
                init_calls.iter().any(|c| c.target == "get_port"),
                "get_port() from NSDMI should be extracted"
            );
        }

        #[test]
        fn test_static_field_initializer() {
            // Static member initializers -> ClassName.<clinit>
            let source = r#"
class Registry {
    static int count = initialize_count();
};
"#;
            let calls = extract_calls(source);
            let clinit_calls = calls
                .get("Registry.<clinit>")
                .expect("Registry.<clinit> should have static field init calls");
            assert!(
                clinit_calls.iter().any(|c| c.target == "initialize_count"),
                "initialize_count() from static NSDMI should be extracted"
            );
        }
    }

    // -------------------------------------------------------------------------
    // Pattern Gap Tests: default params (#6, #7)
    // -------------------------------------------------------------------------

    mod default_param_tests {
        use super::*;

        #[test]
        fn test_function_default_params() {
            // #7: Function default parameter calls
            let source = r#"
void foo(int x = compute(), int y = create()) {
    body_call();
}
"#;
            let calls = extract_calls(source);
            let foo_calls = calls.get("foo").expect("foo should have calls");
            assert!(
                foo_calls.iter().any(|c| c.target == "body_call"),
                "body_call should be extracted"
            );
            assert!(
                foo_calls.iter().any(|c| c.target == "compute"),
                "compute() from default param should be extracted"
            );
            assert!(
                foo_calls.iter().any(|c| c.target == "create"),
                "create() from default param should be extracted"
            );
        }

        #[test]
        fn test_constructor_default_params() {
            // #6: Constructor default parameter calls
            let source = r#"
class Widget {
public:
    Widget(int size = default_size(), int color = get_color()) {
        init();
    }
};
"#;
            let calls = extract_calls(source);
            let ctor_calls = calls
                .get("Widget::Widget")
                .or_else(|| calls.get("Widget"))
                .expect("Constructor should have calls");
            assert!(
                ctor_calls.iter().any(|c| c.target == "default_size"),
                "default_size() from constructor default param should be extracted"
            );
            assert!(
                ctor_calls.iter().any(|c| c.target == "get_color"),
                "get_color() from constructor default param should be extracted"
            );
        }
    }

    // -------------------------------------------------------------------------
    // Pattern Gap Tests: global/namespace init (#10, #22)
    // -------------------------------------------------------------------------

    mod global_init_tests {
        use super::*;

        #[test]
        fn test_global_variable_init() {
            // #10: Global/file-level variable initialization
            let source = r#"
auto global_var = compute_global();
static int count = initialize();
"#;
            let calls = extract_calls(source);
            let module_calls = calls
                .get("<module>")
                .expect("<module> should have global init calls");
            assert!(
                module_calls.iter().any(|c| c.target == "compute_global"),
                "compute_global() from global init should be extracted"
            );
            assert!(
                module_calls.iter().any(|c| c.target == "initialize"),
                "initialize() from static global init should be extracted"
            );
        }

        #[test]
        fn test_const_constexpr_init() {
            // #22: const/constexpr initializer calls
            let source = r#"
const auto config = create_config();
constexpr int val = constexpr_func();
"#;
            let calls = extract_calls(source);
            let module_calls = calls
                .get("<module>")
                .expect("<module> should have const/constexpr init calls");
            assert!(
                module_calls.iter().any(|c| c.target == "create_config"),
                "create_config() from const init should be extracted"
            );
            assert!(
                module_calls.iter().any(|c| c.target == "constexpr_func"),
                "constexpr_func() from constexpr init should be extracted"
            );
        }

        #[test]
        fn test_namespace_level_init() {
            // #10: Namespace-level variable initialization
            let source = r#"
namespace ns {
    auto ns_var = ns_init();
}
"#;
            let calls = extract_calls(source);
            let module_calls = calls
                .get("<module>")
                .expect("<module> should have namespace init calls");
            assert!(
                module_calls.iter().any(|c| c.target == "ns_init"),
                "ns_init() from namespace-level init should be extracted"
            );
        }

        #[test]
        fn test_top_level_function_calls() {
            // #2: Top-level direct function calls (rare in C++ but valid)
            let source = r#"
void helper() {}

auto x = helper();
"#;
            let calls = extract_calls(source);
            let module_calls = calls
                .get("<module>")
                .expect("<module> should have top-level calls");
            assert!(
                module_calls.iter().any(|c| c.target == "helper"),
                "helper() at top level should be extracted into <module>"
            );
        }
    }

    // -------------------------------------------------------------------------
    // Pattern Gap Tests: lambda bodies (#15)
    // -------------------------------------------------------------------------

    mod lambda_tests {
        use super::*;

        #[test]
        fn test_lambda_calls_in_function_body() {
            // #15: Lambda bodies should have calls extracted
            let source = r#"
void process() {
    auto fn1 = [](int x) { return transform(x); };
    auto fn2 = [&]() { compute(); };
}
"#;
            let calls = extract_calls(source);
            let proc_calls = calls
                .get("process")
                .expect("process should have calls (including lambda bodies)");
            assert!(
                proc_calls.iter().any(|c| c.target == "transform"),
                "transform() from lambda body should be extracted"
            );
            assert!(
                proc_calls.iter().any(|c| c.target == "compute"),
                "compute() from lambda body should be extracted"
            );
        }
    }

    // -------------------------------------------------------------------------
    // Pattern Gap Tests: initializer list / designated init (#25, #31)
    // -------------------------------------------------------------------------

    mod initializer_list_tests {
        use super::*;

        #[test]
        fn test_initializer_list_calls() {
            // #25: Calls inside braced initializer lists
            let source = r#"
void setup() {
    auto v = {foo(), bar()};
}
"#;
            let calls = extract_calls(source);
            let setup_calls = calls.get("setup").expect("setup should have calls");
            assert!(
                setup_calls.iter().any(|c| c.target == "foo"),
                "foo() from initializer list should be extracted"
            );
            assert!(
                setup_calls.iter().any(|c| c.target == "bar"),
                "bar() from initializer list should be extracted"
            );
        }

        #[test]
        fn test_designated_initializer_calls() {
            // #31: Calls in C++20 designated initializer fields
            let source = r#"
void setup() {
    Config c{.timeout = compute(), .handler = create()};
}
"#;
            let calls = extract_calls(source);
            let setup_calls = calls.get("setup").expect("setup should have calls");
            assert!(
                setup_calls.iter().any(|c| c.target == "compute"),
                "compute() from designated initializer should be extracted"
            );
            assert!(
                setup_calls.iter().any(|c| c.target == "create"),
                "create() from designated initializer should be extracted"
            );
        }
    }
}
