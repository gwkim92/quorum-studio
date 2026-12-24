//! The files a shell command writes, read from the command line alone.
//! Reading a file by name is far more common than writing it, so a name
//! counts only where the command puts something.
use std::{iter::Peekable, str::Chars};

#[derive(Default)]
pub(super) struct Written {
    pub(super) paths: Vec<String>,
    /// Files a package manager rewrites without being told their names.
    pub(super) names: Vec<&'static str>,
}

pub(super) fn written(command: &str, found: &mut Written) {
    let mut folder = String::new();
    for simple in Parser::new(command).commands() {
        let place = |word: &str| match word.starts_with('/') || folder.is_empty() {
            true => word.to_owned(),
            false => format!("{folder}/{word}"),
        };
        if simple.program() == "cd" {
            if let Some(target) = simple.arguments().next() {
                folder = place(target);
            }
            continue;
        }
        let mut inner = Written::default();
        simple.targets(&mut inner);
        found
            .paths
            .extend(inner.paths.iter().map(|path| place(path)));
        found.names.extend(inner.names);
    }
}

#[derive(Default)]
struct Simple {
    words: Vec<String>,
    /// The body of a here-document.
    input: String,
}

impl Simple {
    fn program(&self) -> &str {
        let word = self.words.first().map_or("", String::as_str);
        word.rsplit('/').next().unwrap_or_default()
    }

    fn arguments(&self) -> impl Iterator<Item = &str> {
        let words = self.words.iter().skip(1).map(String::as_str);
        words.filter(|word| !word.starts_with(['-', '>']))
    }

    fn flag(&self, start: &str) -> bool {
        self.words
            .iter()
            .skip(1)
            .any(|word| word.starts_with(start))
    }

    fn targets(&self, found: &mut Written) {
        for pair in self.words.windows(2) {
            if pair[0] == ">" {
                found.paths.push(pair[1].clone());
            }
        }
        let every = || self.arguments().map(String::from);
        let first = self.arguments().next().unwrap_or_default();
        match self.program() {
            "sh" | "bash" | "zsh" if self.flag("-c") || self.flag("-lc") => written(first, found),
            "mv" | "rm" | "touch" | "tee" | "truncate" | "unlink" => found.paths.extend(every()),
            "cp" | "ln" | "rsync" | "install" => found.paths.extend(every().last()),
            "sed" | "perl" | "ruby" if self.flag("-i") || self.flag("-pi") => {
                found.paths.extend(every())
            }
            "git" if matches!(first, "mv" | "rm" | "checkout" | "restore") => {
                found.paths.extend(every().skip(1))
            }
            "apply_patch" => {
                found.paths.extend(patched(&self.input));
                found.paths.extend(patched(first));
            }
            "python" | "python3" | "node" | "ruby" | "perl" | "deno" | "bun" => {
                found.paths.extend(scripted(&self.input));
                if self.flag("-c") || self.flag("-e") {
                    found.paths.extend(scripted(first));
                }
            }
            _ if self.flag("--write") || self.flag("--fix") || self.flag("--in-place") => {
                found.paths.extend(every())
            }
            _ => {}
        }
        let (action, named) = self.action();
        found.names.extend(manifests(self.program(), action, named));
    }

    /// What a tool with many commands is told to do, and whether the command
    /// names anything besides.
    fn action(&self) -> (&str, bool) {
        const TAKE_A_VALUE: &[&str] = &[
            "-C",
            "-F",
            "--cwd",
            "--dir",
            "--directory",
            "--filter",
            "--manifest-path",
            "--prefix",
            "--project",
            "--workspace",
        ];
        let mut words = self.words.iter().skip(1).map(String::as_str);
        while let Some(word) = words.next() {
            if TAKE_A_VALUE.contains(&word) {
                words.next();
            } else if !word.starts_with(['-', '>', '+']) {
                return (word, words.any(|word| !word.starts_with(['-', '>'])));
            }
        }
        ("", false)
    }
}

