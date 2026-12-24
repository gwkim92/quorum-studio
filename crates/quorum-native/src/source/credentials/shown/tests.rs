use crate::source::{contains_credential, hide_values};

/// A line with a secret, the same line as it is shown, and a harmless text in
/// the same form.
const FORMS: &[(&str, &str, &str)] = &[
    // JSON and Python, also as a text in a text
    (
        r#"{"password": "x", "user": "app"}"#,
        r#"{"password": "[redacted]", "user": "app"}"#,
        r#"{"password": "string", "user": "app"}"#,
    ),
    (
        r#"{"password":"a\"b c","n":1}"#,
        r#"{"password":"[redacted]","n":1}"#,
        r#"{"password":"","n":1}"#,
    ),
    (
        "{'token': 'x', 'n': 1}",
        "{'token': '[redacted]', 'n': 1}",
        "{'token': None, 'n': 1}",
    ),
    (
        "User(name='app', password=b'x', age=3)",
        "User(name='app', password=b'[redacted]', age=3)",
        "User(name='app', password=password, age=3)",
    ),
    (
        "{'secret': '$ecret1', 'n': 1}",
        "{'secret': '[redacted]', 'n': 1}",
        "{'secret': '$SECRET_1', 'n': 1}",
    ),
    (
        r#"body: "{\"secret\":\"x\",\"n\":1}""#,
        r#"body: "{\"secret\":\"[redacted]\",\"n\":1}""#,
        r#"body: "{\"secret\":true,\"n\":1}""#,
    ),
    (
        r#""{\\\"token\\\": \\\"x\\\", \\\"n\\\": 1}""#,
        r#""{\\\"token\\\": \\\"[redacted]\\\", \\\"n\\\": 1}""#,
        r#""{\\\"token\\\": null, \\\"n\\\": 1}""#,
    ),
    // Settings
    (
        "AWS_SECRET_ACCESS_KEY=x",
        "AWS_SECRET_ACCESS_KEY=[redacted]",
        "AWS_SECRET_ACCESS_KEY=",
    ),
    (
        "export DB_PASSWD=ab,c;d(e",
        "export DB_PASSWD=[redacted]",
        "export DB_PASSWD=${DB_PASSWD}",
    ),
    (
        "API_KEY=abcdef npm test",
        "API_KEY=[redacted] npm test",
        "API_KEY=your-key-here npm test",
    ),
    (
        "PGPASSWORD x",
        "PGPASSWORD [redacted]",
        "PGPASSWORD is not set",
    ),
    (
        "TOKEN = \"x\" # test",
        "TOKEN = \"[redacted]\" # test",
        "TOKEN = null # test",
    ),
    // YAML, also with the value in the next lines
    (
        "password: hunter\nuser: app",
        "password: [redacted]\nuser: app",
        "password: string\nuser: app",
    ),
    (
        "  password: |\n    hunter two\n\n    three\n  user: app",
        "  password: |\n    [redacted]\n\n    [redacted]\n  user: app",
        "  password:\n    min_length: 8\n  user: app",
    ),
    (
        "\"apiKey\":\n  \"x\",\n\"n\": 1",
        "\"apiKey\":\n  \"[redacted]\",\n\"n\": 1",
        "\"apiKey\":\n  null,\n\"n\": 1",
    ),
    (
        "+  password: |\n+    hunter two\n+  user: app",
        "+  password: |\n+    [redacted]\n+  user: app",
        "+  password:\n+    min_length: 8\n+  user: app",
    ),
    // The line with the name opens a text that begins below it.
    (
        "password = \"\"\"\nhunter two\nthree\n\"\"\"\nuser = 1",
        "password = \"\"\"\n[redacted]\n[redacted]\n\"\"\"\nuser = 1",
        "password = \"\"\"\nEnter your password\n\"\"\"\nuser = 1",
    ),
    (
        "key(token=dedent('''\\\n    x'''), n=1)",
        "key(token=dedent('''\\\n    [redacted]'''), n=1)",
        "key(token=dedent('''\\\n    ${body}'''), n=1)",
    ),
    (
        "const token: string = `\n  x\n`;\nnext()",
        "const token: string = `\n  [redacted]\n`;\nnext()",
        "const token: string = ``;\nx",
    ),
    (
        "export TOKEN=\"\\\nx\" next",
        "export TOKEN=\"\\\n[redacted]\" next",
        "echo \"TOKEN=\"\nnext",
    ),
    (
        "tool --token \\\n  \"x\" run",
        "tool --token \\\n  \"[redacted]\" run",
        "tool --token \\\n  \"$TOKEN\" run",
    ),
    (
        "TOKEN=$(cat <<'EOF'\nx y\nEOF\n) next",
        "TOKEN=$(cat <<'EOF'\n[redacted]\nEOF\n) next",
        "TOKEN=$(cat <<'EOF'\n<token>\nEOF\n) next",
    ),
    (
        "  token = <<-EOT\n    x\n  EOT\n  n = 1",
        "  token = <<-EOT\n    [redacted]\n  EOT\n  n = 1",
        "  token = 1 << BITS;\n  x",
    ),
    // A tool puts signs of its own in front of each line.
    (
        " token = '''\n-x\n+y\n '''\n+n = 1",
        " token = '''\n-[redacted]\n+[redacted]\n '''\n+n = 1",
        " token = ''\n-x\n+y",
    ),
    (
        "E   - token = '''\nE   - x\nE   - '''",
        "E   - token = '''\nE   - [redacted]\nE   - '''",
        "E   - token = ''\nE   - x",
    ),
    (
        "08:00:11 TOKEN=\n08:00:12   \"x\"",
        "08:00:11 TOKEN=\n08:00:12   \"[redacted]\"",
        "08:00:11 TOKEN=\n08:00:12 NEXT=x",
    ),
    (
        "- name: DB_PASSWORD\n  value: hunter2hunter2",
        "- name: DB_PASSWORD\n  value: [redacted]",
        "- name: DB_PASSWORD\n  valueFrom: app1-secrets2",
    ),
    // Headers
    (
        "> Authorization: Bearer abc",
        "> Authorization: Bearer [redacted]",
        "> Authorization: Bearer <token>",
    ),
    (
        "-H 'Authorization: Digest user=\"app\", response=\"6629\"'",
        "-H 'Authorization: Digest [redacted]",
        "-H 'Authorization: required' http://localhost/",
    ),
    (
        "\"X-Api-Key: abc\" -v",
        "\"X-Api-Key: [redacted]\" -v",
        "\"X-Api-Key: missing\" -v",
    ),
    (
        "Set-Cookie: sid=abc==; Path=/; Max-Age=60",
        "Set-Cookie: sid=[redacted]; Path=/; Max-Age=60",
        "Set-Cookie: sid=; Path=/; Max-Age=60",
    ),
    (
        "[\"X-Api-Key\",\n \"9f86d081884c7d65\"]",
        "[\"X-Api-Key\",\n \"[redacted]\"]",
        "[\"password\",\n \"address\"]",
    ),
    (
        "SESSION_COOKIE=ab+cd12/ef== next",
        "SESSION_COOKIE=[redacted] next",
        "SESSION_COOKIE=${ID} next",
    ),
    // A list of names and values
    (
        "['Cookie', 'sid=x; a=\"b\"'], ['Accept', 'q=1']",
        "['Cookie', 'sid=[redacted]; a=\"[redacted]\"'], ['Accept', 'q=1']",
        "['Cookie', 'theme'], ['Accept', 'q=1']",
    ),
    (
        "[\n  'Set-Cookie',\n  'sid=x; Path=/',\n]",
        "[\n  'Set-Cookie',\n  'sid=[redacted]; Path=/',\n]",
        "[\n  'Set-Cookie',\n  'Path=/',\n]",
    ),
    (
        "[(b'cookie', b'sid=x'), (b'x-api-key', b'x1')]",
        "[(b'cookie', b'sid=[redacted]'), (b'x-api-key', b'[redacted]')]",
        "[(b'cookie', b''), (b'x-api-key', b'none')]",
    ),
    (
        "['session_cookie', 'ab12cd34ef56gh='], ['id_cookie', 'x1']",
        "['session_cookie', '[redacted]'], ['id_cookie', '[redacted]']",
        "['session_cookie', 'max-age=60'], ['id_cookie', '$ID']",
    ),
    (
        "headers.set('Authorization', 'Bearer abc')",
        "headers.set('Authorization', 'Bearer [redacted]')",
        "headers.set('Authorization', `Bearer ${token}`)",
    ),
    (
        "setenv(\"app.DB_PASSWORD\", \"hunter!\", 1);",
        "setenv(\"app.DB_PASSWORD\", \"[redacted]\", 1);",
        "setenv(\"app.DB_PASSWORD\", value, 1);",
    ),
    (
        r#"[\"token\",\"x1\"],[\"n\",\"1\"]"#,
        r#"[\"token\",\"[redacted]\"],[\"n\",\"1\"]"#,
        r#"[\"token\",\"user\"],[\"n\",\"1\"]"#,
    ),
    (
        "map.insert(\"token\", Some(\"x1\"));",
        "map.insert(\"token\", Some(\"[redacted]\"));",
        "map.insert(\"token\", Some(value));",
    ),
    // Addresses and connections
    (
        "postgres://app:x@localhost:5432/app",
        "postgres://app:[redacted]@localhost:5432/app",
        "postgres://postgres:postgres@localhost:5432/app",
    ),
    (
        "redis://:a/b@cache:6379/0",
        "redis://:[redacted]@cache:6379/0",
        "redis://cache:6379/0",
    ),
    (
        "GET /login?token=abc&next=/ 401",
        "GET /login?token=[redacted]&next=/ 401",
        "GET /login?token=&next=/ 401",
    ),
    (
        "\"Server=db;Password=x;Encrypt=true\"",
        "\"Server=db;Password=[redacted];Encrypt=true\"",
        "\"Server=db;Integrated Security=true\"",
    ),
    (
        "AccountName=app;AccountKey=ab/c==;Suffix=net",
        "AccountName=app;AccountKey=[redacted];Suffix=net",
        "AccountName=app;AccountKey=;Suffix=net",
    ),
    // Commands
    (
        "mysql --password hunter -h db",
        "mysql --password [redacted] -h db",
        "mysql --password <password> -h db",
    ),
    (
        "tool --api-key='x' run",
        "tool --api-key='[redacted]' run",
        "tool --token-limit=4096 run",
    ),
    (
        "ALTER USER app PASSWORD 'x';",
        "ALTER USER app PASSWORD '[redacted]';",
        "docker login --password-stdin registry",
    ),
    // Code and sentences
    (
        "const API_KEY: &str = \"x\";",
        "const API_KEY: &str = \"[redacted]\";",
        "const API_KEY: &str = env!(\"API_KEY\");",
    ),
    (
        "token: Some(\"x\"),",
        "token: Some(\"[redacted]\"),",
        "token: Option<String>,",
    ),
    (
        "assert token == 'x', user",
        "assert token == '[redacted]', user",
        "assert token == expected, user",
    ),
    (
        "<password>x</password>",
        "<password>[redacted]</password>",
        "<password></password>",
    ),
    (
        "The password is hunter2.",
        "The password is [redacted].",
        "The password is stored with argon2.",
    ),
    (
        "비밀번호: hunter2입니다",
        "비밀번호: [redacted]입니다",
        "비밀번호: 8자 이상",
    ),
];

