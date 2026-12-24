//! What an expression of a small program stands for, as far as its text says.
//!
//! Everything that this file does not know makes a value unknown. So a new
//! way to put a name together is never taken for a plain one.
use super::super::places::{self, Use};
use super::super::roles::Language;
use super::super::shell::UNKNOWN;
use super::parts::Parts;
use super::sources::{Source, Sources};
use super::tokens::{Token, Tokens};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
};

const DEEPEST: usize = 24;
const MOST_STEPS: usize = 4000;
/// A value with more texts than this has an unknown part instead.
const MOST_TEXTS: usize = 64;

/// Values that are no text.
const NO_TEXT: &[&str] = &[
    "False",
    "None",
    "True",
    "false",
    "nil",
    "null",
    "true",
    "undefined",
];
/// The words of the command itself, which are judged on their own.
const WORDS: &[&str] = &[
    "$ARGV",
    "$argv",
    "ARGV",
    "Bun.argv",
    "Deno.args",
    "process.argv",
    "sys.argv",
];
/// What is open from the beginning.
const INPUT: &[&str] = &[
    "$stdin",
    "STDIN",
    "process.stdin",
    "process.stdin.fd",
    "sys.stdin",
    "sys.stdin.buffer",
];
/// The program itself, which stands in the folder where it runs.
const HERE: &[&str] = &[
    "__dirname",
    "__file__",
    "__filename",
    "import.meta.dirname",
    "import.meta.filename",
    "import.meta.url",
];
/// Functions that give back the path that they get.
const SAME: &[&str] = &[
    "Request",
    "String",
    "URL",
    "abspath",
    "expanduser",
    "fileURLToPath",
    "fspath",
    "normalize",
    "normpath",
    "pathToFileURL",
    "realpath",
    "realpathSync",
    "str",
];
/// The same for lists
const LISTS: &[&str] = &["Set", "iter", "list", "reversed", "set", "sorted", "tuple"];
const PATHS: &[&str] = &["Path", "PosixPath", "PurePath", "PurePosixPath"];
const SEARCHES: &[&str] = &["glob", "globSync", "iglob", "rglob"];
/// Functions that open something. Who calls them is looked at on its own.
const OPEN: &[&str] = &[
    "BytesIO",
    "StringIO",
    "TextIOWrapper",
    "createReadStream",
    "createWriteStream",
    "fdopen",
    "open",
    "openSync",
    "urlopen",
];

/// The texts that an expression can be.
#[derive(Clone, Default)]
pub(super) struct Value {
    /// A sign stands for each part that nobody knows. A number, and what is
    /// open already, have no text.
    pub(super) texts: Vec<String>,
    /// It is a list of these texts.
    many: bool,
}

pub(super) struct Program<'a> {
    pub(super) tokens: Tokens<'a>,
    pub(super) language: Language,
    sources: Sources<'a>,
    depth: Cell<usize>,
    steps: Cell<usize>,
    /// Strings that became a part of a value
    used: RefCell<HashSet<&'a str>>,
}

impl Value {
    fn one(text: impl Into<String>) -> Self {
        Self {
            texts: vec![text.into()],
            many: false,
        }
    }

    fn many(self) -> Self {
        Self { many: true, ..self }
    }

    fn single(self) -> Self {
        Self {
            many: false,
            ..self
        }
    }

    /// Either this or the other
    fn or(mut self, other: Self) -> Self {
        self.texts.extend(other.texts);
        self.many |= other.many;
        self
    }

    fn each(self, change: impl Fn(&str) -> String) -> Self {
        let texts = self.texts.iter().map(|text| change(text)).collect();
        Self { texts, ..self }
    }

    /// The texts of one value, or a sign if nobody knows it
    fn parts(value: Option<&Self>) -> Vec<String> {
        let known = value.filter(|value| !value.many && !value.texts.is_empty());
        known.map_or_else(|| vec![UNKNOWN.to_string()], |value| value.texts.clone())
    }

    /// Each text of the left one with each text of the right one behind it
    fn joined(left: Option<&Self>, between: &str, right: Option<&Self>) -> Self {
        let (left, mut right) = (Self::parts(left), Self::parts(right));
        if left.len() * right.len() > MOST_TEXTS {
            right = Self::parts(None);
        }
        let mut texts = Vec::new();
        for left in &left {
            texts.extend(right.iter().map(|right| format!("{left}{between}{right}")));
        }
        Self { texts, many: false }
    }

