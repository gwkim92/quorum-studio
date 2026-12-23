//! Lines of text that carry a real key or password. Documents and code name
//! passwords and tokens all the time, so the value decides and not the word.

/// Stands where a line was hidden.
pub(crate) const HIDDEN: &str = "[redacted]";

// How the keys of common services begin, and how long they are at least.
const KEYS: &[(&str, usize)] = &[
    ("github_pat_", 11),
    ("ghp_", 14),
    ("gho_", 14),
    ("ghu_", 14),
    ("ghs_", 14),
    ("ghr_", 14),
    ("glpat-", 20),
    ("sk-", 14),
    ("sk_live_", 20),
    ("rk_live_", 20),
    ("AKIA", 20),
    ("ASIA", 20),
    ("AIza", 35),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("xoxa-", 20),
    ("xapp-", 20),
    ("npm_", 36),
    ("hf_", 30),
    // The header of a signed token, which is JSON in Base64.
    ("eyJ", 20),
];

// Names of values that people choose. Digits alone can be one, too.
const PASSWORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "passcode",
    "비밀번호",
    "암호",
    "인증코드",
    "인증번호",
];

const TOKENS: &[&str] = &[
    "token",
    "secret",
    "apikey",
    "accesskey",
    "secretkey",
    "privatekey",
    "authorization",
    "credential",
    "credentials",
];

// Values that only show where a secret belongs.
const PLACEHOLDERS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "example",
    "sample",
    "dummy",
    "fake",
    "mock",
    "test",
    "placeholder",
    "change",
    "your",
    "insert",
    "replace",
    "redacted",
    "xxx",
    "***",
    "...",
];

pub(crate) fn contains_credential(text: &str) -> bool {
    text.lines().any(line_holds_one)
}

/// The text without the lines that hold a real-looking key or password, and
/// how many lines that were.
pub(crate) fn hide_credentials(text: &str) -> (String, usize) {
    let mut hidden = 0;
    let mut inside_key = false;
    let lines: Vec<_> = text
        .lines()
        .map(|line| {
            let hide = inside_key || line_holds_one(line);
            let begins = line.contains("PRIVATE KEY-----") && line.contains("-----BEGIN");
            inside_key = (inside_key || begins) && !line.contains("-----END");
            hidden += usize::from(hide);
            if hide { HIDDEN } else { line }
        })
        .collect();
    (lines.join("\n"), hidden)
}

/// A key of a common service or a private key. Nothing else looks like one.
pub(crate) fn contains_key(text: &str) -> bool {
    text.contains("PRIVATE KEY-----")
        || text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            .any(|word| {
                KEYS.iter()
                    .any(|(start, length)| word.starts_with(start) && word.len() >= *length)
            })
}

/// An address that hands over a secret as a parameter, whatever its value.
pub(crate) fn hands_over_secret(url: &str) -> bool {
    url.split(['?', '&', '#', ';'])
        .skip(1)
        .filter_map(|part| part.split_once('='))
        .any(|(name, _)| names_secret(name).is_some())
}

fn line_holds_one(line: &str) -> bool {
    contains_key(line)
        || header(line)
        || address(line)
        || line
            .match_indices(['=', ':'])
            .any(|(at, _)| assignment(line, at))
}

// Authorization: Bearer <value>
fn header(line: &str) -> bool {
    let words: Vec<_> = line.split([' ', '\t', '"', '\'', '`']).collect();
    words.windows(2).any(|pair| {
        ["bearer", "basic"].contains(&pair[0].to_ascii_lowercase().as_str())
            && pair[1].len() >= 12
            && real(pair[1], Form::Bare, false)
    })
}

