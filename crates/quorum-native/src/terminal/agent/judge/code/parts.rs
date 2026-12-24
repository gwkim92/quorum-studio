//! The strings of a small program and the code around them.
use super::super::places;
use super::super::roles::Language;
use super::super::shell::UNKNOWN;

#[derive(Default)]
pub(super) struct Parts {
    /// A sign stands for each part that only the running program knows.
    pub(super) strings: Vec<String>,
    /// The strings of one list as one text.
    lists: Vec<String>,
    /// The code with a quote in the place of each string.
    pub(super) code: String,
    /// The string behind each of these quotes, on its own.
    pub(super) texts: Vec<Text>,
    pub(super) comments: String,
    /// What stands between slashes.
    pub(super) expressions: Vec<String>,
    /// Backticks, which start a program in some languages.
    pub(super) runs: bool,
}

/// One string, with a sign for each part that only the running program knows.
#[derive(Default)]
pub(super) struct Text {
    pub(super) text: String,
    /// The variables behind these signs. None stands for other code.
    pub(super) names: Vec<Option<String>>,
}

/// How a language puts code into a string.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Places {
    /// `f'{x}'`
    Python,
    /// `${x}` between backticks
    Script,
    /// `#{x}` of Ruby, `{$x}` of PHP and `@{[x]}` of Perl
    General,
    /// Only gaps that something else fills in
    None,
}

