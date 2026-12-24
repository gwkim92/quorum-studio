//! Which files a small program opens, as far as its text tells it.
//!
//! What counts is what a function gets that opens, lists or moves files. It
//! has to be a path that stands in the text, or a variable that gets nothing
//! else. The user decides about everything else.
use super::super::roles::Language;
use super::known::Program;
use super::tokens::Token;

/// Functions that open, change or list the file or folder that they get
/// first. Those of Node are here without the `Sync` at their end.
const FIRST: &[&str] = &[
    "appendfile",
    "chdir",
    "createreadstream",
    "createwritestream",
    "file_get_contents",
    "file_put_contents",
    "fileinput",
    "fileio",
    "fopen",
    "fromfile",
    "genfromtxt",
    "getline",
    "getlines",
    "glob",
    "highlight_file",
    "iglob",
    "imread",
    "import",
    "listdir",
    "load_file",
    "load_workbook",
    "loadtxt",
    "memmap",
    "open",
    "openasblob",
    "opendir",
    "parse_ini_file",
    "require",
    "rglob",
    "rm",
    "rmdir",
    "run_path",
    "scandir",
    "show_source",
    "simplexml_load_file",
    "splfileobject",
    "tarfile",
    "truncate",
    "unlink",
    "writefile",
    "writetextfile",
    "zipfile",
];
/// The same for functions that get two of them
const BOTH: &[&str] = &[
    "copy", "copy2", "copyfile", "copytree", "cp", "link", "move", "rename", "renames", "symlink",
];
/// Names that say so only behind one of these objects
const OF_OBJECT: &[(&str, &[&str])] = &[
    ("connect", &["sqlite3"]),
    ("file", &["Bun"]),
    ("input", &["fileinput", "io"]),
    ("lines", &["io"]),
    ("parse", &["ET", "ElementTree", "etree", "minidom"]),
    ("remove", &["Deno", "os"]),
    ("removedirs", &["os"]),
    ("replace", &["os"]),
    ("walk", &["", "os"]),
    ("write", &["Bun", "File", "IO"]),
];
/// The same in languages other than JavaScript and Python
const ELSEWHERE: &[&str] = &[
    "do",
    "dofile",
    "file",
    "include",
    "include_once",
    "load",
    "loadfile",
    "readfile",
    "require_once",
    "require_relative",
    "source",
    "sysopen",
];
/// Libraries for files, of which everything counts apart from `TELL`.
const LIBRARIES: &[&str] = &[
    "Dir",
    "File",
    "FileUtils",
    "IO",
    "Pathname",
    "fs",
    "fsPromises",
    "fsp",
    "linecache",
    "promises",
    "read",
    "shutil",
];
/// What they only tell about a file, or what works on an open one
const TELL: &[&str] = &[
    "absolute_path",
    "access",
    "basename",
    "close",
    "copyfileobj",
    "copy_stream",
    "dirname",
    "disk_usage",
    "exist",
    "exists",
    "expand_path",
    "extname",
    "fstat",
    "fsync",
    "get_terminal_size",
    "join",
    "lstat",
    "mkdir",
    "mkdir_p",
    "mkdtemp",
    "mtime",
    "pwd",
    "size",
    "stat",
    "touch",
    "utimes",
    "which",
];
/// Names that begin with `read` and take no path
const NO_PATH: &[&str] = &[
    "readable",
    "readall",
    "readdouble",
    "readexactly",
    "readfloat",
    "readint",
    "readinto",
    "readline",
    "readlines",
    "readonly",
    "readuint",
    "readuntil",
    "ready",
];
/// Libraries whose `load` takes what is open already
const DATA: &[&str] = &["json", "marshal", "pickle", "tomllib", "yaml"];
/// Methods of a path in Python that open it or delete it
const OF_A_PATH: &[&str] = &[
    "open",
    "read_bytes",
    "read_text",
    "rmdir",
    "unlink",
    "write_bytes",
    "write_text",
];
/// Words that end a call without brackets.
const END: &[&str] = &["and", "do", "if", "or", "rescue", "then", "unless", "while"];

/// What a program opens
#[derive(Default)]
pub(super) struct Opened {
    /// Each path, with a sign for a part that only the running program knows
    pub(super) paths: Vec<String>,
    /// Strings that became parts of these paths
    pub(super) used: Vec<String>,
    /// It opens something that its text does not tell.
    pub(super) hidden: bool,
    /// It calls a function whose name its text does not tell.
    pub(super) unnamed: bool,
}

