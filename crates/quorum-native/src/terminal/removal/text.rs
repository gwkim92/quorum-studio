//! Read a text of simple commands. Everything that a shell would do beyond
//! running them one after the other has no reading here.
use std::{collections::HashMap, iter::Peekable, str::Chars};

/// How a command follows the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Join {
    /// It is the first one, or runs whatever became of the one before.
    Always,
    /// It runs only if the one before has succeeded.
    IfDone,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Word {
    pub(super) text: String,
    /// Where the first sign of a pattern stands that the shell expands.
    pub(super) pattern: Option<usize>,
    /// Where the value starts, if this is an assignment.
    value: Option<usize>,
    /// Quotes or a variable stand in it, so a shell takes it for no name.
    made: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Command {
    pub(super) join: Join,
    pub(super) words: Vec<Word>,
}

/// Names that a shell uses itself, in small letters. Some shells tie a name in
/// small letters to one in capital letters.
const OWN: [&str; 41] = [
    "path",
    "ifs",
    "cdpath",
    "home",
    "pwd",
    "oldpwd",
    "tmpdir",
    "shell",
    "env",
    "zdotdir",
    "random",
    "srandom",
    "seconds",
    "lineno",
    "uid",
    "euid",
    "gid",
    "egid",
    "ppid",
    "username",
    "status",
    "argv",
    "argc",
    "options",
    "aliases",
    "functions",
    "commands",
    "parameters",
    "builtins",
    "modules",
    "signals",
    "prompt",
    "watch",
    "fpath",
    "manpath",
    "mailpath",
    "module_path",
    "psvar",
    "histcmd",
    "dirstack",
    "nullcmd",
];
const OWN_STARTS: [&str; 8] = [
    "ld_", "dyld_", "git_", "bash", "zsh", "lc_", "posix", "epoch",
];

/// The commands of a text with their variables filled in. None if it is of any
/// other form.
pub(super) fn commands(text: &str) -> Option<Vec<Command>> {
    let mut reader = Reader {
        chars: text.trim().chars().peekable(),
        word: None,
        words: Vec::new(),
        join: Join::Always,
        waits: false,
        values: HashMap::new(),
        done: Vec::new(),
    };
    reader.read()?;
    Some(reader.done)
}

struct Reader<'a> {
    chars: Peekable<Chars<'a>>,
    word: Option<Word>,
    words: Vec<Word>,
    join: Join,
    /// The text must go on, because it ended with `&&`.
    waits: bool,
    values: HashMap<String, String>,
    done: Vec<Command>,
}