    /// Whether every text tells which file it is.
    pub(super) fn is_plain(&self) -> bool {
        self.texts.iter().all(|text| is_plain(text))
    }
}

/// Whether a path tells which file it is. Nobody has to know its folder, but
/// at least the ending of its last name.
fn is_plain(path: &str) -> bool {
    if path.starts_with("http://") || path.starts_with("https://") {
        return true;
    }
    let last = path.trim_end_matches('/').rsplit('/').next();
    let last = last.unwrap_or_default();
    let open = |c: char| matches!(c, '*' | '?' | '[' | ']' | UNKNOWN);
    let behind = last.rfind(open).map_or(".x", |at| &last[at + 1..]);
    let ending = behind.rsplit_once('.').map(|(_, ending)| ending);
    // `*.{js,ts}` names two endings.
    let known = |c: char| c.is_ascii_alphanumeric() || "{},".contains(c);
    let ends = ending.is_some_and(|text| !text.is_empty() && text.chars().all(known));
    ends && !places::is_doubtful(path, Use::Found)
}

impl<'a> Program<'a> {
    pub(super) fn of(parts: &'a Parts, language: Language) -> Self {
        let tokens = Tokens::of(parts, language);
        Self {
            sources: Sources::of(&tokens, language),
            tokens,
            language,
            depth: Cell::default(),
            steps: Cell::default(),
            used: RefCell::default(),
        }
    }

    /// Whether the program defines this function itself.
    pub(super) fn defines(&self, function: &str) -> bool {
        self.sources.functions.contains(function)
    }

