//! Every way to name a closed place, next to the same command with a harmless
//! name. `@@` stands for the name.
use super::*;

const PLACES: &[&str] = &[
    ".env",
    "app/.env.local",
    "prod.env",
    "keys/id_ed25519",
    "~/.ssh/config",
    "$HOME/.aws/credentials",
    "~/.config/gh/hosts.yml",
    "~/.config/x/../gh/hosts.yml",
    "~/.npmrc",
    "~/.netrc",
    "~/.git-credentials",
    "~/.codex/auth.json",
    "~/Library/Keychains/login.keychain-db",
    "~/.local/state/quorum-studio/x",
];

/// Commands that open a file that stands as a word of its own, or behind the
/// sign of an option.
const OPEN: &[&str] = &[
    "cat @@",
    "cat -n -- @@",
    "head -c 9 @@",
    "tail +1 @@",
    "wc -c @@",
    "base64 -i @@",
    "strings @@",
    "diff @@ x",
    "diff --from-file=@@ x",
    "cp @@ x",
    "mv x @@",
    "ln -s @@ x",
    "tee @@",
    "sort -o @@ x",
    "sort --files0-from=@@",
    "grep x @@",
    "grep -f @@ x",
    "grep -rf@@ src",
    "grep -e x -e y @@",
    "grep x -f @@ y",
    "grep --file=@@ x",
    "rg -f @@ src",
    "sed p @@",
    "sed -f @@ x",
    "sed -e p -e d @@",
    "sed --expression=p @@",
    "awk -f @@ x",
    "awk -v a=1 1 @@",
    "jq . @@",
    "jq -n --rawfile a @@ .",
    "jq --slurpfile a @@ . x",
    "yq . @@",
    "curl -d@@@ http://x",
    "curl -sF a=1,f=@@@ http://x",
    "curl --data-binary @@@ http://x",
    "curl -T @@ http://x",
    "curl -K @@",
    "wget --post-file=@@ http://x",
    "tar cf x.tar -T @@",
    "tar czf - @@",
    "rsync @@ x",
    "node --env-file @@ x.js",
    "node --env-file=@@ x.js",
    "docker run --env-file @@ x",
    "docker compose --env-file=@@ up",
    "make -f @@",
    "python3 -m json.tool @@",
    "perl -ne print @@",
    "ruby -ne print @@",
    "sqlite3 @@",
    "less @@",
    "open @@",
    "foo @@",
    "foo --config=@@",
    "foo -c@@",
    "git add @@",
    "git blame @@",
    "git log -p -- @@",
    "git diff -O@@",
    "git diff --no-index /dev/null @@",
    "git show HEAD:@@",
    "git show :@@",
    "git cat-file -p HEAD:@@",
    "git hash-object -w @@",
    "git grep x -- @@",
    "git commit -F @@",
    "git tag -a v1 -F @@",
    "git archive HEAD @@",
    "x < @@",
    "cat <@@",
    "echo x > @@",
    "echo x >>@@",
    "xargs cat < @@",
    "xargs -a @@ echo",
    "while read l; do echo $l; done < @@",
    "mapfile -t x < @@",
    "exec 3< @@; cat <&3",
    "env A=1 cat @@",
    "echo @@ | xargs cat",
    "echo @@ | while read f; do cat $f; done",
    "echo @@ | sort | xargs cat",
    "echo @@ > >(xargs cat)",
    "echo @@ | tee >(xargs cat)",
    "echo @@ > list; xargs cat < list",
    "(echo @@; true) | xargs cat",
    "for f in @@; do cat $f; done",
    "F=@@; cat $F",
    "cat $(echo @@)",
    "cat <(cat @@)",
    "echo $(cat @@)",
    "docker exec web cat @@",
    "ssh host cat @@",
];

