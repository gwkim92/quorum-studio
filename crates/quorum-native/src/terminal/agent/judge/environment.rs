//! The settings with which an agent was started. The keys that it works with
//! can be among them, so a command that shows them is a question.
use super::places::decoded;
use super::roles::Language;
use super::values::names_login;
use crate::accounts::HOST_LOGINS;

/// Words with which a text says that it is about a login.
const LOGINS: &[&str] = &[
    "api-key",
    "api_key",
    "apikey",
    "authorization",
    "bearer ",
    "credential",
    "passwd",
    "password",
    "secret",
    "token",
];
/// Actions of other programs that show settings.
const SHOW: &[&str] = &[
    "env",
    "getenv",
    "inspect",
    "printenv",
    "show-environment",
    "showenv",
];
/// Where code finds these settings.
const IN_JAVASCRIPT: &[&str] = &["Bun.env", "Deno.env", "import.meta.env", "process.env"];
const IN_FILTERS: &[&str] = &["$ENV", "env", "strenv"];
const ELSEWHERE: &[&str] = &[
    "ENV", "ENVIRON", "GLOBALS", "_ENV", "_SERVER", "environ", "environb", "getenv", "getenvb",
    "phpinfo",
];
/// What stands in front of the name of a single setting.
const ONE: &[&str] = &[
    ".fetch(",
    ".get(",
    ".has(",
    ".pop(",
    ".setdefault(",
    "(",
    "[",
    "{",
];

/// These are folders and no passwords.
const FOLDERS: &[&str] = &["OLDPWD", "PWD"];

/// Whether this part of a word, as it stands between the braces of a variable,
/// shows a login that comes from outside of the text.
pub(super) fn shows_login(variable: &str, is_harmless: impl Fn(&str) -> bool) -> bool {
    let end = variable.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let (name, change) = variable.split_at(end.unwrap_or(variable.len()));
    // `${A:+b}` only tells whether there is a value.
    let only_tells = change.trim_start_matches(':').starts_with('+');
    !only_tells && names_login(name) && !FOLDERS.contains(&name) && !is_harmless(name)
}

/// Whether a text names a login, whatever it does with it. Those that the host
/// takes away do not count.
pub(super) fn is_about_logins(text: &str) -> bool {
    let sign = |c: char| !c.is_ascii_alphanumeric() && c != '_';
    let plain = decoded(text).replace(['\'', '"'], "");
    let words = plain.split_inclusive(sign);
    let others = words.filter(|word| !HOST_LOGINS.contains(&word.trim_end_matches(sign)));
    let others = others.collect::<String>().to_lowercase();
    LOGINS.iter().any(|word| others.contains(word))
}

/// Whether a word is only the name of such a variable, which a program such as
/// `docker` looks up itself.
pub(super) fn is_login(word: &str) -> bool {
    let known = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    word.contains('_') && word.chars().all(known) && names_login(word)
}

/// Whether a program can show settings that its own words do not name.
pub(super) fn shows_others(name: &str, args: &[&str]) -> bool {
    let has = |letters: &[char]| {
        let mut short = args.iter().filter_map(|arg| arg.strip_prefix('-'));
        short.any(|rest| !rest.starts_with('-') && rest.contains(letters))
    };
    match name {
        // `env -S 'x y'` starts a command.
        "env" => !has(&['S']) && !args.iter().any(|arg| arg.starts_with("--split")),
        "compgen" => true,
        "declare" | "export" | "readonly" | "typeset" => {
            has(&['n', 'p']) || args.iter().all(|arg| arg.starts_with('-'))
        }
        "local" => has(&['n', 'p']),
        "set" => args.is_empty(),
        "gmake" | "make" => has(&['p']),
        // `ps eww` and `ps -E`, but not `ps -ef`
        "ps" => {
            has(&['E'])
                || args
                    .iter()
                    .any(|arg| !arg.starts_with('-') && arg.contains('e'))
        }
        _ => args.iter().any(|arg| SHOW.contains(arg)),
    }
}

/// Whether a single setting can be a login, as `STRIPE_KEY` is.
fn is_closed(name: &str) -> bool {
    let login = names_login(name) || name.to_ascii_uppercase().ends_with("KEY");
    login && !FOLDERS.contains(&name)
}

