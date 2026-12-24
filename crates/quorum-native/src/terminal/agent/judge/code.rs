//! Small programs inside of a command: the code of an interpreter, and the
//! programs of `sed`, `awk` and `jq`.
use super::super::refusal::Rule;
use super::environment;
use super::places::{self, Use};
use super::programs::Judge;
use super::roles::Language;
use super::shell::UNKNOWN;
use super::{Checked, Output, reserved};

/// Words that start another program or run code that the text does not show.
const STARTS: &[&str] = &[
    "Function",
    "Kernel",
    "Open3",
    "Popen",
    "Worker",
    "child_process",
    "compile",
    "ctypes",
    "dlopen",
    "eval",
    "exec",
    "execFile",
    "execFileSync",
    "execSync",
    "importlib",
    "passthru",
    "pcntl_exec",
    "popen",
    "proc_open",
    "pty",
    "qx",
    "runInContext",
    "runInNewContext",
    "runInThisContext",
    "shell_exec",
    "spawn",
    "spawnSync",
    "subprocess",
    "syscall",
    "system",
    "system2",
    "vm",
    "worker_threads",
    "__import__",
];
/// The same as parts of longer words, and libraries that load secrets.
const STARTS_IN: &[&str] = &[
    "$`",
    "%x(",
    "%x[",
    "%x{",
    ".constructor(",
    ".execl",
    ".execv",
    ".popen",
    ".posix_spawn",
    ".spawn",
    ".system(",
    "Bun.$",
    "Deno.Command",
    "Deno.run",
    "Binding(",
    "NSTask",
    "do shell script",
    "doShellScript",
    "dotenv",
    "process.binding",
    "quit app",
    "subprocess",
    "tell app",
];
/// Signs that a program opens files.
const OPENS: &[&str] = &[
    "<>",
    "ARGV",
    "Bun.file",
    "Deno.",
    "Dir.",
    "File.",
    "IO.",
    "Path(",
    "copy",
    "dofile",
    "file(",
    "file_",
    "fs.",
    "fs/promises",
    "glob",
    "import(",
    "include",
    "linecache",
    "listdir",
    "loadfile",
    "open",
    "read",
    "require(",
    "scandir",
    "shutil",
    "walk(",
];
/// Signs that a program goes through all files of a folder.
const LISTS: &[&str] = &[
    "Dir.", "dir(", "glob", "iterdir", "listdir", "readdir", "walk(",
];
/// Words that make text out of something else, or quote it without quotes.
const BUILDS: &[&str] = &[
    "atob",
    "bytearray",
    "bytes",
    "chr",
    "pack",
    "q",
    "qq",
    "qw",
    "unescape",
];
/// The same as parts of longer words. A quote stands for a string.
const BUILDS_IN: &[&str] = &[
    "\".replace(",
    "\".slice(",
    "\".substr",
    "\".tr(",
    "\".translate(",
    "\"[",
    "%Q",
    "%q",
    "%w",
    "Buffer.from(",
    "[::-1]",
    "b64decode",
    "fromCharCode",
    "fromCodePoint",
    "fromhex",
    "join(reversed(",
    "reverse().join(",
    "rot13",
    "unhexlify",
];

/// Calls that delete a folder with everything in it.
const DELETES: &[&str] = &[
    "fs.rm(",
    "remove_tree(",
    "rimraf",
    "rm_r(",
    "rm_rf(",
    "rmSync(",
    "rmdirSync(",
    "rmtree(",
];

impl Judge {
    pub(super) fn code(&mut self, language: Language, text: &str) -> Checked {
        match language {
            Language::Script | Language::General => self.program(language, text),
            Language::Sed => self.sed(text),
            Language::Awk => self.awk(text),
            Language::Filter => self.filter(text),
        }
    }

    /// The settings of the agent that this code shows.
    fn settings(&mut self, language: Language, text: &str) {
        let shown = environment::read_by_code(language, text, |name| self.is_harmless(name));
        self.ask_if(shown);
    }