#[test]
fn only_the_value_goes_and_a_harmless_text_stays() {
    for (secret, shown, harmless) in FORMS {
        assert_eq!(hide_values(secret), *shown);
        assert_eq!(hide_values(harmless), *harmless);
        // Hidden once, nothing more is found.
        assert_eq!(hide_values(shown), *shown);
        assert!(!contains_credential(shown), "{shown}");
    }
}

#[test]
fn a_failed_test_stays_readable_when_it_talks_about_secrets() {
    for line in [
        "expected token ')'",
        "not ok 3 - password is required",
        "error: unexpected token: }",
        "error: expected token: Identifier, got: Number",
        "SyntaxError: Unexpected token '}', \"{\"a\":1}}\" is not valid JSON",
        "SyntaxError: Unexpected token a in JSON at position 0",
        "expect(token).toBe('abc')",
        "✖ password: rejects a value without a digit (1.234ms)",
        "✓ token: ok",
        "PASS tests/password.test.mjs (5.21 s)",
        "    at Object.token (file:///app/src/token.mjs:12:34)",
        "src/password.rs:12:5: error: password: too short",
        "test password::tests::rejects_empty_passwords ... ok",
        "error[E0425]: cannot find value `token` in this scope",
        "Property 'password' is missing in type '{ email: string; }'",
        "KeyError: 'token'",
        "assertEqual('token', 'expired')",
        "expected ['password', 'username', 'email'] to include 'token'",
        "assert.equal(user['password'], 'x1')",
        "\"Set your password\", \"step2\"",
        "t('password', 'Enter at least 8 characters!')",
        "[ 'token', 'content-type', 'read-only', 'v2' ]",
        "\"password\": \"must be at least 8 characters\"",
        "\"password\": \"Password is required\"",
        "\"password\": \"비밀번호를 입력하세요\"",
        "\"max_tokens\": 4096, \"token_type\": \"bearer\", \"token_count\": 12",
        "password: 12 characters",
        "token: 401",
        "JWT_SECRET environment variable is missing",
        "API_KEY (required)",
        "ERR_INVALID_TOKEN src/app.mjs",
        "Missing credentials: API_KEY, API_SECRET",
        "Invalid API key · Please run /login",
        "Your access token could not be refreshed. Please sign in again.",
        "Login failed: secret=[redacted]",
        "authorization digest is verified",
        "tool --token KEY  Your key",
        "DB_PASSWORD=\nDB_HOST=localhost",
        "--- PASS: TestLogin2fa (0.00s)",
    ] {
        assert_eq!(hide_values(line), line);
        assert!(!contains_credential(line), "{line}");
    }
}

