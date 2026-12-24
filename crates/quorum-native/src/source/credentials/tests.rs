use super::*;
pub(crate) use measured::measured;
use measured::{FRONTS, LETTERS, Made, Measured, front};

mod generated;
mod measured;

/// Each way to write down a secret, next to a harmless text in the same form.
const FORMS: &[(&str, &str)] = &[
    // JSON and Python, also as a text in a text
    (
        r#"{"password": "hunter2hunter2"}"#,
        r#"{"password": "string"}"#,
    ),
    (
        r#"{"passwordProd":"Tr0ub4dor&3"}"#,
        r#"{"passwordPolicy":"min8chars"}"#,
    ),
    ("{'token': '9f86d081884c7d65'}", "{'token': token}"),
    (
        r#"{\"secret\":\"9f86d081884c7d65\"}"#,
        r#"{\"secret\":true}"#,
    ),
    (
        r#""{\\\"token\\\": \\\"9f86d081884c7d65\\\"}""#,
        r#""{\\\"token\\\": \\\"read-only\\\"}""#,
    ),
    // Settings
    (
        "AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI/K7MDENG",
        "AWS_SECRET_ACCESS_KEY=",
    ),
    ("export DB_PASSWD=hunter2hunter2", "DB_PASSWD=changeme"),
    (
        "SECRET_KEY_BASE=9f86d081884c7d659a2f",
        "SECRET_KEY_BASE=$KEY",
    ),
    ("DB_PASS=hunter2hunter2", "bypass=rule12345"),
    (
        "PGPASSWORD hunter2hunter2",
        "password_encryption=scram-sha-256",
    ),
    ("password=sensitive-body", "token=read-only"),
    // YAML, also with the value in the next line
    ("password: hunter2hunter2", "password: string"),
    (
        "password: |\n  hunter2hunter2\n",
        "password:\n  min_length: 8\n",
    ),
    (
        "- name: DB_PASSWORD\n  value: hunter2hunter2",
        "- name: DB_PASSWORD\n  valueFrom: app1-secrets2",
    ),
    (
        "\"password\":\n  \"hunter2hunter2\"",
        "\"password\":\n  \"string\"",
    ),
    // The line with the name opens a text that begins below it.
    (
        "password = \"\"\"\nhunter2hunter2\n\"\"\"",
        "password = \"\"\"\nEnter your password\n\"\"\"",
    ),
    (
        "password = dedent('''\\\n    hunter2hunter2\n    ''')",
        "password = dedent('''\\\n    ${body2}\n    ''')",
    ),
    (
        "const passwd = `\n  hunter2hunter2\n`;",
        "const passwd = ``;\nconst build = hunter2hunter2;",
    ),
    (
        "PASSWD=\"\\\nhunter2hunter2\"",
        "echo \"PASSWD=\"\nhunter2hunter2",
    ),
    (
        "PASSWD=\\\n  hunter2hunter2",
        "PASSWD=\\\n  ${OTHER2_PASSWD}",
    ),
    (
        "PASSWD=$(cat <<'EOF'\nhunter2hunter2\nEOF\n)",
        "PASSWD=$(cat <<'EOF'\n$PASSWD2\nEOF\n)\nhunter2hunter2",
    ),
    (
        "passwd = <<-EOT\n  hunter2hunter2\nEOT",
        "passwd = 1 << BITS;\nhunter2hunter2",
    ),
    (
        "passwd = Some(\n  \"hunter2hunter2\")",
        "passwd = hash2(\n  hunter2hunter2)",
    ),
    // Alone in its line, or with a comment behind it, a value can be short.
    ("PASSWD=\nhunter2!ab", "PASSWD=\nstep2/3"),
    ("passwd:\n  hunter2!ab  # local", "passwd:\n  step2 is next"),
    (
        "The passwd:\n```\nhunter2hunter2\n```",
        "The passwd:\n```\nnpm run app2\n```",
    ),
    (
        "class Login:\n  passwd = \"\"\"\n  hunter2hunter2\"\"\"",
        "class Passwd:\n  \"\"\"Step2of2 of it\n  hunter2hunter2\"\"\"",
    ),
    // A tool puts signs of its own in front of each line.
    (
        "+  passwd = '''\n+    hunter2hunter2\n+  '''",
        "+  passwd = ''\n+  user = 'hunter2hunter2'",
    ),
    (
        " passwd = \"\"\"\n-Example\n+hunter2hunter2\n \"\"\"",
        " passwd = \"\"\"\n-Example\n+Sample\n \"\"\"",
    ),
    (
        "E   PASSWD=\nE     hunter2hunter2",
        "E   PASSWD=\nE   BUILD=hunter2hunter2",
    ),
    (
        " 12 | PASSWD=(\n 13 |   hunter2hunter2",
        " 12 | PASSWD=()\n 13 |   hunter2hunter2",
    ),
    // Headers
    (
        "Authorization: Bearer 9f86d081884c7d65",
        "Authorization: Bearer <token>",
    ),
    (
        "Authorization: Bearer\n  9f86d081884c7d65",
        "Authorization: Bearer\n  ${ACCESS2}",
    ),
    (
        "Authorization: Token 9f86d081884c7d65",
        "Authorization: Token auth",
    ),
    (
        "Authorization: Basic YWRtaW46aHVudGVyMjI=",
        "Basic authentication protects the page.",
    ),
    ("X-Api-Key: 9f86d081884c7d65", "X-Api-Key: required"),
    (
        "Cookie: theme=dark; session=9f86d081884c7d65",
        "Cookie: theme=dark; lang=ko",
    ),
    ("Session-Id: 9f86d081884c7d65", "Session-Id: 'fresh-456'"),
    (
        "[\"X-Api-Key\",\n \"9f86d081884c7d65\"]",
        "[\"password\",\n \"address1\"]",
    ),
    (
        "(b'x-api-key', b'9f86d081884c7d65')",
        "(b'x-api-key', b'required')",
    ),
    (
        "['Cookie', 'theme=dark; sid=9f86d081884c7d65']",
        "['Cookie', 'theme=dark; lang=ko']",
    ),
    (
        r#"{"name": "X-Api-Key", "value": "9f86d081884c7d65"}"#,
        r#"{"name": "X-Api-Key", "value": ""}"#,
    ),
    // Addresses and connections
    (
        "postgres://app:hunter22@db.internal:5432/app",
        "postgres://postgres:postgres@db:5432/app",
    ),
    (
        "https://app:opensesame@db.internal/",
        "https://user:password@host:5432/",
    ),
    (
        "https://9f86d081884c7d659a2f@sentry.internal/4",
        "ssh://git@github.com/owner/repo.git",
    ),
    (
        "Server=db.internal;Password=hunter2x;Encrypt=true",
        "Server=localhost;Database=app1;Trusted=true",
    ),
    // Commands
    (
        "mysql --password hunter2hunter2 -h db",
        "mysql --password <password> -h db1.internal",
    ),
    ("tool --api-key=9f86d081884c7d65", "tool --token-limit 4096"),
    (
        "curl -u admin:hunter22 https://shop.internal/",
        "curl -u admin:hunter22 http://localhost:3000/",
    ),
    (
        "CREATE USER app WITH PASSWORD 'hunter2x';",
        "docker login --password-stdin registry.internal",
    ),
    // Code
    (
        r#"config["api_key"] = "9f86d081884c7d65""#,
        r#"config["api_key"] = keys[0].value"#,
    ),
    (
        r#"const API_KEY: &str = "9f86d081884c7d65";"#,
        r#"const COOKIE: &str = "__Host-session";"#,
    ),
    (
        "let apiKey: string = '9f86d081884c7d65'",
        "const secret = config.v2.key;",
    ),
    (r#"password := "hunter2hunter2""#, "secret: Uint8Array,"),
    ("'token' => '9f86d081884c7d65',", "token => token.id"),
    // Sentences
    (
        "The password is hunter2hunter2.",
        "The password is stored with argon2.",
    ),
    ("**token**: 9f86d081884c7d65", "**token**: 15minutes"),
    ("비밀번호는 hunter2hunter2 입니다", "비밀번호는 8자 이상"),
    ("비밀번호: 4821", "비밀번호: 8자 이상, 특수문자 1개"),
    ("인증코드: 493021", "# pass 1087"),
];

#[test]
fn a_real_value_is_found_in_every_form_and_a_harmless_one_in_none() {
    for (secret, harmless) in FORMS {
        assert!(contains_credential(secret), "{secret}");
        assert!(!contains_credential(harmless), "{harmless}");
    }
}

#[test]
fn a_failed_test_stays_readable_when_it_talks_about_secrets() {
    for line in [
        "expected token ')'",
        "not ok 3 - password is required",
        "error: unexpected token: }",
        "SyntaxError: Unexpected token '}', \"{\"a\":1}}\" is not valid JSON",
        "expect(token).toBe('abc123')",
        "✖ rejects a password without a digit (1.234ms)",
        "PASS tests/password.test.mjs (5.21 s)",
        "    at Object.token (file:///app/src/token2.mjs:12:34)",
        "test password::tests::rejects_empty_passwords ... ok",
        "\"max_tokens\": 4096, \"token_type\": \"bearer\"",
    ] {
        assert!(!contains_credential(line), "{line}");
    }
}

#[test]
fn code_and_documents_that_name_secrets_stay_readable() {
    for line in [
        "  password?: string | undefined,",
        "maxTokens = 128000",
        "비밀번호: 8자 이상",
        "JWT token: 15 minutes",
        "const secret = process.env.SESSION_SECRET;",
        "const token = await getToken2();",
        "connect(user=user, password=password)",
        "fetch('/api', { credentials: 'same-origin' })",
        "API_KEY=your-key-here",
        "DB_PASSWORD=${DB_PASSWORD}",
        "password: \"비밀번호를 입력하세요\"",
        "if (password === confirmation) return;",
        "secret::load()",
        "PWD=/home/dev/app1",
        "id: 9f86d081884c7d65",
        "The token is base64url encoded.",
        "GH_TOKEN=ghp_xxxxxxxxxxxxxxxxxxxx",
        "<div class=\"sk-fading-circle sk-toggleable\">",
        "https://mermaid.live/edit#eyJjb2RlIjoic3RhdGVEaWFncmFtIn0",
        "grep -rn password src",
    ] {
        assert!(!contains_credential(line), "{line}");
    }
}

#[test]
fn the_key_of_a_service_needs_no_name() {
    let openai = "sk-".to_owned() + &"a1B2".repeat(12);
    for key in [
        openai.as_str(),
        "github_pat_123",
        "ghp_fixture_value",
        "키는AKIAIOSFODNN7ABCDEFG",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln",
        "-----BEGIN PRIVATE KEY-----",
    ] {
        assert!(contains_credential(key) && contains_key(key), "{key}");
    }
}

#[test]
fn a_parameter_of_an_address_counts_by_its_name() {
    for url in [
        "http://127.0.0.1:3000/app?token=private",
        "http://127.0.0.1:3000/?page=1&api_key=x",
        "http://127.0.0.1:3000/#access_token=x",
    ] {
        assert!(hands_over_secret(url), "{url}");
    }
    for url in [
        "http://127.0.0.1:3000/password=1",
        "http://127.0.0.1:3000/login?next=/password",
    ] {
        assert!(!hands_over_secret(url), "{url}");
    }
}

#[test]
fn only_the_lines_with_a_secret_are_hidden() {
    let shown = |text: &str| hide_credentials(text);
    let text = "# 규칙\npassword: string\ntoken=9f86d081884c7d65\r\nenv:\n- name: DB_PASSWORD\n  value: hunter2hunter2\n끝\n";
    let rest =
        format!("# 규칙\npassword: string\n{HIDDEN}\nenv:\n- name: DB_PASSWORD\n{HIDDEN}\n끝");
    assert_eq!(shown(text), (rest, 2));
    assert_eq!(shown("a\nb"), ("a\nb".into(), 0));
}

#[test]
fn a_line_with_nothing_but_the_kind_of_a_login_is_no_value() {
    for (open, close) in [
        ("Authorization = \"\"\"", "\"\"\""),
        ("token = '''", "'''"),
        ("const token = `", "`;"),
        ("password=\"\\", "\""),
        ("token=$(cat <<EOF", "EOF\n)"),
    ] {
        for kind in ["Bearer", "key", "Token", "Digest"] {
            for blanks in [" ", "\t", " \t  "] {
                for end in ["\n", "\r\n"] {
                    let text = format!("{open}{end}{kind}{blanks}{end}{close}");
                    assert_eq!(shown::without_values(&text), text);
                    assert_eq!(without_lines(&text).1, 0, "{text:?}");
                    assert!(!holds_credential(&text), "{text:?}");
                    // The value can stand below it.
                    let value = "hunter2hunter2";
                    let text = format!("{open}{end}{kind}{blanks}{end}{value}{end}{close}");
                    let shown = shown::without_values(&text);
                    assert_eq!(shown, text.replace(value, HIDDEN));
                    assert!(holds_credential(&text), "{text:?}");
                }
            }
        }
    }
}

#[test]
fn a_private_key_ends_where_its_lines_end() {
    let begin = "-----BEGIN RSA PRIVATE KEY-----";
    let end = "-----END RSA PRIVATE KEY-----";
    let hidden = |lines: usize| [HIDDEN].repeat(lines).join("\n");
    let head = "Proc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,3F17\n\n";
    let whole = format!("키\n{begin}\n{head}MIIEvQ\nab+/Cd==\n{end}\n끝");
    assert_eq!(
        hide_credentials(&whole),
        (format!("키\n{}\n끝", hidden(7)), 7)
    );
    // A text was cut in a key, or it only says how one begins.
    let cut = format!("  key: |\n    {begin}\n    MIIEvQ\n    ab+/Cd");
    assert_eq!(
        hide_credentials(&cut),
        (format!("  key: |\n{}", hidden(3)), 3)
    );
    let mention = format!("A key begins with {begin}.\nPut it into the settings.");
    assert_eq!(hide_credentials(&mention), (mention.clone(), 0));
}

#[test]
fn no_measured_text_shows_its_secret() {
    for Measured {
        name,
        text,
        secrets,
        harmless,
    } in measured()
    {
        for shown in [hide_values(&text), hide_credentials(&text).0] {
            let left = secrets.iter().any(|secret| shown.contains(secret.as_str()));
            assert_eq!(left, harmless, "{name}: {shown}");
        }
        assert_eq!(contains_credential(&text), !harmless, "{name}: {text}");
    }
}

#[test]
fn a_private_key_is_hidden_behind_every_front_and_where_it_was_cut() {
    let mut made = Made(1);
    let letters = format!("{LETTERS}+/");
    for (kind, length) in [
        ("RSA PRIVATE KEY", 64),
        ("OPENSSH PRIVATE KEY", 70),
        ("PGP PRIVATE KEY BLOCK", 64),
    ] {
        for (before, count) in FRONTS.iter().flat_map(|front| [(front, 1), (front, 6)]) {
            let mut lines = vec![format!("-----BEGIN {kind}-----")];
            let full = (0..count).map(|_| made.text(&letters, length));
            lines.extend(full);
            lines.push(made.text(&letters, 22) + "==");
            lines.push(format!("-----END {kind}-----"));
            let secrets = lines[1..=count + 1].to_vec();
            let line = |(at, text)| format!("{}{text}\n", front(before, at));
            let lines: Vec<String> = lines.iter().enumerate().map(line).collect();
            let half = |line: &str| line[line.len() / 2..].to_owned();
            let mut texts = vec![
                format!("text before it\n{}text after it\n", lines.concat()),
                format!("{}and this is text\n", lines[..count + 2].concat()),
                format!("{}and this is text\n", lines[1..].concat()),
                half(&lines[1]) + &lines[2..].concat(),
                lines.concat().replace('\n', "\n\n"),
                lines.concat().replace('\n', "\r\n"),
            ];
            // Nothing but lines of one length says what this is.
            if count > 1 {
                texts.push(lines[1..count + 2].concat());
                texts.push(half(&lines[1]) + &lines[2..count + 2].concat());
            }
            for text in texts {
                let lines = hide_credentials(&text).0 + "\n";
                for shown in [hide_values(&text), lines] {
                    let parts = secrets.iter().flat_map(|line| line.as_bytes().windows(8));
                    let mut parts = parts.map(|part| std::str::from_utf8(part).unwrap());
                    let left = parts.find(|part| shown.contains(part));
                    assert_eq!(left, None, "{text}\n{shown}");
                    assert_eq!(shown.lines().count(), text.lines().count(), "{shown}");
                    assert_eq!(shown.contains(" text"), text.contains(" text"), "{shown}");
                }
            }
        }
    }
}

#[test]
fn a_private_key_in_one_line_is_hidden() {
    let mut made = Made(2);
    for (open, gap, close) in [
        ("{\"private_key\": \"", "\\n", "\\n\", \"n\": 1}"),
        ("KEY='", " ", "' next"),
        ("x: \\\"", "\\\\n", "\\\\n\\\" y"),
    ] {
        let lines = [(); 3].map(|()| made.text(LETTERS, 64));
        let key = lines.join(gap);
        let (begin, end) = ("-----BEGIN PRIVATE KEY-----", "-----END PRIVATE KEY-----");
        for text in [
            format!("a text\n{open}{begin}{gap}{key}{gap}{end}{close}\nand more"),
            format!("a text\n{open}{begin}{gap}{key}\nand more"),
            format!("{key}{gap}{end}{close}\nand more"),
        ] {
            let shown = hide_values(&text);
            assert!(lines.iter().all(|line| !shown.contains(line)), "{shown}");
            assert!(shown.ends_with("\nand more"), "{shown}");
        }
    }
}

#[test]
fn a_text_that_only_tells_about_keys_stays_readable() {
    for text in [
        "A key begins with -----BEGIN RSA PRIVATE KEY-----.\nPut it into the settings.",
        "키 파일은 `-----BEGIN PRIVATE KEY-----`로 시작합니다.\n\n전체를 붙여 넣으세요.",
        "It starts with `-----BEGIN PRIVATE KEY-----`\nand ends with `-----END PRIVATE KEY-----`.\nOK",
        "It is between -----BEGIN PRIVATE KEY----- and -----END PRIVATE KEY-----.",
        "const START = '-----BEGIN PRIVATE KEY-----';\nconst END = '-----END PRIVATE KEY-----';",
        "key = `-----BEGIN PRIVATE KEY-----\n${body}\n-----END PRIVATE KEY-----`;",
        "if (text.includes('-----BEGIN PRIVATE KEY-----'))\n  return\n",
        "It stops at -----END PRIVATE KEY----- and goes on.",
    ] {
        assert_eq!(hide_values(text), text);
        assert_eq!(hide_credentials(text), (text.trim_end().into(), 0));
        // Whoever refuses a whole text does so as before.
        assert!(contains_credential(text));
    }
    for text in [
        "expected token ')'",
        "not ok 3 - password is required",
        "<div class=\"sk-fading-circle sk-container-id-12\">",
        "sk-ssh-ed25519 and sk-ecdsa-sha2-nistp256 are methods.",
        "npm_lifecycle_script_of_the_whole_project ASIA_PACIFIC_REGION_NAMES",
        "https://user@host/path",
        "ssh://git@github.com/owner/repo@v1.2",
        "file:///srv/node_modules/@scope/pkg/index.js",
        "postgres:postgres@localhost",
        "postgres://postgres:postgres@localhost:5432/app",
        "docker run -u 1000:1000 app",
        "The bearer token is missing.",
        "WWW-Authenticate: Bearer realm=\"api\", error=\"invalid_token\"",
        "password:\n  min_length: 8\n",
        // Two hashes of files
        "expected: n4bQgYhMfWWaL+qgxVrQFaO/TxsrC4Is0V1sFbDwCgg=\nactual:   LPJNul+wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ=",
    ] {
        assert_eq!(hide_values(text), text);
        assert_eq!(hide_credentials(text), (text.trim_end().into(), 0));
        assert!(!contains_credential(text), "{text}");
    }
}

#[test]
fn a_login_keeps_only_a_plain_name() {
    for (text, shown) in [
        ("https://app:hunter@db/a", "https://app:[redacted]@db/a"),
        (
            "https://db_user2:x@db/a",
            "https://db_user2:[redacted]@db/a",
        ),
        (
            "https://x-access-token:9f86@h/a",
            "https://x-access-token:[redacted]@h/a",
        ),
        ("https://9f86d081884c7d65:x@h/a", "https://[redacted]@h/a"),
        ("https://9f86d081884c7d65@h/a", "https://[redacted]@h/a"),
        (
            "postgres://db:5432/app?by=a@b",
            "postgres://db:5432/app?by=a@b",
        ),
        (
            "curl -u app:hunter https://h",
            "curl -u app:[redacted] https://h",
        ),
        (
            "curl -u 9f86d081884c7d65: https://h",
            "curl -u [redacted] https://h",
        ),
    ] {
        assert_eq!(hide_values(text), shown);
    }
}

/// The rule for refusing a text before the value counted
fn refused_before(text: &str) -> bool {
    let lower = text.to_lowercase();
    let compact: String = lower.split_whitespace().collect();
    let mut keys = words(text).map(|word| &text[word]);
    text.contains("PRIVATE KEY-----")
        || keys.any(|word| {
            let mut known = ["ghp_", "ghs_", "gho_", "ghr_", "ghu_", "sk-"].iter();
            word.len() >= 14 && known.any(|start| word.starts_with(start))
                || word.len() >= 20 && word.starts_with("AKIA")
        })
        || lower.contains("github_pat_")
        || lower.contains("bearer ")
        || lower.split_whitespace().any(|word| {
            let host = word
                .split_once("://")
                .map(|(_, rest)| rest.split('/').next());
            host.flatten().is_some_and(|host| host.contains('@'))
        })
        || NAMES.iter().any(|name| {
            let name = name.to_lowercase();
            compact.contains(&format!("{name}=")) || compact.contains(&format!("{name}:"))
        })
}

const NAMES: &[&str] = &[
    "password",
    "api_key",
    "apiKey",
    "api-key",
    "TOKEN",
    "secret",
    "Authorization",
    "비밀번호",
    "인증코드",
];

#[test]
fn a_real_value_that_was_refused_before_is_still_refused() {
    let mut made = Made(3);
    let mut texts = 0;
    for _ in 0..12 {
        let hex = |made: &mut Made, length| made.text("0123456789abcdef", length);
        let values = [
            made.text(LETTERS, 12) + "7a",
            made.text(LETTERS, 40) + "a7",
            hex(&mut made, 30) + "7a",
            hex(&mut made, 64) + "a7",
            made.text(&format!("{LETTERS}+/"), 41) + "7a=",
            made.text(&format!("{LETTERS}-_"), 41) + "a7",
            format!("Sup3r{}Pass!", made.text(LETTERS, 3)),
            format!("{}.{}7a", made.text(LETTERS, 16), made.text(LETTERS, 24)),
            format!("hunter{}hunter2", made.number(100)),
            format!("{}7a-4c1d-9e2f", hex(&mut made, 8)),
        ];
        for value in &values {
            let mut check = |text: String| {
                assert!(refused_before(&text), "{text}");
                assert!(contains_credential(&text), "{text}");
                assert!(!hide_values(&text).contains(value.as_str()), "{text}");
                texts += 1;
            };
            for name in NAMES {
                for (sign, close) in [
                    ("=", ""),
                    (": ", ""),
                    (" = ", " and go on"),
                    ("=\n    ", ""),
                    (":\n\n  ", " # note"),
                    ("=\"", "\""),
                    (": '", "',"),
                    ("=(\n  \"", "\")"),
                    ("=[", "]"),
                    ("=<", ">"),
                    (" => '", "'"),
                    ("=\\\"", "\\\""),
                    (" = \"\"\"\n", "\n\"\"\""),
                    (" = '''\\\n    ", "\n    '''"),
                    (": `\n  ", "\n`"),
                    ("=\"\n", "\""),
                    ("=\\\n    ", ""),
                    (" = \\\n    '", "'"),
                    ("='\\\n", "'"),
                    ("=$(cat <<E\n", "\nE\n)"),
                    ("=\"$(cat <<-'END'\n\t", "\n\tEND\n)\""),
                    (" = <<~EOS\n  ", "\nEOS"),
                ] {
                    check(format!("- {name}{sign}{value}{close}\nnext: 1"));
                    check(format!("DB_{name}{sign}{value}{close}"));
                    // The same lines in a diff
                    let text = format!("    {name}{sign}{value}{close}");
                    check(format!("+{}", text.replace('\n', "\n+")));
                }
            }
            check(format!("Authorization: Bearer {value}"));
            check(format!("the bearer {value} is old"));
            if !value.contains('/') {
                check(format!("https://{value}@github.com/a"));
                check(format!("https://{value}:pass@example.com/a"));
                check(format!("postgres://app:{value}@localhost:5432/app"));
            }
        }
        for start in [
            "ghp_",
            "ghs_",
            "gho_",
            "ghr_",
            "ghu_",
            "sk-",
            "sk-proj-",
            "github_pat_",
        ] {
            let text = format!("sent {start}{} on", &values[1]);
            assert!(
                refused_before(&text) && contains_credential(&text),
                "{text}"
            );
        }
    }
    assert!(texts > 20_000);
}

/// The sign that fills up a value in Base64 stands right in front of a quote.
#[test]
fn a_value_that_ends_like_an_open_text_is_still_one() {
    let value = "nz46WLDdAcoDc72OOdMYuJG7YTrM2ol3ZLe8FN2Ld7a=";
    for name in ["ENCRYPTION_KEY", "DB_PASS", "client_secret"] {
        for sign in ["=", ": ", " = ", ": str = "] {
            for quote in ["'", "\"", "`"] {
                for below in ["", "\nPORT=3000", "\r\nPORT=3000\r\n", "\n\nstart()"] {
                    let text = format!("{name}{sign}{quote}{value}{quote}{below}");
                    assert!(contains_credential(&text), "{text}");
                    assert!(!hide_values(&text).contains(value), "{text}");
                }
            }
        }
    }
    // Nothing is made up where the value is missing.
    assert!(!contains_credential("ENCRYPTION_KEY=''\nPORT=3000"));
}

#[test]
fn a_long_text_is_no_problem() {
    for part in [
        "-----BEGIN PRIVATE KEY-----",
        "a -----BEGIN PRIVATE KEY----- b\ntext goes on\n",
        "abc1 -----END PRIVATE KEY----- ",
        "https://a:b@c ",
        "-u a:b ",
        "password = \n",
        "eyJab.x.",
    ] {
        let text = part.repeat(10_000);
        assert!(hide_values(&text).len() >= hide_credentials(&text).0.len());
    }
}
