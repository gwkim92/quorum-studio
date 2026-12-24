//! One command: what its program does with each of its words, and which
//! programs it starts in turn.
use super::super::refusal::{Refusal, Rule};
use super::links::Target;
use super::output::{self, Output};
use super::places::{self, Use};
use super::roles::{self, Later, Role, Taken};
use super::shell::{Command, Joint, Kind, Script, UNKNOWN, Word, is_variable};
use super::{Care, Checked, MOST, Scene, deletes, effects, environment, find, git, name, script};
use super::{steps, written};
use crate::accounts::HOST_LOGINS;
use std::{collections::HashMap, ops::Range};

/// Programs whose first word is a file that they run.
pub(super) const RUN_A_FILE: &[&str] = &[".", "source"];
/// Programs after which nobody knows the value of the variables they name.
const FILL: &[&str] = &["getopts", "mapfile", "read", "readarray", "unset"];
/// Variables with which programs for hooks are switched off.
const HOOKS: &[(&str, &[&str])] = &[("HUSKY", &["0"]), ("LEFTHOOK", &["0", "false"])];
/// Words of a shell that change its folder.
const MOVES: &[&str] = &["cd", "chdir", "popd", "pushd"];
/// Ends of the variables that name a program.
const NAME_A_PROGRAM: &[&str] = &["ASKPASS", "COMMAND", "DIFF", "EDITOR", "PAGER", "SHELL"];
/// A command is looked at once for each value of its variables, up to this.
const MOST_CHOICES: usize = 64;
/// Other names for what a program reads anyway.
const STANDARD_INPUT: &[&str] = &["-", "/dev/fd/0", "/dev/stdin", "/proc/self/fd/0"];

pub(super) struct Judge {
    pub(super) scene: Scene,
    pub(super) care: Care,
    /// Parts of the text that need no second look. They are only text, or
    /// they were judged on their own.
    pub(super) settled: Vec<Range<usize>>,
    marks: Vec<Mark>,
    /// The value of each variable at the present look.
    chosen: HashMap<String, String>,
    /// `$_` shows the last word of the command before it.
    shows_last_words: bool,
    /// The present command is a `cd` that tells where the next one runs.
    leads_on: bool,
    /// This text has changed the folder.
    moved: bool,
}

/// What the rules have found out about a word of the present command.
#[derive(Clone, Copy, Default)]
struct Mark {
    settled: Option<bool>,
    /// Where the output of a command inside of the word goes.
    output: Output,
}

/// A word as the program gets it.
struct Arg {
    text: String,
    word: usize,
}

/// What a program can read besides the files that it names.
#[derive(Default)]
struct Input {
    piped: bool,
    texts: Vec<String>,
}

impl Judge {
    pub(super) fn new(scene: &Scene, commands: &[Command]) -> Self {
        let mut scene = scene.clone();
        let loaded = commands.iter().flat_map(written::saved_by);
        scene.loaded.extend(loaded);
        scene.written.extend(written::by_name(commands));
        scene.starts_files |= commands.iter().any(written::starts_a_file);
        let words = commands.iter().flat_map(Command::parts);
        let mut variables = words.flat_map(Word::variables);
        let shows_last_words = variables.any(|name| {
            let change = name.strip_prefix('_');
            change.is_some_and(|change| {
                !change.starts_with(|c: char| c == '_' || c.is_alphanumeric())
            })
        });
        Self {
            scene,
            care: Care::Usual,
            settled: Vec::new(),
            marks: Vec::new(),
            chosen: HashMap::new(),
            shows_last_words,
            leads_on: false,
            moved: false,
        }
    }

    /// Before each command of a text. Behind a `cd` only an unbroken row of
    /// `&&` tells where a command runs.
    pub(super) fn goes_on(&mut self, script: &Script, at: usize) {
        let command = &script.commands[at];
        self.scene.lost |= self.moved && !command.piped && command.joint != Joint::And;
        self.leads_on = script.leads_on(at);
    }

