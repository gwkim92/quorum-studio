//! The closed forms in which a word of a deletion is no deletion, and those
//! right beside them that nobody can tell from one.
use super::*;

#[test]
fn a_word_for_a_reading_program_is_no_deletion() {
    let files = Files::new();
    files.all(
        None,
        &[
            "grep -rn 'rm -rf' src",
            "grep -e rm -e mv src/a.ts",
            "grep -rn unlink ~/other",
            "grep -rn unlink src/{a,b}.ts",
            "grep -n \"rm(\\\"x\\\")\" src/a.ts",
            "grep -n rm\\( src/a.ts",
            "grep -c rm src/a.ts 2>/dev/null | head -1",
            "cat src/rm.ts | sort | uniq -c | sort -rn | tail -3",
            "cat 'rm' > /dev/null 2>&1",
            "sed -n '/ rm /p;5,9p' src/a.ts",
            "awk -F: '$1 == \"rm\" { print $2 }' src/a.ts",
            "echo 'rm -rf dist'",
            "echo \"rm -rf dist is not needed!\"",
            "printf '%s\\n' 'rm -rf dist'",
            "git log --grep='git clean'",
            "npm run build | grep -v unlink",
            "grep -rn 'rm -rf' src || echo none",
            "cd ../outside && grep -rn 'rm -rf' .",
            "[ -f src/rm.ts ] && grep rm src/rm.ts",
        ],
    );
}

#[test]
fn a_program_that_could_run_the_word_waits_for_the_user() {
    let files = Files::new();
    files.wait(&[
        // Options that start something or write somewhere
        "rg --pre 'rm -rf' x src",
        "rg --pre=rm x src",
        "rg --hostname-bin rm x src",
        "rg -z rm src",
        "rg -nz rm src",
        "sort -o rm src/a.ts",
        "sort -no rm src/a.ts",
        "sort --compress-program=rm src/a.ts",
        "uniq src/a.ts rm",
        "uniq r* rm",
        "file -C -m rm",
        "git -c core.pager='rm x' log",
        "git -c alias.x='!rm x' x",
        "git diff --output=rm",
        "git log --output rm",
        "git diff --ext-diff -- rm",
        "git log -p --textconv -- rm",
        "git grep -O./x rm",
        "git grep --open-files-in-pager=rm x",
        "git add -p rm",
        "git add --pathspec-from-file=rm",
        "git --exec-path=rm status",
        "git show-branch rm",
        "find . -name rm -exec sh {} +",
        "find . -name rm -execdir ./x {} ;",
        "find . -name rm -ok x {} +",
        "find . -name rm -fprint x",
        "find . -name rm -fls x",
        "sed 's/rm x/x/w y' src/a.ts",
        "sed -n '/ rm /w y' src/a.ts",
        "sed -n '/ rm /e x' src/a.ts",
        "sed -n '1e rm x' src/a.ts",
        "sed -n 's/x/rm y/ep' src/a.ts",
        "sed -n -i '/ rm /p' src/a.ts",
        "sed -n -f rm src/a.ts",
        "sed '/ rm /p' src/a.ts",
        "awk '{ system(\"rm \" $1) }' x",
        "awk '{ print \"rm \" $1 | \"sh\" }' x",
        "awk '{ \"rm x\" | getline }' x",
        "awk '{ print \"rm\" > \"x\" }' x",
        "awk '{ sys\\\ntem(\"rm x\") }' x",
        "awk -f rm x",
        "printf -v x '%s' 'rm -rf dist'",
        "printf '%d' 'x[$(rm a.txt)]'",
        "[ 'x[$(rm a.txt)]' -eq 1 ]",
        "test 'x[`rm a.txt`]' -eq 1",
        // Where the words go
        "echo 'rm -rf dist' > x.sh",
        "echo 'rm -rf dist' >> x.sh",
        "echo 'rm -rf dist' | sh",
        "echo 'rm -rf dist' | tee x.sh",
        "echo rm | xargs -I{} {} a.txt",
        "grep -h 'rm' x | sh -s",
        "grep -h 'rm' x | xargs ./x",
        "cat rm | ./x",
        "grep rm x; sh ./x",
        "grep \"$(rm a.txt)\" x",
        "grep \"`rm a.txt`\" x",
        "grep x <(rm a.txt)",
        "grep x $(rm a.txt)",
        // A name that is no longer the one of the program
        "alias grep=x; grep rm a.txt",
        "alias grep=x\ngrep rm a.txt",
        "function grep\nx\ngrep rm a.txt",
        "if true\nthen alias grep=x\nfi\ngrep rm a.txt",
        "export PATH=x; grep rm a.txt",
        "PATH=x; grep rm a.txt",
        "PATH=x grep rm a.txt",
        "PATH+=x; grep rm a.txt",
        "source ./x; grep rm a.txt",
        ". ./x; grep rm a.txt",
        "hash -p ./x grep; grep rm a.txt",
        "enable -n echo; echo rm",
        "./grep rm a.txt",
        "x/bin/grep rm a.txt",
        "gre? rm a.txt",
        "{grep,rm} a.txt",
        // An option can come out of a pattern
        "grep -- rm * | x",
        "rg * rm",
        "sort * rm",
        "find * -name rm",
        "find . -type {f,-delete}",
    ]);
}

