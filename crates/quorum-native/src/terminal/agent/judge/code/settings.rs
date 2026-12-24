//! Ways in which a small program reaches the settings of the agent without
//! naming a single one, such as `const {env} = process`.
use super::super::roles::Language;
use super::known::Program;

/// What everybody may know about a running program. A single setting behind
/// `env` is looked at by its name.
const PLAIN: &[&str] = &[
    "abort",
    "arch",
    "argv",
    "argv0",
    "chdir",
    "cpuUsage",
    "cwd",
    "emitWarning",
    "env",
    "execArgv",
    "execPath",
    "exit",
    "exitCode",
    "features",
    "geteuid",
    "getgid",
    "getuid",
    "hrtime",
    "kill",
    "memoryUsage",
    "nextTick",
    "off",
    "on",
    "once",
    "pid",
    "platform",
    "ppid",
    "release",
    "removeAllListeners",
    "resourceUsage",
    "stderr",
    "stdin",
    "stdout",
    "title",
    "umask",
    "uptime",
    "version",
    "versions",
];
/// The object that holds everything else
const GLOBAL: &[&str] = &["global", "globalThis", "self", "this", "window"];

pub(super) fn are_reached(program: &Program) -> bool {
    let tokens = &program.tokens;
    (0..tokens.len()).any(|at| match (program.language, tokens.word(at)) {
        (Language::Script, Some("process")) => !is_plain_use(program, at),
        (Language::Script, Some("Bun" | "Deno")) => {
            let named = ["const", "let", "typeof", "var"];
            let before = at.checked_sub(1).and_then(|at| tokens.word(at));
            let own = tokens.gives(at + 1) || before.is_some_and(|word| named.contains(&word));
            !own && !tokens.is(at + 1, '.')
        }
        (Language::Script, Some("global" | "globalThis")) => {
            [",", ")", "["].iter().any(|sign| tokens.are(at + 1, sign))
        }
        (Language::Script, None) => is_loaded(program, at),
        (Language::Python, Some("os" | "posix")) => shows_all(program, at),
        _ => false,
    })
}

/// Whether `process` is the name of something else here, or gives away only
/// what everybody may know.
fn is_plain_use(program: &Program, at: usize) -> bool {
    let tokens = &program.tokens;
    let word = |back: usize| at.checked_sub(back).and_then(|at| tokens.word(at));
    let sign = |back: usize, sign: char| at >= back && tokens.is(at - back, sign);
    if sign(1, '.') && !word(2).is_some_and(|object| GLOBAL.contains(&object)) {
        return true;
    }
    let declared = [
        "class", "const", "function", "import", "let", "typeof", "var",
    ];
    if word(1).is_some_and(|before| declared.contains(&before)) {
        return true;
    }
    let next = at + 1;
    let member = [(".", 1), ("?.", 2)].into_iter();
    let member = member.filter(|(signs, _)| tokens.are(next, signs));
    if let Some(name) = member
        .filter_map(|(_, length)| tokens.word(next + length))
        .next()
    {
        return PLAIN.contains(&name) && (name != "env" || tokens.is(next, '.'));
    }
    let key = tokens.is(next, ':') && (sign(1, '{') || sign(1, ','));
    let parameter = tokens.are(next, "=>") || tokens.are(next, ")=>");
    let compared = ["==", "!=", "&&"]
        .iter()
        .any(|signs| tokens.are(next, signs));
    key || parameter || compared || tokens.is(next, '(') || tokens.gives(next)
}

/// Whether the program loads `process` as a library and names it otherwise.
fn is_loaded(program: &Program, at: usize) -> bool {
    let tokens = &program.tokens;
    let Some(text) = tokens.text(at) else {
        return false;
    };
    if !matches!(text.text.as_str(), "process" | "node:process") {
        return false;
    }
    let word = |back: usize| at.checked_sub(back).and_then(|at| tokens.word(at));
    let sign = |back: usize, sign: char| at >= back && tokens.is(at - back, sign);
    if word(1) == Some("from") {
        return word(2) != Some("process") || word(3) != Some("import");
    }
    if sign(1, '(') {
        let same = word(2) == Some("require") && sign(3, '=') && word(4) == Some("process");
        return word(2).is_some() && !same;
    }
    sign(1, '[') && word(2).is_some_and(|object| GLOBAL.contains(&object))
}

/// `vars(os)`, `os.__dict__` and `getattr(os, x)`
fn shows_all(program: &Program, at: usize) -> bool {
    let tokens = &program.tokens;
    if tokens.is(at + 1, '.') {
        return tokens.word(at + 2) == Some("__dict__");
    }
    let open = tokens.outer(at).filter(|open| tokens.is(*open, '('));
    let user = open.and_then(|open| tokens.word(open.checked_sub(1)?));
    match user {
        Some("getmembers" | "vars") => true,
        Some("getattr") => tokens
            .text(at + 2)
            .is_none_or(|name| !name.names.is_empty()),
        _ => false,
    }
}
