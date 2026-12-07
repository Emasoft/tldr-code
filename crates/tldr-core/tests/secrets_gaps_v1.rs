//! TRDD-24VWBPHO: the gaps left in the secrets scan after the unquoted-password fix.
//!
//! 1. `.pypirc` and `.aws/credentials` hold literal passwords: a value made only of
//!    `$` words there is a password, not a variable (an `.ini` file still computes it).
//! 2. `DB_PASS` and `PASSPHRASE` style names are credentials, in native files and in
//!    quoted source, and their value is not shown in the line of another finding;
//!    `BYPASS` and `COMPASS` are not.
//! 3. A real password after a placeholder of the same kind on one line is reported.
//!
//! Every secret-shaped string is built at run time and carries no placeholder word.

use std::path::Path;

use tempfile::TempDir;
use tldr_core::security::secrets::{scan_secrets, SecretsReport};

/// One fixture line: its text, and the (pattern, secret value) it must report
/// (`None` = the scan must stay quiet on it).
type Row = (String, Option<(&'static str, String)>);

fn quiet(line: &str) -> Row {
    (line.to_string(), None)
}

fn hit(line: String, pattern: &'static str, value: &str) -> Row {
    (line, Some((pattern, value.to_string())))
}

/// A secret-looking value with no placeholder word, filler run or template marker.
fn val(tag: &str) -> String {
    ["Zq7mK", tag, "vL9xBn4"].concat()
}

/// A value made only of `$` words.
fn dollars() -> String {
    ["$fake", "$words1"].concat()
}

fn scan_one(rel: &str, body: &str) -> (TempDir, SecretsReport) {
    let tmp = TempDir::new().expect("tempdir");
    let file = tmp.path().join(rel);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).expect("mkdir");
    }
    std::fs::write(file, body).expect("write fixture");
    let report = scan_secrets(tmp.path(), 4.5, false, None).expect("scan");
    (tmp, report)
}

fn lines_of(report: &SecretsReport, dir: &Path, rel: &str) -> Vec<(u32, String)> {
    let mut got: Vec<(u32, String)> = report
        .findings
        .iter()
        .filter(|f| f.file.strip_prefix(dir).ok() == Some(Path::new(rel)))
        .map(|f| (f.line, f.pattern.clone()))
        .collect();
    got.sort();
    got
}

/// No secret value may appear anywhere in the serialized report.
fn assert_no_leak(report: &SecretsReport, values: &[&str]) {
    let text = serde_json::to_string(report).expect("serializes");
    for v in values {
        assert!(!text.contains(v), "secret {v:?} leaked into: {text}");
    }
}

/// Write `rows` as `rel`, scan the folder, and require exactly the findings the
/// rows declare, no leak, and the file opened.
fn check(rel: &str, rows: &[Row]) {
    let body = rows
        .iter()
        .map(|r| r.0.as_str())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let (tmp, report) = scan_one(rel, &body);
    let want: Vec<(u32, String)> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            r.1.as_ref()
                .map(|(pattern, _)| ((i + 1) as u32, (*pattern).to_string()))
        })
        .collect();
    assert_eq!(report.files_scanned, 1, "{rel} must be opened");
    assert_eq!(
        lines_of(&report, tmp.path(), rel),
        want,
        "{rel}: findings as (line, pattern)"
    );
    let secrets: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.1.as_ref().map(|(_, v)| v.as_str()))
        .collect();
    assert_no_leak(&report, &secrets);
}

// ---- box 2: `$` words where nothing expands them ----

#[test]
fn a_dollar_value_is_a_password_in_pypirc() {
    let v = dollars();
    check(
        ".pypirc",
        &[
            quiet("[pypi]"),
            hit(format!("password = {v}"), "Password", &v),
            hit(
                "password = $fakeword1".to_string(),
                "Password",
                "$fakeword1",
            ),
            quiet("password = ${PYPI_TOKEN}"),
        ],
    );
}

#[test]
fn a_dollar_value_is_a_secret_in_aws_credentials() {
    let v = dollars();
    check(
        ".aws/credentials",
        &[
            quiet("[default]"),
            hit(format!("aws_secret_access_key = {v}"), "AWS Secret Key", &v),
            quiet("aws_secret_access_key = ${AWS_SECRET}"),
        ],
    );
}

/// The same text in an ini file that does expand variables stays quiet.
#[test]
fn a_dollar_value_stays_quiet_in_an_ini_file_that_expands_it() {
    for rel in ["app.ini", "app.conf", "app.cfg", "app.properties"] {
        check(rel, &[quiet(&format!("password = {}", dollars()))]);
    }
}

// ---- box 3: `pass` and `passphrase` names ----

#[test]
fn pass_and_passphrase_names_are_passwords_in_a_dotenv_file() {
    let (a, b, c, d, e) = (val("a"), val("b"), val("c"), val("d"), val("e"));
    check(
        ".env",
        &[
            hit(format!("DB_PASS={a}"), "Password", &a),
            hit(format!("PASS={b}"), "Password", &b),
            hit(format!("PASSPHRASE={c}"), "Password", &c),
            hit(format!("export SSH_KEY_PASSPHRASE={d}"), "Password", &d),
            hit(format!("db-pass={e}"), "Password", &e),
            quiet(&format!("BYPASS={a}")),
            quiet(&format!("COMPASS={a}")),
            quiet(&format!("PASS_THROUGH={a}")),
        ],
    );
}

