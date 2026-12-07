//! TRDD-ZDHRK919: unquoted credentials in the files that hold them natively.
//!
//! The Password, Secret, API Key and AWS Secret Key patterns need a quoted
//! value, so `DB_PASSWORD=value` in a `.env`, `//host/:_authToken=value` in an
//! `.npmrc`, `password value` in a `.netrc` and the other native forms were
//! opened by a folder scan and still gave nothing. Each native form is now a
//! finding, but only in the file kinds that use it: source code keeps needing a
//! quoted value, so `password = get_password()` stays quiet.
//!
//! Each test writes ONE fixture whose rows are either a finding (with the
//! pattern it must carry) or quiet, and compares the exact set of
//! (line, pattern) the scan reports, so a quiet row cannot pass by the file
//! never being opened. Every secret-shaped string is built at run time. The
//! second half covers TRDD-ZDHRK919's masking duty: `line_content` shows the
//! source line with the secret masked.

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

/// A secret-looking value that carries no placeholder word, filler run or
/// template marker; `tag` keeps the values of one fixture distinct.
fn val(tag: &str) -> String {
    ["Zq7mK", tag, "vL9xBn4"].concat()
}

/// 40 characters in the AWS secret-key alphabet.
fn aws_secret() -> String {
    "Qm9z".repeat(10)
}

fn write(dir: &Path, rel: &str, body: &[u8]) {
    let file = dir.join(rel);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).expect("mkdir");
    }
    std::fs::write(file, body).expect("write fixture");
}

