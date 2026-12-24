//! Reads a shell text into its commands, as far as that needs no execution.
//! It keeps what a command reads: files, texts and the output of others.
use std::ops::Range;

/// Stands for a part that only a running shell could fill in.
pub(super) const UNKNOWN: char = '\u{1a}';
/// Around the name of a variable, inside and outside of quotes. A command
/// cannot contain these signs itself.
const QUOTED: char = '\u{1b}';
const BARE: char = '\u{1c}';
const END: char = '\u{1d}';
const DEEPEST: usize = 6;

/// A command that stands inside of a word.
#[derive(Clone, Debug)]
pub(super) struct Inner {
    pub(super) text: String,
    pub(super) place: Range<usize>,
    pub(super) kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// `$(…)`: its output becomes a part of the word.
    Part,
    /// `<(…)`: the program opens its output like a file.
    File,
    /// `>(…)`: it reads what the program writes.
    Reader,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Word {
    /// The text without quotes.
    text: String,
    /// The shell makes several words of `{a,b}`.
    braces: bool,
    pub(super) inner: Vec<Inner>,
    /// Where it stands in the text that was read.
    pub(super) place: Range<usize>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Command {
    pub(super) words: Vec<Word>,
    /// Files that it reads and writes by redirection.
    pub(super) reads: Vec<Word>,
    pub(super) writes: Vec<Word>,
    /// Texts that it reads, such as here-documents.
    pub(super) texts: Vec<Word>,
    /// It reads what the command before it writes.
    pub(super) piped: bool,
    /// A group in brackets ends behind it.
    pub(super) closes: bool,
    pub(super) joint: Joint,
}

/// What stands between a command and the one before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Joint {
    /// `&&`: it only runs if the one before it was successful.
    And,
    /// `||`
    Or,
    /// Anything else, such as `;`, a new line or a bracket.
    #[default]
    Other,
}

#[derive(Debug, Default)]
pub(super) struct Script {
    pub(super) commands: Vec<Command>,
    pub(super) comments: Vec<Range<usize>>,
    /// Some commands stand in brackets, a condition, a loop or a function.
    pub(super) blocks: bool,
    /// Some of them can run again, so their order in the text says nothing.
    pub(super) repeats: bool,
}

/// Words that begin a part with commands of its own.
const BLOCKS: &[&str] = &["{", "case", "if"];
/// The same for parts that can run several times.
const REPEATED: &[&str] = &[
    "for", "foreach", "function", "repeat", "select", "until", "while",
];

impl Script {
    /// Whether this is a `cd` to a place that the text tells for sure, and the
    /// next command only runs there.
    pub(super) fn leads_on(&self, at: usize) -> bool {
        let command = &self.commands[at];
        let words: Vec<_> = command.words.iter().map(Word::plain).collect();
        let named = matches!(words[..], [Some("cd"), Some(path)] if !path.starts_with('-'));
        let next = self.commands.get(at + 1);
        named
            && !self.blocks
            && !command.piped
            && command.joint != Joint::Or
            && next.is_none_or(|next| next.joint == Joint::And)
    }
}

impl Command {
    fn is_empty(&self) -> bool {
        self.parts().next().is_none()
    }

    /// All words, also those of its files and texts.
    pub(super) fn parts(&self) -> impl Iterator<Item = &Word> {
        let parts = [&self.words, &self.reads, &self.writes, &self.texts];
        parts.into_iter().flatten()
    }
}

impl Word {
    /// Its text, if no shell makes anything else of it.
    fn plain(&self) -> Option<&str> {
        let open = |c: char| matches!(c, '*' | '?' | '[' | '{' | QUOTED | BARE | UNKNOWN);
        (self.inner.is_empty() && !self.text.contains(open)).then_some(&self.text)
    }

    /// The variables in it, each as it stands between the braces.
    pub(super) fn variables(&self) -> impl Iterator<Item = &str> {
        let starts = self.text.split([QUOTED, BARE]).skip(1);
        starts.filter_map(|text| text.split(END).next())
    }

