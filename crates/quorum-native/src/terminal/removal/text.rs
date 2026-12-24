//! Read a text of simple commands. Everything that a shell would do beyond
//! running them one after the other has no reading here.
use std::collections::HashMap;

/// How a command follows the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Join {
    /// It is the first one, or runs whatever became of the one before.
    Always,
    /// It runs only if the one before has succeeded.
    IfDone,
    /// It runs only if the one before has failed.
    IfFailed,
    /// It runs at the same time and reads what the one before says.
    Fed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Word {
    pub(super) text: String,
    /// Where the first sign of a pattern stands that the shell expands.
    pub(super) pattern: Option<usize>,
    /// The shell makes other words of it, and the text does not tell which.
    pub(super) open: bool,
    /// It has a backslash before anything but a single quote, or a `$` that
    /// stands for itself.
    pub(super) escaped: bool,
    /// Where the value starts, if this is an assignment.
    value: Option<usize>,
    /// Quotes or a variable stand in it, so a shell takes it for no name.
    made: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Command {
    pub(super) join: Join,
    pub(super) words: Vec<Word>,
    /// The file that takes what it says.
    pub(super) file: Option<Word>,
    /// The lines of the text that it reads.
    pub(super) lines: Option<String>,
    /// The command as it stands in the text, together with these lines.
    pub(super) raw: String,
    start: usize,
}

/// What can be read of a text.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Text<'a> {
    pub(super) commands: Vec<Command>,
    /// The assignments at the start.
    pub(super) values: &'a str,
    /// Everything from the first command on that is of another form.
    pub(super) rest: Option<(Join, &'a str)>,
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
/// What can follow the end of a word.
const ENDS: &str = " \t\n;&|>";

/// The commands of a text with their variables filled in.
pub(super) fn read(text: &str) -> Text<'_> {
    let mut reader = Reader {
        text,
        at: 0,
        start: 0,
        word: None,
        words: Vec::new(),
        file: None,
        wants_file: false,
        join: Join::Always,
        waits: false,
        values: HashMap::new(),
        set: 0,
        waiting: None,
        done: Vec::new(),
    };
    let whole = reader.read().is_some();
    let (mut join, mut start) = (reader.join, reader.start);
    // A command belongs to the one that feeds it, and to the lines that a
    // command before it still waits for.
    let waiting = reader.waiting.map_or(usize::MAX, |(command, _)| command);
    while !whole && (join == Join::Fed || waiting < reader.done.len()) {
        let Some(last) = reader.done.pop() else {
            break;
        };
        (join, start) = (last.join, last.start);
    }
    Text {
        commands: reader.done,
        values: &text[..reader.set],
        rest: (!whole).then(|| (join, &text[start..])),
    }
}

/// The line that ends the lines for a command.
#[derive(Clone, Copy)]
struct End<'a> {
    name: &'a str,
    /// The shell leaves the lines as they are.
    quoted: bool,
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    /// Where the present command starts.
    start: usize,
    word: Option<Word>,
    words: Vec<Word>,
    file: Option<Word>,
    /// The next word is that file.
    wants_file: bool,
    join: Join,
    /// The text must go on, because it ended with `&&`, `||` or `|`.
    waits: bool,
    values: HashMap<String, String>,
    /// Where the assignments end.
    set: usize,
    /// The command that gets the lines below this one.
    waiting: Option<(usize, End<'a>)>,
    done: Vec<Command>,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let next = self.peek()?;
        self.at += next.len_utf8();
        Some(next)
    }

    /// The lines for a command start behind the end of this one, and not in a
    /// quoted text with a line break.
    fn is_clear(&self, quoted: &str) -> Option<()> {
        (self.waiting.is_none() || !quoted.contains('\n')).then_some(())
    }

    fn next_if(&mut self, expected: char) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            self.at += expected.len_utf8();
        }
        found
    }

    fn read(&mut self) -> Option<()> {
        loop {
            let here = self.at;
            let Some(c) = self.next() else {
                break;
            };
            match c {
                ' ' | '\t' => self.word_ends(),
                '\n' => {
                    self.word_ends();
                    if self.has_begun() {
                        self.command_ends(here, Join::Always)?;
                    }
                    self.lines()?;
                    self.start = self.at;
                }
                ';' => self.command_ends(here, Join::Always)?,
                '&' if self.next_if('&') => {
                    self.command_ends(here, Join::IfDone)?;
                    self.waits = true;
                }
                '&' if self.next_if('>') => {
                    self.word_ends();
                    self.drops_output().then_some(())?;
                }
                '|' => {
                    let join = match self.next_if('|') {
                        true => Join::IfFailed,
                        false => Join::Fed,
                    };
                    self.command_ends(here, join)?;
                    self.waits = true;
                }
                '>' => self.redirect()?,
                '<' => self.here_document()?,
                '\'' => {
                    let (quoted, rest) = self.text[self.at..].split_once('\'')?;
                    self.is_clear(quoted)?;
                    self.at = self.text.len() - rest.len();
                    let word = self.word.get_or_insert_default();
                    word.made = true;
                    word.text.push_str(quoted);
                }
                '"' => self.double_quoted()?,
                '$' => self.variable()?,
                '\\' => self.escaped()?,
                '*' | '?' => {
                    let word = self.word.get_or_insert_default();
                    word.pattern = word.pattern.or(Some(word.text.len()));
                    word.text.push(c);
                }
                '=' => {
                    // At the start of a word some shells look for a program.
                    if self.word.is_none() && !self.is_at_an_end() {
                        return None;
                    }
                    let word = self.word.get_or_insert_default();
                    if word.value.is_none() && !word.made && is_name(&word.text) {
                        word.value = Some(word.text.len() + 1);
                    }
                    word.text.push(c);
                }
                // The brackets of a test.
                '[' | ']' if self.word.is_none() && self.is_at_an_end() => {
                    self.word.get_or_insert_default().text.push(c);
                }
                '[' | ']' | '{' => self.expands(c)?,
                '~' | '^' => {
                    // `~/x` is one name, and everything else can be several.
                    let home = c == '~' && self.word.is_none();
                    let home = home && (self.peek() == Some('/') || self.is_at_an_end());
                    let word = self.word.get_or_insert_default();
                    word.open = true;
                    if !home {
                        word.pattern = word.pattern.or(Some(word.text.len()));
                    }
                    word.text.push(c);
                }
                c if c.is_alphanumeric() || "_-./,:+@%".contains(c) => {
                    self.word.get_or_insert_default().text.push(c);
                }
                _ => return None,
            }
        }
        self.word_ends();
        if self.has_begun() {
            self.command_ends(self.at, Join::Always)?;
        }
        (!self.waits && self.waiting.is_none()).then_some(())
    }

    fn has_begun(&self) -> bool {
        !self.words.is_empty() || self.file.is_some() || self.wants_file
    }

    fn word_ends(&mut self) {
        if let Some(word) = self.word.take() {
            if std::mem::take(&mut self.wants_file) {
                self.file = Some(word);
            } else {
                self.words.push(word);
            }
        }
    }

    fn is_at_an_end(&self) -> bool {
        self.peek().is_none_or(|c| ENDS.contains(c))
    }

    fn command_ends(&mut self, end: usize, next: Join) -> Option<()> {
        self.word_ends();
        if self.wants_file || self.words.is_empty() {
            return None;
        }
        if self.words[0].value.is_none() {
            self.done.push(Command {
                join: self.join,
                words: std::mem::take(&mut self.words),
                file: self.file.take(),
                lines: None,
                raw: self.text[self.start..end].to_owned(),
                start: self.start,
            });
            self.join = next;
        } else {
            self.assign()?;
            self.set = end;
            // A value is always set, so the next command does not depend on it.
            self.join = match next {
                Join::Always | Join::IfDone => Join::Always,
                Join::IfFailed | Join::Fed => return None,
            };
        }
        self.waits = false;
        self.start = self.at;
        Some(())
    }

    /// Only the start of the text sets a value, and each one only once.
    fn assign(&mut self) -> Option<()> {
        if !self.done.is_empty() || self.waiting.is_some() || self.file.is_some() {
            return None;
        }
        for word in std::mem::take(&mut self.words) {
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
        Some(())
    }

    /// `> /dev/null`, `2> /dev/null` and `2>&1`, or `> file` and `>> file`
    fn redirect(&mut self) -> Option<()> {
        // A number is the name of a stream.
        let stream = self
            .word
            .take_if(|word| !word.made && is_number(&word.text));
        if stream
            .as_ref()
            .is_some_and(|word| !matches!(word.text.as_str(), "1" | "2"))
        {
            return None;
        }
        self.word_ends();
        if self.next_if('&') {
            let stream = self.next()?;
            return (matches!(stream, '1' | '2') && self.is_at_an_end()).then_some(());
        }
        self.next_if('>');
        if self.drops_output() {
            return Some(());
        }
        if stream.is_some() || self.file.is_some() || self.wants_file {
            return None;
        }
        self.skip_blanks();
        self.wants_file = true;
        (!self.is_at_an_end()).then_some(())
    }

    fn skip_blanks(&mut self) {
        while self.next_if(' ') || self.next_if('\t') {}
    }

    fn drops_output(&mut self) -> bool {
        let from = self.at;
        self.skip_blanks();
        const NOWHERE: &str = "/dev/null";
        if self.text[self.at..].starts_with(NOWHERE) {
            self.at += NOWHERE.len();
            if self.is_at_an_end() {
                return true;
            }
        }
        self.at = from;
        false
    }

    /// `<<'EOF'`, or `<<EOF` if the shell finds nothing in the lines to fill in
    fn here_document(&mut self) -> Option<()> {
        let names_a_stream = self.word.as_ref().is_some_and(|word| is_number(&word.text));
        if names_a_stream || !self.next_if('<') || self.waiting.is_some() {
            return None;
        }
        self.word_ends();
        self.skip_blanks();
        let quote = self.peek().filter(|c| matches!(c, '\'' | '"'));
        self.at += quote.map_or(0, char::len_utf8);
        let rest = &self.text[self.at..];
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let name = &rest[..rest.find(|c| !is_name(c)).unwrap_or(rest.len())];
        self.at += name.len();
        let closed = quote.is_none_or(|quote| self.next_if(quote));
        if name.is_empty() || !closed || !self.is_at_an_end() || self.wants_file {
            return None;
        }
        let quoted = quote.is_some();
        self.waiting = Some((self.done.len(), End { name, quoted }));
        Some(())
    }

    /// Hand the lines that follow to the command that waits for them.
    fn lines(&mut self) -> Option<()> {
        let Some((command, end)) = self.waiting else {
            return Some(());
        };
        let from = self.at;
        for line in self.text[from..].split_inclusive('\n') {
            let until = self.at;
            self.at += line.len();
            if line.strip_suffix('\n').unwrap_or(line) != end.name {
                continue;
            }
            let lines = &self.text[from..until];
            if !end.quoted && lines.contains(['$', '`', '\\']) {
                return None;
            }
            let command = self.done.get_mut(command)?;
            command.raw = format!("{}\n{lines}", command.raw);
            command.lines = Some(lines.to_owned());
            self.waiting = None;
            return Some(());
        }
        None
    }

    /// The next character stands for itself, and the next line goes on with
    /// this one.
    fn escaped(&mut self) -> Option<()> {
        let c = self.next()?;
        if c == '\n' {
            return Some(());
        }
        let word = self.word.get_or_insert_default();
        word.made = true;
        // A single quote has no other way into a quoted text.
        word.escaped |= c != '\'';
        word.text.push(c);
        Some(())
    }

    fn double_quoted(&mut self) -> Option<()> {
        self.word.get_or_insert_default().made = true;
        let from = self.at;
        loop {
            let c = self.next()?;
            let next = self.peek();
            if c == '$' && next != Some('"') {
                self.variable()?;
                continue;
            }
            let word = self.word.get_or_insert_default();
            match c {
                '"' => return self.is_clear(&self.text[from..self.at]),
                '`' => return None,
                '$' => {
                    word.escaped = true;
                    word.text.push(c);
                }
                '\\' => {
                    word.escaped = true;
                    let next = next?;
                    if !matches!(next, '$' | '`' | '"' | '\\' | '\n') {
                        word.text.push(c);
                    }
                    if next != '\n' {
                        word.text.push(next);
                    }
                    self.at += next.len_utf8();
                }
                c => word.text.push(c),
            }
        }
    }

    /// `src/[id]` and `*.{js,ts}`
    fn expands(&mut self, c: char) -> Option<()> {
        let from = self.at - c.len_utf8();
        if c == '{' {
            // Followed by anything else it opens a group.
            let known = |c: char| c.is_alphanumeric() || "_-./,:+@%*".contains(c);
            let rest = &self.text[self.at..];
            let end = rest.find(|c| !known(c))?;
            self.at += end;
            self.next_if('}').then_some(())?;
        }
        let word = self.word.get_or_insert_default();
        word.open = true;
        word.pattern = word.pattern.or(Some(word.text.len()));
        word.text.push_str(&self.text[from..self.at]);
        Some(())
    }

    /// The value of a name that the text itself has set.
    fn variable(&mut self) -> Option<()> {
        let braces = self.next_if('{');
        let rest = &self.text[self.at..];
        let is_part = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let name = &rest[..rest.find(|c| !is_part(c)).unwrap_or(rest.len())];
        self.at += name.len();
        if braces && !self.next_if('}') {
            return None;
        }
        // Some shells read more behind a name, as in $D:h or $D[1].
        if matches!(self.peek(), Some(':' | '[')) {
            return None;
        }
        let value = self.values.get(name)?;
        let word = self.word.get_or_insert_default();
        word.made = true;
        word.text.push_str(value);
        Some(())
    }
}

fn is_number(text: &str) -> bool {
    text.chars().all(|c| c.is_ascii_digit())
}

fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
