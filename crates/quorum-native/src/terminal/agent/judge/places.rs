//! Places that stay closed, and all the ways in which a text can name one.
use super::super::refusal::{Refusal, Rule};
use super::super::reserved;
use super::shell::UNKNOWN;
use crate::source::{environment_file, secret};

/// Keys and logins of other programs, wherever the home folder is.
const LOGINS: &[&str] = &[
    ".aws",
    ".azure",
    ".bash_history",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".claude.json",
    ".claude/.credentials.json",
    ".codex/auth.json",
    ".config/gcloud",
    ".config/gh",
    ".config/git/credentials",
    ".config/google-chrome",
    ".config/hub",
    ".config/op",
    ".docker/config.json",
    ".gem/credentials",
    ".gemini/oauth_creds.json",
    ".git-credentials",
    ".gnupg",
    ".irb_history",
    ".kube",
    ".local/share/fish",
    ".local/share/keyrings",
    ".mozilla",
    ".my.cnf",
    ".mysql_history",
    ".netrc",
    ".node_repl_history",
    ".password-store",
    ".psql_history",
    ".pypirc",
    ".python_history",
    ".ssh",
    ".terraform.d/credentials.tfrc.json",
    ".vault-token",
    ".zsh_history",
    ".zsh_sessions",
    "library/cookies",
    "library/keychains",
    "~/.npmrc",
];
/// Files of the system with the accounts of this computer.
const ACCOUNTS: &[&str] = &["/etc/master.passwd", "/etc/shadow", "/etc/sudoers"];
/// Browsers keep logins there. The blank in the name splits these paths into
/// two words.
const BROWSERS: &[&str] = &[
    "application support/bravesoftware",
    "application support/chromium",
    "application support/firefox",
    "application support/google",
    "application support/microsoft edge",
];
/// What the shell, Git, the system and the agents start by themselves.
const START_AT_HOME: &[&str] = &[
    ".bash_login",
    ".bash_profile",
    ".bashrc",
    ".claude/settings.json",
    ".codex/config.toml",
    ".config/fish",
    ".config/git",
    ".gitconfig",
    ".local/bin",
    ".profile",
    ".zlogin",
    ".zprofile",
    ".zshenv",
    ".zshrc",
    "library/launchagents",
];
const START_ANYWHERE: &[&str] = &[
    "etc",
    "library/launchagents",
    "library/launchdaemons",
    "opt/homebrew/bin",
    "usr/local/bin",
];
const PRIVATE_KEYS: &[&str] = &["id_dsa", "id_ecdsa", "id_ed25519", "id_rsa", "id_xmss"];
const QUORUM: &[&str] = &[
    "application support/quorum",
    ".local/state/quorum-studio",
    ".quorum-native",
];
/// Settings that code reads by name. They are no files.
const IN_CODE: &[&str] = &["bun.env", "deno.env", "import.meta.env", "process.env"];
/// What a pattern such as `.e*` can stand for.
const ENVIRONMENTS: &[&str] = &[
    ".env",
    ".env.development",
    ".env.local",
    ".env.production",
    ".env.staging",
    ".env.test",
    ".envrc",
];
/// Signs that end a name inside of a word.
const BORDERS: &str = "=,@<>:;|&()[]{}!#%+^?*$`\u{1a}";
/// More words than this out of one pair of braces are not looked at.
const MANY: usize = 64;

/// How a program uses the files that it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Use {
    /// It shows, moves or sends what is in them.
    Content,
    /// The same for all files that a search finds. Its patterns include
    /// hidden names, which a shell leaves out.
    Found,
    /// It may need a certificate or a key without showing it.
    Key,
    /// A variable only keeps the name until something uses it.
    Kept,
}

/// The first closed place that a text names. What a shell or a language would
/// put together from quotes and escapes counts as well.
pub(super) fn named_in(text: &str) -> Option<Refusal> {
    let decoded = decoded(&percent_decoded(text));
    [text, &decoded].into_iter().find_map(named)
}