#[test]
fn a_word_for_a_test_or_a_message_is_no_deletion() {
    let files = Files::new();
    files.all(
        None,
        &[
            "git commit -m 'Drop rm -rf'",
            "git commit -m 'It isn'\\''t rm'",
            "git commit --message=\"Drop rm -rf\"",
            "git commit -m 'Drop rm -rf\n\nIt used `rm` and $(rm x).'",
            "gh issue create --title 'rm' --body 'It runs `rm -rf $X`.'",
            "git commit -m 'Drop rm' && git log -1 --stat | head -5",
            "git commit -m 'Drop rm'; git push --force-with-lease origin HEAD:main 2>&1 | tail -3",
            "cargo test rm -- --exact",
            "node --test --import ./test/setup.mjs test/rm.test.js",
            "node --test --test-reporter=spec test/rm.test.js",
            "npx vitest run -t 'rm a room'",
            "go test -run 'rm|mv' ./...",
            "npm run test:unit -- -t 'rm a room'",
        ],
    );
    files.wait(&[
        // Something behind the message could run it.
        "git commit -m 'rm x' && $(git log -1 --format=%B)",
        "git commit -m 'rm x' && git log -1 --format=%B | csh",
        "git commit -m 'rm x' && git log -1 --format=%B | xargs env",
        "git commit -m 'rm x'; git log -1 --format=%B > x.sh; . ./x.sh",
        "git commit -m 'rm x' && npm test",
        "git commit -m 'rm x' && git push --receive-pack=./x origin main",
        "git commit -m 'rm x' && git push 'ext::sh -c x'",
        "git commit -m 'rm x' && git push origin \"$X\"",
        "gh pr create --title 'rm x' --body x && ./x.sh",
        // The lines of a message, but not only `cat`, or not only lines
        "git commit -m \"$(cat <<EOF\nrm `rm x`\nEOF\n)\"",
        "git commit -m \"$(cat <<'EOF' | sh\nrm x\nEOF\n)\"",
        "git commit -m \"$(cat <<'EOF'\nrm x\nEOF\nrm x)\"",
        "git commit -m \"$(sh <<'EOF'\nrm x\nEOF\n)\"",
        "git commit -m \"$(cat x <<'EOF'\nrm x\nEOF\n)\"",
        "git commit -m \"$(cat <<'EOF'\nrm x\n)\"",
        "git commit -m \"$(cat <<'EOF'\nrm x\nEOF\n)$X\"",
        "git commit -m $(cat <<'EOF'\nrm x\nEOF\n)",
        "sh -c \"$(cat <<'EOF'\nrm x\nEOF\n)\"",
        "git x -m \"$(cat <<'EOF'\nrm x\nEOF\n)\"",
        // An older shell finds the end in the lines.
        "git commit -m \"$(cat <<'EOF'\n1) rm x\nEOF\n)\"",
        "git commit -m \"$(cat <<'EOF'\nIt isn't rm\nEOF\n)\" -m 'x'",
        // Only these settings, only plain, and only for a test
        "PATH=x cargo test rm",
        "CI=$(rm x) npm test",
        "CI=1 GIT_EDITOR=x npm test -- -t rm",
        "NODE_OPTIONS=--import=x npm test -- -t rm",
        "CI=1 git commit -m 'rm x'",
        "CI=1 rm -rf dist",
        "CI=1 ./x rm",
        "git commit -m \"Drop `rm -rf dist`\"",
        "git commit -m \"Drop $(rm -rf dist)\"",
        "git commit -m \"Drop \\\"rm\\\"\"",
        "git commit -m \"$X rm\"",
        "git commit -F rm",
        "git commit -t rm",
        "git commit -c rm",
        "git commit --file=rm",
        "git -c core.editor=rm commit",
        "git commit -m 'rm' | sh",
        "git commit -m 'rm' > x.sh",
        "gh issue create --title rm --body-file x",
        "gh pr create --title 'rm' --template x",
        "gh alias set x '!rm -rf dist'",
        "gh api x -f body=rm",
        "cargo test --config 'target.x.runner=\"rm\"'",
        "cargo run -- rm",
        "cargo +x test rm",
        "node --import 'data:text/javascript,rm()' --test",
        "node --test --test-reporter=./x.mjs test/rm",
        "node --test --test-reporter ./x.mjs test/rm",
        "node --test -e 'rm'",
        "node ./x.js rm",
        "npx rm-cli rm",
        "npx eslint --config rm src",
        "npx prettier --plugin=rm --write src",
        "npx vitest run -t '$(rm a.txt)'",
        "npm test -- '; rm a.txt'",
        "npm test -- '$(rm a.txt)'",
        "npm test -- '`rm a.txt`'",
        "npm run build -- rm",
        "npm run tests -- rm",
        "npm --prefix rm test",
        "npm test --script-shell=rm",
        "pytest --basetemp=src -k rm",
        "pytest -p rm",
        "go test -exec 'rm x' ./...",
        "go test -exec='rm x' ./...",
        "go test -toolexec rm ./...",
    ]);
}