    /// The variable that gets its own value back, as in `A=${A:-b}`.
    pub(super) fn keeps(&self) -> Option<&str> {
        let (name, value) = self.text.split_once('=')?;
        let inside = value.strip_prefix([QUOTED, BARE])?.strip_prefix(name)?;
        let only = inside.find(END) == Some(inside.len() - 1);
        let whole = !inside.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        (is_variable(name) && only && whole).then_some(name)
    }

    /// Whether its variables can become several words.
    pub(super) fn splits(&self) -> bool {
        self.text.contains(BARE)
    }

    /// The words that the shell makes of it. `value` knows the variables.
    pub(super) fn filled(&self, value: impl Fn(&str) -> String) -> Vec<String> {
        let mut words = vec![String::new()];
        let mut rest = self.text.as_str();
        while let Some(at) = rest.find([QUOTED, BARE]) {
            let last = words.last_mut().expect("never empty");
            last.push_str(&rest[..at]);
            let bare = rest[at..].starts_with(BARE);
            let (name, after) = rest[at + 1..].split_once(END).unwrap_or_default();
            let value = value(name);
            // A value without quotes around it can become several words.
            let mut parts = value.split(|c: char| bare && c.is_whitespace());
            last.push_str(parts.next().unwrap_or_default());
            words.extend(parts.map(str::to_owned));
            rest = after;
        }
        words.last_mut().expect("never empty").push_str(rest);
        match self.braces {
            true => {
                let all = words
                    .iter()
                    .flat_map(|word| super::places::alternatives(word));
                all.collect()
            }
            false => words,
        }
    }
}

/// Whether a variable can have this name.
pub(super) fn is_variable(name: &str) -> bool {
    let known = |sign: char| sign.is_ascii_alphanumeric() || sign == '_';
    name.chars().all(known) && name.starts_with(|sign: char| !sign.is_ascii_digit())
}

/// None if a quote or a bracket stays open.
pub(super) fn read(text: &str) -> Option<Script> {
    let mut reader = Reader::new(text, 0);
    let commands = reader.commands(false)?;
    let begins = |words: &[&str]| {
        let mut first = commands.iter().filter_map(|command| command.words.first());
        first.any(|word| words.contains(&word.text.as_str()))
    };
    let repeats = reader.functions || begins(REPEATED);
    Some(Script {
        blocks: repeats || reader.brackets || begins(BLOCKS),
        repeats,
        commands,
        comments: reader.comments,
    })
}

/// A here-document whose text begins on the next line.
struct Document {
    command: usize,
    end: String,
    indented: bool,
    // The shell leaves everything in it as it is.
    plain: bool,
}

struct Reader {
    signs: Vec<char>,
    at: usize,
    depth: usize,
    comments: Vec<Range<usize>>,
    // Round brackets around commands, and those behind the name of a function.
    brackets: bool,
    functions: bool,
}

impl Reader {
    fn new(text: &str, depth: usize) -> Self {
        Self {
            signs: text.chars().collect(),
            at: 0,
            depth,
            comments: Vec::new(),
            brackets: false,
            functions: false,
        }
    }

    fn peek(&self) -> Option<char> {
        self.signs.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let sign = self.peek();
        self.at += usize::from(sign.is_some());
        sign
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = text
            .chars()
            .enumerate()
            .all(|(i, c)| self.signs.get(self.at + i) == Some(&c));
        if found {
            self.at += text.chars().count();
        }
        found
    }

    fn text(&self, place: Range<usize>) -> String {
        self.signs[place].iter().collect()
    }

    fn until(&mut self, end: char) -> Option<String> {
        let length = self.signs[self.at..].iter().position(|c| *c == end)?;
        let text = self.text(self.at..self.at + length);
        self.at += length + 1;
        Some(text)
    }

    /// The text up to the bracket that closes the one just read.
    fn enclosed(&mut self, [open, close]: [char; 2]) -> Option<String> {
        let start = self.at;
        let mut depth = 1;
        while depth > 0 {
            let sign = self.next()?;
            depth += i32::from(sign == open) - i32::from(sign == close);
        }
        Some(self.text(start..self.at - 1))
    }

