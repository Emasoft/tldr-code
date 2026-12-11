use crate::types::DefinitionInfo;

use super::{def, lines, redact_url_credentials, Line};

pub(super) fn scan(file_name: &str, source: &str) -> Vec<DefinitionInfo> {
    // ini and cfg files may name a key with spaces, but only when the key ends at `=`
    let ini_like = file_name.ends_with(".ini") || file_name.ends_with(".cfg");
    let mut out = Vec::new();
    // a line ending in an odd run of backslashes continues into the next line, in every format
    let mut continued = false;
    // in ini and cfg only: a continued path (no space before its backslash) does not swallow a section header
    let mut continued_path = false;
    // indent of the last key line: in ini and cfg files a deeper line wraps that key value
    let mut key_indent: Option<usize> = None;
    for line in lines(source) {
        let text = line.text.trim();
        // a blank or comment line neither continues nor ends a value
        if text.is_empty() || text.starts_with(|c: char| "#;!".contains(c)) {
            continue;
        }
        let indent = line.text.len() - line.text.trim_start().len();
        let is_section = text.starts_with("[") && text.ends_with("]");
        let trailing = text.len() - text.trim_end_matches("\\").len();
        let odd = trailing % 2 == 1;
        let path_tail = odd && !text[..text.len() - trailing].ends_with(char::is_whitespace);
        let prev_continued = std::mem::replace(&mut continued, odd);
        let prev_path = std::mem::replace(&mut continued_path, path_tail);
        let was_continued = prev_continued && !(ini_like && prev_path && is_section);
        let wrapped = ini_like && matches!(key_indent, Some(key) if indent > key);
        if !(was_continued || wrapped) {
            if let Some(found) = classify(&line, ini_like) {
                key_indent = (found.kind == "key").then_some(indent);
                out.push(found);
            }
        }
        // a quote left open starts a multi-line value, or is stray; the two cannot be told apart, so no later line is listed
        if scan_quotes(text).is_some() {
            break;
        }
    }
    out
}

/// The quote still open at the end of `text`, starting outside any quote. A double quote opens a quote. A lone single quote opens one only when it starts a value: at the line start, or after whitespace, `=`, `:`, `[`, `(`, `{` or `,`, optionally behind up to two string-prefix letters (`r`, `b`, `f`, `u`, either case); an apostrophe inside a word opens nothing. A run of an odd number of the same quote closes a single or double quote. A run of three or more opens a triple-quoted value at any position, which only a matching triple closes. A backslash escapes the next character, and an unquoted trailing ` #` or ` ;` ends the scan.
fn scan_quotes(text: &str) -> Option<&'static str> {
    let chars: Vec<char> = text.chars().collect();
    let mut open: Option<&'static str> = None;
    let mut prev: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if "\\".contains(c) {
            // a backslash escapes the character after it, which is no quote
            prev = chars.get(i + 1).copied();
            i += 2;
            continue;
        }
        if open.is_none() && "#;".contains(c) && prev.is_some_and(char::is_whitespace) {
            // an unquoted trailing comment: a quote in it opens nothing
            return None;
        }
        if "\"\x27".contains(c) {
            let run = chars[i..].iter().take_while(|&&q| q == c).count();
            match open {
                Some(quote) if quote.len() == 3 => {
                    if quote.contains(c) && run >= 3 {
                        open = None;
                    }
                }
                Some(quote) => {
                    if quote.contains(c) && run % 2 == 1 {
                        open = None;
                    }
                }
                None => {
                    let dq = "\"".contains(c);
                    let boundary = |p: char| p.is_whitespace() || "=:[({,".contains(p);
                    let word_start = chars[..i]
                        .iter()
                        .rposition(|&p| boundary(p))
                        .map_or(0, |j| j + 1);
                    let prefix = &chars[word_start..i];
                    // nothing, or a string prefix such as r or rb, may sit between the boundary and the quote; an apostrophe inside a word opens nothing
                    let starts_value =
                        prefix.len() <= 2 && prefix.iter().all(|&p| "rRbBfFuU".contains(p));
                    if run >= 3 {
                        open = Some(if dq { "\"\"\"" } else { "\x27\x27\x27" });
                    } else if run % 2 == 1 && (dq || starts_value) {
                        open = Some(if dq { "\"" } else { "\x27" });
                    }
                }
            }
            prev = Some(c);
            i += run;
            continue;
        }
        prev = Some(c);
        i += 1;
    }
    open
}