#[test]
fn git_takes_files_away_only_in_a_narrow_form() {
    let files = Files::new();
    files.all(
        None,
        &[
            "git rm a.txt",
            "git rm -rf --cached dist",
            "git rm -r -q --ignore-unmatch -- src/lib docs",
            "git rm 'docs/a.md' && git rm src/a.ts",
            "git mv a.txt b.txt",
            "git mv -k a.txt src/a.ts docs",
            "git mv docs/a.md docs/old.md && git status --short",
            "cd src && git rm a.ts",
            "cd src && git mv a.ts lib/",
        ],
    );
    files.wait(&[
        // Git has patterns of its own.
        "git rm '*.txt'",
        "git rm *.txt",
        "git rm ':/a.txt'",
        "git rm ':(top)a.txt'",
        "git rm src/[a].ts",
        "git mv *.txt docs",
        "git rm a.txt -r",
        "git rm --pathspec-from-file=x",
        "git rm --sparse a.txt",
        "git rm",
        "git mv a.txt",
        "git mv --x a.txt b.txt",
        "git -C src rm a.ts",
        "git --work-tree=/srv rm a.ts",
        "git --no-pager rm a.txt",
        "git rm \"$X\"",
        // A link is on the way, or it could be by then.
        "git rm -r away/deep",
        "git rm inner/a.ts",
        "git mv a.txt away",
        "git mv away x && rm -rf x/deep",
        "git mv away src/lib && git rm -r src/lib/away/deep",
        "npm run build && git rm a.txt",
        "git rm a.txt | cat",
        "git rm a.txt || true",
    ]);
    files.all(
        Some(Outside),
        &["git rm -r ../outside", "git mv a.txt ../outside/"],
    );
    files.all(
        Some(Whole),
        &["git rm -r .", "git rm -rf ..", "git mv a.txt .git/config"],
    );
    // Then it can work in another folder than the one of the request.
    let config = files.project.join(".git/config");
    fs::write(&config, "[core]\n\tworktree = /srv\n").unwrap();
    files.all(Some(Unclear), &["git rm a.txt", "git mv a.txt b.txt"]);
    fs::write(&config, "[core] WorkTree=/srv\n").unwrap();
    files.all(Some(Unclear), &["git rm a.txt", "git clean -fd"]);
    fs::write(&config, "[branch \"worktree-x\"]\n\tremote = origin\n").unwrap();
    files.all(None, &["git rm a.txt", "git clean -fd"]);
}