    /// All commands up to the end, or up to the bracket that closes a group.
    fn commands(&mut self, group: bool) -> Option<Vec<Command>> {
        let mut all: Vec<Command> = Vec::new();
        let mut command = Command::default();
        let mut waiting: Vec<Document> = Vec::new();
        let mut open = 0;
        loop {
            let Some(sign) = self.peek() else {
                if group {
                    return None;
                }
                break;
            };
            // A line goes on behind a backslash.
            if matches!(sign, ' ' | '\t') || self.eat("\\\n") {
                self.at += usize::from(sign != '\\');
                continue;
            }
            if sign == '#' {
                // `(#i)x` is a pattern of some shells.
                let behind = self.signs.get(self.at + 1);
                if self.at > 0
                    && self.signs[self.at - 1] == '('
                    && behind.is_some_and(|c| c.is_alphanumeric())
                {
                    return None;
                }
                self.comment();
                continue;
            }
            if matches!(sign, '<' | '>') || sign == '&' && self.signs.get(self.at + 1) == Some(&'>')
            {
                self.redirection(&mut command, all.len(), &mut waiting)?;
                continue;
            }
            if !matches!(sign, '\n' | ';' | '&' | '|' | '(' | ')') {
                let start = self.at;
                let word = self.word()?;
                // Whatever stands here, the next round begins behind it.
                if self.at == start {
                    return None;
                }
                // `2>` and `1>&2`
                let number = matches!(self.peek(), Some('<' | '>'))
                    && word.text.chars().all(|c| c.is_ascii_digit());
                if number {
                    continue;
                }
                // Some shells take a command right behind `[[ … ]]`.
                let tested = word.text == "]]" && command.words.iter().any(|w| w.text == "[[");
                command.words.push(word);
                if tested {
                    all.push(std::mem::take(&mut command));
                }
                continue;
            }
            self.at += 1;
            // A line can end behind such a sign.
            let same = command.is_empty() && matches!(sign, '\n' | '(');
            let joint = match sign {
                '&' if self.eat("&") => Joint::And,
                '|' if self.eat("|") => Joint::Or,
                _ if same => command.joint,
                _ => Joint::Other,
            };
            let pipe = sign == '|' && joint == Joint::Other;
            let piped = pipe || command.is_empty() && command.piped;
            if piped {
                self.eat("&");
            }
            if !command.is_empty() {
                all.push(std::mem::take(&mut command));
            }
            command.piped = piped;
            command.joint = joint;
            if !group {
                self.brackets |= matches!(sign, '(' | ')');
                self.functions |= sign == '(' && self.peek() == Some(')');
            }
            match sign {
                '\n' => self.documents(&mut all, &mut waiting)?,
                '(' => open += 1,
                ')' if group && open == 0 => return Some(all),
                ')' => {
                    open -= i32::from(open > 0);
                    if let Some(last) = all.last_mut() {
                        last.closes = true;
                    }
                }
                _ => {}
            }
        }
        if !command.is_empty() {
            all.push(command);
        }
        self.documents(&mut all, &mut waiting)?;
        Some(all)
    }

    fn comment(&mut self) {
        let start = self.at;
        while self.peek().is_some_and(|c| c != '\n') {
            self.at += 1;
        }
        self.comments.push(start..self.at);
    }