    /// Code of a language that can do everything. Each string can be a path
    /// or a command.
    fn program(&mut self, language: Language, text: &str) -> Checked {
        places::port(text)?;
        for key in ["local-token", "connect-code"] {
            if text.contains(key) {
                return Err(Rule::QuorumData.on(key));
            }
        }
        let Some(parts) = Parts::of(text, language) else {
            self.doubt_if(true);
            return places::named_in(text).map_or(Ok(()), Err);
        };
        let strings = parts.strings.join("\n");
        let comments = parts.comments.clone() + &parts.expressions.join("\n");
        let seen = [&without_members(&parts.code), &comments, &strings];
        if let Some(refused) = seen.into_iter().find_map(|text| places::named_in(text)) {
            return Err(refused);
        }
        let opens = has(text, &[], OPENS);
        let mut numbers = words(&parts.code).filter_map(|word| word.parse().ok());
        self.ask_if(numbers.any(reserved));
        for string in &parts.strings {
            places::port(string)?;
            self.doubt_if(places::is_doubtful(string, Use::Content));
            if opens {
                self.file(string, Use::Content)?;
            }
            self.maybe_a_command(string)?;
        }
        self.doubt_if(text.contains(UNKNOWN) || is_hidden(&parts, language, opens));
        self.doubt_if(has(&parts.code, &[], DELETES));
        self.settings(language, text);
        let about_logins = self.scene.about_logins;
        self.ask_if(about_logins && environment::reached_by_code(language, text));
        Ok(())
    }

    fn sed(&mut self, text: &str) -> Checked {
        let Some(steps) = Steps::of(text) else {
            self.doubt_if(true);
            return places::named_in(text).map_or(Ok(()), Err);
        };
        for file in &steps.files {
            self.file(file, Use::Content)?;
        }
        for command in &steps.commands {
            self.nested(command, Output::Shown)?;
        }
        self.doubt_if(!steps.commands.is_empty());
        Ok(())
    }

    /// The strings of `awk` are only text until it opens a file or starts a
    /// program.
    fn awk(&mut self, text: &str) -> Checked {
        self.settings(Language::Awk, text);
        let Some(parts) = Parts::of(text, Language::Awk) else {
            self.doubt_if(true);
            return places::named_in(text).map_or(Ok(()), Err);
        };
        let code = parts.code.replace("||", "");
        let starts = code.contains('|') || words(&code).any(|word| word == "system");
        let reads = ["getline", "ARGV", "@include", "@load"];
        let reads = reads.iter().any(|word| code.contains(word));
        let writes = code.replace(' ', "").contains(">\"");
        if !(starts || reads || writes) {
            return Ok(());
        }
        let strings = &parts.strings;
        if let Some(refused) = places::named_in(&strings.join("\n")) {
            return Err(refused);
        }
        for string in strings {
            self.file(string, Use::Content)?;
            self.maybe_a_command(string)?;
        }
        self.doubt_if(starts || reads || places::named_in(&parts.joined()).is_some());
        Ok(())
    }

    /// The filters of `jq` only change data, apart from some that open files.
    fn filter(&mut self, text: &str) -> Checked {
        self.settings(Language::Filter, text);
        let opens = |word| matches!(word, "import" | "include" | "load" | "load_str" | "strload");
        match words(text).any(opens) {
            true => self.file(text, Use::Content),
            false => Ok(()),
        }
    }
}

/// Whether a program does something that its text does not tell: it starts
/// another one, or it puts together the name of what it opens.
fn is_hidden(parts: &Parts, language: Language, opens: bool) -> bool {
    let code = parts.code.replace(".system()", "");
    let joined = parts.joined();
    // `require('node:child_process')` and `getattr(os, 'sys' + 'tem')`
    let names = |text: &str| {
        let name = text.strip_prefix("node:").unwrap_or(text);
        STARTS.contains(&name) || name.starts_with("dotenv")
    };
    let named = parts.strings.iter().any(|text| names(text)) || joined.lines().any(names);
    let starts = named || has(&code, STARTS, STARTS_IN);
    // `open("ls |")` and backticks start a program in some languages.
    let pipes = |string: &String| string.starts_with('|') || string.ends_with('|');
    let pipes = opens && parts.strings.iter().any(pipes);
    let starts = starts || language == Language::General && (parts.runs || pipes);
    let builds = has(&code, BUILDS, BUILDS_IN) || places::named_in(&joined).is_some();
    let mut patterns = code.split(|c: char| c.is_whitespace() || "()<>;,".contains(c));
    let patterns = patterns
        .any(|word| word.starts_with(['.', '/', '~']) && places::is_doubtful(word, Use::Content));
    let mut texts = parts.strings.iter().chain(&parts.expressions);
    let chooses = has(&code, &[], LISTS) && texts.any(|text| places::is_piece(text));
    starts || patterns || opens && (builds || chooses)
}

