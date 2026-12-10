use crate::types::DefinitionInfo;

use super::{def, lines};

pub(super) fn scan(file_name: &str, source: &str) -> Vec<DefinitionInfo> {
    if file_name.ends_with(".cmake") || file_name == "cmakelists.txt" {
        cmake(source)
    } else if file_name == "dockerfile"
        || file_name == "containerfile"
        || file_name.ends_with(".dockerfile")
    {
        dockerfile(source)
    } else {
        makefile(source)
    }
}

fn dockerfile(source: &str) -> Vec<DefinitionInfo> {
    let mut out = Vec::new();
    let mut continued = false;
    // an ARG or ENV line with no key of its own: the key is on the next continuation line
    let mut key_on_next_line = false;
    for line in lines(source) {
        let text = line.text.trim();
        if text.is_empty() || text.starts_with("#") {
            continue;
        }
        // a line after a trailing backslash continues the previous instruction
        if std::mem::replace(&mut continued, text.ends_with("\\")) {
            let word = text.split_whitespace().next().unwrap_or("");
            if key_on_next_line && word != "\\" {
                key_on_next_line = false;
                let key = word.split_once("=").map_or(word, |(k, _)| k);
                if !key.is_empty() {
                    out.push(def("variable", key, &line));
                }
            }
            continue;
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        let Some((&keyword, args)) = words.split_first() else {
            continue;
        };
        if keyword.eq_ignore_ascii_case("FROM") {
            // flags such as --platform=... sit before the image name
            let args: Vec<&str> = args
                .iter()
                .copied()
                .filter(|w| !w.starts_with("--"))
                .collect();
            let Some(&image) = args.first() else {
                continue;
            };
            let name = match (args.get(1), args.get(2)) {
                (Some(kw), Some(&alias)) if kw.eq_ignore_ascii_case("AS") => alias,
                _ => image,
            };
            out.push(def("stage", name, &line));
        } else if keyword.eq_ignore_ascii_case("ARG") || keyword.eq_ignore_ascii_case("ENV") {
            // only the first key of the instruction: the spec reads one key per ARG or ENV
            match args.iter().copied().find(|w| *w != "\\") {
                Some(first) => {
                    let key = first.split_once("=").map_or(first, |(k, _)| k);
                    if !key.is_empty() {
                        out.push(def("variable", key, &line));
                    }
                }
                None => key_on_next_line = continued,
            }
        }
    }
    out
}

fn cmake(source: &str) -> Vec<DefinitionInfo> {
    let mut out = Vec::new();
    for line in lines(source) {
        let text = line.text.trim();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let Some((command, name)) = call(text) else {
            continue;
        };
        let kind = match command.to_ascii_lowercase().as_str() {
            "function" | "macro" => "function",
            "add_executable" | "add_library" | "add_custom_target" => "target",
            "set" => "variable",
            "project" => "project",
            _ => continue,
        };
        out.push(def(kind, name, &line));
    }
    out
}

/// `NAME ( arg` -> (`NAME`, `arg`); the argument ends at whitespace or `)`.
fn call(text: &str) -> Option<(&str, &str)> {
    let cut = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
    let command = text.get(..cut)?;
    let rest = text
        .get(cut..)?
        .trim_start()
        .strip_prefix('(')?
        .trim_start();
    let name = rest.split(|c: char| c.is_whitespace() || c == ')').next()?;
    (!command.is_empty() && !name.is_empty()).then_some((command, name))
}

fn makefile(source: &str) -> Vec<DefinitionInfo> {
    const DIRECTIVES: [&str; 12] = [
        "ifeq", "ifneq", "ifdef", "ifndef", "else", "endif", "include", "-include", "sinclude",
        "unexport", "undefine", "vpath",
    ];
    let mut out = Vec::new();
    let mut in_define = false;
    let mut continued = false;
    for line in lines(source) {
        let text = line.text;
        // a define body is opaque text until its endef, which may carry a trailing comment
        if in_define {
            in_define = text.split_whitespace().next() != Some("endef");
            continue;
        }
        // a line after one ending in a backslash continues the previous line, in make too
        if std::mem::replace(&mut continued, text.trim_end().ends_with("\\")) {
            continue;
        }
        if text.trim().is_empty() || text.starts_with(|c: char| "\t #".contains(c)) {
            continue;
        }
        let body = strip_modifiers(text);
        let first = body.split_whitespace().next().unwrap_or("");
        // make function calls and conditionals/directives are not definitions
        if body.starts_with("$(") || DIRECTIVES.contains(&first) {
            continue;
        }
        if let Some(name) = define_name(body) {
            out.push(def("function", name, &line));
            in_define = true;
        } else if let Some(name) = assigned_name(body) {
            out.push(def("variable", name, &line));
        } else if let Some(name) = target_name(body) {
            out.push(def("target", name, &line));
        }
    }
    out
}

/// Drops every export and override modifier in front of an assignment or define, in any order.
fn strip_modifiers(text: &str) -> &str {
    let mut body = text;
    loop {
        let rest = match body
            .strip_prefix("export")
            .or(body.strip_prefix("override"))
        {
            Some(rest) if rest.starts_with(char::is_whitespace) => rest,
            _ => return body,
        };
        body = rest.trim_start();
    }
}

/// `define NAME [=]` -> NAME; `define = x` is an assignment to a variable named `define`.
fn define_name(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("define")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let word = rest.split_whitespace().next()?;
    let name = word.split(|c: char| "=:?+".contains(c)).next()?;
    (!name.is_empty()).then_some(name)
}

/// `NAME =`, `NAME :=`, `NAME ?=`, `NAME +=` (also `!=`, `::=`): the name before the operator.
fn assigned_name(text: &str) -> Option<&str> {
    let (lhs, _) = text.split_once('=')?;
    let name =
        lhs.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '?' | '+' | '!'));
    (!name.is_empty() && !name.contains(|c: char| c.is_whitespace() || c == ':')).then_some(name)
}