/// Which words of a call are files
#[derive(Clone, Copy, PartialEq, Eq)]
enum Files {
    First,
    Both,
}

pub(super) fn by(program: &Program) -> Opened {
    let mut opened = Opened::default();
    for at in 0..program.tokens.len() {
        match program.tokens.get(at) {
            Some(Token::Word(word)) => opened.word(program, at, word),
            Some(Token::Sign('(')) => opened.unnamed |= is_unnamed(program, at),
            _ => {}
        }
    }
    opened.used = program.used().into_iter().map(str::to_owned).collect();
    opened
}

impl Opened {
    fn word(&mut self, program: &Program, at: usize, word: &str) {
        let tokens = &program.tokens;
        let before = |back: usize| at.checked_sub(back).and_then(|at| tokens.word(at));
        if matches!(
            before(1),
            Some("class" | "def" | "func" | "function" | "sub")
        ) {
            return;
        }
        let member = at > 0 && (tokens.is(at - 1, '.') || tokens.is(at - 1, '>'));
        let object = match member {
            true => before(2).unwrap_or("()"),
            false => "",
        };
        let own = !member && program.defines(word);
        let called = tokens.is(at + 1, '(');
        // Python opens a path without naming it once more.
        let python = program.language == Language::Python;
        if python && called && member && OF_A_PATH.contains(&word) {
            let parts = tokens.between(at + 1);
            if word != "open" || parts.first().is_none_or(|part| is_mode(program, *part)) {
                let start = tokens.start_of(at - 1);
                return self.open(program, start, at - 1);
            }
        }
        if python && called && word == "getattr" {
            let parts = tokens.between(at + 1);
            let name = parts.get(1).and_then(|(start, _)| tokens.text(*start));
            self.unnamed |= name.is_none_or(|name| files(&name.text, "", program).is_some());
        }
        let Some(files) = files(word, object, program).filter(|_| !own) else {
            return;
        };
        // `do "x"` of Perl runs a file, `do` alone begins a block.
        let named = tokens.text(at + 1).is_some()
            || tokens
                .word(at + 1)
                .is_some_and(|word| word.starts_with('$'));
        if word == "do" && !named {
            return;
        }
        let parts = match called {
            true => tokens.between(at + 1),
            false if program.language == Language::General => without_brackets(program, at + 1),
            false => {
                self.hidden |= is_handed_on(program, at, word, member);
                return;
            }
        };
        // `x.copy()` and `copy(x)` work on data.
        if parts.is_empty() || files == Files::Both && parts.len() < 2 {
            return;
        }
        let last = if files == Files::Both { 2 } else { 1 };
        // `open(F, "<", "x")` of Perl
        let handle = program.language == Language::General
            && matches!(word, "open" | "opendir" | "sysopen")
            && parts.len() > 1
            && program.whole(parts[0].0, parts[0].1).is_none();
        let files = match handle {
            true => &parts[1..],
            false => &parts[..last.min(parts.len())],
        };
        for (start, end) in files {
            self.open(program, *start, *end);
        }
    }

    fn open(&mut self, program: &Program, start: usize, end: usize) {
        // `open({port: 0})` calls a function of the project: no path is an
        // object.
        let object = program.language == Language::Script && program.tokens.is(start, '{');
        if object && program.tokens.partner(start) + 1 == end {
            return;
        }
        // `read POSIX file "x"` of AppleScript
        let kind = |at: &usize| matches!(program.tokens.word(*at), Some("POSIX" | "file"));
        let kinds = (start..end).take_while(kind).count();
        let start = start + kinds * usize::from(program.language == Language::General);
        match program.whole(start, end).filter(|value| value.is_plain()) {
            Some(value) => self.paths.extend(value.texts),
            None => self.hidden = true,
        }
    }
}