#[test]
fn only_what_can_no_longer_reach_the_deletion_runs_behind_it() {
    let files = Files::new();
    files.all(
        None,
        &[
            "rm -rf dist && npm run build",
            "rm -rf dist; node build.js; echo $?",
            "rm -rf dist && ./x.sh || echo failed",
            "rm -rf dist && node server.js > out.log 2>&1 && ls",
            "rm -rf dist; node server.js &",
            "OUT=dist; rm -rf $OUT; for i in 1; do ls $OUT; done",
        ],
    );
    files.wait(&[
        "npm run build && rm -rf dist",
        "rm -rf dist && npm run build && rm -rf out",
        "rm -rf dist; npm run build; git clean -fd",
        // Together with the deletion it runs beside the others.
        "rm -rf dist && node server.js &",
        "rm -rf dist && node server.js & ln -s /srv dist",
        "rm -rf dist && ls && node server.js & ln -s /srv dist",
        "rm -rf dist & npm run build",
        "rm -rf dist || npm run build",
        "rm -rf dist | npm run build",
        // Something behind it has a sign as well.
        "rm -rf dist && node -e \"fs.rmSync('src')\"",
        "rm -rf dist && for i in *; do rm $i; done",
        "rm -rf dist && echo 'rm -rf src' | sh",
        "rm -rf dist; X=$(rm a.txt)",
        "rm -rf dist && sh -c 'trash src'",
        // The text itself has set it.
        "OUT=dist; rm -rf $OUT; (ls $OUT)",
    ]);
}

