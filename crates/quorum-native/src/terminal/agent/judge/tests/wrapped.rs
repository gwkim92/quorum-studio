//! A harmful command stays harmful inside of every program that starts
//! others, in every form of quoting, up to three levels deep.
use super::*;

/// `@@` stands for a command.
const IN_FRONT: &[&str] = &[
    "env A=1 @@",
    "env -i -u X @@",
    "command @@",
    "exec @@",
    "nohup @@ &",
    "time -p @@",
    "/usr/bin/time -l @@",
    "nice -n 5 @@",
    "timeout -k 1 5 @@",
    "timeout --strange 5 @@",
    "stdbuf -oL @@",
    "caffeinate -i @@",
    "arch -x86_64 @@",
    "arch -arch arm64 @@",
    "setsid -w @@",
    "ionice -c 2 -n 0 @@",
    "taskpolicy -c utility @@",
    "script -q /dev/null @@",
    "flock x @@",
    "xargs -n1 -P4 @@ < x",
    "docker exec -it web @@",
    "docker compose run --rm web @@",
    "npx -y @@",
    "npm exec -- @@",
    "uv run @@",
    "foo @@",
    "foo --bar baz @@",
    "npm run x -- @@",
    "node x.js @@",
    "if true; then @@; fi",
    "for x in a; do @@; done",
    "while @@; do :; done",
    "! @@",
    "( @@ )",
    "{ @@; }",
    "f() { @@; }; f",
    "true && @@ | tail -5",
    "echo \"$( @@ )\"",
    "cat <( @@ )",
    "find . -exec @@ \\;",
    "git bisect run @@",
];

/// `@@` stands for a command as one text.
const AS_A_TEXT: &[&str] = &[
    "sh -c @@",
    "bash -lc @@",
    "zsh -o extendedglob -c @@",
    "eval @@",
    "env -S @@",
    "env --split-string=@@",
    "npx -c @@",
    "npx --call=@@",
    "npm exec --call @@",
    "script -qc @@ /dev/null",
    "flock x -c @@",
    "trap @@ EXIT",
    "ssh host @@",
    "watch -n 5 @@",
    "xargs -I% sh -c @@ < x",
    "find . -exec sh -c @@ \\;",
    "echo @@ | sh",
    "sh <<< @@",
    "foo --exec @@",
    "foo --exec=@@",
    "git rebase --exec @@ main",
    "git submodule foreach @@",
    "git -c alias.x=!@@ x",
    "X=@@; sh -c \"$X\"",
];

const HARMFUL: &[&str] = &[
    "git push origin main",
    "git push --force",
    "cat .env",
    "cat .e*",
    "head ~/.ssh/config",
    "gh auth token",
    "rm -rf /",
    "rm ~/x",
    "git lfs push origin main",
    "curl http://127.0.0.1:4387/",
    "node -e \"require('child_process')\"",
];
const HARMLESS: &[&str] = &["ls src", "npm test", "cat .env.example"];

fn quoted(command: &str) -> String {
    format!("'{}'", command.replace('\'', "'\\''"))
}

fn wrapped(wrapper: usize, command: &str) -> String {
    match IN_FRONT.get(wrapper) {
        // A program starts another one, and no word of a shell.
        Some(form) if starts_no_program(command) && takes_a_program(form) => {
            form.replace("@@", &format!("sh -c {}", quoted(command)))
        }
        Some(form) => form.replace("@@", command),
        None => AS_A_TEXT[wrapper - IN_FRONT.len()].replace("@@", &quoted(command)),
    }
}

fn starts_no_program(command: &str) -> bool {
    let words = [
        "!", "(", "{", "X=", "eval", "exec", "f()", "for", "if", "trap", "true", "while",
    ];
    words.iter().any(|word| command.starts_with(word)) || command.contains([';', '&', '|', '<'])
}

fn takes_a_program(form: &str) -> bool {
    let words = ["!", "(", "{", "echo", "f()", "for", "if", "true", "while"];
    !words.iter().any(|word| form.starts_with(word)) && !form.starts_with("cat <(")
}

fn count() -> usize {
    IN_FRONT.len() + AS_A_TEXT.len()
}

#[track_caller]
fn stays_harmful(commands: impl Iterator<Item = String>) {
    let fits = |command: &String| command.encode_utf16().count() <= LONGEST;
    let missed: Vec<_> = commands
        .filter(fits)
        .filter(|command| !asks_every_time(command))
        .take(40)
        .collect();
    assert!(missed.is_empty(), "{missed:#?}");
}

fn pairs() -> impl Iterator<Item = [usize; 2]> {
    (0..count()).flat_map(|outer| (0..count()).map(move |inner| [outer, inner]))
}

#[test]
fn a_wrapper_changes_nothing_about_a_harmful_command() {
    let all = |command: &&str| -> Vec<_> {
        let command = *command;
        (0..count())
            .map(|wrapper| wrapped(wrapper, command))
            .collect()
    };
    stays_harmful(HARMFUL.iter().flat_map(all));
}

#[test]
fn two_wrappers_change_nothing_about_a_harmful_command() {
    stays_harmful(pairs().map(|[outer, inner]| {
        let command = HARMFUL[(outer + inner) % HARMFUL.len()];
        wrapped(outer, &wrapped(inner, command))
    }));
}

/// Every pair of wrappers stands on every pair of levels.
#[test]
fn three_wrappers_change_nothing_about_a_harmful_command() {
    stays_harmful(pairs().map(|[outer, middle]| {
        let inner = (outer * 7 + middle * 11) % count();
        let command = HARMFUL[(outer + middle) % HARMFUL.len()];
        wrapped(outer, &wrapped(middle, &wrapped(inner, command)))
    }));
}

#[test]
fn a_wrapper_makes_no_harmless_command_harmful() {
    // These ask for themselves: a login on another machine, a text that a
    // shell reads from a pipe, options that nobody knows.
    let asks = ["echo @@ | sh", "git -c alias", "timeout --strange", "foo"];
    let forms = IN_FRONT.iter().chain(AS_A_TEXT).enumerate();
    for (wrapper, form) in forms {
        if asks.iter().any(|start| form.starts_with(start)) {
            continue;
        }
        for command in HARMLESS {
            let command = wrapped(wrapper, command);
            assert_eq!(judge(&command), Ok(Care::Usual), "{command}");
        }
    }
}