fn has(text: &str, whole: &[&str], parts: &[&str]) -> bool {
    words(text).any(|word| whole.contains(&word)) || parts.iter().any(|part| text.contains(part))
}

/// The names in a program. Of `re.compile` it is only the first.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let names = text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.'));
    names.filter_map(|name| name.split('.').next())
}

/// The code without the members of an object that are called `env`.
fn without_members(code: &str) -> String {
    let mut all = String::with_capacity(code.len());
    for part in code.split_inclusive(".env") {
        let name = part.strip_suffix(".env").unwrap_or(part);
        let member = name.ends_with(|c: char| c.is_alphanumeric() || "_$)]?".contains(c));
        all.push_str(if member { name } else { part });
    }
    all
}

/// The strings of a program and the code around them.
#[derive(Default)]
struct Parts {
    /// A sign stands for each part that only the running program knows.
    strings: Vec<String>,
    /// The strings of one list as one text.
    lists: Vec<String>,
    /// The code with a quote in the place of each string.
    code: String,
    comments: String,
    /// What stands between slashes.
    expressions: Vec<String>,
    /// Backticks, which start a program in some languages.
    runs: bool,
}

impl Parts {
    /// None if a string stays open.
    fn of(text: &str, language: Language) -> Option<Self> {
        let signs: Vec<char> = text.chars().collect();
        let mut parts = Self::default();
        let mut at = 0;
        while let Some(sign) = signs.get(at) {
            if let Some(end) = parts.comment(&signs, at, language) {
                parts.comments.extend(&signs[at..end]);
                parts.comments.push('\n');
                parts.code.push(' ');
                at = end;
            } else if let Some(end) = parts.expression(&signs, at, language) {
                parts.expressions.push(signs[at + 1..end].iter().collect());
                parts.code.push('0');
                at = end + 1;
            } else if matches!(sign, '\'' | '"' | '`') {
                let end = closing(&signs, at)?;
                parts.string(&signs[at..end], &signs[end + 1..]);
                at = end + 1;
            } else {
                parts.code.push(*sign);
                at += 1;
            }
        }
        Some(parts)
    }

    /// Where a comment ends that begins at this place.
    fn comment(&self, signs: &[char], at: usize, language: Language) -> Option<usize> {
        let before = self.code.chars().next_back().unwrap_or(' ');
        let begins = before.is_whitespace() || ";{}(),".contains(before);
        let slashes = language == Language::Script && signs[at..].starts_with(&['/', '/']);
        (begins && (signs[at] == '#' || slashes)).then(|| line_end(signs, at))
    }

    /// Where an expression between slashes ends. A quote in it is only a sign.
    fn expression(&self, signs: &[char], at: usize, language: Language) -> Option<usize> {
        let before = self.code.trim_end();
        let begins = before.is_empty() || before.ends_with(|c| "(,=:[!&|?{};~<>+".contains(c));
        let known = matches!(language, Language::Script | Language::Awk);
        let begins = known && begins && signs[at] == '/';
        begins
            .then(|| closing(&signs[..line_end(signs, at)], at))
            .flatten()
    }