fn classify(line: &Line<'_>, ini_like: bool) -> Option<DefinitionInfo> {
    let trimmed = line.text.trim();
    if trimmed.is_empty() || trimmed.starts_with(|c: char| "#;!".contains(c)) {
        return None;
    }
    if let Some(inner) = trimmed
        .strip_prefix("[")
        .and_then(|rest| rest.strip_suffix("]"))
    {
        return Some(def("section", &redact_url_credentials(inner.trim()), line));
    }
    // the key ends at the earlier of `=` and `:`; its name is the first word before it,
    // except that an ini or cfg key ending at `=` keeps every word
    if let Some(at) = trimmed.find(|c: char| "=:".contains(c)) {
        let before = trimmed[..at].trim();
        let name = if ini_like && trimmed[at..].starts_with("=") {
            before
        } else {
            before.split_whitespace().next().unwrap_or("")
        };
        // a double equals sign marks data such as base64, not an assignment
        if trimmed[at..].starts_with("==") {
            return None;
        }
        if name.is_empty() || !plausible_key(name) {
            return None;
        }
        return Some(def("key", name, line));
    }
    // nginx/apache style `word value`: only unindented lines, never a lone brace.
    if line.text.starts_with(char::is_whitespace) || trimmed == "{" || trimmed == "}" {
        return None;
    }
    let (word, _) = trimmed.split_once(char::is_whitespace)?;
    if !plausible_key(word) {
        return None;
    }
    Some(def("key", word, line))
}

/// A key name is at most 64 characters of letters, digits, spaces and `_ - . / $`; anything else is a value or noise.
fn plausible_key(name: &str) -> bool {
    name.chars().count() <= 64
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " _-./$".contains(c))
}

#[cfg(test)]
mod tests {
    use super::{scan, scan_quotes};