/// The files a package manager writes without being told their names. Any
/// command may settle the exact versions. The list of packages itself changes
/// only on request, so a test run says nothing about it.
fn manifests(program: &str, action: &str, named: bool) -> Vec<&'static str> {
    let changes = |actions: &[&str]| {
        actions.contains(&action) || named && matches!(action, "i" | "install" | "audit")
    };
    let (list, versions, changed): (&[_], &[_], _) = match program {
        "npm" | "pnpm" | "yarn" | "bun" => {
            let changed = changes(&[
                "add",
                "remove",
                "rm",
                "uninstall",
                "un",
                "update",
                "up",
                "upgrade",
                "version",
                "pkg",
                "init",
            ]);
            if !changed && !matches!(action, "" | "i" | "install" | "dedupe") {
                return Vec::new();
            }
            let list = &["package.json", "pnpm-workspace.yaml"];
            let versions = &[
                "package-lock.json",
                "npm-shrinkwrap.json",
                "pnpm-lock.yaml",
                "yarn.lock",
                "bun.lock",
                "bun.lockb",
            ];
            (list, versions, changed)
        }
        "cargo" => {
            let changed = matches!(action, "add" | "remove" | "rm" | "init" | "new" | "upgrade");
            (&["cargo.toml"], &["cargo.lock"], changed)
        }
        "go" if matches!(action, "get" | "mod" | "work") => {
            (&["go.mod", "go.work"], &["go.sum", "go.work.sum"], true)
        }
        "uv" | "poetry" | "pdm" | "pipenv" => (
            &["pyproject.toml", "pipfile"],
            &["uv.lock", "poetry.lock", "pdm.lock", "pipfile.lock"],
            changes(&[
                "add",
                "remove",
                "uninstall",
                "init",
                "new",
                "update",
                "upgrade",
                "version",
            ]),
        ),
        "bundle" => {
            let changed = matches!(action, "add" | "remove" | "init");
            (&["gemfile"], &["gemfile.lock"], changed)
        }
        "composer" => {
            let changed = matches!(action, "require" | "remove" | "init" | "config" | "bump");
            (&["composer.json"], &["composer.lock"], changed)
        }
        "pod" => (&[], &["podfile.lock"], false),
        "swift" if matches!(action, "package" | "build" | "test") => {
            (&[], &["package.resolved"], false)
        }
        _ => return Vec::new(),
    };
    let list = if changed { list } else { &[] };
    list.iter().chain(versions).copied().collect()
}

fn patched(patch: &str) -> impl Iterator<Item = String> {
    const HEADS: &[&str] = &[
        "*** Update File: ",
        "*** Add File: ",
        "*** Delete File: ",
        "*** Move to: ",
    ];
    patch.lines().filter_map(|line| {
        let name = HEADS.iter().find_map(|head| line.strip_prefix(head))?;
        Some(name.trim().to_owned())
    })
}

/// A short script that writes at all counts for every file it names.
fn scripted(script: &str) -> Vec<String> {
    const WRITES: &[&str] = &[
        "write", "'w", "\"w", "'a'", "\"a\"", "rename", "unlink", "remove", "rmtree", "copy",
    ];
    if !WRITES.iter().any(|mark| script.contains(mark)) {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut chars = script.chars();
    while let Some(quote) = chars.find(|c| matches!(c, '\'' | '"' | '`')) {
        let name: String = chars
            .by_ref()
            .take_while(|c| *c != quote && *c != '\n')
            .collect();
        if !name.is_empty() && name.len() <= 1024 {
            found.push(name);
        }
    }
    found
}

/// Splits a command line into simple commands and words. Quotes disappear
/// and `>` stays a word of its own.
struct Parser<'a> {
    chars: Peekable<Chars<'a>>,
    done: Vec<Simple>,
    word: Option<String>,
    /// The next word ends a here-document of the current command.
    names_end: bool,
    here: Vec<(usize, String)>,
}

impl<'a> Parser<'a> {
    fn new(command: &'a str) -> Self {
        Self {
            chars: command.chars().peekable(),
            done: vec![Simple::default()],
            word: None,
            names_end: false,
            here: Vec::new(),
        }
    }