    fn redirection(
        &mut self,
        command: &mut Command,
        index: usize,
        waiting: &mut Vec<Document>,
    ) -> Option<()> {
        let start = self.at;
        for (sign, kind) in [("<(", Kind::File), (">(", Kind::Reader)] {
            if self.eat(sign) {
                let mut word = Word::default();
                self.group(start, kind, &mut word)?;
                word.place = start..self.at;
                command.words.push(word);
                return Some(());
            }
        }
        if self.eat("<<<") {
            let text = self.target()?;
            command.texts.push(text);
            return Some(());
        }
        if self.eat("<<") {
            let indented = self.eat("-");
            self.blanks();
            let plain = matches!(self.peek(), Some('\'' | '"' | '\\'));
            waiting.push(Document {
                command: index,
                end: self.word()?.text,
                indented,
                plain,
            });
            // The command counts, even if it has no words of its own.
            command.texts.push(Word::default());
            return Some(());
        }
        let reads = self.peek() == Some('<');
        let mut last = ' ';
        while let Some(sign) = self.peek().filter(|c| matches!(c, '<' | '>' | '&' | '|')) {
            last = sign;
            self.at += 1;
        }
        let only_reads = reads && last != '>';
        self.blanks();
        if matches!(self.peek(), Some('<' | '>')) {
            // `> >(…)`: the next round reads it.
            return Some(());
        }
        let target = self.word()?;
        let stream = last == '&' && target.text.chars().all(|c| c.is_ascii_digit() || c == '-');
        match (stream, only_reads) {
            (true, _) => {}
            (_, true) => command.reads.push(target),
            (_, false) => command.writes.push(target),
        }
        Some(())
    }