impl Reader<'_> {
    fn read(&mut self) -> Option<()> {
        while let Some(c) = self.chars.next() {
            match c {
                ' ' | '\t' => self.words.extend(self.word.take()),
                '\n' => {
                    self.words.extend(self.word.take());
                    if !self.words.is_empty() {
                        self.end(Join::Always)?;
                    }
                }
                ';' => {
                    self.words.extend(self.word.take());
                    self.end(Join::Always)?;
                }
                '&' => {
                    self.words.extend(self.word.take());
                    match self.chars.next()? {
                        '&' => {
                            self.end(Join::IfDone)?;
                            self.waits = true;
                        }
                        '>' => self.drops_output()?,
                        _ => return None,
                    }
                }
                '>' => self.redirect()?,
                '\'' => {
                    let word = self.word.get_or_insert_default();
                    word.made = true;
                    loop {
                        match self.chars.next()? {
                            '\'' => break,
                            c => word.text.push(c),
                        }
                    }
                }
                '"' => self.double_quoted()?,
                '$' => self.variable()?,
                // The next line goes on with this one.
                '\\' if self.chars.peek() == Some(&'\n') => drop(self.chars.next()),
                '*' | '?' => {
                    let word = self.word.get_or_insert_default();
                    word.pattern = word.pattern.or(Some(word.text.len()));
                    word.text.push(c);
                }
                '=' => {
                    let word = self.word.as_mut()?;
                    if word.value.is_none() && !word.made && is_name(&word.text) {
                        word.value = Some(word.text.len() + 1);
                    }
                    word.text.push(c);
                }
                // The brackets of a test. As a pattern they have no reading.
                '[' | ']' if self.word.is_none() && self.stands_alone() => {
                    self.word.get_or_insert_default().text.push(c);
                }
                c if c.is_alphanumeric() || "_-./,:+@%".contains(c) => {
                    self.word.get_or_insert_default().text.push(c);
                }
                _ => return None,
            }
        }
        self.words.extend(self.word.take());
        if !self.words.is_empty() {
            self.end(Join::Always)?;
        }
        (!self.waits).then_some(())
    }

    fn stands_alone(&mut self) -> bool {
        self.chars.peek().is_none_or(|c| " \t\n;&".contains(*c))
    }

    fn end(&mut self, next: Join) -> Option<()> {
        let words = std::mem::take(&mut self.words);
        let join = std::mem::replace(&mut self.join, next);
        self.waits = false;
        if words.first()?.value.is_none() {
            self.done.push(Command { join, words });
            return Some(());
        }
        // Only the start of the text sets a value, and each one only once.
        if !self.done.is_empty() {
            return None;
        }
        for word in words {
            let (name, value) = word.text.split_at(word.value?);
            let name = name.trim_end_matches('=');
            let plain = |c: char| c.is_ascii_alphanumeric() || "_./-".contains(c);
            let own = name.to_ascii_lowercase();
            if value.is_empty()
                || !value.chars().all(plain)
                || OWN.contains(&own.as_str())
                || OWN_STARTS.iter().any(|start| own.starts_with(start))
                || self.values.insert(name.into(), value.into()).is_some()
            {
                return None;
            }
        }
        // A value is always set, so the next command does not depend on it.
        self.join = Join::Always;
        Some(())
    }

    /// `> /dev/null`, `2> /dev/null` and `2>&1`
    fn redirect(&mut self) -> Option<()> {
        if let Some(word) = self.word.take() {
            if word.made || !matches!(word.text.as_str(), "1" | "2") {
                return None;
            }
        }
        if self.chars.next_if_eq(&'&').is_some() {
            let stream = self.chars.next()?;
            return (matches!(stream, '1' | '2') && self.ends_here()).then_some(());
        }
        self.drops_output()
    }

    fn drops_output(&mut self) -> Option<()> {
        while self.chars.next_if_eq(&' ').is_some() {}
        for expected in "/dev/null".chars() {
            self.chars.next_if_eq(&expected)?;
        }
        self.ends_here().then_some(())
    }

    fn ends_here(&mut self) -> bool {
        self.chars.peek().is_none_or(|c| " \t\n;&>".contains(*c))
    }

    fn double_quoted(&mut self) -> Option<()> {
        self.word.get_or_insert_default().made = true;
        loop {
            match self.chars.next()? {
                '"' => return Some(()),
                '$' => self.variable()?,
                '`' | '\\' | '!' => return None,
                c => self.word.get_or_insert_default().text.push(c),
            }
        }
    }

    /// The value of a name that the text itself has set.
    fn variable(&mut self) -> Option<()> {
        let braces = self.chars.next_if_eq(&'{').is_some();
        let mut name = String::new();
        while let Some(c) = self
            .chars
            .next_if(|c| c.is_ascii_alphanumeric() || *c == '_')
        {
            name.push(c);
        }
        if braces {
            self.chars.next_if_eq(&'}')?;
        }
        // Some shells read more behind a name, as in $D:h or $D[1].
        if matches!(self.chars.peek(), Some(':' | '[')) {
            return None;
        }
        let value = self.values.get(&name)?;
        let word = self.word.get_or_insert_default();
        word.made = true;
        word.text.push_str(value);
        Some(())
    }
}

fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