    fn commands(mut self) -> impl Iterator<Item = Simple> {
        while let Some(c) = self.chars.next() {
            match c {
                '\'' => self.quoted(c),
                '"' => self.quoted(c),
                '\\' => {
                    if let Some(next) = self.chars.next().filter(|c| *c != '\n') {
                        self.push(next);
                    }
                }
                ' ' | '\t' => self.end_word(),
                '<' => self.input(),
                '>' => self.output(),
                '\n' => {
                    self.end_command();
                    self.bodies();
                }
                ';' | '|' | '&' | '(' | ')' => self.end_command(),
                _ => self.push(c),
            }
        }
        self.end_word();
        self.done
            .into_iter()
            .filter(|simple| !simple.words.is_empty())
    }

    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().push(c);
    }

    fn quoted(&mut self, quote: char) {
        let mut text = String::new();
        while let Some(c) = self.chars.next().filter(|c| *c != quote) {
            let escaped = quote == '"' && c == '\\';
            text.extend(if escaped { self.chars.next() } else { Some(c) });
        }
        self.word.get_or_insert_default().push_str(&text);
    }

    fn end_word(&mut self) {
        let Some(word) = self.word.take() else {
            return;
        };
        let current = self.done.len() - 1;
        if std::mem::take(&mut self.names_end) {
            let end = word.trim_start_matches('-').to_owned();
            self.here.push((current, end));
        } else {
            self.done[current].words.push(word);
        }
    }

    fn end_command(&mut self) {
        self.end_word();
        self.done.push(Simple::default());
    }

    fn input(&mut self) {
        self.end_word();
        if self.chars.next_if_eq(&'<').is_some() {
            // `<<<` passes a string and has no body.
            self.names_end = self.chars.next_if_eq(&'<').is_none();
        }
    }

    fn output(&mut self) {
        // The number in `2>` is not a word.
        if self.word.as_deref().is_some_and(|w| matches!(w, "1" | "2")) {
            self.word = None;
        }
        self.end_word();
        self.chars.next_if(|c| matches!(c, '>' | '|'));
        // `2>&1` copies a stream and names no file.
        if self.chars.next_if_eq(&'&').is_some() {
            while self.chars.next_if(char::is_ascii_digit).is_some() {}
        } else {
            self.push('>');
            self.end_word();
        }
    }

    fn bodies(&mut self) {
        for (index, end) in std::mem::take(&mut self.here) {
            while self.chars.peek().is_some() {
                let line: String = self.chars.by_ref().take_while(|c| *c != '\n').collect();
                if line.trim() == end {
                    break;
                }
                let body = &mut self.done[index].input;
                body.push_str(&line);
                body.push('\n');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(command: &str) -> Vec<String> {
        let mut found = Written::default();
        written(command, &mut found);
        found.paths
    }

    #[test]
    fn only_places_a_command_writes_to_are_named() {
        for (command, expected) in [
            ("cat src/a.js | grep x src/b.js", vec![]),
            ("npm test 2>&1 | tail -5", vec![]),
            ("echo 'a > b' >> \"my notes.md\"", vec!["my notes.md"]),
            (
                "node build.js > out.txt 2> err.log",
                vec!["out.txt", "err.log"],
            ),
            (
                "sed -i '' 's/a/b/' src/a.js",
                vec!["", "s/a/b/", "src/a.js"],
            ),
            ("sed -n 1,5p src/a.js", vec![]),
            (
                "cp a.js lib/b.js && mv old.js new.js",
                vec!["lib/b.js", "old.js", "new.js"],
            ),
            (
                "cd web && touch x.ts; (rm ../y.ts)",
                vec!["web/x.ts", "web/../y.ts"],
            ),
            ("bash -lc \"cd api; tee log.txt\"", vec!["api/log.txt"]),
            ("git checkout -- src/a.js", vec!["src/a.js"]),
            ("git status && prettier --write src/a.ts", vec!["src/a.ts"]),
            ("echo hi >| x\\ y.txt", vec!["x y.txt"]),
        ] {
            assert_eq!(paths(command), expected, "{command}");
        }
    }

    #[test]
    fn a_here_document_is_input_and_never_a_command() {
        let command = "cat > src/a.js <<'EOF'\nrm other.js\n> fake.js\nEOF\ntouch b.js";
        assert_eq!(paths(command), ["src/a.js", "b.js"]);
        let script = "python3 - <<PY\nfrom pathlib import Path\np = Path('src/c.py')\np.write_text(p.read_text())\nPY";
        assert_eq!(paths(script), ["src/c.py"]);
        assert!(paths("python3 -c \"print(open('src/c.py').read())\"").is_empty());
        let patch = "apply_patch <<'P'\n*** Begin Patch\n*** Update File: src/d.rs\n*** Move to: src/e.rs\n*** End Patch\nP\n";
        assert_eq!(paths(patch), ["src/d.rs", "src/e.rs"]);
    }

    #[test]
    fn a_package_manager_changes_its_list_only_on_request() {
        let names = |command: &str| {
            let mut found = Written::default();
            written(command, &mut found);
            found.names
        };
        for (command, list) in [
            ("cd web && npm install left-pad", "package.json"),
            ("pnpm --filter web add left-pad", "package.json"),
            ("yarn --cwd web remove left-pad", "package.json"),
            ("cargo add serde", "cargo.toml"),
            ("uv add httpx", "pyproject.toml"),
            ("poetry version patch", "pyproject.toml"),
            ("pipenv install requests", "pipfile"),
            ("bundle add rack", "gemfile"),
            ("composer require a/b", "composer.json"),
            ("go mod tidy", "go.mod"),
        ] {
            assert!(names(command).contains(&list), "{command}");
        }
        // These settle versions at most. The list may be the user's own edit.
        for (command, versions) in [
            ("npm install", "package-lock.json"),
            ("cargo test", "cargo.lock"),
            ("cargo +nightly fmt --check", "cargo.lock"),
            ("cargo update", "cargo.lock"),
            ("uv run pytest", "uv.lock"),
            ("poetry run pytest", "poetry.lock"),
            ("bundle exec rspec", "gemfile.lock"),
            ("composer install", "composer.lock"),
        ] {
            let found = names(command);
            assert!(found.contains(&versions), "{command}");
            for list in [
                "package.json",
                "cargo.toml",
                "pyproject.toml",
                "pipfile",
                "gemfile",
            ] {
                assert!(!found.contains(&list), "{command}");
            }
            assert!(!found.contains(&"composer.json"), "{command}");
        }
        for command in ["npm test && npm run build", "npm run add", "go test ./..."] {
            assert!(names(command).is_empty(), "{command}");
        }
    }
}