    #[test]
    fn ini_sections_and_keys_report_kind_name_and_line() {
        let source = "[core]\nname = tldr\n\n; note\n[paths]\nroot: /tmp\n";
        let defs = scan("tool.ini", source);
        let got: Vec<(&str, &str, u32)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.line_start))
            .collect();
        let expected: [(&str, &str, u32); 4] = [
            ("section", "core", 1),
            ("key", "name", 2),
            ("section", "paths", 5),
            ("key", "root", 6),
        ];
        assert_eq!(got, expected);
    }

    #[test]
    fn comments_blank_lines_and_non_ascii_yield_no_stray_entries() {
        let source = "# comment\n; semicolon\n! bang\n\n   \nnombre = café\nßtraße 10\n{\n}\n= empty\n  orphan\nbare\n";
        let defs = scan("odd.conf", source);
        let got: Vec<(&str, &str, u32)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.line_start))
            .collect();
        let expected: [(&str, &str, u32); 2] = [("key", "nombre", 6), ("key", "ßtraße", 7)];
        assert_eq!(got, expected);
    }

    #[test]
    fn values_never_reach_names_or_signatures_in_conf() {
        let src = "password hunter-fake:x\ntoken = fake-value\ntoken: fake-value==\nproxy_set_header Authorization \"Basic fake=\"\ncmd = fake-run \\\nfake-tail=fake-value\nnext = 1\n"; // ubs:ignore - fake fixture text, no comparison of a secret
        let defs = scan("service.conf", src);
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.name.as_str(), d.signature.as_str()))
            .collect();
        let names: Vec<&str> = got.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "password",
                "token",
                "token",
                "proxy_set_header",
                "cmd",
                "next"
            ]
        );
        for (name, signature) in &got {
            assert!(
                !name.contains("fake") && !signature.contains("fake"),
                "{name} {signature}"
            );
        }
    }

    #[test]
    fn ini_sections_redact_url_credentials_and_keep_indented_keys() {
        let src = "password hunter-fake:x\ntoken = fake-value\n[url \"https://user:fake-value@host/\"]\n[remote \"https://fake-token@host/\"]\n[user]\n\tname = example\n";
        let defs = scan("tool.ini", src);
        let got: Vec<(&str, &str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.signature.as_str()))
            .collect();
        let expected: [(&str, &str, &str); 6] = [
            ("key", "password", "password"),
            ("key", "token", "token"),
            ("section", "url \"https://host/\"", "url \"https://host/\""),
            (
                "section",
                "remote \"https://host/\"",
                "remote \"https://host/\"",
            ),
            ("section", "user", "user"),
            ("key", "name", "name"),
        ];
        assert_eq!(got, expected);
    }

    #[test]
    fn setup_cfg_wrapped_value_names_nothing() {
        let defs = scan(
            "setup.cfg",
            "[metadata]\nlong = fake-a\n    ZmFrZQ==\nname = tool\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [("section", "metadata"), ("key", "long"), ("key", "name")]
        );
    }

    #[test]
    fn windows_paths_and_comments_do_not_swallow_the_next_line() {
        let src = "dir = C:\\tools\\\n[section]\n# see C:\\\nnext = 1\n";
        let defs = scan("tool.ini", src);
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [("key", "dir"), ("section", "section"), ("key", "next")]
        );
    }

    #[test]
    fn properties_backslash_joins_without_a_space() {
        let defs = scan("app.properties", "secret=fake\\\nfake-tail==\nnext=1\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "secret"), ("key", "next")]);
    }

    #[test]
    fn gitconfig_backslash_joins_without_a_space() {
        let defs = scan("config.gitconfig", "token = fake\\\nfake-tail==\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "token")]);
    }

    #[test]
    fn reg_hex_continuation_names_nothing() {
        let defs = scan("settings.reg", "\"Data\"=hex:01,\\\n  fake-tail==\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn conf_backslash_joins_the_next_line_without_a_space() {
        let defs = scan("service.conf", "password=fake\\\nfake-tail==\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "password")]);
    }

    #[test]
    fn joined_value_never_turns_a_bracket_line_into_a_section() {
        let defs = scan("app.properties", "password=fake\\\n[fake-tail]\nnext=1\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "password"), ("key", "next")]);
    }

    #[test]
    fn quoted_multi_line_value_holds_no_keys() {
        let defs = scan(
            "service.conf",
            "key = \"-----BEGIN\nfakevalue=\nfake-value tail\n-----END\"\nnext = 1\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "key")]);
    }

    #[test]
    fn key_names_outside_the_plain_charset_are_not_emitted() {
        let defs = scan("service.conf", "fake-value(x) = 1\nok_key = 2\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "ok_key")]);
    }

    #[test]
    fn single_quoted_multi_line_value_holds_no_keys() {
        let defs = scan(
            "service.conf",
            "key = \x27fake-a\nfakevalue=\n\x27\nnext = 1\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "key")]);
    }

    #[test]
    fn quote_opened_on_a_continued_line_is_tracked() {
        let defs = scan(
            "service.conf",
            "key = \\\n\"fake-a\nfakevalue=\nfake-end\"\nnext = 1\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "key")]);
    }

    #[test]
    fn triple_quoted_value_holds_no_keys() {
        let defs = scan(
            "service.conf",
            "secret = \x27\x27\x27\nfakevalue=\n\x27\x27\x27\nnext = 1\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "secret")]);
    }

    #[test]
    fn two_single_quotes_then_open_value_holds_no_keys() {
        let defs = scan(
            "service.conf",
            "a = \x27x\x27 \x27fake-a\nfakevalue=\n\x27\nnext = 1\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "a")]);
    }

    #[test]
    fn escaped_single_quote_stays_open() {
        let defs = scan(
            "service.conf",
            "key = \x27fake \\\x27\nfakevalue=\n\x27\nnext = 1\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "key")]);
    }

    #[test]
    fn space_started_single_quote_holds_no_keys() {
        let defs = scan(
            "service.conf",
            "password \x27fake-a\nfakevalue=\n\x27\nnext = 1\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "password")]);
    }

    #[test]
    fn double_equals_line_is_not_a_key() {
        let defs = scan("service.conf", "key = a\nfake-value==\nnext = 1\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "key"), ("key", "next")]);
    }

    #[test]
    fn quote_after_bracket_or_string_prefix_holds_no_keys() {
        let cases = [
            ("[\x27\x27\x27", "\x27\x27\x27"),
            ("(\x27\x27\x27", "\x27\x27\x27"),
            ("[1,\x27\x27\x27", "\x27\x27\x27"),
            ("{\x27\x27\x27", "\x27\x27\x27"),
            ("r\x27\x27\x27", "\x27\x27\x27"),
            ("[\x27", "\x27"),
            ("{\x27", "\x27"),
            ("r\x27", "\x27"),
        ];
        for (opener, closer) in cases {
            let source = format!("k = {opener}\nfakevalue = x\n{closer}\nnext = 1\n");
            let defs = scan("service.conf", &source);
            let got: Vec<(&str, &str)> = defs
                .iter()
                .map(|d| (d.kind.as_str(), d.name.as_str()))
                .collect();
            assert_eq!(got, [("key", "k")], "opener {opener:?}");
        }
    }

    #[test]
    fn trailing_comment_quote_does_not_hide_later_keys() {
        let defs = scan(
            "service.conf",
            "port = 80 # the \x27main port\nfakevalue = x\nnext = 1\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [("key", "port"), ("key", "fakevalue"), ("key", "next")]
        );
    }

    #[test]
    fn unclosed_quote_stops_the_key_list() {
        let defs = scan(
            "service.conf",
            "size = 5\"\nsecret = \"\nfakevalue = x\n\"\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "size")]);
    }

    #[test]
    fn apostrophe_inside_a_word_opens_no_quote() {
        let defs = scan("service.conf", "k = don\x27t\nnext = 1\n");
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(got, [("key", "k"), ("key", "next")]);
    }

    #[test]
    fn scan_quotes_reports_the_quote_left_open() {
        let dq = Some("\"");
        let triple = Some("\"\"\"");
        // an escaped quote does not close
        assert_eq!(scan_quotes("a = \"x \\\""), dq);
        // an escaped quote does not open
        assert_eq!(scan_quotes("a = \\\""), None);
        // an apostrophe inside a triple-quoted value neither opens nor closes
        assert_eq!(scan_quotes("a = \"\"\"it\x27s"), triple);
        assert_eq!(scan_quotes("a = \"\"\"it\x27s\"\"\""), None);
        // inside a quote, a comment-shaped tail is text, so the quote stays open
        assert_eq!(scan_quotes("a = \"\"\"x # y"), triple);
        assert_eq!(scan_quotes("a = \"x ; y"), dq);
        // outside a quote, the comment ends the scan
        assert_eq!(scan_quotes("a = 1 # \""), None);
    }
}