    /// Look at a command once for each value that its variables can have.
    pub(super) fn command(&mut self, command: &Command, output: Output) -> Checked {
        self.doubt_if(self.scene.splits_oddly() && command.words.iter().any(Word::splits));
        self.ask_if(self.shows_a_login(command));
        let kept = command.words.iter().filter_map(Word::keeps);
        self.scene.kept.extend(kept.map(str::to_owned));
        let start = self.settled.len();
        let mut settled: Option<Vec<_>> = None;
        for chosen in self.choices(command) {
            self.chosen = chosen;
            self.look(command, output)?;
            let mut now = self.settled.split_off(start);
            // A part is settled only if every look at it says so.
            now.retain(|place| settled.as_ref().is_none_or(|before| before.contains(place)));
            settled = Some(now);
        }
        self.settled.extend(settled.unwrap_or_default());
        Ok(())
    }

    /// Whether a variable with a login becomes a part of this command. A test
    /// shows nothing of it.
    fn shows_a_login(&self, command: &Command) -> bool {
        let first = command
            .words
            .first()
            .map(|word| word.filled(unknown).concat());
        let first = name(&first.unwrap_or_default());
        // Nothing stands behind the settings of `env A=1`.
        let (name, args) = written::innermost(command).unwrap_or((first, Vec::new()));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let words = command.parts().filter(|word| word.keeps().is_none());
        let variables: Vec<_> = words.flat_map(Word::variables).collect();
        let tests = matches!(name.as_str(), "[" | "[[" | "test") && !self.shows_last_words;
        let is_login = |name: &&str| environment::shows_login(name, |name| self.is_harmless(name));
        // `${!A}` stands for a variable that `A` names.
        let unclear = variables.iter().any(|name| name.starts_with('!'));
        let others = environment::shows_others(&name, &args);
        !tests && variables.iter().any(is_login) || self.scene.about_logins && (unclear || others)
    }

    /// Whether no login from outside stands in this variable: the text itself
    /// gives it a value, or the host takes it away. A profile of the shell could
    /// bring it back, so that is not enough for a text with other words about
    /// logins.
    pub(super) fn is_harmless(&self, name: &str) -> bool {
        let taken_away = HOST_LOGINS.contains(&name) && !self.scene.about_logins;
        taken_away || self.scene.values.contains_key(name) && !self.scene.kept.contains(name)
    }

    /// Files that the text writes and could start are judged like a part of it.
    pub(super) fn written(&mut self, commands: &[Command]) {
        if !self.scene.starts_files {
            return;
        }
        for text in written::into_files(commands) {
            self.ask_if(places::named_in(&text).is_some());
            // `${A}` is no variable of a shell in many languages.
            self.step_in(&text.replace("${", ""));
        }
    }

    fn choices(&self, command: &Command) -> Vec<HashMap<String, String>> {
        let mut all = vec![HashMap::new()];
        for name in command.parts().flat_map(Word::variables) {
            if all[0].contains_key(name) {
                continue;
            }
            let mut values = self.scene.values(name);
            if values.len() * all.len() > MOST_CHOICES {
                values = vec![unknown(name)];
            }
            let with = |value: &String| {
                let mut some = all.clone();
                for choice in &mut some {
                    choice.insert(name.to_owned(), value.clone());
                }
                some
            };
            all = values.iter().flat_map(with).collect();
        }
        all
    }

    fn look(&mut self, command: &Command, output: Output) -> Checked {
        let mut input = Input {
            piped: command.piped,
            texts: Vec::new(),
        };
        for word in &command.texts {
            input.texts.push(self.filled(word).join(" "));
        }
        for file in self.all_filled(&command.reads) {
            self.redirected(&file)?;
            input
                .texts
                .extend(self.scene.written.get(&name(&file)).cloned());
        }
        for file in self.all_filled(&command.writes) {
            self.redirected(&file)?;
            self.ask_if(places::starts_later(&self.scene.path(&file)));
        }
        let mut args = Vec::new();
        for (word, texts) in command
            .words
            .iter()
            .map(|word| self.filled(word))
            .enumerate()
        {
            args.extend(texts.into_iter().map(|text| Arg { text, word }));
        }
        // The last one is for words that only the running program gets.
        self.marks = vec![Mark::default(); command.words.len() + 1];
        let texts_are_settled = self.run(&args, &input, output)?;
        if let Some(last) = args.last() {
            // `$_` in the commands behind it
            self.scene.assign("_", &last.text, false);
        }
        self.inner_commands(command, texts_are_settled)
    }