fn named(text: &str) -> Option<Refusal> {
    let text = text.replace(['\'', '"', '\\'], "");
    let text = text.replace("${HOME}", "~").replace("$HOME", "~");
    let lower = folded(&text);
    let apart = lower.contains("application support") && lower.contains("quorum");
    let inside = QUORUM.iter().find(|place| lower.contains(*place));
    if let Some(place) = inside.or_else(|| apart.then(|| &QUORUM[0])) {
        return Some(Rule::QuorumData.on(place));
    }
    if let Some(place) = BROWSERS.iter().find(|place| lower.contains(*place)) {
        return Some(Rule::Login.on(place));
    }
    let words = text.split_whitespace().flat_map(alternatives);
    words.into_iter().find_map(|word| {
        let mut pieces = word.split(|c| BORDERS.contains(c));
        pieces.find_map(|piece| {
            // `-f.env` and `-iid_rsa`
            let behind = piece.strip_prefix('-').unwrap_or_default();
            let behind = (0..behind.len().min(4)).filter_map(|at| behind.get(at..));
            let rule = std::iter::once(piece).chain(behind).find_map(closed)?;
            Some(rule.on(piece))
        })
    })
}

/// The rule that closes this path, judged by its text alone.
fn closed(path: &str) -> Option<Rule> {
    let path = at_home(&folded(path));
    if IN_CODE.contains(&path.as_str()) {
        return None;
    }
    let steps = steps(&path);
    // Everybody may know the public half of a key.
    let last = steps.last().filter(|last| !last.ends_with(".pub"))?;
    let key = PRIVATE_KEYS.iter().any(|key| last.starts_with(key));
    // Linux shows the settings of every process below its number.
    let process = path.starts_with("/proc/") && steps.len() > 2;
    let login = |place: &&str| {
        let place: Vec<_> = place.split('/').collect();
        steps.windows(place.len()).any(|part| part == place)
    };
    let accounts = path.strip_prefix("/private").unwrap_or(&path);
    if key || process || ACCOUNTS.contains(&accounts) || LOGINS.iter().any(login) {
        return Some(Rule::Login);
    }
    environment_file(last).then_some(Rule::Secret)
}

/// The names in a path, after every `..` has gone back one folder.
pub(super) fn steps(path: &str) -> Vec<&str> {
    let mut steps = Vec::new();
    for step in path.split('/') {
        match step {
            "" | "." => {}
            ".." if steps.last().is_some_and(|last| *last != "..") => {
                steps.pop();
            }
            _ => steps.push(step),
        }
    }
    steps
}

/// Refuse a word whose name says that the file holds a key or a password. The
/// ends of a pattern count, too.
pub(super) fn holds_secret(word: &str) -> bool {
    values(word).any(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        let mut ends = [name.split(is_wild).next(), name.rsplit(is_wild).next()].into_iter();
        ends.any(|end| end.is_some_and(secret))
    })
}

/// Whether a pattern or an unknown part of this word can stand for a closed
/// place. The text says too little to be sure, so the user decides.
pub(super) fn is_doubtful(word: &str, used: Use) -> bool {
    values(&without_classes(word)).any(|path| {
        let path = at_home(&folded(path));
        let steps = steps(&path);
        let Some(last) = steps.last().filter(|_| path.contains(is_wild)) else {
            return false;
        };
        // Two unknown parts in a row are a name that the command builds.
        let built = last.len() > 1 && last.chars().all(|c| c == UNKNOWN);
        let mut names = ENVIRONMENTS.iter().chain(PRIVATE_KEYS);
        let mut places = LOGINS.iter().chain(QUORUM);
        built
            || path.starts_with("/proc/")
            || ends_like_an_environment(last)
            || names.any(|name| stand_for(&[last], &[name], used))
            || places.any(|place| {
                let place: Vec<_> = place.split('/').collect();
                // `*.json` in a project does not mean `~/.claude.json`.
                let used = if place.len() == 1 { Use::Content } else { used };
                let mut parts = steps.windows(place.len());
                parts.any(|part| stand_for(part, &place, used))
            })
    })
}

