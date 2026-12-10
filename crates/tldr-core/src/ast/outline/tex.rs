//! TeX-family outline scanners: BibTeX (`.bib`, `.bst`), LaTeX `.aux`,
//! `latexmkrc` (Perl) and LaTeX package, class and font files (`.def`, `.fd`, `.clo`).

use crate::types::DefinitionInfo;

use super::{def, lines, Line};

#[derive(Clone, Copy)]
enum Dialect {
    Bib,
    Bst,
    Aux,
    Latexmkrc,
    Macros,
}

/// Outline definitions of one TeX-family file; `file_name` is already lowercased.
pub(super) fn scan(file_name: &str, source: &str) -> Vec<DefinitionInfo> {
    let dialect = if file_name.ends_with(".bib") {
        Dialect::Bib
    } else if file_name.ends_with(".bst") {
        Dialect::Bst
    } else if file_name.ends_with(".aux") {
        Dialect::Aux
    } else if file_name == "latexmkrc" || file_name == ".latexmkrc" {
        Dialect::Latexmkrc
    } else if file_name.ends_with(".def")
        || file_name.ends_with(".fd")
        || file_name.ends_with(".clo")
    {
        Dialect::Macros
    } else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in lines(source) {
        let text = line.text.trim_start();
        // A line starting with `%` is a TeX comment; Perl (latexmkrc) has no such comment.
        if !matches!(dialect, Dialect::Latexmkrc) && text.starts_with('%') {
            continue;
        }
        match dialect {
            Dialect::Bib => {
                if let Some((kind, name)) = bib_def(text) {
                    push(&mut out, kind, name, &line);
                }
            }
            Dialect::Bst => {
                if let Some(name) = bst_def(text) {
                    push(&mut out, "function", name, &line);
                }
            }
            Dialect::Aux => aux_defs(before_comment(text), &line, &mut out),
            Dialect::Latexmkrc => latexmkrc_def(text, &line, &mut out),
            Dialect::Macros => macro_defs(before_comment(text), &line, &mut out),
        }
    }
    out
}

/// Adds one definition unless its name is blank.
fn push(out: &mut Vec<DefinitionInfo>, kind: &str, name: &str, line: &Line<'_>) {
    let name = name.trim();
    if !name.is_empty() {
        out.push(def(kind, name, line));
    }
}

/// The text before its first unescaped `%`, where a TeX comment starts.
fn before_comment(text: &str) -> &str {
    let mut escaped = false;
    for (idx, c) in text.char_indices() {
        match c {
            '\\' if !escaped => escaped = true,
            '%' if !escaped => return text.get(..idx).unwrap_or_default(),
            _ => escaped = false,
        }
    }
    text
}

/// Splits the leading ASCII letters off `s`: `"FUNCTION {x}"` gives `("FUNCTION", " {x}")`.
fn alpha_word(s: &str) -> (&str, &str) {
    let end = s
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(s.len());
    (
        s.get(..end).unwrap_or_default(),
        s.get(end..).unwrap_or_default(),
    )
}

/// BibTeX: `@type{key,` is an entry, `@string{name =` a string; `@comment` and `@preamble` are skipped.
fn bib_def(text: &str) -> Option<(&'static str, &str)> {
    let (ty, body) = alpha_word(text.strip_prefix('@')?);
    if ty.is_empty() || ty.eq_ignore_ascii_case("comment") || ty.eq_ignore_ascii_case("preamble") {
        return None;
    }
    let open = |c: char| c == '{' || c == '(';
    let inner = body.trim_start().strip_prefix(open)?;
    if ty.eq_ignore_ascii_case("string") {
        return inner.split_once('=').map(|(name, _)| ("string", name));
    }
    let key = inner.split(|c: char| "},".contains(c)).next()?;
    Some(("entry", key))
}

/// BST: `FUNCTION {name}` and `MACRO {name}`, any letter case.
fn bst_def(text: &str) -> Option<&str> {
    let (word, rest) = alpha_word(text);
    if !(word.eq_ignore_ascii_case("function") || word.eq_ignore_ascii_case("macro")) {
        return None;
    }
    let (name, _) = rest.trim_start().strip_prefix('{')?.split_once('}')?;
    Some(name)
}