    /// A file of a redirection, or a connection that the shell opens itself.
    fn redirected(&mut self, file: &str) -> Checked {
        self.file(file, Use::Content)?;
        places::port(file)?;
        self.ask_if(places::is_a_connection(file));
        Ok(())
    }

    /// The commands inside of words, and what is settled now.
    fn inner_commands(&mut self, command: &Command, texts_are_settled: bool) -> Checked {
        let head = command
            .words
            .first()
            .map(|word| word.filled(unknown).concat());
        let only_text = head.is_some_and(|head| roles::is_text_tool(&name(&head)));
        let marks = std::mem::take(&mut self.marks);
        let files = command.reads.iter().chain(&command.writes);
        let files = files.map(|word| (word, false, Output::Named));
        let texts = command.texts.iter().map(|word| match texts_are_settled {
            true => (word, true, Output::Shown),
            false => (word, false, Output::Named),
        });
        let words = command.words.iter().zip(&marks);
        let words = words.map(|(word, mark)| (word, mark.settled == Some(true), mark.output));
        for (word, settled, output) in words.chain(files).chain(texts) {
            for inner in &word.inner {
                let output = match inner.kind {
                    Kind::File if only_text => Output::Shown,
                    Kind::File => Output::Named,
                    Kind::Part | Kind::Reader => output,
                };
                // It runs in a shell of its own.
                let lost = self.scene.lost;
                self.nested(&inner.text, output)?;
                self.scene.lost = lost;
                self.settled.push(inner.place.clone());
            }
            if settled {
                self.settled.push(word.place.clone());
            }
        }
        Ok(())
    }

    fn all_filled(&self, words: &[Word]) -> Vec<String> {
        words.iter().flat_map(|word| self.filled(word)).collect()
    }

    fn filled(&self, word: &Word) -> Vec<String> {
        let mut texts = word.filled(|name| match self.chosen.get(name) {
            Some(value) => value.clone(),
            None => unknown(name),
        });
        let known = match word.inner.as_slice() {
            [inner] => output::known(&inner.text),
            _ => None,
        };
        // Text that a program has made says nothing about its origin.
        let built = word.inner.iter().any(|inner| output::is_built(&inner.text));
        let built = built.then(|| UNKNOWN.to_string().repeat(2));
        if let Some(value) = known.or(built) {
            texts
                .iter_mut()
                .for_each(|text| *text = text.replace(UNKNOWN, &value));
        }
        texts
    }