    fn blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.at += 1;
        }
    }

    fn target(&mut self) -> Option<Word> {
        self.blanks();
        self.word()
    }

    /// The texts of here-documents follow the line that announces them.
    fn documents(&mut self, all: &mut [Command], waiting: &mut Vec<Document>) -> Option<()> {
        for document in waiting.drain(..) {
            let start = self.at;
            let mut text = String::new();
            while self.peek().is_some() {
                let line = self.until('\n').unwrap_or_else(|| {
                    let rest = self.text(self.at..self.signs.len());
                    self.at = self.signs.len();
                    rest
                });
                let line = match document.indented {
                    true => line.trim_start_matches('\t'),
                    false => &line,
                };
                if line == document.end {
                    break;
                }
                text.push_str(line);
                text.push('\n');
            }
            let mut word = match document.plain {
                true => Word {
                    text,
                    ..Word::default()
                },
                false => Reader::new(&text, self.depth).quoted(None)?,
            };
            word.place = start..self.at;
            // Its commands were read from a copy, so their places say nothing.
            word.inner.iter_mut().for_each(|inner| inner.place = 0..0);
            let texts = &mut all.get_mut(document.command)?.texts;
            match texts.iter_mut().find(|text| text.place.is_empty()) {
                Some(place) => *place = word,
                None => texts.push(word),
            }
        }
        Some(())
    }

    fn word(&mut self) -> Option<Word> {
        let start = self.at;
        let mut word = Word::default();
        while let Some(sign) = self.peek() {
            if sign == '(' && self.is_pattern(&word.text) {
                self.at += 1;
                let inside = self.enclosed(['(', ')'])?;
                // `*(D)` includes hidden files.
                if inside.contains('D') && !inside.contains('|') {
                    return None;
                }
                // `@(a|b)`, `!(a)` and the like: the sign belongs to it.
                if word.text.ends_with(['!', '*', '+', '?', '@']) {
                    word.text.pop();
                }
                word.text.push(UNKNOWN);
                continue;
            }
            if sign == '(' && word.text == "=" {
                // The `<(…)` of another shell.
                self.at += 1;
                word.text.clear();
                self.group(start, Kind::File, &mut word)?;
                continue;
            }
            if " \t\n;&|()<>".contains(sign) {
                break;
            }
            self.at += 1;
            match sign {
                '\\' => word.text.extend(self.next().filter(|sign| *sign != '\n')),
                '\'' => word.text.push_str(&self.until('\'')?),
                '"' => {
                    let inner = self.quoted(Some('"'))?;
                    word.text.push_str(&inner.text);
                    word.inner.extend(inner.inner);
                }
                '$' if self.eat("'") => word.text.push_str(&self.escaped()?),
                '$' if self.peek() == Some('"') => {}
                '$' | '`' => self.expansion(sign, BARE, &mut word)?,
                _ => {
                    word.braces |= sign == '{';
                    word.text.push(sign);
                }
            }
        }
        word.place = start..self.at;
        Some(word)
    }

    /// Whether a bracket behind this text belongs to a pattern such as
    /// `.(a|b)`, and not to a function, a list or a word of the shell.
    fn is_pattern(&self, before: &str) -> bool {
        let list = before.ends_with('=');
        let keyword = matches!(before, "" | "!" | "elif" | "for" | "if" | "until" | "while");
        !list && !keyword && self.signs.get(self.at + 1) != Some(&')')
    }

    /// The text up to this quote, or the whole rest.
    fn quoted(&mut self, end: Option<char>) -> Option<Word> {
        let mut word = Word::default();
        loop {
            match self.next() {
                None => return end.is_none().then_some(word),
                sign if sign == end => return Some(word),
                Some('\\') => match self.next()? {
                    '\n' => {}
                    sign @ ('$' | '`' | '"' | '\\') => word.text.push(sign),
                    sign => word.text.extend(['\\', sign]),
                },
                Some(sign @ ('$' | '`')) => self.expansion(sign, QUOTED, &mut word)?,
                Some(sign) => word.text.push(sign),
            }
        }
    }

    /// `$'…'` with signs such as `\x41`.
    fn escaped(&mut self) -> Option<String> {
        let mut text = String::new();
        loop {
            match self.next()? {
                '\'' => return Some(super::places::decoded(&text)),
                '\\' => {
                    text.push('\\');
                    text.push(self.next()?);
                }
                sign => text.push(sign),
            }
        }
    }

    /// `$NAME`, `${NAME}`, `$(…)` and `…` in backticks.
    fn expansion(&mut self, sign: char, mark: char, word: &mut Word) -> Option<()> {
        let start = self.at - 1;
        if sign == '`' {
            return self.backticks(start, word);
        }
        if self.eat("(") {
            return self.group(start, Kind::Part, word);
        }
        let name = if self.eat("{") {
            // `${A:-$(b)}` starts a command.
            self.enclosed(['{', '}'])
                .filter(|name| !name.contains(['(', '`']))?
        } else {
            let rest = &self.signs[self.at..];
            let length = match rest.first() {
                Some('@' | '*' | '#' | '?' | '!' | '-' | '$' | '0'..='9') => 1,
                _ => rest
                    .iter()
                    .position(|c| !c.is_ascii_alphanumeric() && *c != '_')
                    .unwrap_or(rest.len()),
            };
            self.at += length;
            self.text(self.at - length..self.at)
        };
        match name.is_empty() {
            true => word.text.push('$'),
            false => word
                .text
                .extend([mark].into_iter().chain(name.chars()).chain([END])),
        }
        Some(())
    }

    fn backticks(&mut self, start: usize, word: &mut Word) -> Option<()> {
        let mut text = String::new();
        loop {
            match self.next()? {
                '`' => break,
                '\\' if matches!(self.peek(), Some('`' | '\\' | '$')) => text.extend(self.next()),
                sign => text.push(sign),
            }
        }
        word.text.push(UNKNOWN);
        word.inner.push(Inner {
            text,
            place: start..self.at,
            kind: Kind::Part,
        });
        Some(())
    }

    /// The commands up to the closing bracket, as a part of this word.
    fn group(&mut self, start: usize, kind: Kind, word: &mut Word) -> Option<()> {
        if self.depth == DEEPEST {
            return None;
        }
        let from = self.at;
        self.depth += 1;
        self.commands(true)?;
        self.depth -= 1;
        word.text.push(UNKNOWN);
        word.inner.push(Inner {
            text: self.text(from..self.at - 1),
            place: start..self.at,
            kind,
        });
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(words: &[Word]) -> String {
        let value = |name: &str| match name {
            "A" => "1".into(),
            "MANY" => "x y".into(),
            _ => UNKNOWN.into(),
        };
        let texts: Vec<_> = words.iter().flat_map(|word| word.filled(value)).collect();
        texts.join("·").replace(UNKNOWN, "?")
    }

    fn seen(text: &str) -> Vec<String> {
        let line = |command: &Command| {
            let mut line = shown(&command.words);
            for (sign, words) in [
                (" < ", &command.reads),
                (" > ", &command.writes),
                (" <<< ", &command.texts),
            ] {
                if !words.is_empty() {
                    line.push_str(sign);
                    line.push_str(&shown(words));
                }
            }
            if command.piped {
                line.insert_str(0, "| ");
            }
            line
        };
        read(text).unwrap().commands.iter().map(line).collect()
    }

    #[test]
    fn commands_words_pipes_and_files_are_told_apart() {
        for (text, commands) in [
            ("a 'b c' \"d\\\"e\" f\\ g", vec!["a·b c·d\"e·f g"]),
            ("a && b || c; d & e", vec!["a", "b", "c", "d", "e"]),
            ("a | b |& c\n| d", vec!["a", "| b", "| c", "| d"]),
            ("a |\n b", vec!["a", "| b"]),
            ("a 2>&1 >x 2>>y <z &>w <>v", vec!["a < z > x·y·w·v"]),
            ("(a; b) | c", vec!["a", "b", "| c"]),
            ("a # don't\nb", vec!["a", "b"]),
            ("a $A \"$A$B\" ${B}c ${B:-x}", vec!["a·1·1?·?c·?"]),
            ("a $MANY \"$MANY\"", vec!["a·x·y·x y"]),
            ("a $@ $1x $? cost$", vec!["a·?·?x·?·cost$"]),
            ("a $(b \"$(c)\") `d`", vec!["a·?·?"]),
            ("a <(b) >(c) =(d)", vec!["a·?·?·?"]),
            ("a > >(b) c", vec!["a·?·c"]),
            ("a .{b,c}d '{e,f}'", vec!["a·.bd·.cd·{e,f}"]),
            ("a .(b|c) @(d)e", vec!["a·.?·?e"]),
            ("a() { b; }", vec!["a", "{·b", "}"]),
            ("a=(b c)", vec!["a=", "b·c"]),
            ("a $'\\x2eb\\'' $\"c\"", vec!["a·.b'·c"]),
            ("a \\\n b", vec!["a·b"]),
            ("a b\\\nc", vec!["a·bc"]),
            ("case x in y) a;; esac", vec!["case·x·in·y", "a", "esac"]),
            ("if [[ a ]] b", vec!["if·[[·a·]]", "b"]),
            ("[[ a ]] && b | c", vec!["[[·a·]]", "b", "| c"]),
            ("a ]] b", vec!["a·]]·b"]),
        ] {
            assert_eq!(seen(text), commands, "{text}");
        }
        for open in [
            "a 'b",
            "a \"b",
            "a $(b",
            "a `b",
            "a ${b",
            "a ${b:-$(c)}",
            "a *(D)",
            "a (#i)b",
        ] {
            assert!(read(open).is_none(), "{open}");
        }
    }

    #[test]
    fn a_here_document_belongs_to_its_command() {
        for (text, commands) in [
            (
                "a <<'E' | b\ndon't $A\nE\nc",
                vec!["a <<< don't $A\n", "| b", "c"],
            ),
            ("a <<E <<-F\n$A\nE\n\tx\n\tF\nb", vec!["a <<< 1\n·x\n", "b"]),
            ("a <<< \"$A b\"", vec!["a <<< 1 b"]),
            ("a \"$(b <<'E'\nit's )\nE\n)\" c", vec!["a·?·c"]),
            ("a <<E\nrest", vec!["a <<< rest\n"]),
            ("a <<'E'\nb \\\nE\nc", vec!["a <<< b \\\n", "c"]),
        ] {
            assert_eq!(seen(text), commands, "{text}");
        }
    }

    #[test]
    fn every_word_knows_its_place() {
        let text = "a 'ä b' \"$(c d)\" # e\nf <<E\ng\nE";
        let script = read(text).unwrap();
        let at = |place: &Range<usize>| -> String {
            let signs = text.chars().skip(place.start);
            signs.take(place.len()).collect()
        };
        let first = &script.commands[0].words;
        assert_eq!(at(&first[1].place), "'ä b'");
        assert_eq!(at(&first[2].inner[0].place), "$(c d)");
        assert_eq!(first[2].inner[0].text, "c d");
        assert_eq!(at(&script.comments[0]), "# e");
        assert_eq!(at(&script.commands[1].texts[0].place), "g\nE");
    }
}