// scheme://user:password@host
fn address(line: &str) -> bool {
    line.split("://").skip(1).any(|rest| {
        let end = |c: char| c == '/' || c.is_whitespace() || "\"'`<>".contains(c);
        let place = rest.split(end).next().unwrap_or_default();
        let Some((user, host)) = place.rsplit_once('@') else {
            return false;
        };
        let local = ["localhost", "127.0.0.1", "[::1]"];
        match user.split_once(':') {
            Some((_, password)) => {
                !password.is_empty()
                    && !password.starts_with(['$', '{', '%'])
                    && !local.iter().any(|name| host.starts_with(name))
                    && !placeholder(place)
            }
            None => user.len() >= 16 && real(user, Form::Bare, false),
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Form {
    // "value"
    Quoted,
    // NAME=value
    Joined,
    // name: value
    Bare,
}

fn assignment(line: &str, at: usize) -> bool {
    let (before, after) = (&line[..at], &line[at + 1..]);
    // Comparisons, arrows and paths of modules assign nothing.
    if after.starts_with(['=', '>', ':']) || before.ends_with(['=', '!', '<', '>']) {
        return false;
    }
    let sign = &line[at..=at];
    let before = before.trim_end_matches(':');
    let Some(password) = names_secret(before).or_else(|| {
        // A type stands between the name and the value in many languages.
        let (name, kind) = before.rsplit_once(':').filter(|_| sign == "=")?;
        let plain = |c: char| c.is_ascii_alphanumeric() || " _<>&'?[]".contains(c);
        kind.chars().all(plain).then(|| names_secret(name))?
    }) else {
        return false;
    };
    let value = after.trim_start();
    if let Some(quote) = value.chars().next().filter(|c| "\"'`".contains(*c)) {
        let value = value[1..].split(quote).next().unwrap_or_default();
        return real(value, Form::Quoted, password);
    }
    let joined = sign == "=" && value.len() == after.len() && !before.ends_with(' ');
    let end = |c: char| c.is_whitespace() || ",;)}\"'`".contains(c);
    let value = value.split(end).next().unwrap_or_default();
    real(
        value,
        if joined { Form::Joined } else { Form::Bare },
        password,
    )
}

/// Whether a text ends with the name of a secret, and if it is a password.
fn names_secret(text: &str) -> Option<bool> {
    let text = text.trim_end_matches([' ', '\t', '"', '\'', '`', ']', '*']);
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_' || *c == '-')
        .last()?
        .0;
    let name = text[start..].to_lowercase().replace(['_', '-'], "");
    let ends = |list: &[&str]| list.iter().any(|word| name.ends_with(word));
    if ends(PASSWORDS) {
        Some(true)
    } else {
        ends(TOKENS).then_some(false)
    }
}

fn placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    value.bytes().filter(u8::is_ascii_digit).count() < 4
        && PLACEHOLDERS.iter().any(|word| lower.contains(word))
}

// A type, a sentence, a number or an expression is no secret.
fn real(value: &str, form: Form, password: bool) -> bool {
    let digits = value.bytes().any(|c| c.is_ascii_digit());
    let letters = value.bytes().any(|c| c.is_ascii_alphabetic());
    let signs = value
        .bytes()
        .any(|c| !c.is_ascii_alphanumeric() && c != b'_' && c != b'.');
    if password && value.len() >= 4 && value.bytes().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if value.len() < 7
        || !value.is_ascii()
        || value.contains([' ', '(', '<', '{', '$'])
        || value.starts_with(['/', '.', '~', '[', '%'])
        || value.contains("://")
        || placeholder(value)
    {
        return false;
    }
    match form {
        Form::Bare => letters && digits,
        Form::Quoted | Form::Joined => {
            [letters, digits, signs].into_iter().filter(|v| *v).count() >= 2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talking_about_secrets_is_no_secret() {
        for line in [
            "password: string",
            "password: string;",
            "  password?: string | undefined,",
            "max_token: 8000",
            "maxTokens = 128000",
            "비밀번호: 8자 이상",
            "비밀번호: 8자 이상, 특수문자 1개",
            "JWT token: 15 minutes",
            "const secret = process.env.SESSION_SECRET;",
            "let token = generate_token(32);",
            "connect(user=user, password=password)",
            "Authorization: required",
            "Authorization: Bearer <token>",
            "Basic authentication protects the page.",
            "API_KEY=your-key-here",
            "DB_PASSWORD=changeme",
            "DB_PASSWORD=${DB_PASSWORD}",
            "password: \"비밀번호를 입력하세요\"",
            "if (password === confirmation) return;",
            "secret::load()",
            "token => token.id",
            "DATABASE_URL=postgres://postgres:postgres@localhost:5432/app",
            "git clone ssh://git@github.com/owner/repo.git",
            "https://user:pass@example.com/",
            "grep -rn password src",
            "sk-learn is a library",
        ] {
            assert!(!contains_credential(line), "{line}");
        }
    }

    #[test]
    fn real_looking_values_are_found_in_every_form() {
        for line in [
            "password: hunter2hunter2",
            "password=sensitive-body",
            "비밀번호: 4821",
            "비밀번호는 abc라서 인증코드: 493021",
            "\"password\": \"Tr0ub4dor&3\",",
            "config[\"api_key\"] = \"9f86d081884c7d65\"",
            "const API_KEY: &str = \"9f86d081884c7d65\";",
            "let apiKey: string = '9f86d081884c7d65'",
            "password := \"hunter2hunter2\"",
            "export AUTH_TOKEN=9f86d081884c7d65",
            "**token**: 9f86d081884c7d65",
            "curl -H 'Authorization: Bearer 9f86d081884c7d65'",
            "Authorization: Basic YWRtaW46aHVudGVyMjI=",
            "postgres://app:hunter22@db.internal:5432/app",
            "https://9f86d081884c7d659a2f@sentry.internal/4",
            "github_pat_123",
            "key ghp_fixture_value",
            "AKIAIOSFODNN7ABCDEFG",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln",
            "-----BEGIN PRIVATE KEY-----",
        ] {
            assert!(contains_credential(line), "{line}");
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
        let text = "# 규칙\npassword: string\ntoken=9f86d081884c7d65\n-----BEGIN PRIVATE KEY-----\nMIIEvQ\n-----END PRIVATE KEY-----\n끝\n";
        assert_eq!(
            hide_credentials(text),
            (
                format!("# 규칙\npassword: string\n{HIDDEN}\n{HIDDEN}\n{HIDDEN}\n{HIDDEN}\n끝"),
                4
            )
        );
        assert_eq!(hide_credentials("a\nb"), ("a\nb".into(), 0));
    }
}