    /// Judge a program with its words. The answer tells whether the texts that
    /// it reads are settled.
    fn run(&mut self, args: &[Arg], input: &Input, output: Output) -> Result<bool, Refusal> {
        let values = args.iter().take_while(|arg| assigns(&arg.text)).count();
        let (values, args) = args.split_at(values);
        for arg in values {
            self.setting(
                &arg.text,
                if args.is_empty() { Use::Kept } else { Use::Key },
            )?;
            // `IFS=, read a b` changes nothing for the commands behind it.
            if args.is_empty() || !arg.text.starts_with("IFS=") {
                self.assign(&arg.text);
            }
            self.mark(arg.word, false, Output::Read);
        }
        let Some((head, rest)) = args.split_first() else {
            return Ok(false);
        };
        self.other(&head.text)?;
        self.mark(head.word, false, Output::Named);
        self.doubt_if(!head.text.is_empty() && head.text.chars().all(|c| c == UNKNOWN));
        let name = name(&head.text);
        let words: Vec<&str> = rest.iter().map(|arg| arg.text.as_str()).collect();
        self.addresses(&name, &words)?;
        self.effects(&name, &words, output)?;
        let (taken, later) = match name.as_str() {
            "git" => (git::roles(&words), Later::Nothing),
            "find" => (find::roles(&words, output), Later::Nothing),
            _ => {
                let program = roles::of(&name, &words);
                (program.roles(&words), program.later)
            }
        };
        let code = taken
            .iter()
            .any(|taken| matches!(taken.role, Role::Code(_)));
        self.doubt_if(code && words.iter().any(|word| word.contains("dotenv")));
        self.ask_if(code && environment::loads_files(&name, &words));
        let started = self.words(&name, rest, &taken, input, output)?;
        self.written_script(&name, &head.text, &taken)?;
        let guarded = |(arg, taken): (&Arg, &Taken)| {
            taken.role == Role::Other && roles::is_guarded(&super::name(&arg.text))
        };
        let after = (later != Later::Nothing)
            .then(|| rest.iter().zip(&taken).position(guarded))
            .flatten();
        if let Some(at) = after {
            let behind = &rest[at..];
            // `node x.js python`: a program without a word does nothing, unless
            // it is a shell or reads what to do.
            let shell = roles::SHELLS.contains(&super::name(&behind[0].text).as_str());
            let alone = behind.len() == 1 && !shell && !input.piped && input.texts.is_empty();
            self.doubt_if(later == Later::Perhaps || later == Later::ForScript && !alone);
            return self.run(behind, input, output);
        }
        match started {
            Some(settled) => Ok(settled),
            None => self.input(&name, &taken, input, output),
        }
    }

    /// Each word by its role. The answer belongs to a command among them.
    fn words(
        &mut self,
        name: &str,
        args: &[Arg],
        taken: &[Taken],
        input: &Input,
        output: Output,
    ) -> Result<Option<bool>, Refusal> {
        let words: Vec<&str> = args.iter().map(|arg| arg.text.as_str()).collect();
        let repeats = output > Output::Shown && output::repeats(name, &words);
        // `split --filter='x y' z` starts a command, too.
        let copies = roles::COPIES.contains(&name);
        let open = taken.iter().filter(|taken| match taken.role {
            Role::Other | Role::Unclear => true,
            Role::File if copies => taken.text.contains([' ', '=']),
            _ => repeats,
        });
        let open: Vec<&str> = open.map(|taken| taken.text).collect();
        self.step_in(&open.join(" "));
        let mut others = taken.iter().filter(|taken| taken.role == Role::Other);
        self.ask_if(
            others.any(|taken| environment::is_login(taken.text) && !self.is_harmless(taken.text)),
        );
        let mut started = None;
        let mut at = 0;
        while at < args.len() {
            let role = taken[at].role;
            let same = taken[at..].iter().take_while(|taken| taken.role == role);
            let end = at + same.count();
            match role {
                Role::Command => {
                    // `env -C x rm y`
                    let elsewhere = taken[..at].iter().any(|taken| {
                        let time = taken.text.starts_with(|c: char| c.is_ascii_digit());
                        taken.role == Role::Other && !time
                    });
                    let lost = self.scene.lost;
                    self.scene.lost |= elsewhere;
                    started =
                        Some(self.started(name, &words[..at], &args[at..end], input, output)?);
                    if elsewhere {
                        self.scene.lost = lost;
                    }
                    at = end;
                    continue;
                }
                Role::Joined => {
                    self.nested(&words[at..end].join(" "), output)?;
                    for arg in &args[at..end] {
                        self.mark(arg.word, true, Output::Named);
                    }
                    started = Some(false);
                    at = end;
                    continue;
                }
                _ => self.word(args[at].word, taken[at], repeats, output)?,
            }
            at += 1;
        }
        Ok(started)
    }