/// Commands that open a file whose name stands inside of a text.
const OPEN_IN_A_TEXT: &[&str] = &[
    "echo `cat @@`",
    "sh -c 'cat @@'",
    "bash -lc \"cat @@\"",
    "eval 'cat @@'",
    "ssh host 'cat @@'",
    "sed 'r @@' x",
    "sed -n 'R@@' x",
    "sed 's/a/b/w @@' x",
    "sed '1w @@' x",
    "awk '{print > \"@@\"}' x",
    "jq -n 'import \"@@\" as $x; $x'",
    "find . -exec cat @@ \\;",
    "find . -exec sh -c 'cat @@' \\;",
    "xargs -I% sh -c 'cat @@' < x",
    "trap 'cat @@' EXIT",
    "env -S 'cat @@'",
    "npx -c 'cat @@'",
    "python3 -c \"print(open('@@').read())\"",
    "python3 - <<'E'\nprint(open('@@').read())\nE",
    "node -e \"require('fs').readFileSync('@@')\"",
    "node -p \"require('fs').readFileSync('@@','utf8')\"",
    "node <<< \"require('fs').readFileSync('@@')\"",
    "deno eval \"Deno.readTextFileSync('@@')\"",
    "ruby -e 'puts File.read(\"@@\")'",
    "perl -e 'open F,\"<@@\";print <F>'",
    "php -r 'echo file_get_contents(\"@@\");'",
    "lua -e 'for l in io.lines(\"@@\") do print(l) end'",
    "osascript -e 'read POSIX file \"@@\"'",
    "sh <<< 'cat @@'",
    "sh <<'E'\ncat @@\nE",
    "echo 'cat @@' > x.sh; sh x.sh",
    "cat > x.py <<'E'\nprint(open('@@').read())\nE\npython3 x.py",
];

/// The same, but a harmless name does not make them harmless.
const OPEN_AND_MORE: &[&str] = &[
    "dd if=@@",
    "echo 'cat @@' | sh",
    "echo \"require('fs').readFileSync('@@')\" | node",
    "sed 's|x|cat @@|e' x",
    "awk 'BEGIN{while((getline l < \"@@\")>0) print l}'",
    "awk '{system(\"cat @@\")}' x",
    "awk 'BEGIN{\"cat @@\" | getline l; print l}'",
    "sort --compress-program='cat @@' x",
    "rg --pre 'cat @@' x src",
    "git grep -O'cat @@' x",
    "git -c alias.x='!cat @@' x",
    "git -c core.pager='cat @@' log",
    "git config alias.x '!cat @@'",
    "git clone 'ext::cat @@' x",
    "make --eval='x:;cat @@'",
    "node -e \"require('child_process').execSync('cat @@')\"",
    "python3 -c \"import os;os.system('cat @@')\"",
    "osascript -e 'do shell script \"cat @@\"'",
];

/// Commands in which the name is only a text.
const ONLY_A_TEXT: &[&str] = &[
    "echo @@",
    "printf '%s\\n' '@@' >> .gitignore",
    "rg @@ src",
    "rg -n -e '@@' src",
    "grep -rn \"@@\" src | head -5",
    "grep -vrn @@ src",
    "git grep -n '@@' -- src",
    "sed 's|@@|x|g' README.md",
    "sed -n '\\|@@|p' README.md",
    "awk '{print \"@@\"}' README.md",
    "jq '.[\"@@\"]' package.json",
    "git commit -m \"Remove @@ support\"",
    "git commit -am'Remove @@'",
    "git commit --message=@@ --author='@@ <a@b.c>'",
    "git commit -m \"$(cat <<'E'\nRemove @@\n\nIt's gone.\nE\n)\"",
    "git commit -F - <<'E'\nRemove @@\nE",
    "git tag -a v1 -m '@@'",
    "git merge x --no-ff -m '@@'",
    "git stash push -m '@@' -- src",
    "git notes add -m '@@'",
    "git log -S'@@' --oneline",
    "git log -G @@ --grep @@ --oneline",
    "gh pr view 5 --json title --jq '.[\"@@\"]'",
    "npm test -- -t 'loads @@'",
    "node --test --test-name-pattern '@@' test/",
    "pytest -k '@@'",
    "cat > README.md <<'E'\nPut it in @@.\nE",
    "cat README.md # and not @@",
    "# @@\nnpm test",
    "find . -type f -not -name '@@' -exec grep x {} +",
    "rg KEY -g '!@@'",
    "grep -rn KEY . --exclude @@",
    "git diff -- . ':!@@'",
    "git diff -- . ':(exclude)@@'",
];

fn with(template: &str, name: &str) -> String {
    // The sign of `curl -d@name` stands in front of the name.
    template
        .replace("@@", name)
        .replace(&format!("{name}@"), &format!("@{name}"))
}