/// Which words of this call are files, if any
fn files(word: &str, object: &str, program: &Program) -> Option<Files> {
    let small = word.to_ascii_lowercase();
    let name = small.strip_suffix("sync").unwrap_or(&small);
    let general = program.language == Language::General;
    let of_object = OF_OBJECT.iter().find(|(other, _)| *other == name);
    let of_object = of_object.is_some_and(|(_, objects)| objects.contains(&object));
    let reads = name.starts_with("read") && !NO_PATH.iter().any(|other| name.starts_with(other));
    let loads = name == "load" && program.language == Language::Python && !DATA.contains(&object);
    let library = LIBRARIES.contains(&object) && !TELL.contains(&name);
    match () {
        _ if BOTH.contains(&name) => Some(Files::Both),
        _ if FIRST.contains(&name) || of_object || loads || library => Some(Files::First),
        _ if general && ELSEWHERE.contains(&name) => Some(Files::First),
        _ if reads && !OF_A_PATH.contains(&name) => Some(Files::First),
        _ => None,
    }
}

/// `x[y](z)` and `f(x)(y)`. A function that runs where it stands is none.
fn is_unnamed(program: &Program, at: usize) -> bool {
    let tokens = &program.tokens;
    let Some(before) = at.checked_sub(1) else {
        return false;
    };
    if tokens.is(before, ']') {
        return true;
    }
    if !tokens.is(before, ')') {
        return false;
    }
    let group = tokens.partner(before)..before;
    let function = group
        .clone()
        .any(|at| tokens.are(at, "=>") || tokens.word(at) == Some("function"));
    let parts = tokens.between(at);
    let known = |(start, end): &(usize, usize)| program.whole(*start, *end).is_some();
    !function && !parts.iter().all(known)
}

/// Whether the program gives a function that opens files another name, or
/// hands it on to somebody else.
fn is_handed_on(program: &Program, at: usize, word: &str, member: bool) -> bool {
    let tokens = &program.tokens;
    // Short words are names of other things as well.
    let certain = word.ends_with("Sync") || word.contains("File") || word.contains("Stream");
    let certain = certain || matches!(word, "getlines" | "listdir" | "readdir" | "scandir");
    let python = program.language == Language::Python && word == "open";
    let object = at.checked_sub(2).and_then(|at| tokens.word(at));
    let builtin = !member || matches!(object, Some("builtins" | "codecs" | "io" | "os"));
    let loader = matches!(word, "import" | "require") && !member;
    if !(certain || python && builtin || loader && program.language == Language::Script) {
        return false;
    }
    if loader {
        // `require.resolve` and `import x from 'y'`
        return word == "require" && !tokens.is(at + 1, '.');
    }
    if tokens.gives(at + 1) || tokens.word(at + 1) == Some("as") {
        return !tokens.gives(at + 1);
    }
    // `import {a} from 'x'`, `from x import a` and `const {a} = x`
    let brace = tokens.outer(at).filter(|open| tokens.is(*open, '{'));
    let start = brace.unwrap_or(at);
    let key = tokens.is(at + 1, ':');
    let given = brace.is_some_and(|open| tokens.gives(tokens.behind(open)));
    let mut before = (0..start).rev().take_while(|at| {
        matches!(
            tokens.get(*at),
            Some(Token::Word(_) | Token::Sign(',' | '.' | '*'))
        )
    });
    let imported = before.any(|at| tokens.word(at) == Some("import"));
    match key {
        // A key of other data, unless it gives the function another name
        true => given,
        false => !(given || imported),
    }
}

/// `r`, `wb` and the like, as they stand behind the name of a file
fn is_mode(program: &Program, (start, _): (usize, usize)) -> bool {
    let named = program.tokens.gives(start + 1);
    let mode = program.tokens.text(start).map(|text| text.text.as_str());
    named || mode.is_some_and(|mode| mode.chars().all(|c| "+abrtwx".contains(c)))
}

/// The words of a call without brackets, as in `File.read "x"`
fn without_brackets(program: &Program, from: usize) -> Vec<(usize, usize)> {
    let tokens = &program.tokens;
    let ends = |at: &usize| match tokens.get(*at) {
        None | Some(Token::Line) => true,
        Some(Token::Sign(sign)) => ";)]}|=".contains(sign),
        Some(Token::Word(word)) => END.contains(&word),
        _ => false,
    };
    let begins = matches!(tokens.get(from), Some(Token::Text(_) | Token::Word(_)));
    if !begins || ends(&from) {
        return Vec::new();
    }
    let end = (from..=tokens.len()).find(ends).unwrap_or(from);
    tokens.divided(from, end, ',')
}