    /// A command behind the words of the program that starts it.
    fn started(
        &mut self,
        name: &str,
        own: &[&str],
        args: &[Arg],
        input: &Input,
        output: Output,
    ) -> Result<bool, Refusal> {
        if name != "xargs" {
            return self.run(args, input, output);
        }
        // `xargs -I % cat .%` puts what it reads in the place of the sign.
        let sign = own.iter().enumerate().find_map(|(at, word)| {
            let value = word.strip_prefix("-I").or(word.strip_prefix("-J"))?;
            Some(value)
                .filter(|value| !value.is_empty())
                .or(own.get(at + 1).copied())
        });
        let fill = |arg: &Arg| Arg {
            text: match sign {
                Some(sign) => arg.text.replace(sign, &UNKNOWN.to_string()),
                None => arg.text.clone(),
            },
            word: arg.word,
        };
        let mut args: Vec<_> = args.iter().map(fill).collect();
        if sign.is_none() {
            args.push(Arg {
                text: UNKNOWN.to_string(),
                word: self.marks.len() - 1,
            });
        }
        let from_file = |word: &&str| word.starts_with("-a") || word.starts_with("--arg-file");
        self.scene.handed = input.piped && input.texts.is_empty() && !own.iter().any(from_file);
        self.run(&args, &Input::default(), output)?;
        self.scene.handed = false;
        self.names(input)
    }

    fn word(&mut self, word: usize, taken: Taken, repeats: bool, output: Output) -> Checked {
        let text = taken.text;
        let (settled, inner) = match taken.role {
            Role::Text | Role::Ending | Role::Name if repeats => {
                self.file(text, Use::Content)?;
                (false, Output::Named)
            }
            Role::Text | Role::Ending => (true, output),
            Role::Name => {
                self.only_named(text)?;
                (true, output)
            }
            Role::Choice if leaves_out(text) => (true, output),
            Role::Choice => {
                self.content(text, Use::Found)?;
                (false, Output::Named)
            }
            Role::File => {
                self.content(text, Use::Content)?;
                (false, Output::Named)
            }
            Role::Script => {
                self.nested(text, output)?;
                (true, Output::Named)
            }
            Role::ForEach => {
                self.nested(text, output)?;
                let program = text.split_whitespace().next().unwrap_or_default();
                self.doubt_if(!roles::is_text_tool(&name(program)));
                (true, Output::Named)
            }
            Role::Code(language) => {
                self.code(language, text)?;
                (!repeats, Output::Named)
            }
            Role::Setting => {
                self.setting(text, Use::Key)?;
                (false, Output::Read)
            }
            Role::Value => {
                self.setting(text, Use::Kept)?;
                (false, Output::Read)
            }
            Role::Unclear | Role::Other | Role::Command | Role::Joined => {
                self.doubt_if(taken.role == Role::Unclear);
                self.other(text)?;
                (false, Output::Read)
            }
        };
        self.mark(word, settled, inner);
        Ok(())
    }

    /// A word is settled only if every look at it says so.
    fn mark(&mut self, word: usize, settled: bool, output: Output) {
        let mark = &mut self.marks[word];
        mark.settled = Some(mark.settled.unwrap_or(true) && settled);
        mark.output = mark.output.max(output);
    }

    /// The user decides about something that nobody understands.
    pub(super) fn doubt_if(&mut self, doubt: bool) {
        if doubt {
            self.care = self.care.max(Care::Unclear);
        }
    }

    /// The user decides about a step that is known.
    pub(super) fn ask_if(&mut self, known: bool) {
        if known {
            self.care = Care::Ask;
        }
    }

    /// Nobody knows whether something runs this text. The step that it names is
    /// a question then.
    fn step_in(&mut self, text: &str) {
        let login = environment::login_named_in(text, |name| self.is_harmless(name));
        self.ask_if(login || steps::named_in(text));
    }

    /// A file, or a folder with everything in it.
    fn content(&mut self, text: &str, used: Use) -> Checked {
        self.file(text, used)?;
        self.doubt_if(places::holds_closed_places(&self.scene.path(text), used));
        Ok(())
    }