/// `name: deps` (not `name := value`); names starting with `.` are special targets and skipped.
fn target_name(text: &str) -> Option<&str> {
    let (head, after) = text.split_once(':')?;
    if after.starts_with('=') {
        return None;
    }
    let name = head.split_whitespace().next()?;
    (!name.starts_with('.')).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::scan;

    #[test]
    fn dockerfile_stages_args_and_envs() {
        let src = "# base café\nFROM --platform=$BUILDPLATFORM golang:1.22 AS builder\n\nfrom alpine:3.19\nARG VERSION=1.0\nenv PATH=/usr/bin\nENV NOM=élan\nARG_NOT\nENVIRONMENT=x\nRUN apt-get install \\\n env SKIPPED=1 cmd\n";
        let defs = scan("dockerfile", src);
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("stage", "builder"),
                ("stage", "alpine:3.19"),
                ("variable", "VERSION"),
                ("variable", "PATH"),
                ("variable", "NOM"),
            ]
        );
    }

    #[test]
    fn cmake_functions_targets_variables_projects() {
        let src = "cmake_minimum_required(VERSION 3.20)\n# set(IGNORED 1)\nPROJECT(demo LANGUAGES C)\nfunction(Build_All arg)\nMACRO (helper)\nadd_executable(app main.c)\nAdd_Library(core STATIC core.c)\nadd_custom_target(docs ALL)\nset(CACHE_DIR ${CMAKE_BINARY_DIR})\nset(ÜBER 1)\nif(WIN32)\n";
        let defs = scan("cmakelists.txt", src);
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("project", "demo"),
                ("function", "Build_All"),
                ("function", "helper"),
                ("target", "app"),
                ("target", "core"),
                ("target", "docs"),
                ("variable", "CACHE_DIR"),
                ("variable", "ÜBER"),
            ]
        );
    }

    #[test]
    fn makefile_variables_defines_targets() {
        let src = "# build café\nCC ?= gcc\nCFLAGS := -O2 -Wall\nLDFLAGS += -lm\nVERSION = 1.0\nÉTAT := ok\ndefine RECIPE\necho hi\nINNER = 1\necho a: b\nendef\nifeq ($(CC),gcc:x)\n$(info a: b)\nendif\nall: app\n\t$(CC) -o app main.c\n.PHONY: clean\nclean:\napp: main.o\n\t$(CC) -o $@ $^\nx:=1\n";
        let defs = scan("makefile", src);
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("variable", "CC"),
                ("variable", "CFLAGS"),
                ("variable", "LDFLAGS"),
                ("variable", "VERSION"),
                ("variable", "ÉTAT"),
                ("function", "RECIPE"),
                ("target", "all"),
                ("target", "clean"),
                ("target", "app"),
                ("variable", "x"),
            ]
        );
    }

    #[test]
    fn dockerfile_env_key_on_the_line_after_a_bare_backslash() {
        let src = "ENV \\\n  TOKEN=fake-value\nARG \\\n  VERSION=1\nRUN apt-get install \\\n  env SKIPPED=1\n";
        let defs = scan("dockerfile", src);
        let got: Vec<(&str, &str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.signature.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("variable", "TOKEN", "TOKEN"),
                ("variable", "VERSION", "VERSION")
            ]
        );
    }

    #[test]
    fn makefile_export_override_and_define_blocks() {
        let src = "export X = y\noverride Y := z\nexport define N\necho a: b\nendef\noverride define M\nx := 1\nendef # note\nafter := 2\nexport\n";
        let defs = scan("makefile", src);
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("variable", "X"),
                ("variable", "Y"),
                ("function", "N"),
                ("function", "M"),
                ("variable", "after")
            ]
        );
    }

    #[test]
    fn secret_values_never_reach_dockerfile_or_makefile_names() {
        let docker = scan("dockerfile", "ENV TOKEN=fake-value\n");
        let make = scan("makefile", "TOKEN = fake-value\n");
        for d in docker.iter().chain(make.iter()) {
            assert!(
                d.name == "TOKEN" && d.signature == "TOKEN", // ubs:ignore - test assertion on a key name, not a secret
                "{} {}",
                d.name,
                d.signature
            );
        }
        assert_eq!(docker.len() + make.len(), 2);
    }

    #[test]
    fn makefile_target_lines_never_carry_values() {
        let src = "deploy: TOKEN := fake-value\ndeploy2:TOKEN=fake-value\ndeploy3: ; curl -H \"X-Token: fake-value\" host\n";
        let defs = scan("makefile", src);
        let got: Vec<(&str, &str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str(), d.signature.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("target", "deploy", "deploy"),
                ("target", "deploy2", "deploy2"),
                ("target", "deploy3", "deploy3")
            ]
        );
    }

    #[test]
    fn makefile_continuation_lines_name_nothing() {
        let src = "TOKEN = a \\\nfake-value=ZmFrZQ==\nnext := 1\n";
        let defs = scan("makefile", src);
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.name.as_str(), d.signature.as_str()))
            .collect();
        assert_eq!(got, [("TOKEN", "TOKEN"), ("next", "next")]);
    }

    #[test]
    fn dockerfile_from_name_drops_url_credentials() {
        let defs = scan(
            "dockerfile",
            "FROM https://user:fake=value@host/img\nFROM https://user:fake-value@host/img\n",
        );
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [("stage", "https://host/img"), ("stage", "https://host/img")]
        );
    }

    #[test]
    fn variable_names_keep_their_dollar_braces() {
        let cmake = scan("cmakelists.txt", "add_executable(${PROJECT_NAME} main.c)\n");
        let docker = scan("dockerfile", "FROM ${BASE_IMAGE}\n");
        let got: Vec<(&str, &str)> = cmake
            .iter()
            .chain(docker.iter())
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [("target", "${PROJECT_NAME}"), ("stage", "${BASE_IMAGE}")]
        );
    }

    #[test]
    fn makefile_stacked_export_and_override_modifiers() {
        let src = "override export X = y\noverride export define N\necho a: b\nendef\nafter := 2\n";
        let defs = scan("makefile", src);
        let got: Vec<(&str, &str)> = defs
            .iter()
            .map(|d| (d.kind.as_str(), d.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [("variable", "X"), ("function", "N"), ("variable", "after")]
        );
    }
}