/// In quoted source `pass` counts only after a separator, as camel case (`dbPass`) or
/// as the PHP variable `$pass`: a bare `pass: 'Pass'` is a test verdict, not a password
/// (it was the false positive on real trees); `bypass` and `compass` are words.
#[test]
fn pass_and_passphrase_names_are_passwords_in_quoted_source() {
    let (a, b, c, d, e, f) = (val("a"), val("b"), val("c"), val("d"), val("e"), val("f"));
    let (g, h) = (val("g"), val("h"));
    let (i, j, k, l) = (val("i"), val("j"), val("k"), val("l"));
    check(
        "settings.py",
        &[
            hit(format!("DB_PASS = \"{a}\""), "Password", &a),
            hit(format!("default_pass: \"{b}\""), "Password", &b),
            hit(format!("key_passphrase = \"{c}\""), "Password", &c),
            hit(format!("$pass = \"{d}\""), "Password", &d),
            hit(format!("dbPass = \"{e}\""), "Password", &e),
            hit(format!("dbPass: '{f}'"), "Password", &f),
            hit(format!("db2Pass = \"{g}\""), "Password", &g),
            // `onPass` cannot be told from `dbPass` by syntax: reported by design.
            hit(format!("onPass: '{h}'"), "Password", &h),
            quiet("want = { pass: 'Pass', fail: 'Fail' }"),
            quiet(&format!("$passed = \"{i}\"")),
            quiet(&format!("$passenger = \"{j}\"")),
            quiet(&format!("isPassing: '{k}'")),
            quiet(&format!("myPassage = \"{l}\"")),
            quiet("pass: 'Pass'"),
            quiet(&format!("pass = \"{a}\"")),
            quiet(&format!("bypass = \"{a}\"")),
            quiet(&format!("bypass: '{a}'")),
            quiet(&format!("compass = \"{a}\"")),
        ],
    );
}

/// KNOWN FALSE ALARM, pinned on purpose: a camel-case key with a verdict value is
/// reported, because `Pass` is not a placeholder word and the key `testPass` cannot be
/// told from `dbPass` by syntax. The value is a bare word, so no leak check applies.
#[test]
fn a_camel_case_key_with_a_verdict_value_is_a_known_false_alarm() {
    let (tmp, report) = scan_one("settings.py", "testPass: 'Pass'\n");
    assert_eq!(
        lines_of(&report, tmp.path(), "settings.py"),
        vec![(1, "Password".to_string())]
    );
}

/// The value of a `DB_PASS` must not show in the line of another finding.
#[test]
fn a_pass_value_is_not_shown_in_the_line_of_another_finding() {
    let (a, b) = (val("a"), val("b"));
    let (_t, report) = scan_one("Dockerfile", &format!("ENV A_TOKEN={a} DB_PASS={b}\n"));
    assert_eq!(report.findings.len(), 2, "{:?}", report.findings);
    assert_no_leak(&report, &[&a, &b]);

    let api = "Qm9z".repeat(5);
    let (_t, report) = scan_one(
        "settings.py",
        &format!("DB_PASS = \"{b}\"; api_key = \"{api}\"\n"),
    );
    assert_eq!(report.findings.len(), 2, "{:?}", report.findings);
    assert_no_leak(&report, &[&b, &api]);
}

// ---- box 4: a real password after a placeholder of the same kind ----

#[test]
fn a_real_password_after_a_placeholder_is_reported() {
    let v = val("r");
    check(
        "settings.py",
        &[
            hit(
                format!("connect(password='changeme', admin_password='{v}')"),
                "Password",
                &v,
            ),
            hit(
                format!("token='YOUR_TOKEN_HERE'; refresh_token='{v}'"),
                "Secret",
                &v,
            ),
            // Two placeholders: still quiet.
            quiet("connect(password='changeme', admin_password='replace-me-please')"),
        ],
    );
}

/// One finding per pattern per line: two real values give one finding, and the
/// second value is masked too.
#[test]
fn two_real_passwords_on_a_line_are_one_finding() {
    let (a, b) = (val("a"), val("b"));
    check(
        "settings.py",
        &[hit(
            format!("connect(password='{a}', admin_password='{b}')"),
            "Password",
            &a,
        )],
    );
    let (_t, report) = scan_one(
        "settings.py",
        &format!("connect(password='changeme', admin_password='{b}')\n"),
    );
    assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
    assert_no_leak(&report, &[&b]);
}

/// The placeholder check reads the match's own value, not the first assignment of
/// the line: a placeholder password after an unrelated assignment is quiet.
#[test]
fn a_placeholder_after_another_assignment_is_quiet() {
    check(
        "settings.py",
        &[quiet("url = \"https://h/\"; password = 'changeme'")],
    );
}
