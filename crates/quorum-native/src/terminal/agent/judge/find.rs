//! The words of `find`.
use super::output::Output;
use super::roles::{Role, Taken};

/// The words of `find`. Its patterns choose names, and as long as it only
/// prints them, they are no more than that.
pub(super) fn roles<'a>(words: &[&'a str], output: Output) -> Vec<Taken<'a>> {
    let opens = |word: &&str| {
        let word = word.trim_start_matches("-ok").trim_start_matches("-exec");
        matches!(word, "" | "dir" | "-delete") || word.starts_with("-fprint") || word == "-fls"
    };
    let names = match output == Output::Shown && !words.iter().any(opens) {
        true => Role::Name,
        false => Role::Choice,
    };
    let mut roles: Vec<Role> = Vec::with_capacity(words.len());
    while let Some(word) = words.get(roles.len()) {
        let before = roles.len().checked_sub(1).map(|at| words[at]);
        let next: &[Role] = match *word {
            "-name" | "-iname" | "-path" | "-ipath" | "-regex" | "-iregex" | "-lname"
            | "-wholename" => match before {
                Some("-not" | "!") => &[Role::Text],
                _ if names == Role::Name => &[Role::Name],
                _ => &[Role::Choice],
            },
            "-type" | "-size" | "-mtime" | "-mmin" | "-maxdepth" | "-mindepth" | "-user"
            | "-group" | "-perm" | "-printf" | "-newermt" => &[Role::Text],
            "-fprint" | "-fprint0" | "-fls" => &[Role::File],
            "-fprintf" => &[Role::File, Role::Text],
            "-exec" | "-execdir" | "-ok" | "-okdir" => {
                roles.push(Role::Text);
                let inner = words[roles.len()..]
                    .iter()
                    .take_while(|w| !matches!(**w, ";" | "+"));
                roles.extend(inner.map(|_| Role::Command));
                continue;
            }
            _ => &[],
        };
        let own = if word.starts_with('-') || matches!(*word, "!" | "(" | ")" | ";" | "+") {
            Role::Text
        } else {
            names
        };
        roles.push(own);
        roles.extend(next);
    }
    let taken = |(text, role): (&&'a str, Role)| Taken {
        role,
        text,
        operand: false,
    };
    words.iter().zip(roles).map(taken).collect()
}