#[test]
fn code_that_names_secrets_stays_readable() {
    for line in [
        "  password?: string | undefined,",
        "const secret = process.env.SESSION_SECRET;",
        "const token = await getToken(user);",
        "const token = req.headers.authorization?.split(' ')[1];",
        "const secret = crypto.randomBytes(32).toString('hex');",
        "login({ password: credentials.password, token: authToken })",
        "connect(user=user, password=password)",
        "fetch('/api', { credentials: 'same-origin' })",
        "config[\"api_key\"] = keys[0].value",
        "secret: Uint8Array,",
        "let secret = Secret::new(value);",
        "password: { min: 8, max: 64 }",
        "password: varchar(255) not null",
        "apiKey: OPENAI_KEY,",
        "secrets: inherit",
        "token => token.id",
        "TOKEN=$(cat token.txt) make",
        "secret: ./keys/app.pem",
        "git grep -n 'token=' -- src",
        "grep -rn password src",
        "PWD=/home/dev/app",
    ] {
        assert_eq!(hide_values(line), line);
    }
}

#[test]
fn a_secret_is_hidden_wherever_it_stands_again() {
    let text = "token=9f86d081\nexpected 9f86d081 to be /9f86d081/i\npassword=1234 port 1234";
    let shown =
        "token=[redacted]\nexpected [redacted] to be /[redacted]/i\npassword=[redacted] port 1234";
    assert_eq!(hide_values(text), shown);
    // The next name in a list can look like a value.
    let text =
        "f('Password', 'urllib2'), g('urllib2'), h('token', '9f86d081884c7d65') 9f86d081884c7d65";
    let shown = "f('Password', '[redacted]'), g('urllib2'), h('token', '[redacted]') [redacted]";
    assert_eq!(hide_values(text), shown);
}