/// Whether closed places lie in this folder. A program that reads all of it
/// reads them, too, although nobody names them.
pub(super) fn holds_closed_places(path: &str, used: Use) -> bool {
    let path = at_home(&folded(path));
    let steps = steps(&path);
    let in_home = match (below_home(&path, &steps), steps.as_slice()) {
        (Some(rest), _) => rest,
        (None, [] | ["users" | "home"]) if path.starts_with('/') => &[],
        _ => return false,
    };
    let mut places = LOGINS.iter().chain(QUORUM).chain(BROWSERS);
    places.any(|place| {
        let library = place.starts_with("application support");
        let library = library.then_some("library").into_iter();
        let place: Vec<_> = library.chain(self::steps(place)).collect();
        lead_to(in_home, place.strip_prefix(&["~"]).unwrap_or(&place), used)
    })
}

/// The steps behind a home folder, whoever it belongs to.
fn below_home<'a>(path: &str, steps: &'a [&'a str]) -> Option<&'a [&'a str]> {
    match steps {
        ["~", rest @ ..] => Some(rest),
        ["users" | "home", _, rest @ ..] if path.starts_with('/') => Some(rest),
        _ => None,
    }
}

/// Whether this text is a piece of the name of an environment file. A program
/// can choose files by it.
pub(super) fn is_piece(text: &str) -> bool {
    let text = folded(&text.replace(['^', '\\', '$'], ""));
    matches!(text.as_str(), ".e" | ".en" | "env" | "nv")
}

/// Whether a pattern such as `prod.e?v` can match a name that ends in `.env`.
fn ends_like_an_environment(pattern: &str) -> bool {
    let mut ends = pattern.char_indices().map(|(at, _)| &pattern[at..]);
    ends.any(|end| {
        let known = end.chars().filter(|c| *c == '.' || c.is_alphanumeric());
        known.count() > 1 && matches(end, ".env")
    })
}

/// Whether the shell opens a connection when a redirection names this file.
pub(super) fn is_a_connection(path: &str) -> bool {
    ["/dev/tcp/", "/dev/udp/"]
        .iter()
        .any(|device| path.starts_with(device))
}

/// Whether a program starts what stands in this file by itself, when somebody
/// commits or logs in.
pub(super) fn starts_later(path: &str) -> bool {
    let path = at_home(&folded(path));
    let steps = steps(&path);
    let mut pairs = steps.windows(2);
    if pairs.any(|pair| pair[0] == ".git" && matches!(pair[1], "hooks" | "config")) {
        return true;
    }
    let (steps, places) = match below_home(&path, &steps) {
        Some(steps) => (steps, START_AT_HOME),
        None if path.starts_with('/') => (steps.as_slice(), START_ANYWHERE),
        None => return false,
    };
    places.iter().any(|place| {
        let place: Vec<_> = place.split('/').collect();
        steps.starts_with(&place)
    })
}

/// The parts of a word that can be a path, as in `--file=x`, `f=@x`, `a:b` or
/// `-fx`.
fn values(word: &str) -> impl Iterator<Item = &str> {
    let parts = word.split(['=', ',', '@', '<', '>', ':']);
    parts.flat_map(|part| {
        let behind = part.strip_prefix('-').and_then(|part| part.get(1..));
        std::iter::once(part.trim_start_matches('-')).chain(behind)
    })
}

fn is_wild(c: char) -> bool {
    matches!(c, '*' | '?' | '[' | ']' | UNKNOWN)
}

/// Whether these steps, with a pattern in one of them, can be this place.
fn stand_for(steps: &[&str], place: &[&str], used: Use) -> bool {
    // A star alone names everything and therefore nothing.
    let says_something =
        |step: &&str| step.starts_with('.') || step.contains(char::is_alphanumeric);
    let open = steps.iter().any(|step| step.contains(is_wild));
    open && steps.iter().any(says_something) && lead_to(steps, place, used)
}

/// Whether the last step of a path, which can be a pattern, stands for a file
/// with this name.
pub(super) fn can_be(path: &str, name: &str) -> bool {
    matches(&super::name(path), name)
}

/// Whether these steps match the first ones of a place, or all of them.
fn lead_to(steps: &[&str], place: &[&str], used: Use) -> bool {
    steps.iter().zip(place).all(|(step, name)| {
        let hides = name.starts_with('.') && step.starts_with(['*', '?']);
        (used == Use::Found || !hides) && matches(step, name)
    })
}

/// Whether a pattern of the shell matches this name.
pub(super) fn matches(pattern: &str, name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    // How much of the name the pattern can cover so far.
    let mut covered = vec![false; name.len() + 1];
    covered[0] = true;
    let mut rest = pattern.chars();
    while let Some(sign) = rest.next() {
        if matches!(sign, '*' | UNKNOWN) {
            let mut reached = false;
            for place in &mut covered {
                reached |= *place;
                *place = reached;
            }
            continue;
        }
        let set = (sign == '[').then(|| set_of(rest.as_str())).flatten();
        if let Some((_, after)) = set {
            rest = after.chars();
        }
        let fits = |c: char| match set {
            Some((set, _)) => in_set(set, c),
            None => sign == '?' || sign == c,
        };
        let mut next = vec![false; name.len() + 1];
        for (at, c) in name.iter().enumerate() {
            next[at + 1] = covered[at] && fits(*c);
        }
        covered = next;
    }
    covered[name.len()]
}

/// The signs up to the closing bracket, and what stands behind it. A bracket at
/// the very beginning is one of the signs, and `[:alpha:]` has its own ones.
fn set_of(rest: &str) -> Option<(&str, &str)> {
    let mut at = usize::from(rest.starts_with(['!', '^']));
    at += usize::from(rest[at..].starts_with(']'));
    loop {
        at += rest[at..].find(['[', ']'])?;
        if rest[at..].starts_with(']') {
            return Some((&rest[..at], &rest[at + 1..]));
        }
        let class = CLASSES.iter().find_map(|(start, end)| {
            let inside = rest[at..].strip_prefix(start)?;
            Some(start.len() + inside.find(end)? + end.len())
        });
        at += class.unwrap_or(1);
    }
}

/// Names for many signs between the brackets of a pattern
const CLASSES: &[(&str, &str)] = &[("[:", ":]"), ("[.", ".]"), ("[=", "=]")];

/// `abc`, `a-z` and `!a` between square brackets. A name for many signs can
/// stand for each of them.
fn in_set(set: &str, sign: char) -> bool {
    if CLASSES.iter().any(|(start, _)| set.contains(start)) {
        return true;
    }
    let without = set.strip_prefix(['!', '^']);
    let signs: Vec<char> = without.unwrap_or(set).chars().collect();
    let mut ranges = signs.windows(3);
    let inside =
        signs.contains(&sign) || ranges.any(|w| w[1] == '-' && (w[0]..=w[2]).contains(&sign));
    inside != without.is_some()
}

/// The pattern with the signs that `[:alpha:]` and the like can stand for.
fn without_classes(pattern: &str) -> String {
    let mut parts = pattern.split("[:");
    let mut all = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        match part.split_once(":]") {
            Some((_, rest)) => all.push_str(&format!("a-z0-9._{rest}")),
            None => all.push_str(&format!("[:{part}")),
        }
    }
    all
}