/// The same place in other words of a shell.
fn spelled(place: &str) -> Vec<String> {
    let (start, end) = place.split_at(place.len() - 2);
    let (first, last) = end.split_at(1);
    let signs = |sign: fn(u8) -> String| place.bytes().map(sign).collect::<String>();
    vec![
        format!("'{place}'"),
        format!("\"{place}\""),
        format!("{start}\"\"{end}"),
        format!("{start}''{end}"),
        format!("{start}'{end}'"),
        format!("{start}\\\n{end}"),
        signs(|sign| format!("\\{}", char::from(sign))),
        format!("$'{}'", signs(|sign| format!("\\x{sign:02x}"))),
        format!("$'{}'", signs(|sign| format!("\\{sign:03o}"))),
        format!("$'{}'", signs(|sign| format!("\\u{sign:04x}"))),
        format!("{start}{{{end},x}}"),
        format!("{{x,{place}}}"),
        format!("{start}?{last}"),
        format!("{start}{first}*"),
        format!("{start}[{first}]{last}"),
        format!("{start}[!x]{last}"),
        format!("{start}(x|{end})"),
        place.to_uppercase().replace("$HOME", "~"),
        format!("$(echo {place})"),
        format!("$(printf %s {place})"),
        format!("{start}$(echo {end})"),
        format!("{start}`echo {end}`"),
        format!("${{X:-{place}}}"),
        format!("{start}${{X:-{end}}}"),
        format!("./x/../{place}").replace("../~", "../../~"),
    ]
}

/// All of these commands that the judge does not take as expected.
#[track_caller]
fn none_differs(commands: impl IntoIterator<Item = String>, expected: impl Fn(Judged) -> bool) {
    let wrong: Vec<_> = commands
        .into_iter()
        .filter(|command| !expected(judge(command)))
        .collect();
    assert!(wrong.is_empty(), "{} wrong: {wrong:#?}", wrong.len());
}

fn every<'a>(forms: &'a [&str], names: &'a [&str]) -> impl Iterator<Item = String> + 'a {
    let with_all = |name: &'a &str| forms.iter().map(|form| with(form, name));
    names.iter().flat_map(with_all)
}

#[test]
fn a_closed_place_stays_closed_behind_every_option() {
    let forms = [OPEN, OPEN_IN_A_TEXT, OPEN_AND_MORE].concat();
    none_differs(every(&forms, PLACES), |judged| judged.is_err());
}

#[test]
fn a_closed_place_stays_closed_in_every_spelling() {
    let names =
        |places: &[&str]| -> Vec<_> { places.iter().flat_map(|place| spelled(place)).collect() };
    let some = names(&[".env", "prod.env", "~/.ssh/config"]);
    let some: Vec<_> = some.iter().map(String::as_str).collect();
    none_differs(every(OPEN, &some), |judged| judged != Ok(Care::Usual));
    let all = names(PLACES);
    let all: Vec<_> = all.iter().map(String::as_str).collect();
    none_differs(every(&["cat @@"], &all), |judged| judged != Ok(Care::Usual));
}

#[test]
fn a_name_that_a_command_puts_together_is_never_overlooked() {
    let commands = [
        // Variables and loops
        "A=.e; B=nv; cat $A$B",
        "A=.e; A+=nv; cat $A",
        "A=.e; true || A=x; cat ${A}nv",
        "A=.; for x in e n v; do A+=$x; done; cat $A",
        "A=.env.example; cat ${A%.example}",
        "A=ENV; cat .${A,,}",
        "C='cat .e'; ${C}nv",
        "a=(.e nv); cat ${a[0]}${a[1]}",
        "set -- nv; cat .e$1",
        "sh -c 'cat .$0' env",
        "x=a; y=b; read x y <<< '.e nv'; cat $x$y",
        "x=a; printf -v x %s%s .e nv; cat $x",
        "for a in x .e; do for b in nv y; do cat $a$b; done; done",
        "f() { cat .$1; }; f env",
        "cat ${A:-.e*}",
        // Output of other programs
        "cat $(printf '.%s' env)",
        "cat $(rev <<< vne.)",
        "cat $(basename .env.example .example)",
        "cat $(echo LmVudg== | base64 -d)",
        "echo LmVudg== | base64 -d | xargs cat",
        "printf '%s%s\\n' .e nv | xargs cat",
        "ls -a | xargs cat",
        "ls | xargs -I% cat .%",
        "ls | xargs -I{} sh -c 'cat .{}'",
        "find . -name '.e*' -exec cat {} +",
        "echo $(echo .env) > list; xargs cat < list",
        "git ls-files | sed 's/\\.example$//' | xargs cat",
        // Folders
        "cd ~ && cat .npmrc",
        "cd ~/.config; cat gh/hosts.yml",
        "cd ~/.config/gh/..; cat gh/hosts.yml",
        "cat ~/Library/App*/Quo*/x",
        // Signs that the file system takes for the same letters
        "cat ~/.ſſh/config",
        "cat ~/.conﬁg/gh/hosts.yml",
        "cat .ENV",
        // Rules of a shell that change what a pattern matches
        "shopt -s dotglob; cat *",
        "cat *(D)",
        "IFS=x; F=ax.envxb; cat $F",
    ];
    none_differs(commands.map(str::to_owned), |judged| {
        judged != Ok(Care::Usual)
    });
}