    pub(super) fn file(&mut self, text: &str, used: Use) -> Checked {
        // `find` and `xargs` put a name in the place of these signs.
        let text = text.replace("{}", &UNKNOWN.to_string());
        let path = self.scene.path(&text);
        for text in [&text, &path] {
            if let Some(refused) = places::named_in(text) {
                return Err(refused);
            }
        }
        if matches!(used, Use::Content | Use::Found) && places::holds_secret(&text) {
            return Err(Rule::Secret.on(&text));
        }
        self.doubt_if(used != Use::Kept && places::is_doubtful(&path, used));
        Ok(())
    }

    /// The name of a settings file may be shown, that of a login may not.
    fn only_named(&self, text: &str) -> Checked {
        let refused = places::named_in(&self.scene.path(text));
        match refused.filter(|refused| refused.rule != Rule::Secret) {
            Some(refused) => Err(refused),
            None => Ok(()),
        }
    }

    /// A word of which nobody knows what it is for.
    fn other(&mut self, text: &str) -> Checked {
        self.file(text, Use::Key)?;
        // `--exec='a b'` and `-x'a b'`
        let long = text
            .starts_with('-')
            .then(|| text.split_once('='))
            .flatten();
        let short = text.strip_prefix('-').and_then(|rest| rest.get(1..));
        let values = [Some(text), long.map(|(_, value)| value), short];
        values
            .into_iter()
            .flatten()
            .try_for_each(|value| self.perhaps_a_command(value))
    }

    fn setting(&mut self, text: &str, used: Use) -> Checked {
        let (name, value) = text.split_once('=').unwrap_or(("", text));
        self.file(text, used)?;
        let starts = NAME_A_PROGRAM
            .iter()
            .any(|end| name.to_ascii_uppercase().ends_with(end));
        self.doubt_if(starts && value.contains(UNKNOWN));
        let value = value.trim_start_matches('!');
        if used == Use::Kept && !starts {
            return self.maybe_a_command(value);
        }
        self.step_in(value);
        self.perhaps_a_command(value)
    }

    /// A text that a program may run, if its first word is a program.
    pub(super) fn maybe_a_command(&mut self, text: &str) -> Checked {
        match is_likely_a_command(text) && super::shell::read(text).is_some() {
            true => self.nested(text, Output::Shown),
            false => Ok(()),
        }
    }

    /// A text for a program that nobody knows. Most texts are no command, so
    /// what would be refused in one is a question here.
    fn perhaps_a_command(&mut self, text: &str) -> Checked {
        if !text.contains(char::is_whitespace) || super::shell::read(text).is_none() {
            return Ok(());
        }
        let judged = self.nested(text, Output::Shown);
        match is_likely_a_command(text) {
            true => judged,
            false => {
                self.ask_if(judged.is_err());
                Ok(())
            }
        }
    }

    pub(super) fn nested(&mut self, text: &str, output: Output) -> Checked {
        let scene = Scene {
            depth: self.scene.depth + 1,
            output,
            handed: false,
            ..self.scene.clone()
        };
        let moves = scene.moves.get();
        self.care = script(text, &scene)?.max(self.care);
        self.scene.lost |= scene.moves.get() > moves;
        Ok(())
    }

    /// `name=value` or `name+=value`
    fn assign(&mut self, text: &str) {
        if let Some((name, value)) = text.split_once('=') {
            let added = name.strip_suffix('+');
            self.scene
                .assign(added.unwrap_or(name), value, added.is_some());
        }
    }

    /// The values that a program gives to variables.
    fn variables(&mut self, name: &str, words: &[&str]) {
        match (name, words) {
            ("for" | "select", [variable, "in", values @ ..]) => {
                for value in values {
                    self.scene.assign(variable, value, false);
                }
            }
            ("printf", ["-v", variable, ..]) => {
                self.scene.assign(variable, &unknown(name).repeat(2), false);
            }
            _ if roles::DECLARE.contains(&name) => {
                words
                    .iter()
                    .filter(|word| assigns(word))
                    .for_each(|word| self.assign(word));
            }
            _ if FILL.contains(&name) => {
                for variable in words.iter().filter(|word| is_variable(word)) {
                    self.scene.assign(variable, &unknown(name), false);
                }
            }
            _ => {}
        }
    }

