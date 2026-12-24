//! Small programs inside of a command: the code of an interpreter, and the
//! programs of `sed`, `awk` and `jq`.
mod known;
mod opened;
mod parts;
mod settings;
mod sources;
mod tokens;

use super::super::refusal::Rule;
use super::environment;
use super::links::Target;
use super::places::{self, Use};
use super::programs::Judge;
use super::roles::Language;
use super::shell::UNKNOWN;
use super::{Checked, Output, reserved};
use known::Program;
use parts::Parts;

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

/// Calls that delete or move the files that they get.
const TAKES: &[&str] = &[
    ".delete(",
    ".unlink",
    "move(",
    "os.remove",
    "os.replace(",
    "rename",
    "rmdir",
    "unlink(",
];

impl Judge {
    pub(super) fn code(&mut self, language: Language, text: &str) -> Checked {
        match language {
            Language::Script | Language::Python | Language::General => self.program(language, text),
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
            // The quote in `s/"//g` of Perl opens nothing.
            self.doubt_if(language != Language::General || !only_replaces(text));
            return places::named_in(text).map_or(Ok(()), Err);
        };
        let strings = parts.strings.join("\n");
        let comments = parts.comments.clone() + &parts.expressions.join("\n");
        let seen = [&without_members(&parts.code), &comments, &strings];
        if let Some(refused) = seen.into_iter().find_map(|text| places::named_in(text)) {
            return Err(refused);
        }
        let program = Program::of(&parts, language);
        let opened = opened::by(&program);
        for path in &opened.paths {
            self.file(path, Use::Content)?;
        }
        if has(&parts.code, &[], TAKES) {
            let paths = opened.paths.iter();
            self.takes(paths.map(|path| Target::new(path, false)).collect());
        }
        let opens = has(text, &[], OPENS);
        self.doubt_if(opened.hidden || opens && opened.unnamed);
        let mut numbers = words(&parts.code).filter_map(|word| word.parse().ok());
        self.ask_if(numbers.any(reserved));
        for string in &parts.strings {
            places::port(string)?;
            let care = self.care;
            self.doubt_if(places::is_doubtful(string, Use::Content));
            if opens {
                self.file(string, Use::Content)?;
            }
            // The path of which it is a part was looked at on its own.
            if !opened.hidden && opened.used.contains(string) {
                self.care = care;
            }
            self.maybe_a_command(string)?;
        }
        self.doubt_if(text.contains(UNKNOWN) || is_hidden(&parts, language, opens));
        self.doubt_if(has(&parts.code, &[], DELETES));
        self.settings(language, text);
        let named = |text: &String| environment::is_all(language, text);
        self.ask_if(settings::are_reached(&program) || parts.strings.iter().any(named));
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

/// What a program of `sed` names and starts.
#[derive(Default)]
struct Steps<'a> {
    files: Vec<&'a str>,
    commands: Vec<&'a str>,
    /// It writes other text than it reads.
    changes: bool,
}

/// Whether a program consists of nothing but `s/a/b/` and `y/a/b/`.
fn only_replaces(text: &str) -> bool {
    let mut steps = Steps::default();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches([' ', '\n', ';']);
        let Some(command @ ('s' | 'y')) = rest.chars().next() else {
            return rest.is_empty() && steps.commands.is_empty() && steps.files.is_empty();
        };
        match steps.replacement(command, &rest[1..]) {
            Some(behind) => rest = behind,
            None => return false,
        }
    }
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