/// The same for a text that a shell could read. Other languages have variables
/// with a small name, which come from somewhere else.
pub(super) fn login_named_in(text: &str, is_harmless: impl Fn(&str) -> bool) -> bool {
    text.split('$').skip(1).any(|part| {
        let part = match part.strip_prefix('{') {
            Some(inside) => inside.split('}').next().unwrap_or_default(),
            None => {
                let end = part.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
                &part[..end.unwrap_or(part.len())]
            }
        };
        !part.contains(|c: char| c.is_ascii_lowercase()) && shows_login(part, &is_harmless)
    })
}

/// Whether `printenv` shows more than single settings that are no login.
pub(super) fn printed(args: &[&str]) -> bool {
    let mut names = args.iter().filter(|arg| !arg.starts_with('-')).peekable();
    let known = |name: &&str| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    names.peek().is_none() || names.any(|name| is_closed(name) || !known(name))
}

/// Whether code reads more than single settings that are no login from outside.
pub(super) fn read_by_code(
    language: Language,
    text: &str,
    is_harmless: impl Fn(&str) -> bool,
) -> bool {
    let code = without_blanks(text);
    let places = match language {
        Language::Script => IN_JAVASCRIPT,
        Language::Filter => IN_FILTERS,
        _ => ELSEWHERE,
    };
    let uses = places.iter().flat_map(|place| behind(&code, place));
    // `.env`, `{env: 1}` and `"env"` are parts of the data.
    let of_data = |(before, rest): &(&str, &str)| {
        before.ends_with(['.', '"']) || rest.starts_with([':', '}', '"'])
    };
    let mut uses = uses.filter(|place| language != Language::Filter || !of_data(place));
    uses.any(|(_, rest)| match single(rest, language) {
        Some(name) => is_closed(name) && !is_harmless(name),
        None => true,
    })
}

/// Whether a string is the name under which a program finds all settings.
pub(super) fn is_all(language: Language, text: &str) -> bool {
    language != Language::Script && ELSEWHERE.contains(&text)
}

/// Whether code could reach the settings on another way, as in
/// `const {env} = process`.
pub(super) fn reached_by_code(language: Language, text: &str) -> bool {
    let code = without_blanks(text);
    let known = IN_JAVASCRIPT
        .iter()
        .map(|place| behind(&code, place).count());
    language == Language::Script && behind(&code, "env").count() > known.sum()
}

/// Whether a program reads such settings from the files of the project before
/// it runs its code.
pub(super) fn loads_files(name: &str, words: &[&str]) -> bool {
    let loads = name == "bun" || words.iter().any(|word| word.starts_with("--env"));
    let reads = |word: &&str| {
        let mut places = IN_JAVASCRIPT.iter();
        places.any(|place| word.contains(place))
    };
    loads && words.iter().any(reads)
}

/// The code without blanks beside its signs, so that `a . b [ c ]` is `a.b[c]`.
fn without_blanks(text: &str) -> String {
    let mut all = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        let part_of_a_name = |c: char| c.is_alphanumeric() || c == '_';
        if all.ends_with(part_of_a_name) && word.starts_with(part_of_a_name) {
            all.push(' ');
        }
        all.push_str(word);
    }
    all
}

/// The code before and behind each use of this name.
fn behind<'a>(code: &'a str, name: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let part_of_a_name = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(name).filter_map(move |(at, _)| {
        let (before, rest) = (&code[..at], &code[at + name.len()..]);
        // `$_ENV` belongs to PHP, `NODE_ENV` is the name of a setting.
        let longer = before.ends_with(part_of_a_name) && !before.ends_with("$_");
        (!longer && !rest.starts_with(part_of_a_name)).then_some((before, rest))
    })
}