    fn string(&mut self, signs: &[char], behind: &[char]) {
        let mut string = filled(&signs[1..]);
        let follows = |sign: &[char]| {
            let code = self.code.trim_end();
            let code = code.strip_suffix(sign).unwrap_or(code);
            code.trim_end().ends_with('"')
        };
        // `'a' + 'b'` and `'a' 'b'` are one string.
        let (joined, listed) = (follows(&['+', '.']), follows(&[',']));
        if !joined && joins_before(&self.code) {
            string.insert(0, UNKNOWN);
        }
        if joins_behind(behind) {
            string.push(UNKNOWN);
        }
        self.runs |= signs[0] == '`';
        self.code.push('"');
        add(&mut self.lists, &string, joined || listed);
        add(&mut self.strings, &string, joined);
    }

    /// What the strings of a list become if the program joins them.
    fn joined(&self) -> String {
        let joins = ["join", "concat", "implode", "reduce"];
        match joins.iter().any(|word| self.code.contains(word)) {
            true => self.lists.join("\n").replace(UNKNOWN, ""),
            false => String::new(),
        }
    }
}

fn add(texts: &mut Vec<String>, text: &str, continues: bool) {
    match texts.last_mut().filter(|_| continues) {
        Some(last) => last.push_str(text),
        None => texts.push(text.to_owned()),
    }
}

fn line_end(signs: &[char], at: usize) -> usize {
    let end = signs[at..].iter().position(|c| *c == '\n');
    end.map_or(signs.len(), |length| at + length)
}

/// Where the text ends that begins with the sign at this place.
fn closing(signs: &[char], start: usize) -> Option<usize> {
    let mut at = start + 1;
    let mut set = false;
    while let Some(sign) = signs.get(at) {
        match sign {
            '\\' => at += 1,
            '[' if signs[start] == '/' => set = true,
            ']' => set = false,
            _ if *sign == signs[start] && !set => return Some(at),
            _ => {}
        }
        at += 1;
    }
    None
}

/// `x + 'a'`, and `$x.'a'` in languages that join with a dot
fn joins_before(code: &str) -> bool {
    let code = code.trim_end();
    code.ends_with('+') || code.ends_with('.') && code.len() > 1
}

fn joins_behind(signs: &[char]) -> bool {
    let mut signs = signs.iter().filter(|c| !c.is_whitespace());
    match (signs.next(), signs.next()) {
        (Some('+'), Some(next)) => !matches!(next, '\'' | '"' | '`'),
        (Some('.'), Some(next)) => matches!(next, '$' | '.'),
        _ => false,
    }
}

/// The text of a string with a sign for each place that is filled in later,
/// such as `${x}`, `#{x}`, `{x}` and `%s`.
fn filled(signs: &[char]) -> String {
    let text = places::decoded(&signs.iter().collect::<String>());
    let mut all = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(['$', '#', '{', '%']) {
        all.push_str(&rest[..at]);
        rest = &rest[at..];
        let length = place_length(rest);
        match length {
            0 => {
                all.extend(rest.chars().next());
                rest = &rest[1..];
            }
            _ => {
                all.push(UNKNOWN);
                rest = &rest[length..];
            }
        }
    }
    all + rest
}

fn place_length(text: &str) -> usize {
    let braces = text.trim_start_matches(['$', '#']);
    let before = text.len() - braces.len();
    if braces.starts_with('{') {
        let end = braces.find('}').map_or(0, |end| before + end + 1);
        let simple = !braces[..end.saturating_sub(before)].contains(['"', ',', ' ']);
        return if before > 0 || simple { end } else { 0 };
    }
    if let Some(name) = text.strip_prefix('$') {
        let end = name.find(|c: char| !c.is_alphanumeric() && c != '_');
        let length = end.unwrap_or(name.len());
        return if length > 0 { length + 1 } else { 0 };
    }
    let format = text.strip_prefix('%').and_then(|rest| rest.chars().next());
    2 * usize::from(format.is_some_and(|c| "scdirvx".contains(c)))
}

/// What a program of `sed` names and starts.
#[derive(Default)]
struct Steps<'a> {
    files: Vec<&'a str>,
    commands: Vec<&'a str>,
    /// It writes other text than it reads.
    changes: bool,
}

pub(super) fn sed_changes(text: &str) -> bool {
    Steps::of(text).is_none_or(|steps| steps.changes || !steps.commands.is_empty())
}