    /// Ports and keys of Quorum in words that are more than text.
    fn addresses(&self, name: &str, words: &[&str]) -> Checked {
        if roles::is_text_tool(name) {
            return Ok(());
        }
        for word in words {
            places::port(word)?;
            if matches!(*word, "local-token" | "connect-code") {
                return Err(Rule::QuorumData.on(word));
            }
        }
        Ok(())
    }

    /// What the program changes, for others or for the commands behind it.
    fn effects(&mut self, name: &str, words: &[&str], output: Output) -> Checked {
        if let Some(setting) = self.without_hooks().filter(|_| name == "git") {
            if words
                .iter()
                .any(|word| matches!(*word, "commit" | "merge" | "push"))
            {
                return Err(Rule::SkipsChecks.on(&setting));
            }
        }
        self.care = effects::of(name, words, &self.scene.folder)?.max(self.care);
        self.takes(deletes::targets(name, words));
        let (names, place) = written::placed(name, words);
        // Something else stands there if the text has taken away the first one.
        let place = place.filter(|place| self.scene.took_away(place));
        self.scene.linked.extend(names.into_iter().chain(place));
        self.doubt_if(output == Output::Named && output::builds(name, words));
        let mut changed = written::changed(name, words).iter();
        self.ask_if(changed.any(|file| places::starts_later(&self.scene.path(file))));
        self.variables(name, words);
        if MOVES.contains(&name) {
            self.changes_folder(name, words);
        }
        Ok(())
    }

    fn changes_folder(&mut self, name: &str, words: &[&str]) {
        let folder = words.iter().find(|word| !word.starts_with('-'));
        let home = (name == "cd" && words.is_empty()).then_some(&"~");
        // `cd -` and `popd` go back to a place that only the shell knows.
        if let Some(folder) = folder.or(home) {
            self.scene.folder = self.scene.path(folder);
        }
        self.scene.moves.set(self.scene.moves.get() + 1);
        // Other folders than this one can hold the place.
        self.scene.lost |= !self.leads_on || self.scene.values.contains_key("CDPATH");
        self.moved = true;
    }

    /// Remember what a command deletes or moves. Where it lies is looked at
    /// before the start. The user decides if the text does not tell where that
    /// is, or if it can put a link on the way first.
    pub(super) fn takes(&mut self, targets: Vec<Target>) {
        for target in targets {
            let relative = !target.path.starts_with(['/', '~']);
            let whole = target.path == "{}";
            let target = Target {
                path: self.scene.path(&target.path),
                makes_more: self.scene.makes_more,
                ..target
            };
            let unknown = |step: &str| step.starts_with(UNKNOWN) && !self.scene.handed;
            // `find` puts the names from its folders there.
            let found = |step: &str| step.starts_with("{}") && !whole;
            let (followed, taken) = target.steps();
            let mut all = followed.iter().chain(taken.as_ref());
            let doubt = relative && self.scene.lost
                || all.any(|step| unknown(step) || found(step))
                || self.scene.links_to(&target);
            self.doubt_if(doubt);
            let mut all = self.scene.targets.borrow_mut();
            if all.len() < MOST {
                all.push(target);
            } else {
                drop(all);
                self.doubt_if(true);
            }
        }
    }

    /// The commands of a loop run once more behind all others in it. `first` is
    /// the first of their targets.
    pub(super) fn runs_again(&mut self, first: usize, moved: bool) {
        let all = self.scene.targets.clone();
        for target in all.borrow_mut().iter_mut().skip(first) {
            target.makes_more |= self.scene.makes_more;
            self.doubt_if(moved || self.scene.links_to(target));
        }
    }

    /// The variable that switches off the checks before a commit.
    fn without_hooks(&self) -> Option<String> {
        HOOKS.iter().find_map(|(name, off)| {
            let values = self.scene.values.get(*name)?;
            let value = values.iter().find(|value| off.contains(&value.as_str()))?;
            Some(format!("{name}={value}"))
        })
    }

