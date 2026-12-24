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
    /// It gets a setting for a test.
    pub(super) set: bool,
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

/// Names that zsh or bash give a value or a meaning themselves, from their
/// lists of parameters. Some shells tie a name in small letters to one in
/// capital letters, so all of them stand here in small letters.
const OWN: &str = "aliases argc argv argv0 auto_resume buffer bufferlines builtins cdpath child_max \
    chpwd_functions columns commands comppostfuncs compprefuncs compreply compstate context \
    coproc correct_ignore correct_ignore_file cputype current cursor cutbuffer dirstack \
    dirstacksize egid emacs env errno errnos euid execignore fcedit fignore fpath \
    funcfiletrace funcname funcnest funcsourcetrace funcstack functions functions_source \
    functrace galiases gid globignore globsort groups home hostfile hostname hosttype ifs \
    ignoreeof infopath inputrc inside_emacs iprefix isuffix jobdirs jobstates jobtexts \
    keyboard_hack keymap keymaps keys keys_queued_count keytimeout killring lang langinfo \
    lastabortedsearch lastsearch lastwidget lbuffer lineno lines listmax logcheck logname \
    machtype mail mailcheck mailpath manpath mapfile mark match mbegin mend module_path \
    modules nameddirs nullcmd numeric oldpwd optarg opterr optind options ostype parameters \
    patchars path pending period periodic_functions pipestatus postdisplay postedit ppid \
    prebuffer precmd_functions predisplay preexec_functions prefix prompt prompt2 prompt3 \
    prompt4 prompt_command prompt_dirtrim prompt_eol_mark ps0 ps1 ps2 ps3 ps4 psvar pwd \
    qiprefix qisuffix random rbuffer readnullcmd region_active region_highlight registers \
    reply reportmemory reporttime reswords rprompt rprompt2 rps1 rps2 saliases savehist \
    seconds shell shellopts shlvl signals sprompt srandom status stty suffix suffix_active \
    suffix_end suffix_start sysparams term termcap terminfo terminfo_dirs textdomain \
    textdomaindir timefmt timeformat tmout tmpdir tmpprefix tmpsuffix try_block_error \
    try_block_interrupt tty ttyidle uid undo_change_no undo_limit_no userdirs usergroups \
    username vendor watch watchfmt widget widgetfunc widgets widgetstyle wordchars words \
    yank_active yank_end yank_start zbeep zdotdir zgdbm_tied";
const OWN_STARTS: [&str; 16] = [
    "ld_",
    "dyld_",
    "git_",
    "bash",
    "zsh",
    "lc_",
    "posix",
    "epoch",
    "hist",
    "comp_",
    "dis_",
    "readline_",
    "isearch",
    "zle_",
    "zcurses",
    "zftp",
];

/// Whether such a name keeps the value that the text gives to it. No name of
/// one character does, because a shell sets some of those itself.
fn keeps_a_value(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.len() > 1
        && !OWN.split_whitespace().any(|own| own == name)
        && !OWN_STARTS.iter().any(|start| name.starts_with(start))
}

/// Settings for one test, which change nothing about what a command deletes.
const OF_A_TEST: [&str; 6] = [
    "RUST_BACKTRACE",
    "CI",
    "NODE_ENV",
    "FORCE_COLOR",
    "NO_COLOR",
    "RUST_LOG",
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
        let set = self.takes_settings();
        if self.words[0].value.is_none() {
            self.done.push(Command {
                set,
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

    /// Take away `CI=1` and its like in front of a command.
    fn takes_settings(&mut self) -> bool {
        let is_one = |word: &Word| {
            let plain = |c: char| c.is_ascii_alphanumeric() || "_./-,:=".contains(c);
            word.value.is_some_and(|at| {
                let (name, value) = word.text.split_at(at);
                OF_A_TEST.contains(&&name[..at - 1]) && value.chars().all(plain)
            }) && !word.open
                && !word.escaped
                && word.pattern.is_none()
        };
        let count = self.words.iter().take_while(|word| is_one(word)).count();
        let follows = self.words.get(count);
        let takes = count > 0 && follows.is_some_and(|word| word.value.is_none());
        if takes {
            self.words.drain(..count);
        }
        takes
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
            if value.is_empty()
                || !value.chars().all(plain)
                || !keeps_a_value(name)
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
            command.raw = format!("{} \n{lines}", command.raw);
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
        if self.takes_a_message() {
            if let Some(end) = message(&self.text[self.at..]) {
                return self.message(end);
            }
        }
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

    /// Whether the text of `git commit` or of a new pull request comes next.
    fn takes_a_message(&self) -> bool {
        let words: Vec<&str> = self.words.iter().map(|word| word.text.as_str()).collect();
        self.word.is_none()
            && !self.wants_file
            && matches!(
                words.as_slice(),
                ["git", "commit", .., "-m"] | ["gh", "pr", "create", .., "--body"]
            )
    }

    fn message(&mut self, (lines, len): (std::ops::Range<usize>, usize)) -> Option<()> {
        let from = self.at;
        self.at += len;
        self.is_clear(&self.text[from..self.at])?;
        let word = self.word.get_or_insert_default();
        word.made = true;
        word.text.push_str(&self.text[from..][lines]);
        self.is_at_an_end().then_some(())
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

/// `$(cat <<'EOF'` with its lines and `)"`. Returns where the lines stand and
/// how long all of it is.
fn message(text: &str) -> Option<(std::ops::Range<usize>, usize)> {
    let rest = text.strip_prefix("$(cat <<")?;
    let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let (name, rest) = rest[1..].split_once(quote)?;
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if name.is_empty() || !name.chars().all(is_name) {
        return None;
    }
    let body = rest.strip_prefix('\n')?;
    let from = text.len() - body.len();
    let mut until = from;
    for line in body.split_inclusive('\n') {
        if line.strip_suffix('\n') == Some(name) {
            let rest = text[until + line.len()..].trim_start_matches([' ', '\t', '\n']);
            let after = rest.strip_prefix(")\"")?;
            let lines = &text[from..until];
            let closed = is_closed(lines)?;
            // An older shell looks for the end of an open quote behind it.
            let clean = !after.contains(['\'', '"', '`', ')']);
            return (closed || clean).then_some((from..until, text.len() - after.len()));
        }
        until += line.len();
    }
    None
}

/// Whether every shell finds the end of `$(` behind these lines. An older one
/// looks for the bracket without a regard for the lines. None if it could find
/// one in them.
fn is_closed(lines: &str) -> Option<bool> {
    let (mut open, mut rest) = (0usize, lines);
    while let Some(at) = rest.find(['(', ')', '\\', '\'', '"', '`']) {
        let sign = rest.as_bytes()[at];
        let named = rest[..at].ends_with('$');
        rest = &rest[at + 1..];
        match sign {
            b'(' => open += 1,
            b')' => open = open.checked_sub(1)?,
            b'\\' => return None,
            quote => {
                let Some(end) = rest.find(char::from(quote)) else {
                    return Some(false);
                };
                let quoted = &rest[..end];
                let more = quote != b'\'' && quoted.contains('\\')
                    || quote == b'"' && quoted.contains(['`', '$']);
                if named || more {
                    return None;
                }
                rest = &rest[end + 1..];
            }
        }
    }
    Some(open == 0)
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
