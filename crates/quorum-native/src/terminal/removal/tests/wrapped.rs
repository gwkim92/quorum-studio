//! Every simple text again, inside of everything that a shell knows beyond
//! simple commands. The rule must not try to see through any of it.
use super::*;

/// `%` stands for the text.
const WRAPPERS: &[&str] = &[
    // Loops, conditions and functions
    "for i in 1 2; do %; done",
    "for i in 1 2\ndo\n%\ndone",
    "while read -r x; do %; done < list",
    "until ls x; do %; done",
    "if true; then %; fi",
    "if [ -d dist ]; then ls; else %; fi",
    "case x in x) %;; esac",
    "f() { %; }; f",
    "f( ) { %; }; f",
    "f ()\n{\n%\n}\nf",
    "function f { %; }; f",
    // Groups, substitutions and pipelines
    "(%)",
    "( % )",
    "{ %; }",
    "echo $(%)",
    "echo \"$(%)\"",
    "echo `%`",
    "cat <(%)",
    "OF=$(%)",
    "sleep 1 & %",
    "ls | xargs -n1 %",
    "ls | (%)",
    "yes | %",
    "false || %",
    "! %",
    "coproc %",
    // Texts that something else reads
    "trap '%' EXIT",
    "trap \"%\" EXIT",
    "eval \"%\"",
    "eval '%'",
    "alias x='%'; x",
    "bash -c '%'",
    "sh -c \"%\"",
    "ls | xargs %",
    "ls | xargs -I{} sh -c '%'",
    "find . -name x -exec % {} +",
    "find . -name x -execdir % \\;",
    "cat <<EOF\n%\nEOF",
    "bash <<'EOF'\n%\nEOF",
    "sh <<< '%'",
    "ssh host '%'",
    // Variables that are more than a name for a plain text
    "DIR=x; DIR=y; %",
    "DIR=$HOME; %",
    "DIR=$(pwd); %",
    "DIR='a b'; %",
    "DIR=~/x; %",
    "export DIR=x; %",
    "PATH=x; %",
    "read DIR; %",
    // Other folders and other programs
    "cd web; %",
    "cd; %",
    "ls; cd web && %",
    "pushd web; %",
    "npm run build && %",
    "ln -s /srv x; %",
    "ln -s /srv x\n%",
    "git checkout other && %",
    "cp -R /srv/x x && %",
    "source ./x.sh; %",
    ". ./x.sh; %",
    "shopt -s dotglob; %",
    "setopt chase_links; %",
    "exec %",
    "sudo %",
    "nohup %",
    "time %",
    "env -C / %",
    "node build.js; %",
    "npm test; %",
    "npx prettier --write .; %",
    "git commit -m x; %",
    "ls || ls; %",
    "ls && ls || %",
    "DIR=dist; DIR+=/../..; %",
    "alias ls=x; %",
    "- %",
    "noglob %",
    "repeat 2 %",
    // Commands that only seem to look for it or to keep it
    "git commit -m \"$(%)\"",
    "git commit -m \"`%`\"",
    "git commit -m \"$(cat <<END\n$(%)\nEND\n)\"",
    "git commit -m \"$(cat <<'END'\nx\nEND\n%)\"",
    "git commit -m \"$(cat <<'END' | sh\n%\nEND\n)\"",
    "git commit -m '%' && $(git log -1 --format=%B)",
    "git commit -F <(%)",
    "gh pr create --title x --body \"$(%)\"",
    "echo \"%\" | sh",
    "grep \"%\" x | sh",
    "grep \"%\" x | xargs -I{} sh -c {}",
    "cat x | xargs %",
    "grep x <(%)",
    "ls \"$(%)\"",
    "rg --pre \"%\" x src",
    "git -c \"alias.x=!%\" x",
    "git log --output=\"%\"",
    "sort --compress-program=\"%\" x",
    "sed -n \"1e %\" x",
    "awk \"BEGIN { system(%) }\"",
    "npm test -- \"; %\"",
    // A backslash at the end of a line that goes on nowhere
    "x 'a\\'\n% $Y",
    "x \"a\\\\\"\n% $Y",
    "x a\\\\\n% $Y",
    "# a\\\n%",
    "ls # a\\\n%",
    // Lines for a file that do not stay in it, or that a shell changes
    "cat > x.sh <<'EOF'\n%\nEOF\nsh x.sh",
    "cat > x.sh <<'EOF'\n%\nEOF\n./x.sh",
    "cat > x.sh <<'EOF' && npm test\n%\nEOF",
    "cat > test/x.js <<'EOF'\n%\nEOF\nnode --test test/x.js",
    "cat > x.sh <<'EOF'\n%\nEOF\nif true; then sh x.sh; fi",
    "cat <<'EOF' | tee x.sh | sh\n%\nEOF",
    "cat > .git/hooks/post-commit <<'EOF'\n%\nEOF",
    "cat > hooks/pre-push <<'EOF'\n%\nEOF",
    "cat > .zshenv <<'EOF'\n%\nEOF",
    "cat > ~/x.sh <<'EOF'\n%\nEOF",
    "cat > ../outside/x.sh <<'EOF'\n%\nEOF",
    "cat > src/kept.txt <<'EOF'\n%\nEOF",
    "tee x.sh .envrc <<'EOF'\n%\nEOF",
    "cat > x.sh <<EOF\n$(%)\nEOF",
    "cat > x.sh <<EOF\n`%`\nEOF",
    "cat > x.sh <<EOF\nx\nEOF\ntime %",
];

