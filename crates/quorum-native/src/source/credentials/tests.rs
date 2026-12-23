use super::*;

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
    // Headers
    (
        "Authorization: Bearer 9f86d081884c7d65",
        "Authorization: Bearer <token>",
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
    let rest = format!("{HIDDEN}\nPut it into the settings.");
    assert_eq!(hide_credentials(&mention), (rest, 1));
}