impl<'a> Steps<'a> {
    /// None if the program is not understood to its end.
    fn of(text: &'a str) -> Option<Self> {
        let mut steps = Self::default();
        let mut rest = text;
        loop {
            rest = rest.trim_start_matches([' ', '\t', '\n', ';', '{', '}']);
            if rest.is_empty() {
                return Some(steps);
            }
            rest = without_address(rest)?.trim_start_matches([' ', '!', '{']);
            // A place without a command is no program.
            let command = rest.chars().next()?;
            let after = &rest[command.len_utf8()..];
            let line = after.find('\n').unwrap_or(after.len());
            rest = match command {
                'd' | 'D' | 'g' | 'G' | 'h' | 'H' | 'n' | 'N' | 'p' | 'P' | 'x' | 'z' | '='
                | '}' | 'F' => after,
                'q' | 'Q' | 'l' | 'L' => after.trim_start_matches(|c: char| c.is_ascii_digit()),
                '#' => &after[line..],
                ':' | 'b' | 't' | 'T' => {
                    &after[after.find(['\n', ';', '}']).unwrap_or(after.len())..]
                }
                'a' | 'i' | 'c' => {
                    steps.changes = true;
                    after_text(after)
                }
                'r' | 'R' | 'w' | 'W' => {
                    steps.files.push(after[..line].trim());
                    &after[line..]
                }
                'e' => {
                    steps.commands.push(after[..line].trim());
                    &after[line..]
                }
                's' | 'y' => {
                    steps.changes = true;
                    steps.replacement(command, after)?
                }
                _ => return None,
            };
        }
    }

    /// `/old/new/flags`
    fn replacement(&mut self, command: char, text: &'a str) -> Option<&'a str> {
        let sign = text.chars().next().filter(|c| !matches!(c, '\n' | '\\'))?;
        let old = &text[sign.len_utf8()..];
        let end = closing_sign(old, sign)?;
        let new = &old[end + sign.len_utf8()..];
        let end = closing_sign(new, sign)?;
        let (new, mut rest) = (&new[..end], &new[end + sign.len_utf8()..]);
        while let Some(flag) = rest.chars().next().filter(|_| command == 's') {
            let line = rest.find('\n').unwrap_or(rest.len());
            match flag {
                'g' | 'i' | 'I' | 'm' | 'M' | 'p' | '0'..='9' => {}
                'e' => self.commands.push(new),
                'w' => {
                    self.files.push(rest[1..line].trim());
                    return Some(&rest[line..]);
                }
                _ => break,
            }
            rest = &rest[1..];
        }
        Some(rest)
    }
}

/// The text behind `a`, `i` or `c` reaches to the end of its line, and further
/// after a backslash.
fn after_text(text: &str) -> &str {
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        end += line.len();
        if !line.trim_end_matches('\n').ends_with('\\') {
            break;
        }
    }
    &text[end..]
}

/// The program behind `1,5` or `/a/,/b/`.
fn without_address(text: &str) -> Option<&str> {
    let mut rest = text;
    loop {
        let sign = rest.chars().next();
        rest = match sign {
            Some('0'..='9' | '$' | ',' | '~' | '+' | ' ' | UNKNOWN) => &rest[1..],
            Some('/') => {
                let after = &rest[1..];
                after[closing_sign(after, '/')? + 1..].trim_start_matches(['I', 'M'])
            }
            Some('\\') => {
                let sign = rest[1..].chars().next()?;
                let after = &rest[1 + sign.len_utf8()..];
                &after[closing_sign(after, sign)? + sign.len_utf8()..]
            }
            _ => return Some(rest),
        };
    }
}

/// Where this sign stands without a backslash and outside of square brackets.
fn closing_sign(text: &str, sign: char) -> Option<usize> {
    let mut escaped = false;
    let mut set = false;
    for (at, other) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match other {
            '\\' => escaped = true,
            '[' => set = true,
            ']' => set = false,
            _ if other == sign && !set => return Some(at),
            _ => {}
        }
    }
    // `s/[/x/` has a bracket that opens nothing.
    set.then(|| text.find(sign)).flatten()
}