/// Aux: `\newlabel{name}` is a label, `\bibcite{name}` a citation.
fn aux_defs(text: &str, line: &Line<'_>, out: &mut Vec<DefinitionInfo>) {
    for (word, rest) in control_words(text) {
        let kind = match word {
            "newlabel" => "label",
            "bibcite" => "citation",
            _ => continue,
        };
        if let Some(groups) = brace_groups(rest, 1) {
            push(out, kind, &groups.join("/"), line);
        }
    }
}

/// latexmkrc (Perl): `$name = ...` is a variable, `sub name` a function.
fn latexmkrc_def(text: &str, line: &Line<'_>, out: &mut Vec<DefinitionInfo>) {
    if let Some(rest) = text.strip_prefix('$') {
        let name = name_run(rest);
        let after = rest.get(name.len()..).unwrap_or_default().trim_start();
        let assigns = match after.strip_prefix('=') {
            Some(tail) => !tail.starts_with(|c: char| "=~".contains(c)),
            None => false,
        };
        if assigns {
            push(out, "variable", name, line);
        }
    } else if let Some(rest) = text
        .strip_prefix("sub")
        .filter(|r| r.starts_with(char::is_whitespace))
    {
        push(out, "function", name_run(rest.trim_start()), line);
    }
}

/// `.def` / `.fd` / `.clo`: macro, environment, provides, font-shape and option definitions.
fn macro_defs(text: &str, line: &Line<'_>, out: &mut Vec<DefinitionInfo>) {
    for (word, rest) in control_words(text) {
        if let Some((kind, name)) = tex_def(word, rest) {
            push(out, kind, &name, line);
        }
    }
}

/// The definition made by control word `word`, whose following text is `rest`, as (kind, name).
fn tex_def(word: &str, rest: &str) -> Option<(&'static str, String)> {
    match word {
        "def" | "gdef" | "edef" => Some(("macro", cs_name(rest)?.to_string())),
        "newcommand" | "renewcommand" | "providecommand" | "DeclareRobustCommand" => {
            let rest = rest.strip_prefix('*').unwrap_or(rest).trim_start();
            let rest = match rest.strip_prefix('{') {
                Some(inner) => inner.trim_start(),
                None => rest,
            };
            Some(("macro", cs_name(rest)?.to_string()))
        }
        "newenvironment" => {
            let rest = rest.strip_prefix('*').unwrap_or(rest);
            Some(("environment", brace_groups(rest, 1)?.join("/")))
        }
        "ProvidesFile" | "ProvidesPackage" => Some(("provides", brace_groups(rest, 1)?.join("/"))),
        "DeclareFontShape" => Some(("font-shape", brace_groups(rest, 4)?.join("/"))),
        "DeclareOption" => Some(("option", brace_groups(rest, 1)?.join("/"))),
        _ => None,
    }
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '@' | '_' | ':')
}

/// The leading run of name characters in `s`.
fn name_run(s: &str) -> &str {
    let end = s.find(|c: char| !is_name_char(c)).unwrap_or(s.len());
    s.get(..end).unwrap_or_default()
}