/// The name of the only setting that the code takes here.
fn single(rest: &str, language: Language) -> Option<&str> {
    let rest = rest.trim_start_matches('?');
    let inside = ONE.iter().find_map(|start| rest.strip_prefix(start));
    // `$ENV{A}` and `env(A)` need no quotes.
    let bare = rest.starts_with('{') || language == Language::Filter;
    let name = match inside {
        Some(inside) if bare => inside.trim_start_matches(['\'', '"']),
        Some(inside) => inside.strip_prefix(['\'', '"', '`'])?,
        None if matches!(language, Language::Script | Language::Filter) => {
            rest.strip_prefix('.')?
        }
        None => return None,
    };
    let end = name.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let (name, after) = name.split_at(end.unwrap_or(name.len()));
    (!name.is_empty() && !after.starts_with('(')).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_is_told_from_other_settings() {
        for shown in ["OPENAI_API_KEY", "DB_PASSWORD", "GITHUB_TOKEN:-x", "TOKEN"] {
            assert!(shows_login(shown, |_| false), "{shown}");
            assert!(!shows_login(shown, |_| true), "{shown}");
        }
        for harmless in [
            "PATH",
            "PWD",
            "#API_KEY",
            "API_KEY:+set",
            "API_KEY+x",
            "1",
            "KEYS",
        ] {
            assert!(!shows_login(harmless, |_| false), "{harmless}");
        }
        assert!(login_named_in("curl -u $API_KEY: x", |_| false));
        assert!(login_named_in("a ${API_KEY} b", |_| false));
        for text in [
            "$password = $_POST['x'];",
            "$PATH",
            "API_KEY",
            "${#API_KEY}",
        ] {
            assert!(!login_named_in(text, |_| false), "{text}");
        }
        assert!(printed(&[]) && printed(&["-0"]) && printed(&["PATH", "API_KEY"]));
        assert!(printed(&["STRIPE_KEY"]) && !printed(&["PATH"]) && !printed(&["PWD", "HOME"]));
    }

    #[test]
    fn code_reads_single_settings_or_all() {
        use Language::{Awk, Filter, General, Script};
        for (language, text) in [
            (Script, "console.log(process.env)"),
            (Script, "console.log(process . env)"),
            (Script, "x = {...process.env, A: 1}"),
            (Script, "process.env[k]"),
            (Script, "process.env.OPENAI_API_KEY"),
            (Script, "process.env?.OPENAI_API_KEY"),
            (Script, "process.env['OPENAI_API_KEY']"),
            (Script, "Deno.env.toObject()"),
            (General, "print(os.environ)"),
            (General, "dict(os.environ.items())"),
            (General, "os.environ['DB_PASSWORD']"),
            (General, "os.getenv(\"DB_PASSWORD\")"),
            (General, "puts ENV.to_h"),
            (General, "print %ENV"),
            (General, "print $ENV{API_KEY}"),
            (General, "print_r($_SERVER);"),
            (Awk, "BEGIN{for (k in ENVIRON) print ENVIRON[k]}"),
            (Awk, "BEGIN{print ENVIRON[\"API_KEY\"]}"),
            (Filter, "env"),
            (Filter, "$ENV | keys"),
            (Filter, "{a: env.API_KEY}"),
            (Filter, ".a = strenv(API_KEY)"),
        ] {
            assert!(read_by_code(language, text, |_| false), "{text}");
        }
        for (language, text) in [
            (Script, "console.log(process.env.HOME)"),
            (Script, "process.env['NODE_ENV'] === 'test'"),
            (Script, "Deno.env.get('HOME')"),
            (Script, "const ENV = 1"),
            (General, "os.environ['HOME']"),
            (General, "os.environ.get(\"PORT\", 3000)"),
            (General, "os.getenv('HOME')"),
            (General, "puts ENV['RAILS_ENV']"),
            (General, "print $ENV{HOME}"),
            (General, "echo $_SERVER['argv'][1];"),
            (Awk, "{print ENVIRON[\"HOME\"]}"),
            (Filter, ".env.production, .\"env\", {env: 1}, {env}"),
            (Filter, "select(.name == \"env\")"),
            (Filter, ".a = env(PORT) | .b = env.HOME"),
        ] {
            assert!(!read_by_code(language, text, |_| false), "{text}");
        }
        for text in [
            "const {env} = process",
            "process['env'].A",
            "const p = process; p.env.A",
        ] {
            assert!(reached_by_code(Script, text), "{text}");
        }
        assert!(!reached_by_code(Script, "process.env.A + environment"));
    }

    #[test]
    fn a_program_shows_its_settings_or_starts_another_one() {
        for shown in [
            "env",
            "export -p",
            "export",
            "declare -x",
            "typeset -n y=A",
            "set",
            "ps eww",
            "ps -wwE",
            "make -pn",
            "docker inspect web",
            "npm run env",
        ] {
            let words: Vec<_> = shown.split(' ').collect();
            assert!(shows_others(words[0], &words[1..]), "{shown}");
        }
        for other in [
            "export A=1",
            "export A",
            "local a",
            "set -e",
            "ps aux",
            "ps -ef",
            "make test",
            "docker ps",
            "npm run env:check",
            "env -S ls",
        ] {
            let words: Vec<_> = other.split(' ').collect();
            assert!(!shows_others(words[0], &words[1..]), "{other}");
        }
        assert!(is_login("DB_PASSWORD") && !is_login("password") && !is_login("NODE_ENV"));
    }
}