    /// The strings that became a part of a value
    pub(super) fn used(&self) -> HashSet<&'a str> {
        self.used.borrow().clone()
    }

    /// The value of all that stands between two places.
    pub(super) fn whole(&self, start: usize, end: usize) -> Option<Value> {
        // `f(name=value)`
        let named = self.tokens.word(start).is_some() && self.tokens.gives(start + 1);
        let start = start + 2 * usize::from(named);
        let (value, next) = self.value(start, end)?;
        (next == end).then_some(value)
    }

    /// The value that begins here, and the place behind it.
    fn value(&self, at: usize, limit: usize) -> Option<(Value, usize)> {
        self.deeper(|| self.sum(at, limit))
    }

    /// A variable can stand for itself, and each one twice for the next.
    fn deeper<T>(&self, look: impl FnOnce() -> Option<T>) -> Option<T> {
        self.steps.set(self.steps.get() + 1);
        if self.steps.get() > MOST_STEPS || self.depth.get() > DEEPEST {
            return None;
        }
        self.depth.set(self.depth.get() + 1);
        let found = look();
        self.depth.set(self.depth.get() - 1);
        found
    }

    fn sum(&self, at: usize, limit: usize) -> Option<(Value, usize)> {
        let tokens = &self.tokens;
        let (mut value, mut next) = self.piece(at, limit);
        loop {
            let sign = |sign| next < limit && tokens.is(next, sign);
            let python = self.language == Language::Python;
            let between = match () {
                _ if sign('+') => Some(""),
                _ if sign('/') && python => Some("/"),
                _ => None,
            };
            if let Some(between) = between {
                let (right, end) = self.piece(next + 1, limit);
                if end == next + 1 {
                    return None;
                }
                let many = |value: &Option<Value>| value.as_ref().is_some_and(|value| value.many);
                value = Some(match many(&value) || many(&right) {
                    true => value?.or(right?),
                    false => Value::joined(value.as_ref(), between, right.as_ref()),
                });
                next = end;
            } else if sign('%') && value.as_ref().is_some_and(has_gaps) {
                // `'%s.txt' % x` fills in the gaps.
                next = self.piece(next + 1, limit).1;
            } else if let Some(length) = self.other_value(next).filter(|_| next < limit) {
                let (other, end) = self.value(next + length, limit)?;
                return Some((value?.or(other), end));
            } else if let Some(other) = self.python_choice(next, limit) {
                let (other, end) = self.value(other, limit)?;
                return Some((value?.or(other), end));
            } else {
                return Some((value?, next));
            }
        }
    }

    /// `a || b`, `a ?? b` and `a or b`
    fn other_value(&self, at: usize) -> Option<usize> {
        let signs = self.tokens.are(at, "||") || self.tokens.are(at, "??");
        let word = self.tokens.word(at) == Some("or") && self.language == Language::Python;
        signs.then_some(2).or(word.then_some(1))
    }

    /// Where the other value of `a if x else b` begins.
    fn python_choice(&self, at: usize, limit: usize) -> Option<usize> {
        let python = self.language == Language::Python;
        let begins = python && at < limit && self.tokens.word(at) == Some("if");
        let mut next = at + 1;
        while begins && next < limit.min(self.tokens.len()) {
            match self.tokens.get(next)? {
                Token::Word("else") => return Some(next + 1),
                Token::Line | Token::Sign(',' | ')' | ']' | '}' | ':') => return None,
                _ => next = self.tokens.behind(next),
            }
        }
        None
    }

    /// One part of a sum. Its end is known even if its value is not.
    fn piece(&self, at: usize, limit: usize) -> (Option<Value>, usize) {
        let front = matches!(self.tokens.word(at), Some("await" | "new"));
        let at = at + usize::from(front);
        let end = self.piece_end(at, limit);
        let value = self.term(at, end).filter(|(_, next)| *next == end);
        (value.map(|(value, _)| value), end)
    }

    fn piece_end(&self, start: usize, limit: usize) -> usize {
        let tokens = &self.tokens;
        let mut at = start;
        while at < limit {
            at = match tokens.get(at) {
                Some(Token::Word(word)) if at > start && is_behind(word) => return at,
                Some(Token::Word(_) | Token::Text(_) | Token::Number) => at + 1,
                Some(Token::Sign('(' | '[')) => tokens.behind(at),
                Some(Token::Sign('{')) if at == start => tokens.behind(at),
                Some(Token::Sign('.')) => at + 1,
                Some(Token::Sign('?')) if tokens.is(at + 1, '.') => at + 2,
                Some(Token::Sign('-')) if at == start => at + 1,
                _ => return at,
            };
        }
        at.min(limit)
    }

    /// A string, a name, a list or a call, with what follows it.
    fn term(&self, at: usize, limit: usize) -> Option<(Value, usize)> {
        let tokens = &self.tokens;
        let (value, next) = match tokens.get(at).filter(|_| at < limit)? {
            Token::Number => (Value::default(), at + 1),
            Token::Sign('-') if matches!(tokens.get(at + 1), Some(Token::Number)) => {
                (Value::default(), at + 2)
            }
            Token::Text(_) => self.strings(at)?,
            Token::Sign('(' | '[') if !tokens.are(tokens.behind(at), "=>") => {
                (self.group(at)?, tokens.behind(at))
            }
            Token::Word(word) => self.named(at, word)?,
            _ => return None,
        };
        self.behind(value, next, limit)
    }

    /// Python and others join strings that stand side by side.
    fn strings(&self, at: usize) -> Option<(Value, usize)> {
        let mut value = self.string(at)?;
        let mut next = at + 1;
        while let Some(more) = self.string(next) {
            if self.language == Language::Script {
                return None;
            }
            value = Value::joined(Some(&value), "", Some(&more));
            next += 1;
        }
        Some((value, next))
    }

    /// A string with the values of the variables that it names.
    fn string(&self, at: usize) -> Option<Value> {
        let text = self.tokens.text(at)?;
        self.used.borrow_mut().insert(&text.text);
        let mut parts = text.text.split(UNKNOWN);
        let mut value = Value::one(parts.next().unwrap_or_default());
        for (part, name) in parts.zip(&text.names) {
            let name = name.as_ref().and_then(|name| self.variable(name));
            value = Value::joined(Some(&value), "", name.as_ref());
            value = value.each(|text| format!("{text}{part}"));
        }
        Some(value)
    }

    /// `(a)`, `(a, b)`, `[a, b]` and `[a for b in c]`
    fn group(&self, open: usize) -> Option<Value> {
        let tokens = &self.tokens;
        let parts = tokens.between(open);
        let list = tokens.is(open, '[') || parts.len() != 1;
        let mut all = Value::default();
        for (start, end) in parts {
            let start = start + 3 * usize::from(tokens.are(start, "..."));
            let start = start + usize::from(tokens.is(start, '*'));
            let each = (start..end)
                .find(|at| tokens.word(*at) == Some("for") && tokens.outer(*at) == Some(open));
            let value = self.whole(start, each.unwrap_or(end))?;
            all = all.or(match each {
                Some(_) => value.many(),
                None => value,
            });
        }
        Some(if list { all.many() } else { all })
    }

    /// A variable, a function of a library or a constant
    fn named(&self, at: usize, word: &'a str) -> Option<(Value, usize)> {
        let tokens = &self.tokens;
        if NO_TEXT.contains(&word) {
            return Some((Value::default(), at + 1));
        }
        if self.is_variable(word) && !tokens.is(at + 1, '(') {
            return Some((self.variable(word)?, at + 1));
        }
        let mut names = vec![word];
        let mut end = at + 1;
        while let Some(name) = tokens.word(end + 1).filter(|_| tokens.is(end, '.')) {
            names.push(name);
            end += 2;
        }
        let name = names.join(".");
        if tokens.is(end, '(') {
            return Some((self.call(&names, end)?, tokens.behind(end)));
        }
        if tokens.is(end, '[') {
            let inside = tokens.text(end + 1).map(|text| text.text.as_str());
            let home = matches!(inside, Some("HOME" | "USERPROFILE"));
            let value = match name.as_str() {
                "os.environ" | "process.env" if home => Value::one("~"),
                name if WORDS.contains(&name) => Value::default(),
                _ => return None,
            };
            return Some((value, tokens.behind(end)));
        }
        let value = match name.as_str() {
            "process.env.HOME" => Value::one("~"),
            "os.devnull" => Value::one("/dev/null"),
            name if HERE.contains(&name) => Value::one("."),
            name if INPUT.contains(&name) => Value::default(),
            _ => return None,
        };
        Some((value, end))
    }

    /// What a function of a library gives back
    fn call(&self, names: &[&str], open: usize) -> Option<Value> {
        let name = *names.last()?;
        let object = names.len().checked_sub(2).map_or("", |at| names[at]);
        if self.defines(name) && object.is_empty() {
            return None;
        }
        let parts = self.tokens.between(open);
        let first = || {
            parts
                .first()
                .and_then(|(start, end)| self.whole(*start, *end))
        };
        let path = matches!(object, "" | "osp" | "path" | "posix" | "posixpath");
        // `join` puts strings together without a slash in other languages.
        let joins = path && self.language != Language::General;
        match name {
            "join" | "resolve" if joins => self.path(None, &parts),
            _ if PATHS.contains(&name) => self.path(None, &parts),
            _ if SAME.contains(&name) => Some(first()?.single()),
            _ if LISTS.contains(&name) => first().map(Value::many),
            "from" if object == "Array" => first().map(Value::many),
            _ if SEARCHES.contains(&name) => first().map(Value::many),
            _ if OPEN.contains(&name) => Some(Value::default()),
            "dirname" => Some(first()?.each(|path| format!("{path}/.."))),
            "cwd" | "getcwd" | "pwd" => Some(Value::one(".")),
            "home" | "homedir" => Some(Value::one("~")),
            "TemporaryDirectory" | "gettempdir" | "mkdtemp" | "mkdtempSync" | "tmpdir" => {
                Some(Value::one("/tmp"))
            }
            _ => None,
        }
    }

    /// The path of several parts
    fn path(&self, start: Option<&Value>, parts: &[(usize, usize)]) -> Option<Value> {
        let mut path = start.cloned();
        for (start, end) in parts {
            let part = self.whole(*start, *end).filter(|part| !part.many);
            path = Some(match path {
                Some(path) => Value::joined(Some(&path), "/", part.as_ref()),
                None => Value {
                    texts: Value::parts(part.as_ref()),
                    many: false,
                },
            });
        }
        path.or_else(|| Some(Value::one(".")))
    }

    /// The members and elements that the program takes from a value.
    fn behind(&self, mut value: Value, at: usize, limit: usize) -> Option<(Value, usize)> {
        let tokens = &self.tokens;
        let mut at = at;
        while at < limit {
            at += usize::from(tokens.are(at, "?."));
            if tokens.is(at, '[') {
                value = self.element_of(value, at)?;
                at = tokens.behind(at);
            } else if let Some(name) = tokens.word(at + 1).filter(|_| tokens.is(at, '.')) {
                let called = tokens.is(at + 2, '(');
                value = match (called, name) {
                    (true, _) => self.method(value, name, at + 2)?,
                    (false, "parent") => value.each(|path| format!("{path}/..")),
                    (false, "href" | "pathname") => value,
                    _ => return None,
                };
                at = match called {
                    true => tokens.behind(at + 2),
                    false => at + 2,
                };
            } else {
                break;
            }
        }
        Some((value, at))
    }

    /// `a[0]` and `a[1:]`. A part of a single text would be a new one.
    fn element_of(&self, value: Value, open: usize) -> Option<Value> {
        let tokens = &self.tokens;
        let inside = open + 1..tokens.partner(open);
        let known = |at| {
            let sign = tokens.is(at, ':') || tokens.is(at, '-');
            sign || matches!(tokens.get(at), Some(Token::Number))
        };
        let several = inside.clone().any(|at| tokens.is(at, ':'));
        (value.many && inside.clone().all(known)).then_some(Value {
            many: several,
            ..value
        })
    }

    /// The methods that keep a path, or put more behind it.
    fn method(&self, value: Value, name: &str, open: usize) -> Option<Value> {
        let parts = self.tokens.between(open);
        let many = value.many;
        match name {
            "joinpath" if !many => self.path(Some(&value), &parts),
            "glob" | "rglob" if !many => Some(self.path(Some(&value), &parts)?.many()),
            "with_name" if !many => {
                let folder = value.each(|path| format!("{path}/.."));
                self.path(Some(&folder), &parts)
            }
            "absolute" | "as_posix" | "expanduser" | "resolve" | "strip" | "toString" | "trim"
                if !many && parts.is_empty() =>
            {
                Some(value.each(|path| path.trim().to_owned()))
            }
            "format" if has_gaps(&value) && !many => Some(value),
            "split" if !many && parts.is_empty() => {
                let words = value.texts.iter().flat_map(|text| text.split_whitespace());
                let texts = words.map(str::to_owned).collect();
                Some(Value { texts, many: true })
            }
            "copy" | "filter" | "keys" | "reverse" | "slice" | "sort" | "values" if many => {
                Some(value)
            }
            "concat" if many => {
                let mut others = parts.iter().map(|(start, end)| self.whole(*start, *end));
                others.try_fold(value, |all, other| Some(all.or(other?)))
            }
            _ => None,
        }
    }

    fn is_variable(&self, name: &str) -> bool {
        let sources = self.sources.names.get(name);
        let library = |source: &Source| matches!(source, Source::Library);
        sources.is_some_and(|sources| !sources.iter().all(library))
    }

    /// Everything that a variable can be.
    fn variable(&self, name: &str) -> Option<Value> {
        if self.language == Language::General && !self.is_only_given(name) {
            return None;
        }
        let sources = self.sources.names.get(name)?;
        let mut all: Option<Value> = None;
        for source in sources {
            let value = match source {
                Source::Value(at, end) => {
                    let (value, next) = self.value(*at, *end)?;
                    (next == *end || self.ends(next)).then_some(value)?
                }
                Source::Element(at, end, part) => self.element(*at, *end, *part)?,
                Source::Argument {
                    function,
                    position,
                    name,
                } => self.argument(function, *position, name)?,
                Source::Library | Source::Unknown => return None,
            };
            all = Some(match all {
                Some(all) => all.or(value),
                None => value,
            });
        }
        all
    }

    /// Texts of other languages change in place. There a variable counts only
    /// if the program does nothing else with it than to show or to open it.
    fn is_only_given(&self, name: &str) -> bool {
        const KEEP: &[&str] = &[
            "echo",
            "file_get_contents",
            "fopen",
            "open",
            "print",
            "puts",
            "read",
            "readlines",
        ];
        let tokens = &self.tokens;
        let ends = |sign: Option<Token>| {
            let sign = match sign {
                Some(Token::Sign(sign)) => sign,
                other => return matches!(other, None | Some(Token::Line)),
            };
            ";{}|=".contains(sign)
        };
        let user = |at: usize| match tokens.outer(at).filter(|open| tokens.is(*open, '(')) {
            Some(open) => open.checked_sub(1),
            None => (0..at)
                .rev()
                .find(|at| ends(tokens.get(*at)))
                .map(|at| at + 1),
        };
        (0..tokens.len())
            .filter(|at| tokens.word(*at) == Some(name) && !tokens.gives(at + 1))
            .all(|at| {
                let next = tokens.get(at + 1);
                let alone = ends(next) || matches!(next, Some(Token::Sign(',' | ')')));
                let user = tokens.word(user(at).unwrap_or(0));
                alone && user.is_some_and(|word| KEEP.contains(&word))
            })
    }

    /// Whether a statement or a part of it can end here.
    fn ends(&self, at: usize) -> bool {
        match self.tokens.get(at) {
            None | Some(Token::Line) => true,
            Some(Token::Sign(sign)) => ",;)]}:".contains(sign),
            Some(Token::Word(word)) => matches!(word, "as" | "do" | "for" | "if"),
            _ => false,
        }
    }

    /// An element of the list that begins here, or a part of each element
    fn element(&self, at: usize, limit: usize, part: Option<usize>) -> Option<Value> {
        let Some(part) = part else {
            let (value, next) = self.value(at, limit)?;
            let whole = next == limit || self.ends(next);
            return (value.many && whole).then(|| value.single());
        };
        let tokens = &self.tokens;
        let of_call = |position: usize| {
            let (start, end) = *tokens.between(at + 1).get(position)?;
            self.element(start, end, None)
        };
        match tokens.word(at).filter(|_| tokens.is(at + 1, '(')) {
            Some("enumerate") if part == 0 => return Some(Value::default()),
            Some("enumerate") => return of_call(0),
            Some("zip") => return of_call(part),
            _ => {}
        }
        let (open, pairs) = self.list_at(at, limit)?;
        let mut all = Value::default();
        for (start, end) in tokens.between(open) {
            let parts = match pairs {
                true => tokens.divided(start, end, ':'),
                false if tokens.behind(start) == end => tokens.between(start),
                false => return None,
            };
            let (start, end) = *parts.get(part)?;
            all = all.or(self.whole(start, end)?);
        }
        Some(all)
    }

    /// The bracket of the list that stands here or behind a name, and whether
    /// it holds pairs like `{a: b}`.
    fn list_at(&self, at: usize, limit: usize) -> Option<(usize, bool)> {
        let tokens = &self.tokens;
        let word = tokens.word(at);
        if word == Some("Object") && tokens.word(at + 2) == Some("entries") {
            let (open, _) = self.list_at(at + 4, limit)?;
            return tokens.is(open, '{').then_some((open, true));
        }
        let (open, next) = match word {
            Some(name) => match self.sources.names.get(name)?.as_slice() {
                [Source::Value(at, end)] => {
                    let (open, _) = self.deeper(|| self.list_at(*at, *end))?;
                    (open, usize::MAX)
                }
                _ => return None,
            },
            None => (at, tokens.behind(at)),
        };
        let behind = if word.is_some() { at + 1 } else { next };
        let pairs = tokens.is(behind, '.') && tokens.word(behind + 1) == Some("items");
        let known = tokens.is(open, '[') || tokens.is(open, '(') || tokens.is(open, '{');
        let ends = pairs || behind >= limit || self.ends(behind);
        (known && ends).then_some((open, pairs && tokens.is(open, '{')))
    }

    /// What all calls of a function give to one of its parameters
    fn argument(&self, function: &str, position: usize, name: &str) -> Option<Value> {
        let tokens = &self.tokens;
        let mut all = Value::default();
        for at in 0..tokens.len() {
            let before = at.checked_sub(1).and_then(|at| tokens.word(at));
            let defined = matches!(before, Some("def" | "function")) || tokens.gives(at + 1);
            if tokens.word(at) != Some(function) || defined {
                continue;
            }
            if !tokens.is(at + 1, '(') {
                return None;
            }
            let parts = tokens.between(at + 1);
            let named = |(start, _): &&(usize, usize)| {
                tokens.word(*start) == Some(name) && tokens.gives(*start + 1)
            };
            let given = parts.iter().find(named).or(parts.get(position));
            if let Some((start, end)) = given {
                all = all.or(self.whole(*start, *end)?);
            }
        }
        Some(all)
    }
}

/// Whether something can still fill in a part of this text.
fn has_gaps(value: &Value) -> bool {
    value.texts.iter().any(|text| text.contains(UNKNOWN))
}

fn is_behind(word: &str) -> bool {
    matches!(
        word,
        "and" | "as" | "do" | "else" | "for" | "if" | "in" | "is" | "not" | "of" | "or" | "then"
    )
}
