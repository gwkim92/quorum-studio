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
    "X=$(%)",
    "% &",
    "% & ls",
    "sleep 1 & %",
    "% | cat",
    "% |& cat",
    "ls | %",
    "yes | %",
    "false || %",
    "% || true",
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
    "A=x; A=y; %",
    "A=$HOME; %",
    "A=$(pwd); %",
    "A='a b'; %",
    "A=~/x; %",
    "export A=x; %",
    "PATH=x; %",
    "read A; %",
    // Other folders and other programs
    "cd web; %",
    "cd; %",
    "ls; cd web && %",
    "pushd web; %",
    "npm run build && %",
    "% && npm test",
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
    "% > out.txt",
    "% # x",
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
    let mut silent = Vec::new();
    for wrapper in WRAPPERS {
        for simple in SIMPLE {
            let command = wrapper.replace('%', simple);
            if files.asks(&command).is_none() {
                silent.push(command);
            }
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

#[test]
fn deletions_wrapped_at_random_wait_for_the_user() {
    let files = Files::new();
    let mut numbers = Numbers(0x5eed_2025_1225);
    let mut silent = Vec::new();
    for _ in 0..6000 {
        let mut command = numbers.one(SIMPLE).to_owned();
        for _ in 0..=numbers.below(3) {
            if numbers.below(3) == 0 {
                let join = numbers.one(&[" && ", "; ", "\n", " ;"]);
                command = format!("{command}{join}{}", numbers.one(BESIDE));
            }
            command = numbers.one(WRAPPERS).replace('%', &command);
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
