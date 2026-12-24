//! Where the variables of a small program get their values from.
//!
//! JavaScript and Python are read here with their loops and functions. Of
//! other languages only `name = value` is known.
use super::super::roles::Language;
use super::tokens::{Token, Tokens};
use std::collections::{HashMap, HashSet};

/// Methods that call a function for each element of a list.
const EACH: &[&str] = &[
    "every", "filter", "find", "flatMap", "forEach", "map", "some",
];
/// Methods that change a list.
const CHANGE: &[&str] = &[
    "add",
    "clear",
    "copyWithin",
    "extend",
    "fill",
    "insert",
    "set",
    "setdefault",
    "splice",
    "unshift",
    "update",
];

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    /// The expression from here, at most to there
    Value(usize, usize),
    /// An element of such a list, or one part of each element
    Element(usize, usize, Option<usize>),
    /// What the calls of a function give to a parameter
    Argument {
        function: &'a str,
        position: usize,
        name: &'a str,
    },
    /// A library, whose functions have names of their own
    Library,
    Unknown,
}

#[derive(Default)]
pub(super) struct Sources<'a> {
    pub(super) names: HashMap<&'a str, Vec<Source<'a>>>,
    /// Functions that the program defines itself
    pub(super) functions: HashSet<&'a str>,
}

struct Reader<'t, 'a> {
    tokens: &'t Tokens<'a>,
    language: Language,
    found: Sources<'a>,
}

impl<'a> Sources<'a> {
    pub(super) fn of(tokens: &Tokens<'a>, language: Language) -> Self {
        let mut reader = Reader {
            tokens,
            language,
            found: Self::default(),
        };
        for at in 0..tokens.len() {
            match tokens.get(at) {
                Some(Token::Word(word)) => reader.word(at, word),
                Some(Token::Sign('=')) if tokens.is(at + 1, '>') => reader.arrow(at),
                Some(Token::Sign('=')) if tokens.gives(at) => reader.group(at),
                _ => {}
            }
        }
        reader.found
    }
}