#[test]
fn the_keys_of_services_and_private_keys_need_no_name() {
    let token = format!("xoxb-{}", "12ab".repeat(8));
    let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln-X_9";
    let text = format!("url {token} ok\r\nsent {jwt}, 401");
    assert_eq!(
        hide_values(&text),
        "url [redacted] ok\r\nsent [redacted], 401"
    );
    let begin = "-----BEGIN RSA PRIVATE KEY-----";
    let end = "-----END RSA PRIVATE KEY-----";
    let text =
        format!("a\n  key: {begin}\n  MIIEvQ\n  ab+/Cd==\n  {end}\nb {begin}\\nMII\\n{end} c");
    let shown = "a\n  key: [redacted]\n  [redacted]\n  [redacted]\n  [redacted]\nb [redacted] c";
    assert_eq!(hide_values(&text), shown);
}

#[test]
fn many_names_in_one_line_are_no_problem() {
    for (part, shown) in [
        ("password=x&", "password=[redacted]&"),
        ("\"token\": \"x\", ", "\"token\": \"[redacted]\", "),
        ("token: null, ", "token: null, "),
        ("password=", "password=[redacted]"),
        ("a://b:", "a://b:"),
        ("'token','x1',", "'token','[redacted]',"),
        ("'cookie','a=b',", "'cookie','a=[redacted]',"),
        ("password=\"\"\"\n", "password=\"\"\"\n"),
        ("password=$(cat <<E\n", "password=$(cat <<E\n"),
    ] {
        assert!(hide_values(&part.repeat(5000)).starts_with(shown));
    }
}