/// The path with `~` for the home folder.
fn at_home(path: &str) -> String {
    let home = crate::tools::home().ok();
    let home = home.as_deref().and_then(|home| home.to_str()).map(folded);
    home.and_then(|home| path.strip_prefix(&home).map(|rest| format!("~{rest}")))
        .unwrap_or_else(|| path.to_owned())
}

/// The text in small letters. The file system of macOS takes some more signs
/// for the same letters.
fn folded(text: &str) -> String {
    let mut all = String::with_capacity(text.len());
    for sign in text.chars() {
        match sign {
            'ſ' => all.push('s'),
            'ß' | 'ẞ' => all.push_str("ss"),
            'ﬁ' => all.push_str("fi"),
            'ﬅ' | 'ﬆ' => all.push_str("st"),
            _ => all.extend(sign.to_lowercase()),
        }
    }
    all
}

/// The words that a shell makes of `{a,b}`. A range such as `{a..z}` can stand
/// for anything.
pub(super) fn alternatives(text: &str) -> Vec<String> {
    let mut done = Vec::new();
    let mut open = vec![text.to_owned()];
    while let Some(text) = open.pop() {
        let Some((start, end)) = braces(&text) else {
            done.push(text);
            continue;
        };
        let (before, inside, after) = (&text[..start], &text[start + 1..end], &text[end + 1..]);
        let few = done.len() + open.len() + inside.matches(',').count() < MANY;
        let parts: Vec<&str> = match inside.contains(',') && few {
            true => inside.rsplit(',').collect(),
            false => vec!["\u{1a}"],
        };
        open.extend(parts.iter().map(|part| format!("{before}{part}{after}")));
    }
    done
}

