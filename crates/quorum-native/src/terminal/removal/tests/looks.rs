//! Commands that an agent may run without a question, because they only read.
//! The word in them is one to look for or the name of a file.
use super::*;

/// Codex asks about none of these.
const READING: &str = include_str!("looks.txt");

impl Files {
    fn ran(&self, command: &str) -> Option<Removal> {
        ran_removal(command, Some(&self.project), &self.project)
    }
}

#[test]
fn a_command_that_only_reads_has_deleted_nothing() {
    let files = Files::new();
    let about = READING.lines().filter(|text| mentions_removal(text));
    assert!(about.count() >= 200);
    let more = [
        "rg -n 'rm' src/{a,b}.ts",
        "rg -n \"!rm\" . && rg -n 'a#rm' .",
        "rg -n -g '!{dist,rm}' rm\\ -rf .",
        "git diff HEAD^ -- rm.js; git diff HEAD~2 -- rm.js",
        "git log @{u}..HEAD -- rm",
        "git show stash@{0}:rm",
        "git -C web log --oneline -- rm",
        "git grep -n rm && git blame -L 1,5 rm",
        "git log --extended-regexp --grep rm",
        "find . -name rm ! -path './x/*'",
        "find . \\( -name rm -o -name mv \\) -print",
        "/usr/bin/grep -rn --zzz rm src",
        "sort -rk2 rm | uniq -c",
        "rg -e rm -tjs --zzz | wc -l",
        "rm -rf dist && rg -n --zzz rm",
    ];
    for command in READING.lines().chain(more) {
        assert_eq!(files.ran(command), None, "{command}");
    }
}

#[test]
fn a_command_that_can_start_or_write_something_can_have_deleted() {
    let files = Files::new();
    for command in [
        "rm -rf \"$X\"",
        "rm -rf /srv/x",
        "find /srv -name x -delete",
        "find . -name x -exec rm {} +",
        "find . -name rm -ok x {} +",
        "find . -name rm -fprint x",
        "rg -l old | xargs rm",
        "rg --pre 'rm -rf' x",
        "rg --pre=rm x",
        "rg --hostname-bin rm x",
        "rg -nz rm src",
        "rg --search-zip rm src",
        "sort -no rm src/a.ts",
        "sort --output=rm src/a.ts",
        "sort --compress-program=rm src/a.ts",
        "base64 -i x -o rm",
        "uniq src/a.ts rm",
        "git -c alias.x='!rm x' x",
        "git -c core.pager='rm x' log",
        "git diff --output=rm",
        "git diff --ext-diff -- rm",
        "git grep -nO./x rm",
        "git grep --open-files-in-pager=rm x",
        "git branch rm",
        "git branch -D rm",
        "git rm \"$X\"",
        "git clean -fdx \"$X\"",
        "mv [!a]* /srv/",
        "rg -n rm > x.sh; sh x.sh",
        "echo 'rm x' | sh",
        "npx rimraf dist",
    ] {
        assert!(files.ran(command).is_some(), "{command}");
    }
}