/// The same for what only reaches the last command of the text.
const ENDINGS: &[&str] = &[
    "% &",
    "% & ls",
    "% | cat",
    "% |& cat",
    "% || true",
    "% || npm test",
    "% && npm run dev &",
    "% && npm run dev & ln -s /srv dist",
    "% > out.txt",
    "% # x",
    "% && trash a.txt",
    "% && for i in 1; do git clean -fd; done",
];

/// What can follow the last deletion: it starts when everything is done.
const TAILS: &[&str] = &[
    " && npm run build",
    " && npm ci && npm run build",
    "; npm test 2>&1 | tail -20",
    "\nnode build.js",
    " && npx tsc -p . && ls dist",
    " && cd web && npm run build",
    "; for i in 1 2; do echo x; done",
    " && (cd web && npm run build)",
    " && make || true",
    " && git add -A && git commit -m 'Drop rm -rf'",
    "; sleep 1; node server.js > out.log 2>&1 &",
    " && git checkout other && npm ci",
    " && touch x # done",
    " && cat > src/x.ts <<'EOF'\nx\nEOF",
    " && cat > src/x.ts <<'EOF'\nx\nEOF\nnpm run build",
];

/// Commands that change nothing about the others.
const BESIDE: &[&str] = &[
    "ls",
    "ls -la dist",
    "echo done",
    "mkdir -p build/x",
    "test -d dist",
    "touch build/x.txt",
    "git status --short",
    "cp src/a.ts build/",
    "du -sh dist 2>/dev/null",
];

/// The simple texts of which the last command deletes or moves something.
fn ending() -> Vec<&'static str> {
    let others = ["mkdir", "ls", "echo", "git status"];
    let ends = |text: &&str| {
        let last = text.rsplit([';', '&', '\n']).next().unwrap_or(text).trim();
        !others.iter().any(|other| last.starts_with(other))
    };
    SIMPLE.iter().copied().filter(ends).collect()
}

struct Numbers(u64);

impl Numbers {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).unwrap() % count
    }
    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

#[test]
fn each_wrapped_deletion_waits_for_the_user() {
    let files = Files::new();
    let ending = ending();
    assert!(ending.len() * 5 > SIMPLE.len() * 4);
    let mut silent = Vec::new();
    for (wrappers, texts) in [(WRAPPERS, SIMPLE), (ENDINGS, ending.as_slice())] {
        for wrapper in wrappers {
            for text in texts {
                let command = wrapper.replace('%', text);
                if files.asks(&command).is_none() {
                    silent.push(command);
                }
            }
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

#[test]
fn deletions_wrapped_at_random_wait_for_the_user() {
    let files = Files::new();
    let mut numbers = Numbers(0x5eed_2025_1225);
    let ending = ending();
    let mut silent = Vec::new();
    for _ in 0..9000 {
        // What only reaches the last command comes first, so that this is one
        // of the deletions.
        let ends = numbers.below(3) == 0;
        let texts = if ends { ending.as_slice() } else { SIMPLE };
        let mut command = numbers.one(texts).to_owned();
        for round in 0..=numbers.below(3) {
            let ends = ends && round == 0;
            if numbers.below(3) == 0 && !ends {
                let join = numbers.one(&[" && ", "; ", "\n", " ;"]);
                command = format!("{command}{join}{}", numbers.one(BESIDE));
            }
            let wrappers = if ends { ENDINGS } else { WRAPPERS };
            command = numbers.one(wrappers).replace('%', &command);
            if numbers.below(4) == 0 {
                command = command.replacen(' ', "  ", 2);
            }
        }
        if files.asks(&command).is_none() {
            silent.push(command);
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

#[test]
fn simple_commands_beside_a_deletion_change_nothing() {
    let files = Files::new();
    let mut numbers = Numbers(0x5eed_2025_1225);
    for _ in 0..2000 {
        let mut command = numbers.one(SIMPLE).to_owned();
        for _ in 0..=numbers.below(3) {
            let join = numbers.one(&[" && ", "; ", "\n", " ;", " \\\n  && "]);
            command = format!("{command}{join}{}", numbers.one(BESIDE));
        }
        assert_eq!(files.asks(&command), None, "{command}");
    }
}

#[test]
fn what_starts_behind_the_last_deletion_runs_as_ever() {
    let files = Files::new();
    for simple in SIMPLE {
        for tail in TAILS {
            let command = format!("{simple}{tail}");
            assert_eq!(files.asks(&command), None, "{command}");
        }
    }
}

#[test]
fn a_deletion_in_the_lines_of_a_file_or_in_a_message_is_a_text() {
    let files = Files::new();
    for simple in SIMPLE {
        for form in [
            "cat > src/x.sh <<'EOF'\n%\nEOF",
            "cat <<'EOF' > src/x.sh\n%\nEOF\nchmod +x src/x.sh",
            "tee src/x.sh <<'EOF' > /dev/null\n%\nEOF",
            "cat > src/x.sh <<'EOF'\n%\nEOF\nrm -rf dist",
        ] {
            let command = form.replace('%', simple);
            assert_eq!(files.asks(&command), None, "{command}");
        }
        let quoted = simple.replace('\'', "'\\''");
        let command = format!("git add src && git commit -m '{quoted}'");
        assert_eq!(files.asks(&command), None, "{command}");
    }
}