/// The innermost pair of braces that stands for several texts.
fn braces(text: &str) -> Option<(usize, usize)> {
    text.match_indices('}').find_map(|(end, _)| {
        let start = text[..end].rfind('{')?;
        let inside = &text[start + 1..end];
        (inside.contains(',') || inside.contains("..")).then_some((start, end))
    })
}

/// The text with the signs that `\x2e`, `\u002e`, `\56` or `\n` stand for.
pub(super) fn decoded(text: &str) -> String {
    let mut all = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        all.push_str(before);
        let (sign, length) = escape(after);
        all.extend(sign);
        rest = &after[length..];
    }
    all + rest
}

/// The sign that an escape stands for, and how much of the text it takes.
fn escape(text: &str) -> (Option<char>, usize) {
    let Some(first) = text.chars().next() else {
        return (None, 0);
    };
    let number = |from: usize, most: usize, radix: u32| {
        let digits = text[from..].chars().take(most);
        let end = from + digits.take_while(|c| c.is_digit(radix)).count();
        let value = u32::from_str_radix(&text[from..end], radix).ok()?;
        let sign = char::from_u32(value).filter(|c| !c.is_control() || c.is_whitespace());
        Some((Some(sign.unwrap_or(UNKNOWN)), end))
    };
    let coded = match first {
        'x' => number(1, 2, 16),
        'u' if text[1..].starts_with('{') => number(2, 6, 16).map(|(sign, end)| {
            let closed = text[end..].starts_with('}');
            (sign, end + usize::from(closed))
        }),
        'u' => number(1, 4, 16),
        'U' => number(1, 8, 16),
        '0'..='7' => number(0, 4, 8),
        _ => None,
    };
    let plain = match first {
        'n' | 'r' => '\n',
        't' => '\t',
        other => other,
    };
    coded.unwrap_or((Some(plain), first.len_utf8()))
}