/// The control-sequence name after optional blanks: `" \foo{x}"` gives `foo`.
fn cs_name(s: &str) -> Option<&str> {
    let name = name_run(s.trim_start().strip_prefix('\\')?);
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// The first `n` brace groups at the start of `s`, each trimmed; None unless all `n` are present.
fn brace_groups(s: &str, n: usize) -> Option<Vec<&str>> {
    let mut rest = s;
    let mut groups = Vec::with_capacity(n);
    for _ in 0..n {
        let inner = rest.trim_start().strip_prefix('{')?;
        let close = inner.find('}')?;
        groups.push(inner.get(..close)?.trim());
        rest = inner.get(close + 1..)?;
    }
    Some(groups)
}

/// Each control word on the line with the text after it: `\def\x{y}` gives `("def", "\x{y}")`.
fn control_words(text: &str) -> Vec<(&str, &str)> {
    let mut words = Vec::new();
    let mut idx = 0;
    while let Some(offset) = text.get(idx..).and_then(|rest| rest.find("\\")) {
        let start = idx + offset + 1;
        let after = text.get(start..).unwrap_or_default();
        let end = after
            .find(|c: char| !(c.is_ascii_alphabetic() || "@".contains(c)))
            .unwrap_or(after.len());
        if end > 0 {
            words.push((&after[..end], &after[end..]));
            idx = start + end;
        } else {
            // not a control word (`\\`, `\{`): the escaped character is skipped with the backslash
            idx = start + after.chars().next().map_or(1, char::len_utf8);
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::scan;

    /// "kind name" for each definition `scan` finds in `src`, when the file is called `file`.
    fn kinds_names(file: &str, src: &str) -> Vec<String> {
        scan(file, src)
            .into_iter()
            .map(|d| format!("{} {}", d.kind, d.name))
            .collect()
    }

    #[test]
    fn bib_entries_and_strings() {
        let src = "@comment{ignored,\n}\n@preamble{\"x\"}\n@STRING{venue = \"V\"}\n@Article{smith2020,\n  title = {T}\n}\n% @misc{skipped,\n@book(knuth84,\n@article{clé,\n";
        assert_eq!(
            kinds_names("refs.bib", src),
            vec![
                "string venue",
                "entry smith2020",
                "entry knuth84",
                "entry clé"
            ]
        );
    }

    #[test]
    fn bst_functions_and_macros() {
        let src = "% style\nFUNCTION {format.names}\n{ s }\nMACRO {jan} {\"January\"}\nfunction {sort.format}\n";
        assert_eq!(
            kinds_names("plain.bst", src),
            vec![
                "function format.names",
                "function jan",
                "function sort.format"
            ]
        );
    }

    #[test]
    fn aux_labels_and_citations() {
        let src = "\\relax \n\\newlabel{sec:intro}{{1}{1}}\n\\bibcite{smith2020}{1}\n\\newlabel{eq:1}{{2}{3}}\n\\relax % \\newlabel{old}{}\n";
        assert_eq!(
            kinds_names("main.aux", src),
            vec!["label sec:intro", "citation smith2020", "label eq:1"]
        );
    }

    #[test]
    fn latexmkrc_variables_and_subs() {
        let src =
            "$pdf_mode = 1;\n$bibtex_use = 2;\nsub clean_extra {\n  unlink 'x';\n}\n$x == 1;\n";
        assert_eq!(
            kinds_names("latexmkrc", src),
            vec![
                "variable pdf_mode",
                "variable bibtex_use",
                "function clean_extra"
            ]
        );
    }

    #[test]
    fn macro_definitions_in_def_and_fd_files() {
        let src = "\\def\\mypkg@helper{x}\n\\gdef \\globalone{y}\n\\newcommand*{\\starcmd}[1]{z}\n\\renewcommand\\plain{w}\n\\newenvironment{myenv}{a}{b}\n\\ProvidesPackage{mypkg}[2026/01/01]\n\\DeclareOption{draft}{}\n\\DeclareOption*{}\n\\def\\kept{v} % \\def\\old{}\n%\\def\\commented{}\n\\def\\café{u}\n";
        assert_eq!(
            kinds_names("mypkg.def", src),
            vec![
                "macro mypkg@helper",
                "macro globalone",
                "macro starcmd",
                "macro plain",
                "environment myenv",
                "provides mypkg",
                "option draft",
                "macro kept",
                "macro café",
            ]
        );
        let fd = "\\ProvidesFile{OT1cmr.fd}\n\\DeclareFontShape{OT1}{cmr}{m}{n}{<-> cmr10}{}\n";
        assert_eq!(
            kinds_names("ot1cmr.fd", fd),
            vec!["provides OT1cmr.fd", "font-shape OT1/cmr/m/n"]
        );
    }

    #[test]
    fn aux_escaped_backslash_is_not_a_control_word() {
        let src = "\\\\newlabel{x}{1}\n\\\\\\newlabel{y}{2}\n";
        assert_eq!(kinds_names("main.aux", src), vec!["label y"]);
    }

    #[test]
    fn latexmkrc_value_never_reaches_name_or_signature() {
        let defs = scan("latexmkrc", "$secret = 'fake-value';\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.name.as_str(), d.signature.as_str()))
            .collect();
        assert_eq!(got, [("secret", "secret")]);
    }
}