fn scan_one(rel: &str, body: &str) -> (TempDir, SecretsReport) {
    let tmp = TempDir::new().expect("tempdir");
    write(tmp.path(), rel, body.as_bytes());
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

#[test]
fn dotenv_names_with_a_secret_word_at_the_end() {
    let (a, b, c, d, e, f) = (val("a"), val("b"), val("c"), val("d"), val("e"), val("f"));
    check(
        ".env",
        &[
            quiet("# DB_PASSWORD=commented-out-line"),
            hit(format!("DB_PASSWORD={a}"), "Password", &a),
            hit(format!("API_KEY={b}"), "API Key", &b),
            hit(format!("SECRET_KEY={c}"), "Secret", &c),
            hit(format!("GITHUB_TOKEN={d}"), "Secret", &d),
            hit(format!("export STRIPE_SECRET={e}"), "Secret", &e),
            hit(
                format!("AWS_SECRET_ACCESS_KEY={}", aws_secret()),
                "AWS Secret Key",
                &aws_secret(),
            ),
            hit(format!("DB_PASSWORD='{f}'"), "Password", &f),
            hit(format!("APP_PASSWORD={a} # note"), "Password", &a),
        ],
    );
}

#[test]
fn dotenv_values_that_are_not_secrets_stay_quiet() {
    let real = val("r");
    check(
        ".env",
        &[
            quiet("DB_PASSWORD="),
            quiet("A_PASSWORD=${DB_PW}"),
            quiet("B_PASSWORD=$DB_PW"),
            quiet("C_PASSWORD=%DB_PW%"),
            quiet("D_TOKEN={{ token }}"),
            quiet("E_TOKEN=<your-token>"),
            quiet("F_PASSWORD=changeme"),
            quiet("G_API_KEY=example"),
            quiet("H_SECRET=placeholder"),
            quiet("I_TOKEN=xxxx"),
            quiet("J_PASSWORD=true"),
            quiet("K_PASSWORD=false"),
            quiet("L_PASSWORD=null"),
            quiet("M_PASSWORD=none"),
            quiet("N_TOKEN=12345"),
            quiet("O_SECRET=3600"),
            quiet("SECRET_FILE=/run/secrets/x"),
            quiet("P_PASSWORD=/run/secrets/db_password"),
            quiet("Q_PASSWORD=./secrets/db"),
            quiet("TOKEN_TTL=3600"),
            quiet("PASSWORD_MIN_LENGTH=8"),
            quiet("TOKEN_URL=https://auth.example.com/token"),
            quiet("API_KEY_HEADER=X-Api-Key"),
            quiet("DEBUG=1"),
            hit(format!("R_TOKEN={real}"), "Secret", &real),
        ],
    );
}

/// A number is no secret for a token, but is for a password.
#[test]
fn a_plain_number_is_a_password_but_not_a_token() {
    check(
        ".env",
        &[
            quiet("PIN_TOKEN=12345678"),
            hit("PIN_PASSWORD=12345678".to_string(), "Password", "12345678"),
        ],
    );
}

#[test]
fn dotenv_variants_are_opened_and_placeholders_in_examples_stay_quiet() {
    let v = val("v");
    for name in [".env.local", ".env.production", "prod.env", ".envrc"] {
        check(
            name,
            &[hit(format!("export DB_PASSWORD={v}"), "Password", &v)],
        );
    }
    for name in [".env.example", ".env.sample"] {
        check(
            name,
            &[
                quiet("DB_PASSWORD=changeme"),
                quiet("API_KEY=<your-api-key>"),
                quiet("SECRET_KEY="),
                quiet("GITHUB_TOKEN=${GITHUB_TOKEN}"),
                quiet("STRIPE_SECRET=xxxxxxxx"),
            ],
        );
    }
}

/// A quoted value the old patterns already find is one finding, not two.
#[test]
fn a_quoted_value_is_reported_once() {
    let v = val("q");
    check(
        ".env",
        &[hit(format!("DB_PASSWORD=\"{v}\""), "Password", &v)],
    );
}

#[test]
fn shell_scripts_only_export_lines() {
    let v = val("s");
    check(
        "deploy.sh",
        &[
            quiet("#!/bin/sh"),
            hit(format!("export DB_PASSWORD={v}"), "Password", &v),
            quiet("DB_PASSWORD=$(get_password)"),
            quiet("export API_KEY=$(cat /run/secrets/key)"),
            quiet("DB_PASSWORD=plainassignmentnotexported"),
            quiet("export PATH=/usr/bin"),
        ],
    );
}

/// Source code keeps needing a quoted value: nothing below is a secret.
#[test]
fn source_code_stays_quiet() {
    let tmp = TempDir::new().expect("tempdir");
    write(
        tmp.path(),
        "config.py",
        b"password = get_password()\ntoken = load_token_value\napi_key = os.environ[\"KEY\"]\n",
    );
    write(
        tmp.path(),
        "app.js",
        b"const password = readPassword();\nconst apiKey = process.env.KEY;\n",
    );
    write(
        tmp.path(),
        "lib.rs",
        b"let password = read_password();\nlet secret = vault.fetch();\n",
    );
    let report = scan_secrets(tmp.path(), 4.5, false, None).expect("scan");
    assert_eq!(report.files_scanned, 3);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
}

#[test]
fn npmrc_auth_token_and_auth() {
    let (a, b) = (val("a"), val("b"));
    check(
        ".npmrc",
        &[
            quiet("; a comment"),
            quiet("registry=https://registry.npmjs.org/"),
            hit(
                format!("//registry.npmjs.org/:_authToken={a}"),
                "Secret",
                &a,
            ),
            hit(format!("_auth={b}"), "Secret", &b),
            quiet("//registry.npmjs.org/:_authToken=${NPM_TOKEN}"),
            quiet("_auth=${NPM_AUTH}"),
        ],
    );
}

#[test]
fn netrc_password_keyword() {
    let (a, b) = (val("a"), val("b"));
    for name in [".netrc", "_netrc"] {
        check(
            name,
            &[
                hit(
                    format!("machine example.com login me password {a}"),
                    "Password",
                    &a,
                ),
                quiet("machine other.example.com"),
                quiet("  login me"),
                hit(format!("  password {b}"), "Password", &b),
                quiet("machine third.example.com login me password ${NETRC_PW}"),
            ],
        );
    }
}

#[test]
fn pypirc_password() {
    let v = val("p");
    check(
        ".pypirc",
        &[
            quiet("[pypi]"),
            quiet("username = __token__"),
            hit(format!("password = {v}"), "Password", &v),
        ],
    );
}

#[test]
fn pgpass_fifth_field() {
    let v = val("g");
    check(
        ".pgpass",
        &[
            quiet("# host:port:database:user:comment"),
            hit(format!("db.internal:5432:app:app_user:{v}"), "Password", &v),
            quiet("db.internal:5432:app:app_user:changeme"),
            quiet("db.internal:5432"),
            quiet("db.internal:5432:app:app_user:"),
        ],
    );
}

#[test]
fn git_credentials_url_password() {
    let v = val("u");
    // Built from parts: a URL with a password in it trips the commit hook.
    let url = |password: &str| ["https://me:", password, "@github.com"].concat();
    check(
        ".git-credentials",
        &[
            hit(url(&v), "Password", &v),
            quiet("https://me@github.com"),
            quiet(&url("${GIT_TOKEN}")),
        ],
    );
}

#[test]
fn aws_credentials_secret_access_key() {
    let secret = aws_secret();
    check(
        ".aws/credentials",
        &[
            quiet("[default]"),
            quiet("region = eu-west-1"),
            hit(
                format!("aws_secret_access_key = {secret}"),
                "AWS Secret Key",
                &secret,
            ),
            quiet("aws_secret_access_key = ${AWS_SECRET}"),
        ],
    );
}

#[test]
fn dockerfile_env_and_arg() {
    let (a, b, c) = (val("a"), val("b"), val("c"));
    check(
        "Dockerfile",
        &[
            quiet("FROM alpine"),
            hit(format!("ENV GITHUB_TOKEN {a}"), "Secret", &a),
            hit(format!("ENV API_KEY={b}"), "API Key", &b),
            hit(format!("ARG DB_PASSWORD={c}"), "Password", &c),
            quiet("ARG DB_PASSWORD"),
            quiet("ENV PATH=/usr/local/bin"),
            quiet("ENV APP_TOKEN=${TOKEN}"),
            quiet("ARG X_TOKEN=$TOKEN"),
            quiet("ENV TOKEN_TTL=3600"),
            hit(format!("env lower_secret {a}"), "Secret", &a),
        ],
    );
    check(
        "Dockerfile.prod",
        &[hit(format!("ENV A_PASSWORD={a} MODE=prod"), "Password", &a)],
    );
}

#[test]
fn ini_style_files() {
    let (a, b) = (val("a"), val("b"));
    for name in ["app.ini", "app.conf", "app.cfg", "app.properties"] {
        check(
            name,
            &[
                quiet("; a comment"),
                quiet("[database]"),
                hit(format!("password = {a}"), "Password", &a),
                hit(format!("db.password={b}"), "Password", &b),
                quiet("max_password_length = 8"),
                quiet("password = ${DB_PASSWORD}"),
                quiet("host = db.internal"),
            ],
        );
    }
}

#[test]
fn asc_files_are_opened_as_key_files() {
    let header = ["-----BEGIN PGP", " PRIVATE KEY", " BLOCK-----"].concat();
    let (tmp, report) = scan_one("key.asc", &format!("{header}\nlQcYBF\n-----END-----\n"));
    assert_eq!(report.files_scanned, 1);
    assert_eq!(
        lines_of(&report, tmp.path(), "key.asc"),
        vec![(1, "Private Key".to_string())]
    );

    let public = ["-----BEGIN PGP", " PUBLIC KEY", " BLOCK-----"].concat();
    let (tmp, report) = scan_one("pub.asc", &format!("{public}\nmQENBF\n-----END-----\n"));
    assert_eq!(report.files_scanned, 1, "a public key is opened");
    assert!(
        lines_of(&report, tmp.path(), "pub.asc").is_empty(),
        "a public key block is not a finding: {:?}",
        report.findings
    );
}

// ---- line_content: the source line with the secret masked ----

fn only_finding_line_content(report: &SecretsReport, pattern: &str) -> String {
    report
        .findings
        .iter()
        .find(|f| f.pattern == pattern)
        .and_then(|f| f.line_content.clone())
        .expect("a finding of that pattern with a line_content")
}

#[test]
fn line_content_masks_a_quoted_value() {
    let v = val("w");
    let (_t, report) = scan_one("settings.py", &format!("password = \"{v}\"\n"));
    let shown = only_finding_line_content(&report, "Password");
    assert!(shown.contains("password"), "key name stays: {shown}");
    assert!(!shown.contains(&v), "value leaked: {shown}");
    assert_no_leak(&report, &[&v]);
}

#[test]
fn line_content_masks_an_unquoted_value() {
    let v = val("x");
    let (_t, report) = scan_one(".env", &format!("DB_PASSWORD={v}\n"));
    let shown = only_finding_line_content(&report, "Password");
    assert!(shown.starts_with("DB_PASSWORD="), "key name stays: {shown}");
    assert!(!shown.contains(&v), "value leaked: {shown}");
}

#[test]
fn line_content_masks_an_entropy_finding() {
    let v = ["aB3$kL9@", "mN2#pQ7&", "rS5!tU8"].concat();
    let (_t, report) = scan_one("blob.py", &format!("token_blob = \"{v}\"\n"));
    let shown = only_finding_line_content(&report, "High Entropy");
    assert!(shown.contains("token_blob"), "key name stays: {shown}");
    assert!(!shown.contains(&v), "value leaked: {shown}");
    assert_no_leak(&report, &[&v]);
}

#[test]
fn line_content_masks_every_secret_on_the_line() {
    let (a, b) = (val("a"), val("b"));
    let (_t, report) = scan_one("Dockerfile", &format!("ENV A_TOKEN={a} B_PASSWORD={b}\n"));
    assert_eq!(report.findings.len(), 2, "{:?}", report.findings);
    for f in &report.findings {
        let shown = f.line_content.clone().unwrap_or_default();
        assert!(!shown.contains(&a) && !shown.contains(&b), "{shown}");
    }
    assert_no_leak(&report, &[&a, &b]);
}

#[test]
fn line_content_never_shows_the_start_of_a_value_cut_at_the_limit() {
    let v = ["Zq7mKvL9xBn4"; 12].concat();
    let (_t, report) = scan_one(".env", &format!("DB_PASSWORD={v}\n"));
    let shown = only_finding_line_content(&report, "Password");
    assert!(shown.len() <= 100, "{shown}");
    assert!(!shown.contains(&v[..12]), "value prefix leaked: {shown}");
}

#[test]
fn line_content_masks_a_token_with_a_known_format() {
    let key = format!("AKIA{}", "Q7".repeat(8));
    let (_t, report) = scan_one("keys.py", &format!("x = \"{key}\"\n"));
    let shown = only_finding_line_content(&report, "AWS Access Key");
    assert_eq!(shown, format!("x = \"{}\"", "*".repeat(key.len())));
}

/// A key body that follows the header on the same line is never shown. In a key
/// file the entropy rule is off, so the header stays readable and the body is
/// all stars; no 4-character piece of the body may appear.
#[test]
fn private_key_header_stays_readable_and_the_body_never_shows() {
    let header = ["-----BEGIN", " PRIVATE", " KEY-----"].concat();
    let body = "Wq5t".repeat(10);
    let (_t, report) = scan_one("one-line.key", &format!("{header}{body}\n"));
    let shown = only_finding_line_content(&report, "Private Key");
    assert_eq!(shown, format!("{header}{}", "*".repeat(body.len())));
    for piece in body.as_bytes().windows(4) {
        let piece = std::str::from_utf8(piece).expect("ascii");
        assert!(
            !shown.contains(piece),
            "key body piece {piece} leaked: {shown}"
        );
    }
}

/// The same key inside a JSON string, where the entropy rule finds it too:
/// everything after the header is stars.
#[test]
fn private_key_body_inside_a_json_string_never_shows() {
    let header = ["-----BEGIN", " PRIVATE", " KEY-----"].concat();
    let letters: Vec<u8> = (b'a'..=b'z')
        .chain(b'A'..=b'Z')
        .chain(b'0'..=b'9')
        .collect();
    let body: String = (0..48)
        .map(|i| letters[(i * 37 + 11) % letters.len()] as char)
        .collect();
    let start = "{\"k\": \"";
    let (_t, report) = scan_one("creds.json", &format!("{start}{header}\\n{body}\"}}\n"));
    let shown = only_finding_line_content(&report, "Private Key");
    let tail = &shown[start.len() + header.len()..];
    assert_eq!(tail, "*".repeat(2 + body.len() + 2), "{shown}");
    assert!(
        report.findings.iter().any(|f| f.pattern == "High Entropy"),
        "the entropy rule must take part: {:?}",
        report.findings
    );
}

/// A value with non-ASCII text must not panic the masking (byte slicing).
#[test]
fn non_ascii_values_are_masked_without_a_panic() {
    let v = "p\u{e4}ssw\u{f6}rd-\u{dc}n\u{ef}code1";
    let (_t, report) = scan_one(".env", &format!("DB_PASSWORD={v}\n"));
    let shown = only_finding_line_content(&report, "Password");
    assert!(!shown.contains(v), "{shown}");
    let (_t, report) = scan_one("n.py", "password = \"p\u{e4}ss\"\n");
    assert!(
        report.findings.iter().any(|f| f.pattern == "Password"),
        "{:?}",
        report.findings
    );
}

/// One pattern can match twice on a line; only the first match is a finding, but
/// the second value must be masked too.
#[test]
fn line_content_masks_a_second_match_of_the_same_pattern() {
    let (a, b) = (val("a"), val("b"));
    let (_t, report) = scan_one(
        "settings.py",
        &format!("connect(password='{a}', admin_password='{b}')\n"),
    );
    assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
    assert_no_leak(&report, &[&a, &b]);
    // The first value is a placeholder, so the line's only finding is the AWS key.
    let key = format!("AKIA{}", "Q7".repeat(8));
    let (_t, report) = scan_one(
        "settings.py",
        &format!("connect(password='changeme', admin_password='{b}', id='{key}')\n"),
    );
    assert!(!report.findings.is_empty());
    assert_no_leak(&report, &[&b, &key]);
}

/// Values a shell computes, switches and an empty value before a comment are no
/// secrets. The last rows keep the fixture honest: nothing is expanded inside
/// single quotes.
fn computed_rows(v: &str, dollar: &str) -> Vec<Row> {
    vec![
        quiet("export A_TOKEN=$1"),
        quiet("export B_TOKEN=\"$(cat \"$FILE\")\""),
        quiet("export C_TOKEN=$(echo $(id))"),
        quiet("export D_TOKEN=$USER:$PASS"),
        quiet("export E_PASSWORD= # set this before you start"),
        quiet("export ALLOW_EMPTY_PASSWORD=yes"),
        quiet("export MYSQL_RANDOM_ROOT_PASSWORD=1"),
        hit(format!("export F_TOKEN={v}"), "Secret", v),
        hit(format!("export G_PASSWORD='{dollar}'"), "Password", dollar),
        hit("export H_TOKEN='$aBcD'".to_string(), "Secret", "$aBcD"),
        hit(
            format!("export I_PASSWORD=\"{dollar}\""),
            "Password",
            dollar,
        ),
    ]
}

#[test]
fn computed_values_stay_quiet_in_a_dotenv_file() {
    check(
        ".env",
        &computed_rows(&val("k"), &["$ecret", "$mKvL9"].concat()),
    );
}

#[test]
fn computed_values_stay_quiet_in_a_shell_script() {
    check(
        "deploy.sh",
        &computed_rows(&val("k"), &["$ecret", "$mKvL9"].concat()),
    );
}

#[test]
fn an_ini_reference_stays_quiet() {
    let v = val("k");
    check(
        "app.ini",
        &[
            quiet("password = %(DB_PASSWORD)s"),
            quiet("password = $db_password"),
            hit(format!("password = {v}"), "Password", &v),
        ],
    );
}

/// `$` is expanded in a dotenv file but not in these two: the same text is a real
/// password there.
#[test]
fn a_dollar_value_is_a_password_where_nothing_expands_it() {
    let v = ["$ecret", "$mKvL9"].concat();
    let plain = val("d");
    check(
        ".env",
        &[
            quiet(&format!("DB_PASSWORD={v}")),
            hit(format!("A_PASSWORD={plain}"), "Password", &plain),
        ],
    );
    let one = ["$ec", "retmKvL9"].concat();
    check(
        ".pgpass",
        &[hit(format!("h:1:d:u:{one}"), "Password", &one)],
    );
    check(
        ".netrc",
        &[hit(
            format!("machine h login me password {v}"),
            "Password",
            &v,
        )],
    );
    check(".pgpass", &[hit(format!("h:1:d:u:{v}"), "Password", &v)]);
}

/// `masked_value` masks the value, not the key name with it: the end of a short
/// password must not show.
#[test]
fn masked_value_hides_a_short_quoted_password() {
    let v = ["ab", "cd", "12", "34"].concat();
    let (_t, report) = scan_one("settings.py", &format!("password = '{v}'\n"));
    assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
    assert_eq!(report.findings[0].masked_value, "*".repeat(8));
}
