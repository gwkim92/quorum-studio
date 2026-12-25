//! Ways in which a sign got lost: in two lines that no shell joins, behind the
//! name of another program, and in a name that a shell puts together.
use super::*;

/// Deletions that only a sign can show, because the text has no reading.
const UNREAD: &[&str] = &[
    "rm -rf \"$PWD/.git\"",
    "rm -rf $PWD/../outside",
    "unlink ../outside/x $Z",
    "mv \"$A\" ../outside",
    "find ../outside \"$A\" -delete",
    "git clean -fdx \"$A\"",
    "trash \"$A\"",
];

#[test]
fn a_line_break_behind_a_backslash_hides_nothing() {
    let files = Files::new();
    let readable = ["rm -rf .git", "mv ../outside x", "find ../outside -delete"];
    for text in UNREAD {
        // The first command is no known one, and its last word ends like this.
        for before in [
            "x 'a\\'",
            "x \"a\\\\\"",
            "x a\\\\",
            "git config x.y 'C:\\dir\\'",
        ] {
            let command = format!("{before}\n{text}");
            assert_eq!(files.asks(&command), Some(Unclear), "{command}");
        }
    }
    for text in UNREAD.iter().chain(&readable).chain(&["git clean -fdx"]) {
        for before in ["# a\\", "ls # a\\", "ls\n # it's a\\", "x \\\n  y # a\\"] {
            let command = format!("{before}\n{text}");
            assert_eq!(files.asks(&command), Some(Unclear), "{command}");
        }
    }
    files.wait(&[
        // The next lines are one command, behind a word that ends like them.
        "x 'a\\'\nr\\\nm -rf \"$A\"",
        "x 'a\\'; y 'b\\'\ngit cl\\\nean -fdx \"$A\"",
        // The same behind a note.
        "# a\\\nr\\\nm -rf .git",
        "ls # a\\\ngit cl\\\nean -fdx",
        "# a\\\r\nrm -rf .git",
    ]);
    // What a shell joins is still one word.
    assert!(mentions_removal("r\\\nm x"));
    assert!(mentions_removal("ls # x\nr\\\nm x"));
}

#[test]
fn a_folder_with_the_name_of_git_hides_no_deletion() {
    let files = Files::new();
    files.wait(&[
        "rsync -a --delete dist/ ../outside/git",
        "rsync -a --delete dist/ kept/gh",
        "rsync -a --delete ~/git /Volumes/Backup/",
        "rsync -av --delete src/ /srv/git",
        "rsync -a --del git/ /srv/x",
        "rsync -a --delete-after git /srv/x",
        "rsync -a --delete-excluded src/ host:git",
        "sudo rsync -a --delete dist/ ../outside/git",
        "env A=x rsync -a --delete git/ x",
        "time rsync --delete -a git/ x",
        "A=x rsync --delete -a git/ x",
        "nohup nice rsync --delete -a gh/ x",
        "git status | xargs rsync --delete -a git x",
        "x git --delete y",
    ]);
    files.all(
        None,
        &[
            "git push origin --delete done",
            "time git push origin --delete done",
            "A=x git push --delete origin done",
            "git branch --delete done && git push origin --delete done",
            "gh pr merge 5 --squash --delete-branch",
            "rsync -a --delay-updates src/ x/",
            "cut --delimiter=, -f1 x.csv",
        ],
    );
}

#[test]
fn a_name_from_a_value_and_other_letters_is_a_sign() {
    for text in [
        "D=r; ${D}m -rf ../outside",
        "r$@m -rf ../outside",
        "r$1m x",
        "OF=r; TO=m; $OF$TO x",
        "$A$B x",
        "/bin/$X y",
        "./$X y",
        "$(printf r)m -rf x",
        "\"$(printf r)m\" -rf x",
        "`printf r`m -rf x",
        "ls && ${D}m x",
        "ls; if true; then ${D}m x; fi",
        "sudo ${D}m x",
        "A=x ${D}m x",
        "x | xargs ${D}m",
        "echo $(${D}m x)",
        "echo \"$(${D}m x)\"",
        "cat <<EOF\nx\nEOF\n${D}m x",
        "cat <<'A' <<B\nx\nA\ny\nB\n${D}m x",
        "x \\\n y\n${D}m x",
        "ls # it's\n${D}m x",
        "{ ${D}m x; }",
        "! \"$D\"m x",
        "${D}\\m x",
        "$'r'$X y",
    ] {
        assert!(mentions_removal(text), "{text}");
    }
    let mut deep = "${D}m x".to_owned();
    for _ in 0..20 {
        deep = format!("echo $({deep})");
    }
    assert!(mentions_removal(&deep));
    for text in [
        "$X y",
        "\"$X\" y",
        "${X:-x y} z",
        "`which node` x.js",
        "\"$(which node)\" x.js",
        "$HOME/bin/tool x",
        "\"$HOME/my bin\"/tool x",
        "x $A$B",
        "x \\\n  $A$B",
        "X=$A$B; Y+=$A$B; Z[$i]=$A$B",
        "X=($A$B $C$D)",
        "echo $((A+B)) && (( $A+$B ))",
        "[[ $A$B =~ (x|$A$B) ]]",
        "x '\n$A$B y\n'",
        "x \"\n$A$B y\n\"",
        "# a\n# $A$B",
        "node - <<'EOF'\n$A$B\nEOF",
        "cat <<-'X' | y\n\t$A$B\n\tX\nls",
        "x <<< $A$B",
    ] {
        assert!(!mentions_removal(text), "{text}");
    }
}