impl<'a> Reader<'_, 'a> {
    fn give(&mut self, name: &'a str, source: Source<'a>) {
        self.found.names.entry(name).or_default().push(source);
    }

    /// Nobody knows what each name between these places gets.
    fn forget(&mut self, from: usize, end: usize) {
        for at in from..end {
            if let Some(name) = self.tokens.word(at) {
                self.give(name, Source::Unknown);
            }
        }
    }

    fn word(&mut self, at: usize, word: &'a str) {
        let tokens = self.tokens;
        if self.language != Language::General {
            match word {
                "for" => return self.each_of(at),
                "with" => return self.opened(at),
                "def" | "function" => return self.function(at),
                "lambda" => {
                    let end = (at..tokens.len()).find(|at| tokens.is(*at, ':'));
                    return self.forget(at + 1, end.unwrap_or(tokens.len()));
                }
                _ => {}
            }
        }
        // `x.a = 1` changes something else than `a`.
        if at > 0 && tokens.is(at - 1, '.') {
            return;
        }
        // `a: str = 'x'` and `(a := 'x')`
        let typed = tokens.is(at + 1, ':') && tokens.word(at + 2).is_some();
        let value = match () {
            _ if tokens.gives(at + 1) => Some(at + 2),
            _ if typed && tokens.gives(at + 3) => Some(at + 4),
            _ if tokens.are(at + 1, ":=") => Some(at + 3),
            _ => None,
        };
        if let Some(value) = value {
            let source = match self.is_library(value) {
                true => Source::Library,
                false => Source::Value(value, usize::MAX),
            };
            self.give(word, source);
            self.names_before(at);
            return;
        }
        let member = tokens.word(at + 2).filter(|_| tokens.is(at + 1, '.'));
        match member.filter(|_| tokens.is(at + 3, '(')) {
            Some("append" | "push") => {
                for (start, end) in tokens.between(at + 3) {
                    self.give(word, Source::Value(start, end));
                }
            }
            method => {
                let part = tokens.is(at + 1, '[') && tokens.gives(tokens.behind(at + 1));
                let changed = method.is_some_and(|method| CHANGE.contains(&method));
                if part || changed || self.is_changed(at + 1) {
                    self.give(word, Source::Unknown);
                }
            }
        }
    }

    /// `a, b = x` gives each name something else. In JavaScript only the last
    /// one gets a value.
    fn names_before(&mut self, at: usize) {
        let tokens = self.tokens;
        let several = at > 0 && (tokens.is(at - 1, ',') || tokens.is(at - 1, '*'));
        if !several || self.language == Language::Script || tokens.outer(at).is_some() {
            return;
        }
        let mut start = at;
        while start > 0 && !matches!(tokens.get(start - 1), Some(Token::Line | Token::Sign(';'))) {
            start -= 1;
        }
        self.forget(start, at + 1);
    }

    /// `+=`, `||=`, `.=`, `<<`, `++` and the like
    fn is_changed(&self, at: usize) -> bool {
        let tokens = self.tokens;
        let mut signs = "+-*/%|&^?.<>".chars();
        let Some(sign) = signs.find(|sign| tokens.is(at, *sign)) else {
            return tokens.are(at, "=~");
        };
        match tokens.is(at + 1, sign) {
            true => matches!(sign, '<' | '+') || tokens.gives(at + 2),
            false => !matches!(sign, '<' | '>') && tokens.gives(at + 1),
        }
    }

    /// `require('x')`, and the same with `await import`
    fn is_library(&self, at: usize) -> bool {
        let tokens = self.tokens;
        let at = at + usize::from(tokens.word(at) == Some("await"));
        let loads = matches!(tokens.word(at), Some("import" | "require"));
        loads && tokens.is(at + 1, '(') && tokens.partner(at + 1) == at + 3
    }

    /// `[a, b] = x` and `const {a} = x`
    fn group(&mut self, at: usize) {
        let tokens = self.tokens;
        let Some(last) = at.checked_sub(1) else {
            return;
        };
        let open = tokens.partner(last);
        let closes = [')', ']', '}'].iter().any(|sign| tokens.is(last, *sign));
        let part = open > 0 && tokens.is(last, ']') && tokens.word(open - 1).is_some_and(is_name);
        if closes && !part {
            self.forget(open, last);
            self.names_before(open);
        }
    }

    /// `for a, b in x` and `for (const a of x)`
    fn each_of(&mut self, at: usize) {
        let tokens = self.tokens;
        let open = [at + 1, at + 2].into_iter().find(|at| tokens.is(*at, '('));
        let open = open.filter(|_| self.language == Language::Script);
        let (from, end) = match open {
            Some(open) => (open + 1, tokens.partner(open)),
            None => (at + 1, usize::MAX),
        };
        let mut words = from..end.min(tokens.len());
        let Some(middle) = words.find(|at| matches!(tokens.word(*at), Some("in" | "of"))) else {
            return;
        };
        let declared = matches!(tokens.word(from), Some("const" | "let" | "var"));
        self.parts_of(from + usize::from(declared), middle, (middle + 1, end));
    }

    /// The names between these places get the elements of a list.
    fn parts_of(&mut self, from: usize, to: usize, list: (usize, usize)) {
        let tokens = self.tokens;
        let grouped = (tokens.is(from, '(') || tokens.is(from, '[')) && tokens.behind(from) == to;
        let parts = match grouped {
            true => tokens.between(from),
            false => tokens.divided(from, to, ','),
        };
        let alone = parts.len() == 1 && !grouped;
        for (position, (start, end)) in parts.into_iter().enumerate() {
            match tokens.word(start).filter(|_| end == start + 1) {
                Some(name) => {
                    let part = (!alone).then_some(position);
                    self.give(name, Source::Element(list.0, list.1, part));
                }
                None => self.forget(start, end),
            }
        }
    }

    /// `with open(x) as a, open(y) as b:`
    fn opened(&mut self, at: usize) {
        let tokens = self.tokens;
        let end = (at..tokens.len()).find(|at| tokens.is(*at, ':') && tokens.outer(*at).is_none());
        for (start, end) in tokens.divided(at + 1, end.unwrap_or(at + 1), ',') {
            let middle = (start..end).find(|at| tokens.word(*at) == Some("as"));
            if let Some((middle, name)) = middle.and_then(|at| Some((at, tokens.word(at + 1)?))) {
                self.give(name, Source::Value(start, middle));
            }
        }
    }

    /// `def a(b)` and `const a = function (b)`
    fn function(&mut self, at: usize) {
        let tokens = self.tokens;
        let next = at + 1 + usize::from(tokens.is(at + 1, '*'));
        let named = tokens.word(next);
        let open = next + usize::from(named.is_some());
        if tokens.is(open, '(') {
            let name = named.or_else(|| self.receiver(at));
            self.parameters(name, tokens.between(open));
        }
    }

    /// The name that gets the function which begins here.
    fn receiver(&self, start: usize) -> Option<&'a str> {
        let tokens = self.tokens;
        let before = start.checked_sub(1)?;
        let sign = match tokens.word(before) {
            Some("async") => before.checked_sub(1)?,
            _ => before,
        };
        let name = sign.checked_sub(1)?;
        tokens.word(name).filter(|_| tokens.gives(sign))
    }

    /// `(a, b) => x`, at its arrow
    fn arrow(&mut self, at: usize) {
        let tokens = self.tokens;
        let Some(last) = at.checked_sub(1) else {
            return;
        };
        let (start, parameters) = match tokens.word(last) {
            Some(_) => (last, vec![(last, at)]),
            None if tokens.is(last, ')') => {
                let open = tokens.partner(last);
                (open, tokens.between(open))
            }
            None => return,
        };
        let name = self.receiver(start);
        let list = name.is_none().then(|| self.list_of(start)).flatten();
        match (list, parameters.split_first()) {
            (Some(list), Some(((from, end), others))) => {
                self.parts_of(*from, *end, list);
                others
                    .iter()
                    .for_each(|(start, end)| self.forget(*start, *end));
            }
            _ => self.parameters(name, parameters),
        }
    }

    /// The list in `x.forEach(a => b)`, for the function that begins here.
    fn list_of(&self, start: usize) -> Option<(usize, usize)> {
        let tokens = self.tokens;
        let before = start.checked_sub(1)?;
        let open = match tokens.word(before) {
            Some("async") => before.checked_sub(1)?,
            _ => before,
        };
        let dot = open.checked_sub(2)?;
        let each = tokens
            .word(dot + 1)
            .is_some_and(|word| EACH.contains(&word));
        let called = tokens.is(open, '(') && tokens.is(dot, '.');
        (each && called).then(|| (tokens.start_of(dot), dot))
    }

    fn parameters(&mut self, function: Option<&'a str>, parameters: Vec<(usize, usize)>) {
        let tokens = self.tokens;
        self.found.functions.extend(function);
        let first = parameters
            .first()
            .and_then(|(start, _)| tokens.word(*start));
        // Nobody looks for the calls of a method.
        let function = function.filter(|_| !matches!(first, Some("cls" | "self")));
        for (position, (start, end)) in parameters.into_iter().enumerate() {
            let typed = tokens.is(start + 1, ':') || tokens.gives(start + 1);
            let name = tokens.word(start).filter(|_| end == start + 1 || typed);
            match (name, function) {
                (Some(name), Some(function)) => {
                    let source = Source::Argument {
                        function,
                        position,
                        name,
                    };
                    self.give(name, source);
                }
                _ => self.forget(start, end),
            }
        }
    }
}

/// Whether something can belong to this word, as in `a[0]`.
fn is_name(word: &str) -> bool {
    !matches!(word, "const" | "let" | "my" | "return" | "var")
}
