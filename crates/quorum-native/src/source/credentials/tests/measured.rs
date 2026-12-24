//! Texts from which a secret was once shown, for everyone who hides them.
pub(crate) struct Measured {
    pub name: String,
    pub text: String,
    pub secrets: Vec<String>,
    pub harmless: bool,
}

pub(super) const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// Made-up letters that are the same in every run.
pub(super) struct Made(pub u64);

impl Made {
    pub fn number(&mut self, below: usize) -> usize {
        let next = self.0.wrapping_mul(6364136223846793005);
        self.0 = next.wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % below
    }

    pub fn text(&mut self, letters: &str, length: usize) -> String {
        let letters = letters.as_bytes();
        let letter = |_| char::from(letters[self.number(letters.len())]);
        (0..length).map(letter).collect()
    }
}

/// What tools put in front of the lines of a text
pub(super) const FRONTS: &[&str] = &[
    "",
    "    ",
    "\t",
    "E   ",
    "E         - ",
    "-",
    "+",
    " ",
    "> ",
    ">> ",
    "| ",
    "  1{} | ",
    "    1{}\t",
    "certs/a.txt:1{}:",
    "# ",
    "// ",
    " * ",
    "2026-12-24T08:00:1{}Z ",
    "[08:00:1{}.042] ",
    "2026-12-24 08:00:00,01{} INFO app.main - ",
    "web-1  | ",
    "  \"",
    "\u{1b}[31m-",
];

/// The front of a line. The numbers in it change.
pub(super) fn front(front: &str, line: usize) -> String {
    front.replace("{}", &(line % 10).to_string())
}

pub(crate) fn measured() -> Vec<Measured> {
    let mut made = Made(9);
    let mut all = Vec::new();
    let mut add = |name: &str, text: String, secrets: &[&String]| {
        all.push(Measured {
            name: name.into(),
            text,
            secrets: secrets.iter().map(|secret| (*secret).clone()).collect(),
            harmless: name.contains("harmless"),
        });
    };
    let lines = [(); 3].map(|()| made.text(LETTERS, 64));
    let secrets: Vec<_> = lines.iter().collect();
    let key = |before: &str, kind: &str, head: &str| {
        let line = |(at, text): (usize, &str)| format!("{}{text}\n", front(before, at));
        let (begin, end) = (
            format!("-----BEGIN {kind}-----"),
            format!("-----END {kind}-----"),
        );
        let head = head.lines();
        let all = std::iter::once(begin.as_str()).chain(head);
        let all = all.chain(lines.iter().map(String::as_str)).chain([&*end]);
        all.enumerate().map(line).collect::<String>() + "after it\n"
    };
    for front in FRONTS {
        let name = format!("key behind {front:?}");
        add(&name, key(front, "RSA PRIVATE KEY", ""), &secrets);
    }
    let pgp = key("", "PGP PRIVATE KEY BLOCK", "Version: x\n\n");
    add("PGP", pgp, &secrets);
    let open = format!("-----BEGIN PRIVATE KEY-----\n\n{}\n", lines[0]);
    add("key without an end", open, &secrets[..1]);

    let (token, password) = (made.text(LETTERS, 32), made.text(LETTERS, 12));
    for login in [
        format!("{token}:x-oauth-basic"),
        format!("{token}:"),
        format!("{token}:pass"),
        format!("{token}:{password}"),
        token.clone(),
    ] {
        let text = format!("see https://{login}@github.com/a/b");
        add("address", text, &[&token]);
    }
    for (name, text) in [
        ("quoted below", format!("api_key=\n    \"{token}\"")),
        ("below", format!("api_key=\n    {token}")),
        ("apart", format!("api_key =\n    \"{token}\"")),
        ("in a bracket", format!("api_key=(\n    \"{token}\")")),
        (
            "below three quotes",
            format!("api_key = \"\"\"\n{token}\n\"\"\""),
        ),
        ("below a backslash", format!("api_key=\\\n    {token}")),
        (
            "in a here-document",
            format!("api_key=$(cat <<E\n{token}\nE\n)"),
        ),
        (
            "in a diff",
            format!("+  api_key = '''\n+    {token}\n+  '''"),
        ),
        ("in a pair", format!("['x-api-key', '{token}']")),
        ("in a pair of bytes", format!("(b'x-api-key', b'{token}')")),
        ("in a cookie", format!("['Cookie', 'sid={token}; a=b']")),
        ("harmless setting", format!("API_KEY=\nBUILD_ID={token}")),
        (
            "harmless setting in a diff",
            format!("+API_KEY=\n+BUILD_ID={token}"),
        ),
    ] {
        add(name, text, &[&token]);
    }
    let letters = "abcdefghijklmnopqrstuvwxyzab";
    for start in ["glpat-", "xoxb-", "xoxp-", "xoxa-", "xapp-", "sk-"] {
        for rest in [letters, "12ab-34cd-56ef-78ab-90cd"] {
            let key = format!("{start}{rest}");
            add(&key, format!("sent {key} to host"), &[&key]);
        }
    }
    for key in [
        format!("ghp_{}EXAMPLE", made.text(LETTERS, 29)),
        format!(
            "ghp_{}xxxx{}",
            made.text(LETTERS, 16),
            made.text(LETTERS, 16)
        ),
    ] {
        add("like an example", format!("sent {key} on"), &[&key]);
    }
    all
}