impl Parts {
    /// None if a string stays open.
    pub(super) fn of(text: &str, language: Language) -> Option<Self> {
        let signs: Vec<char> = text.chars().collect();
        let mut parts = Self::default();
        let mut inside = Vec::new();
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
                let places = parts.places(*sign, language);
                let (from, end, behind) = borders(&signs, at, language, places)?;
                let (text, code) = fill(&signs[from..end], places);
                inside.extend(code);
                parts.runs |= *sign == '`';
                parts.string(text, &signs[behind..]);
                at = behind;
            } else {
                parts.code.push(*sign);
                at += 1;
            }
        }
        // The code inside of a string is code like the rest.
        for code in inside {
            parts.add(Self::of(&code, language)?);
        }
        Some(parts)
    }

    fn add(&mut self, other: Self) {
        self.code.push('\n');
        self.code.push_str(&other.code);
        self.comments.push_str(&other.comments);
        self.strings.extend(other.strings);
        self.lists.extend(other.lists);
        self.texts.extend(other.texts);
        self.expressions.extend(other.expressions);
        self.runs |= other.runs;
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
            .then(|| closing(&signs[..line_end(signs, at)], at, Places::None))
            .flatten()
    }

    /// How code stands in the string that begins now. The letters in front of a
    /// string of Python belong to it, not to the code.
    fn places(&mut self, sign: char, language: Language) -> Places {
        match language {
            Language::Script if sign == '`' => Places::Script,
            Language::General if sign != '\'' => Places::General,
            Language::Python => {
                let name = |c: char| c.is_alphanumeric() || c == '_';
                let rest = self.code.trim_end_matches(name).len();
                let letters = self.code[rest..].to_ascii_lowercase();
                if letters.is_empty() || !letters.chars().all(|c| "bfrtu".contains(c)) {
                    return Places::None;
                }
                self.code.truncate(rest);
                match letters.contains(['f', 't']) {
                    true => Places::Python,
                    false => Places::None,
                }
            }
            _ => Places::None,
        }
    }

    fn string(&mut self, text: Text, behind: &[char]) {
        let mut string = text.text.clone();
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
        self.code.push('"');
        self.texts.push(text);
        add(&mut self.lists, &string, joined || listed);
        add(&mut self.strings, &string, joined);
    }

    /// What the strings of a list become if the program joins them.
    pub(super) fn joined(&self) -> String {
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

/// Where the text of a string begins and ends, and where the code goes on.
fn borders(
    signs: &[char],
    at: usize,
    language: Language,
    places: Places,
) -> Option<(usize, usize, usize)> {
    let sign = signs[at];
    if language == Language::Python && signs[at..].starts_with(&[sign; 3]) {
        let mut end = at + 3;
        while !signs.get(end..)?.starts_with(&[sign; 3]) {
            end += 1 + usize::from(signs[end] == '\\');
        }
        return Some((at + 3, end, end + 3));
    }
    let end = closing(signs, at, places)?;
    Some((at + 1, end, end + 1))
}

/// Where the text ends that begins with the sign at this place.
fn closing(signs: &[char], start: usize, places: Places) -> Option<usize> {
    let mut at = start + 1;
    let mut set = false;
    while let Some(sign) = signs.get(at) {
        match sign {
            '\\' => at += 1,
            '[' if signs[start] == '/' => set = true,
            ']' => set = false,
            _ if *sign == signs[start] && !set => return Some(at),
            _ => {
                if let Some((_, end)) = code_in(signs, at, places) {
                    at = end;
                }
            }
        }
        at += 1;
    }
    None
}

/// The borders of the code that begins at this place of a string: its first
/// sign, and the brace behind it.
fn code_in(signs: &[char], at: usize, places: Places) -> Option<(usize, usize)> {
    let next = signs.get(at + 1);
    let open = match (places, signs[at]) {
        (Places::Python, '{') if next != Some(&'{') => at,
        (Places::Script, '$') | (Places::General, '#' | '@') if next == Some(&'{') => at + 1,
        (Places::General, '{') if next == Some(&'$') => at,
        _ => return None,
    };
    let mut depth = 0;
    let mut end = open;
    while let Some(sign) = signs.get(end) {
        match sign {
            '{' => depth += 1,
            '}' if depth == 1 => return Some((open + 1, end)),
            '}' => depth -= 1,
            '`' => end = closing(signs, end, places)?,
            '\'' | '"' => end = closing(signs, end, Places::None)?,
            _ => {}
        }
        end += 1;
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
/// and the code that does this.
fn fill(signs: &[char], places: Places) -> (Text, Vec<String>) {
    let mut text = Text::default();
    let mut inside = Vec::new();
    let mut plain = String::new();
    let mut at = 0;
    while let Some(sign) = signs.get(at) {
        let next = signs.get(at + 1);
        // `\{`, and `{{` in a string of Python
        let pair = places == Places::Python && matches!(sign, '{' | '}') && next == Some(sign);
        if *sign == '\\' || pair {
            plain.push(*sign);
            plain.extend(next.filter(|_| !pair));
            at += 2;
        } else if let Some((from, end)) = code_in(signs, at, places) {
            text.add(&std::mem::take(&mut plain), places);
            let code: String = signs[from..end].iter().collect();
            text.text.push(UNKNOWN);
            text.names.push(only_name(&code));
            inside.push(code);
            at = end + 1;
        } else {
            plain.push(*sign);
            at += 1;
        }
    }
    text.add(&plain, places);
    (text, inside)
}

impl Text {
    /// A stretch without code. Later the program can still put something into
    /// `{x}`, `%s` and the like.
    fn add(&mut self, plain: &str, places: Places) {
        let plain = places::decoded(plain);
        let mut rest = plain.as_str();
        // Other braces of a string with code are only signs.
        let gaps: &[char] = match places {
            Places::Python | Places::Script => &['%', UNKNOWN],
            Places::General | Places::None => &['$', '#', '{', '%', UNKNOWN],
        };
        while let Some(at) = rest.find(gaps) {
            self.text.push_str(&rest[..at]);
            rest = &rest[at..];
            let length = gap(rest);
            match length {
                0 => self.text.push_str(&rest[..1]),
                _ => {
                    self.text.push(UNKNOWN);
                    self.names.push(None);
                }
            }
            rest = &rest[length.max(1)..];
        }
        self.text.push_str(rest);
    }
}

/// The variable of which this code consists.
fn only_name(code: &str) -> Option<String> {
    let name = code.trim();
    let known = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let starts = name.starts_with(|c: char| !c.is_ascii_digit());
    (starts && name.chars().all(known)).then(|| name.to_owned())
}

/// The length of a place such as `${x}`, `#{x}`, `{x}` or `%s`.
fn gap(text: &str) -> usize {
    if text.starts_with(UNKNOWN) {
        return 1;
    }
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