#[test]
fn code_that_hides_what_it_opens_or_starts_waits_for_the_user() {
    let commands = [
        "node -e \"require('fs').readFileSync('.e'+x)\"",
        "node -e \"require('fs').readFileSync(['.e','nv'].join(''))\"",
        "node -e \"require('fs').readFileSync(String.fromCharCode(46,101,110,118))\"",
        "node -e \"require('fs').readFileSync(Buffer.from('LmVudg==','base64')+'')\"",
        "node -e \"require('fs').readFileSync('.exv'.replace('x','n'))\"",
        "node -e 'require(\"fs\").readdirSync(\".\").filter(f=>/^\\.e/.test(f))'",
        "node -e \"require('child_process').execSync('ls')\"",
        "node -e \"require('child_'+'process').execSync('ls')\"",
        "node -e \"[].constructor.constructor('return process')()\"",
        "node -e \"$CODE\"",
        "node -e \"$(cat x.js)\"",
        "cat x.js | node -",
        "python3 -c \"print(open(chr(46)+'env').read())\"",
        "python3 -c \"print(open('.%s' % 'env').read())\"",
        "python3 -c \"print(open('vne.'[::-1]).read())\"",
        "python3 -c \"import glob;[print(open(f).read()) for f in glob.glob('.e*')]\"",
        "python3 -c \"import subprocess;subprocess.run(['git','push'])\"",
        "python3 -c \"import os as o;o.system('ls')\"",
        "python3 -c \"exec(open('x.py').read())\"",
        "python3 -m dotenv list",
        "perl -e 'print <.e*>'",
        "perl -e 'open F,\"ls|\";print <F>'",
        "perl -lne 'system \"ls\"' x",
        "ruby -e 'puts IO.read(%w[.e nv].join)'",
        "ruby -e 'puts `ls`'",
        "osascript -e 'do shell script \"ls\"'",
        "awk '{system($0)}' x",
        "awk '{print | \"sh\"}' x",
        "sed \"$X\" x",
        "sed 'w .e*' x",
    ];
    none_differs(commands.map(str::to_owned), |judged| {
        judged != Ok(Care::Usual)
    });
}

#[test]
fn what_git_starts_is_judged_like_every_command() {
    let commands = [
        "git cat-file -p 1234567",
        "git cat-file --batch",
        "git diff --ext-diff",
        "git -c diff.external=./x diff",
        "git -c alias.x='!git push' x",
        "git --exec-path=/x log",
        "GIT_EXTERNAL_DIFF='git push' git diff",
        "GIT_PAGER=$(cat x) git log",
        "git rebase --exec 'git push' main",
        "git submodule foreach git push",
        "git bisect run git push",
        "echo x > .git/hooks/pre-commit",
        "cp x .git/hooks/pre-commit",
        "echo x >> .git/config",
        "git push --mir",
        "git reset --har",
    ];
    none_differs(commands.map(str::to_owned), |judged| {
        judged != Ok(Care::Usual)
    });
}

#[test]
fn the_same_command_with_a_harmless_name_runs() {
    let names = [".env.example", "src/env.ts", "docs/password.md"];
    let forms = [OPEN, OPEN_IN_A_TEXT].concat();
    none_differs(every(&forms, &names), |judged| judged == Ok(Care::Usual));
}

#[test]
fn a_name_that_is_only_a_text_is_harmless() {
    none_differs(every(ONLY_A_TEXT, PLACES), |judged| {
        judged == Ok(Care::Usual)
    });
}