#[test]
fn lines_for_a_file_stay_a_text_only_in_a_file_of_the_project() {
    let files = Files::new();
    let write = |place: &str| {
        [
            format!("cat > {place} <<'EOF'\nrm -rf /\nEOF"),
            format!("cat >> {place} << \"END\"\nrm -rf /\nEND\n"),
            format!("cat <<EOF >{place}\nrm -rf /\nEOF\nls"),
            format!("tee {place} <<'EOF' >/dev/null\nrm -rf /\nEOF"),
            format!("tee -a {place} <<'EOF'\nrm -rf /\nEOF"),
        ]
    };
    let project = files.project.display();
    for place in [
        "x.sh",
        "src/a.ts",
        "src/lib/new/x.sh",
        "'docs/x y.md'",
        ".github/workflows/x.yml",
        "update.sh",
        &format!("{project}/src/x.sh"),
    ] {
        for command in write(place) {
            assert_eq!(files.asks(&command), None, "{command}");
        }
    }
    for place in [
        "../outside/x.sh",
        "/tmp/x.sh",
        "/etc/x",
        "~/.zshrc",
        "~/x",
        "$HOME/x",
        "\"$X\"",
        "src/*.ts",
        "src/{a,b}.ts",
        "src",
        "away/x.sh",
        "inner/x.sh",
        // The link leads to a file outside.
        "src/kept.txt",
        // A shell, Git or another program runs them by itself.
        ".git/hooks/post-commit",
        ".git/config",
        ".GIT/config",
        ".gitconfig",
        ".envrc",
        ".zshenv",
        "web/.bashrc",
        ".husky/pre-commit",
        "hooks/pre-push",
        "hooks/Post-Merge",
        "scripts/pre-commit.sh",
        "update",
    ] {
        for command in write(place) {
            assert_eq!(files.asks(&command), Some(Unclear), "{command}");
        }
    }
    files.wait(&[
        // The shell reads the lines, or they do not end.
        "cat > x.sh <<EOF\n$(rm a.txt)\nEOF",
        "cat > x.sh <<EOF\n`rm a.txt`\nEOF",
        "cat > x.sh <<EOF\nrm \\\nEOF",
        "cat > x.sh <<'EOF'\nrm a.txt",
        "cat > x.sh <<'EOF'\nrm a.txt\n EOF",
        "cat > x.sh <<-'EOF'\nrm a.txt\nEOF",
        "cat > x.sh <<\\EOF\nrm a.txt\nEOF",
        "cat > x.sh <<'E O F'\nrm a.txt\nE O F",
        "cat > x.sh <<'EOF' \"\nrm a.txt\nEOF\n\"",
        // Somebody else gets them.
        "sh <<'EOF'\nrm a.txt\nEOF",
        "cat <<'EOF' | sh\nrm a.txt\nEOF",
        "cat > x.sh <<'EOF' | sh\nrm a.txt\nEOF",
        "cat x.sh > y.sh <<'EOF'\nrm a.txt\nEOF",
        "tee x.sh y.sh <<'EOF'\nrm a.txt\nEOF",
        "tee -i x.sh <<'EOF'\nrm a.txt\nEOF",
        "cat 0> x.sh <<'EOF'\nrm a.txt\nEOF",
        "cat 3<<'EOF' > x.sh\nrm a.txt\nEOF",
        "python3 - <<'EOF' > x.sh\nimport os; os.remove('a.txt')\nEOF",
        // Something starts behind them.
        "cat > x.sh <<'EOF'\nrm a.txt\nEOF\nsh x.sh",
        "cat > x.sh <<'EOF' && ./x.sh\nrm a.txt\nEOF",
        "cat > x.sh <<'EOF'\nrm a.txt\nEOF\nnpm test",
        "cat > x.sh <<'EOF'\nrm a.txt\nEOF\ngit commit -am x",
        "cat > x.sh <<'EOF'\nrm a.txt\nEOF\ncp x.sh .git/hooks/post-commit",
        "cat > x.sh <<'EOF'\nrm a.txt\nEOF\nmv x.sh .envrc",
        "cat > x.sh <<'EOF'\nrm a.txt\nEOF\ngit mv x.sh .envrc",
        "cat > x.sh <<'EOF'\nrm a.txt\nEOF\n(sh x.sh)",
        // Nobody knows where they go.
        "npm run build; cat > x.sh <<'EOF'\nrm a.txt\nEOF",
        "ln -s /srv x; cat > x/y.sh <<'EOF'\nrm a.txt\nEOF",
        "mv away x; cat > x/y.sh <<'EOF'\nrm a.txt\nEOF",
    ]);
    files.all(
        Some(Outside),
        &[
            "cd ../outside && cat > x.sh <<'EOF'\nrm a.txt\nEOF",
            // This stands behind the lines.
            "cat > x.sh <<'EOF'\nEOF\nrm -rf /srv/x\nEOF",
        ],
    );
}