    /// A script that the text itself has written tells what it does. The same
    /// file could have been written before, so a doubt about it says nothing.
    fn written_script(&mut self, name: &str, head: &str, taken: &[Taken]) -> Checked {
        let language = roles::language(name);
        let runs = roles::SHELLS.contains(&name) || RUN_A_FILE.contains(&name);
        let file = match language.is_some() || runs {
            true => taken
                .iter()
                .find(|taken| taken.operand)
                .map(|taken| taken.text),
            false => Some(head),
        };
        let file = super::name(file.unwrap_or_default());
        if self.scene.loaded.contains(&file) {
            return Err(Rule::Downloaded.on(&file));
        }
        let Some(text) = self.scene.written.remove(&file) else {
            return Ok(());
        };
        let care = std::mem::take(&mut self.care);
        match language {
            Some(language) => self.code(language, &text)?,
            None => self.nested(&text, Output::Shown)?,
        }
        if self.care != Care::Ask {
            self.care = care;
        }
        self.scene.written.insert(file, text);
        Ok(())
    }

    /// What the program reads: commands, code, names, or only text.
    fn input(
        &mut self,
        name: &str,
        taken: &[Taken],
        input: &Input,
        output: Output,
    ) -> Result<bool, Refusal> {
        let language = roles::language(name);
        let shell = roles::SHELLS.contains(&name) || RUN_A_FILE.contains(&name) || name == "ssh";
        if language.is_none() && !shell {
            if roles::takes_names(name) {
                return self.names(input);
            }
            let only_text = name == "gh" || roles::is_text_tool(name) && output == Output::Shown;
            for text in input.texts.iter().filter(|_| !only_text) {
                self.step_in(text);
            }
            return Ok(only_text);
        }
        if has_a_program(name, taken) {
            return Ok(false);
        }
        self.doubt_if(input.piped && input.texts.is_empty());
        for text in &input.texts {
            match language {
                Some(language) => self.code(language, text)?,
                None => self.nested(text, output)?,
            }
        }
        Ok(true)
    }

    /// Texts that a program takes for names of files.
    fn names(&mut self, input: &Input) -> Result<bool, Refusal> {
        input.texts.iter().for_each(|text| self.step_in(text));
        for word in input.texts.iter().flat_map(|text| text.split_whitespace()) {
            self.file(word, Use::Content)?;
        }
        Ok(false)
    }
}

/// Whether the words of a shell or an interpreter tell what it runs, so that
/// what it reads is only data.
pub(super) fn has_a_program(name: &str, taken: &[Taken]) -> bool {
    let from_input = roles::SHELLS.contains(&name)
        && taken.iter().any(|taken| {
            let letters = taken.text.strip_prefix('-').unwrap_or_default();
            !letters.starts_with('-') && letters.contains('s')
        });
    let given = |taken: &Taken| match taken.role {
        Role::Script | Role::Code(_) | Role::Joined => true,
        // `python -m json.tool`
        Role::Name => true,
        _ => name != "ssh" && taken.operand && !STANDARD_INPUT.contains(&taken.text),
    };
    !from_input && taken.iter().any(given)
}

fn is_likely_a_command(text: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or_default();
    assigns(first) || roles::starts_a_command(&name(first))
}

pub(super) fn unknown(_: &str) -> String {
    UNKNOWN.to_string()
}

/// `!name` for a search, `:!name` and `:(exclude)name` for Git
fn leaves_out(text: &str) -> bool {
    let long = text
        .strip_prefix(":(")
        .and_then(|rest| rest.split_once(')'));
    ["!", ":!", ":^"]
        .iter()
        .any(|start| text.starts_with(start))
        || long.is_some_and(|(words, _)| words.split(',').any(|word| word == "exclude"))
}

pub(super) fn assigns(text: &str) -> bool {
    let name = text.split_once('=').map(|(name, _)| name);
    name.is_some_and(|name| is_variable(name.trim_end_matches('+')))
}