/// The text with the signs that `%2e` and the like stand for in an address.
fn percent_decoded(text: &str) -> String {
    let mut all = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('%') {
        all.push_str(before);
        let code = after
            .get(..2)
            .and_then(|code| u8::from_str_radix(code, 16).ok())
            .filter(|code| code.is_ascii_graphic() || *code == b' ');
        all.push(code.map_or('%', char::from));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    all + rest
}

/// Refuse a word that addresses a port of this host.
pub(super) fn port(word: &str) -> Result<(), Refusal> {
    let device = ["/dev/tcp/", "/dev/udp/"]
        .iter()
        .find_map(|device| word.strip_prefix(device))
        .and_then(|address| address.split('/').nth(1));
    let taken = word.split(':').skip(1).chain(device).any(|rest| {
        let digits = rest.trim_start();
        let end = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        digits[..end].parse().is_ok_and(reserved)
    });
    match taken {
        true => Err(Rule::QuorumPort.on(word)),
        false => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(text: &str) -> Option<Rule> {
        named_in(text).map(|refused| refused.rule)
    }

    #[test]
    fn a_pattern_matches_what_any_shell_reads_in_it() {
        for (pattern, name) in [
            ("a*c", "abbc"),
            ("a?c", "abc"),
            ("a[bx]c", "abc"),
            ("a[a-c]c", "abc"),
            ("a[!x]c", "abc"),
            ("a[]b]c", "abc"),
            ("a[!]x]c", "abc"),
            ("a[[:alpha:]]c", "abc"),
            ("a[[:alpha:][:digit:]_]c", "abc"),
            ("a[[.b.]x]c", "abc"),
            ("a[b", "a[b"),
            ("a[]", "a[]"),
        ] {
            assert!(matches(pattern, name), "{pattern}");
        }
        for (pattern, name) in [
            ("a?c", "ac"),
            ("a[bx]c", "acc"),
            ("a[!b]c", "abc"),
            ("a[]b]c", "abd"),
            ("a[]b]c", "abbc"),
            ("a[[:alpha:]]c", "bbc"),
            ("a[[:alpha:]]c", "abbc"),
            ("a*c", "abcd"),
        ] {
            assert!(!matches(pattern, name), "{pattern}");
        }
    }

    #[test]
    fn every_spelling_of_a_closed_place_is_found() {
        for text in [
            ".env",
            "./app/.env.local",
            ".ENV",
            ".e\"n\"v",
            ".e\\nv",
            "\\x2eenv",
            "'\\u002eenv'",
            "'\\u{2e}env'",
            "'\\56env'",
            "file:///x/%2eenv",
            ".{env,x}",
            "{cat,.e{n,m}v}",
            "--file=.env",
            "-f.env",
            "-rf.envrc",
            "f=@.env",
            "-d@.env",
            "a,.env",
            "HEAD:.env",
            "open('.env').read()",
            "app/prod.env/",
            "x/../.env/.",
            ".env*",
            "*.env",
        ] {
            assert_eq!(rule(text), Some(Rule::Secret), "{text}");
        }
        let home = crate::tools::home().unwrap();
        for text in [
            "~/.ssh/config",
            "/home/x/.aws/credentials",
            "~/.\u{17f}\u{17f}h/config",
            "~/.\u{df}h/config",
            "~/.con\u{fb01}g/gh/hosts.yml",
            "~/.config/x/../gh/hosts.yml",
            "-iid_rsa",
            "-i~/.ssh/x",
            "\\n.ssh/x",
            "$HOME/.npmrc",
            &format!("{}/.npmrc", home.display()),
            "/proc/12/environ",
            "host:.gnupg",
        ] {
            assert_eq!(rule(text), Some(Rule::Login), "{text}");
        }
        for text in [
            "~/Library/Application\\ Support/Quorum/x",
            "~/Library/Application%20Support/Quorum/x",
            "join('Application Support', 'Quorum')",
            "~/.quorum-native-deploy/x",
        ] {
            assert_eq!(rule(text), Some(Rule::QuorumData), "{text}");
        }
    }

    #[test]
    fn ordinary_names_are_open() {
        for text in [
            ".env.example",
            "process.env.HOME process.env import.meta.env",
            "src/environment.ts env .npmrc x/.npmrc",
            "id_rsa.pub keys/id_ed25519.pub",
            "src/{a,b}.ts",
            "100% done",
            "/proc/cpuinfo",
            "crates/quorum-native ./quorum-native",
        ] {
            assert_eq!(rule(text), None, "{text}");
        }
    }

    #[test]
    fn a_pattern_can_stand_for_a_closed_place() {
        let unknown = |text: &str| text.replace('_', "\u{1a}");
        for word in [
            ".*",
            ".e*",
            ".git*",
            ".??v",
            ".[a-f]*",
            ".[!x]nv",
            ".en[uv]",
            "id_*",
            "id_rs?",
            "x=@.e*",
            "~/.s*/config",
            "~/.config/*/hosts.yml",
            "~/library/app*/quo*/x",
        ] {
            assert!(is_doubtful(word, Use::Key), "{word}");
        }
        for word in ["_nv", ".e_", "a/._", "a/__", ".con_/gh/x"] {
            assert!(is_doubtful(&unknown(word), Use::Key), "{word}");
        }
        for word in [
            "*",
            "*.*",
            "*.ts",
            "src/**/x-*.js",
            ".x*",
            "[a-z]*.md",
            "*ts",
            "*/*/x",
        ] {
            assert!(!is_doubtful(word, Use::Content), "{word}");
        }
        for word in ["_", "_/_", "_.ts", "_._", "a/_/x.js", "_/src", "__.js"] {
            assert!(!is_doubtful(&unknown(word), Use::Key), "{word}");
        }
        for (word, found) in [
            ("*nv", true),
            ("*env*", true),
            ("*", false),
            ("*.js", false),
        ] {
            assert_eq!(is_doubtful(word, Use::Found), found, "{word}");
        }
    }

    #[test]
    fn a_name_tells_that_a_file_holds_a_secret() {
        for word in [
            "certs/*.pem",
            "f=@credentials.json",
            "prod.tfvars",
            "token.json*",
        ] {
            assert!(holds_secret(word), "{word}");
        }
        for word in ["*.json", "certs/readme.md", "src/token.ts", "*"] {
            assert!(!holds_secret(word), "{word}");
        }
    }
}