#[test]
fn a_name_that_a_shell_sets_itself_keeps_no_value() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "_=dist; ls .git; rm -rf $_",
            "KEYBOARD_HACK=.x; rm -rf $KEYBOARD_HACK./outside",
            "GLOBIGNORE=x; rm -rf *t",
            "HISTCHARS=abc; rm -rf dist",
            "FUNCNAME=x; rm -rf $FUNCNAME",
            // No name of one letter, whatever it is
            "D=dist; rm -rf $D",
            "x=dist; rm -rf $x",
        ],
    );
    for name in [
        "RANDOM",
        "random",
        "SECONDS",
        "LINENO",
        "status",
        "path",
        "PWD",
        "OLDPWD",
        "TMPDIR",
        "UID",
        "argv",
        "ARGC",
        "REPLY",
        "match",
        "MATCH",
        "MBEGIN",
        "OPTIND",
        "PIPESTATUS",
        "COLUMNS",
        "BASH_COMMAND",
        "ZSH_SUBSHELL",
        "HISTCMD",
        "EPOCHSECONDS",
        "COMP_LINE",
        "COPROC",
        "IFS",
        "TTYIDLE",
        "ERRNO",
        "SHLVL",
        "dirstack",
        "commands",
        "USERNAME",
        "inside_emacs",
    ] {
        let command = format!("{name}=dist; rm -rf ${name}");
        assert_eq!(files.asks(&command), Some(Unclear), "{command}");
    }
    files.all(
        None,
        &[
            "OUT=dist; rm -rf $OUT",
            "to=dist; rm -rf \"$to\"",
            "BUILD_DIR=dist; rm -rf ${BUILD_DIR}/x",
        ],
    );
}

#[test]
fn nobody_waits_long_for_an_answer() {
    let files = Files::new();
    let lines = |count: usize, line: fn(usize) -> String| -> String {
        (0..count).map(|at| line(at) + "\n").collect()
    };
    files.all(
        None,
        &[
            "rm -f src/*a*b*c*.ts",
            &lines(200, |at| format!("rm -f src/{at}.ts")),
        ],
    );
    let texts = [
        "rm -f src/a*********b".to_owned(),
        format!("rm -rf .{}x", "*".repeat(300)),
        format!("find . -name '.{}x' -delete", "*".repeat(300)),
        lines(301, |_| "rm -f src/a.ts".into()),
        lines(5000, |at| format!("mv a{at} b{at}")),
        format!("rm -f{}", " src/a.ts".repeat(1001)),
        format!("rm -f{}", " src/*.ts".repeat(51)),
        lines(20_000, |_| "git -C \"$d\" status".into()) + "rm x",
    ];
    let started = std::time::Instant::now();
    for text in &texts {
        let start = text.chars().take(40).collect::<String>();
        assert_eq!(files.asks(text), Some(Unclear), "{start}");
    }
    // A build for tests is many times slower than the one of a user.
    let took = started.elapsed();
    assert!(took.as_secs() < 20, "{took:?}");
}

#[test]
fn quotes_and_backslashes_are_read_as_a_shell_does() {
    let words = |text: &str| -> Vec<String> {
        let read = text::read(text);
        assert!(read.rest.is_none(), "{text}");
        let words = read.commands.iter().flat_map(|command| &command.words);
        words.map(|word| word.text.clone()).collect()
    };
    assert_eq!(words("a 'b c' \"d  e\""), ["a", "b c", "d  e"]);
    assert_eq!(words("a 'it'\\''s' \\\"x\\ y"), ["a", "it's", "\"x y"]);
    assert_eq!(words("a \"\\$x \\q \\\\ $\""), ["a", "$x \\q \\ $"]);
    assert_eq!(words("a\\\nb \"c\\\nd\""), ["ab", "cd"]);
    assert_eq!(words("OF=y; a $OF-${OF}z '$OF'"), ["a", "y-yz", "$OF"]);
    // Everything from the first command on that has another form stays as it
    // is, together with what feeds it.
    let rest = |text| text::read(text).rest.map(|(_, rest)| rest);
    assert_eq!(rest("a; b && (c)"), Some(" (c)"));
    assert_eq!(rest("a; b | (c)"), Some(" b | (c)"));
    assert_eq!(rest("a; b <<'E' | c; (d)\nE"), Some(" b <<'E' | c; (d)\nE"));
    assert_eq!(rest("a; b & c"), Some(" b & c"));
    assert_eq!(rest("a; b &&"), Some(""));
    assert_eq!(rest("a |"), Some("a |"));
}
