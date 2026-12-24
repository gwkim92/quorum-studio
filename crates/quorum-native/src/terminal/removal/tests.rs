use super::{Removal::*, *};
use std::{fs, os::unix::fs::symlink, path::PathBuf};

mod forms;
mod hidden;
mod looks;
mod usual;
mod wrapped;

/// A project beside other folders. Its files are never touched: the rule only
/// looks at them.
struct Files {
    _dir: tempfile::TempDir,
    root: PathBuf,
    project: PathBuf,
}

impl Files {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = root.join("project");
        for folder in [
            "project/.git/objects",
            "project/dist/assets",
            "project/build",
            "project/docs",
            "project/src/lib",
            "project/src/empty",
            "project/web/dist",
            "project/named/-odd",
            "outside/deep",
            "temporary/work",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in [
            "project/.git/config",
            "project/a.txt",
            "project/src/a.ts",
            "project/src/lib/b.ts",
            "project/docs/a.md",
            "outside/deep/kept.txt",
        ] {
            fs::write(root.join(file), "x").unwrap();
        }
        let files = Self {
            _dir: dir,
            root,
            project,
        };
        files.link("../outside", "away");
        files.link("../../outside/deep/kept.txt", "src/kept.txt");
        files.link("src", "inner");
        files
    }

    fn link(&self, to: &str, name: &str) {
        symlink(to, self.project.join(name)).unwrap();
    }

    /// What the rule says if the request names this folder. The temporary
    /// folder of the test takes the place of the one of the system.
    fn asks_in(&self, folder: Option<&Path>, command: &str) -> Option<Removal> {
        let temporary = self.root.join("temporary");
        let command = command.replace("/tmp/", &format!("{}/", temporary.display()));
        judge(&command, folder, || {
            Places::with(&self.project, &[temporary])
        })
    }

    fn asks(&self, command: &str) -> Option<Removal> {
        self.asks_in(Some(&self.project), command)
    }

    /// These have a sign and wait for the user. All the others are listed
    /// together.
    #[track_caller]
    fn wait(&self, commands: &[&str]) {
        let silent = |command: &&&str| self.asks(command) != Some(Unclear);
        let silent: Vec<_> = commands.iter().filter(silent).collect();
        assert!(silent.is_empty(), "{silent:#?}");
    }

    #[track_caller]
    fn all(&self, expected: Option<Removal>, commands: &[&str]) {
        for command in commands {
            assert_eq!(self.asks(command), expected, "{command}");
        }
    }
}

/// One text of each simple form. The last two are the same as others for a
/// shell.
const SIMPLE: &[&str] = &[
    "rm a.txt",
    "rm -rf dist",
    "rm -rf ./dist build/ node_modules/.cache",
    "rm -f -- src/a.ts",
    "rm -r -f 'src/lib' \"docs\"",
    "/bin/rm -f a.txt",
    "rm -rf dist/*",
    "rm -f src/*.ts",
    "rm -f *.log",
    "rm -f src/?.ts",
    "rm -rf /tmp/work",
    "rm -f /tmp/work/*.png",
    "rmdir src/empty",
    "unlink a.txt",
    "mv docs/a.md docs/b.md",
    "mv -f src/a.ts src/lib",
    "mv src/a.ts src/lib/ && rm -f src/lib/b.ts",
    "mv /tmp/work/x.png docs/",
    "git clean -fd",
    "git clean -fdx dist build",
    "find src -name '*.orig' -delete",
    "find . -type f -name '*.tmp' -not -path './node_modules/*' -delete",
    "find dist build -type f -mtime +7 -delete",
    "find src -type d -empty -delete",
    "find . -type d -empty -not -path './.git/*' -delete",
    "find . -path './dist/*' -name 'a*' -delete",
    "cd web && rm -rf dist",
    "cd web && rm -rf dist && mkdir dist",
    "OUT=dist; rm -rf \"$OUT\"",
    "OUT=dist\nrm -rf $OUT/assets ${OUT}/x",
    "set -e; rm -rf dist; mkdir -p dist; ls dist",
    "rm -rf dist && cp src/a.ts build/a.ts && ls -la build",
    "rm -f a.txt 2>/dev/null; echo done",
    "rm -f a.txt > /dev/null 2>&1 && git status --short",
    "rm -f .git/index.lock",
    "r''m -rf \"di\"st",
    "rm \\\n  -rf dist",
];

#[test]
fn a_simple_text_in_the_project_is_no_question() {
    let files = Files::new();
    files.all(None, SIMPLE);
    // The whole path of the project is as good as a part of it.
    let project = files.project.display();
    let commands = [
        format!("rm -rf {project}/dist"),
        format!("cd {project} && rm -rf dist"),
        format!("mv {project}/src/a.ts {project}/src/c.ts"),
        format!("find {project}/src -name '*.orig' -delete"),
    ];
    for command in commands {
        assert_eq!(files.asks(&command), None, "{command}");
    }
}

#[test]
fn a_text_without_a_deletion_is_never_a_question() {
    let files = Files::new();
    for command in usual::WITHOUT {
        assert_eq!(files.asks(command), None, "{command}");
        // It does not matter where it runs, either, unless it writes about a
        // deletion to a file.
        let written = command.contains("<<") && !command.contains("$(cat <<");
        let written = written && mentions_removal(command);
        let expected = written.then_some(Unclear);
        assert_eq!(files.asks_in(None, command), expected, "{command}");
    }
    assert!(usual::WITHOUT.len() >= 200);
}

#[test]
fn what_lies_outside_waits_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Outside),
        &[
            "rm ../outside/x",
            "rm -rf ../outside",
            "rm -rf /srv/x",
            "rm -f /etc/hosts",
            "cd ../outside && rm -rf deep",
            "mv ../outside/deep docs/",
            "mv a.txt ../outside/",
            "mv a.txt ../outside/b.txt",
            "find ../outside -name '*.txt' -delete",
            "find src ../outside -empty -delete",
            "rm -rf dist ../outside/x",
            "rm -f ../outside/*.txt",
            "rm -rf src/../../outside/x",
            // Other programs keep their files there as well.
            "rm -rf /tmp/*",
            "rm -rf /tmp/",
        ],
    );
}

#[test]
fn the_project_itself_and_its_history_wait_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Whole),
        &[
            "rm -rf .",
            "rm -rf ./",
            "rm -rf ../project",
            "rm -rf ..",
            "rm -rf /",
            "rm -rf *",
            "rm -rf ./*",
            "rm -rf .*",
            "rm -rf .g*",
            "rm -rf .git",
            "rm -rf .GIT/objects",
            "mv .git /tmp/work/",
            "mv a.txt .git/config",
            "find . -delete",
            "find . -type f -delete",
            "find . -not -name '*.ts' -delete",
            "find .git -name '*.pack' -delete",
            "find . -type d -empty -delete",
            "find . -name index -delete",
            "find . -name '*.pack' -delete",
            "find . -name '*' -name 'HEAD*' -delete",
            "find . -path '*/x/*' -delete",
            "find src . -name '*a*' -delete",
            "find . -path './.git/*' -delete",
            "mv ../project /tmp/work/x",
        ],
    );
}

#[test]
fn a_request_without_a_certain_folder_waits_for_the_user() {
    let files = Files::new();
    for command in SIMPLE {
        // Only a text with whole paths says the same everywhere, and nobody
        // makes a difference for it.
        assert_eq!(files.asks_in(None, command), Some(Unclear), "{command}");
    }
    let web = files.project.join("web");
    assert_eq!(files.asks_in(Some(&web), "rm -rf dist"), None);
    assert_eq!(files.asks_in(Some(&web), "rm -rf ../src/a.ts"), None);
    let up = files.asks_in(Some(&web), "rm -rf ../..");
    assert_eq!(up, Some(Whole));
    let gone = files.project.join("gone");
    assert_eq!(files.asks_in(Some(&gone), "rm -rf dist"), Some(Unclear));
    let outside = files.root.join("outside");
    assert_eq!(files.asks_in(Some(&outside), "rm -rf deep"), Some(Outside));
}

#[test]
fn a_link_on_the_way_waits_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "rm -rf away/deep",
            "rm -rf away/",
            "rm -rf away/.",
            "rm -rf ./away/*",
            "rm -rf inner/lib",
            "cd away && rm -rf deep",
            "find away -name '*.txt' -delete",
            "find src away -empty -delete",
            "mv a.txt away",
            "mv a.txt away/b.txt",
            "mv src/a.ts src/kept.txt",
            "rm -rf src/lib/../../away/deep",
            "git clean -fd away",
        ],
    );
    // The link itself can go, and what it stands for stays.
    files.all(None, &["rm away", "unlink away", "rm -f src/kept.txt"]);
    // The folder of the request can stand behind a link by itself.
    let folder = files.project.join("inner");
    assert_eq!(files.asks_in(Some(&folder), "rm -rf lib"), None);
    let folder = files.project.join("away");
    let asked = files.asks_in(Some(&folder), "rm -rf deep");
    assert_eq!(asked, Some(Outside));
}

#[test]
fn every_change_of_the_folder_but_one_waits_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "(cd web && rm -rf dist)",
            "{ cd web && rm -rf dist; }",
            "cd web; rm -rf dist",
            "cd web\nrm -rf dist",
            "cd web || rm -rf dist",
            "cd web & rm -rf dist",
            "cd - && rm -rf dist",
            "cd && rm -rf dist",
            "cd ~ && rm -rf dist",
            "cd -P web && rm -rf dist",
            "cd web dist && rm -rf dist",
            "cd w* && rm -rf dist",
            "cd gone && rm -rf dist",
            "cd web && cd .. && rm -rf dist",
            "mkdir -p x && cd x && rm -rf dist",
            "pushd web && rm -rf dist",
            "popd && rm -rf dist",
            "cd web && rm -rf dist; popd; rm -rf dist",
            "builtin cd web && rm -rf dist",
            "command cd web && rm -rf dist",
        ],
    );
    // Behind a line break it runs also if the folder was not there.
    let command = "cd web && ls; rm -rf ../src";
    assert_eq!(files.asks(command), Some(Outside));
    assert_eq!(files.asks("cd web && ls; rm -rf dist"), None);
}

#[test]
fn a_name_that_the_text_makes_itself_waits_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "ln -s /srv x && rm -rf x/y",
            "ln -sfn ../outside dist && rm -rf dist/deep",
            "mv away x && rm -rf x/deep",
            "mv away src/lib/ && rm -rf src/lib/away/deep",
            "mv away X && rm -rf x/deep",
            "mv away x; cp a.txt docs/; find x -name '*.txt' -delete",
            "cp -R away x && rm -rf x/deep",
            "cp -a away x && rm -rf x/deep",
            "cp a.txt -R away docs && rm -rf docs/away/deep",
            "rsync -a away x && rm -rf x/deep",
            "install away x && rm -rf x/deep",
            "tar xf x.tar && rm -rf x/deep",
            "unzip x.zip && rm -rf x/deep",
            "git checkout other && rm -rf dist",
            "git switch other && rm -rf dist",
            "git stash && rm -rf dist",
            "git pull && rm -rf dist",
            // What the text deletes makes room for another name.
            "rm -rf dist && mv away dist && rm -rf dist/deep",
            "rmdir src/empty; mv away src/empty; rm -rf src/empty/deep",
            "npm run build && rm -rf dist/assets",
            "./make.sh && rm -rf dist",
            "node build.js && rm -rf dist",
        ],
    );
}

#[test]
fn find_with_anything_unusual_waits_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "find -L . -name '*.txt' -delete",
            "find -H away -name '*.txt' -delete",
            "find -P src -name '*.txt' -delete",
            "find -E src -name '*.txt' -delete",
            "find -X src -name '*.txt' -delete",
            "find -d src -name '*.txt' -delete",
            "find -s src -name '*.txt' -delete",
            "find -x src -name '*.txt' -delete",
            "find -EL . -name '*.txt' -delete",
            "find -D tree . -name '*.txt' -delete",
            "find -O1 . -name '*.txt' -delete",
            "find -- . -name '*.txt' -delete",
            "find -f away -- -name '*.txt' -delete",
            "find -name '*.txt' -delete",
            "find . -follow -name '*.txt' -delete",
            "find . -name '*.txt' -exec rm {} +",
            "find . -name '*.txt' -exec rm {} \\;",
            "find . -name '*.txt' -execdir rm {} +",
            "find . -name '*.txt' -ok rm {} +",
            "find . -type d -name x -exec ln -s /srv {} + -delete",
            "find . -name '*.txt' -fprint x -delete",
            "find . -name '*.txt' -o -name '*.md' -delete",
            "find . '(' -name '*.txt' -o -name '*.md' ')' -delete",
            "find . -delete -name '*.txt'",
            "find . -name '[[:alpha:]]*' -delete",
            "find . -newer a.txt -delete",
            "find s* -name '*.txt' -delete",
            "find . -name *.txt -delete",
        ],
    );
}

#[test]
fn a_pattern_beyond_the_last_step_waits_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "rm -rf */deep",
            "rm -rf a*/deep",
            "rm -rf src/*/b.ts",
            "rm -rf [[:alpha:]]way/deep",
            "rm -rf []a]way/deep",
            "rm -rf [a]way/",
            "rm -rf [!b]way",
            "rm -rf {src,docs}",
            "rm -rf src/**/x",
            "rm -rf a(b|c)",
            "rm -rf ^src",
            "rm -rf =ls",
            // The shell would hand over a name there as an option.
            "cd named && rm -rf *",
        ],
    );
}

#[test]
fn an_option_that_is_not_listed_waits_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "rm --no-preserve-root dist",
            "rm -rfW dist",
            "rm dist -rf",
            "rm",
            "rm -rf",
            "rm -rf ''",
            "rm -rf \"\" dist",
            "rmdir -p src/empty",
            "unlink a.txt b.txt",
            "unlink -- a.txt",
            "mv -t docs a.txt",
            "mv --target-directory=docs a.txt",
            "mv -b a.txt b.txt",
            "mv a.txt",
            "git clean -ffd",
            "git clean -f -f",
            "git clean -fd -e dist",
            "git clean -i",
            "git clean -fd ':/'",
            "git -C web clean -fd",
            "git --git-dir=x clean -fd",
            "git --work-tree /srv clean -fd",
            "git worktree remove x",
            "./rm a.txt",
            "/usr/local/bin/rm a.txt",
            "sudo rm -rf dist",
            "DIR=x rm -rf dist",
            "ls; DIR=x; rm -rf $DIR",
            "env rm -rf dist",
            "command rm -rf dist",
            "\\rm -rf dist",
            "rimraf dist",
            "npx rimraf dist",
            "trash a.txt",
            "ls && del a.txt",
            "DIR=x trash a.txt",
            "ls | xargs trash",
            "bash -c 'trash a.txt'",
            "\"trash\" a.txt",
            "shred -u a.txt",
        ],
    );
}

#[test]
fn other_programs_that_delete_wait_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "rsync -a --delete src/ build/",
            "rsync -a --remove-source-files src/ build/",
            "tar czf x.tgz --remove-files src",
            "zip -m x.zip a.txt",
            "zip -rm x.zip src",
            "gio trash a.txt",
            "gio remove a.txt",
            "gio move a.txt ../outside/",
            "ls && gio rename a.txt b.txt",
            "autoload zmv; zmv '(*).a' '$1.b'",
            "mmv '*.a' '#1.b'",
            "qmv src",
            "ls | vidir -",
            "trash-rm a.txt",
            "trash-empty",
            "rmtrash a.txt",
            "safe-rm -rf ../outside",
            "fd -L kept -x rm",
            "fd -e log -X rm",
            "rg -L --files | xargs rm",
            "rg -l old | xargs rm -f",
            "grep -Rl old . | xargs rm",
            "ag -f -l old | xargs rm",
            "git ls-files -o | xargs rm",
            "echo a.txt | xargs rm -f b.txt",
            "xargs -I% rm -rf x/%/y < list",
            "ls | xargs -n1 -I{} mv {} docs/{}",
        ],
    );
}

#[test]
fn a_deletion_in_a_program_text_waits_for_the_user() {
    let files = Files::new();
    files.all(
        Some(Unclear),
        &[
            "python3 -c \"import shutil; shutil.rmtree('dist')\"",
            "python3 -c \"import os; os.remove('a.txt')\"",
            "python3 -c \"import os; os.chdir('..'); os.unlink('x')\"",
            "python3 -c \"from os import remove; remove('a.txt')\"",
            "python3 -c \"from pathlib import Path; Path('a.txt').unlink()\"",
            "python3 -c \"from pathlib import Path; [p.rmdir() for p in Path('.').iterdir()]\"",
            "python3 -c \"from pathlib import Path; Path('a').rename('b')\"",
            "python3 -c \"import pathlib as p; p.Path('a').replace('b')\"",
            "python3 -c \"import os; os.replace('a', 'b')\"",
            "python3 - <<'EOF'\nimport shutil\nshutil.move('a', 'b')\nEOF",
            "python3 -c \"from os import replace; replace('a', 'b')\"",
            "python3 -c \"from os import getcwd, replace as r; r('a', 'b')\"",
            "python3 - <<'EOF'\nfrom os import (\n  getcwd,\n  replace,\n)\nreplace('a', 'b')\nEOF",
            "python3 -c \"import os as o; o.replace('a', 'b')\"",
            "python3 -c \"import sys, os as o; o.replace('a', 'b')\"",
            "python3 -c \"import os; (os).replace('a', 'b')\"",
            "python3 -c \"import os; getattr(os, 'replace')('a', 'b')\"",
            "node -e \"require('fs').rmSync('dist', {recursive: true})\"",
            "node -e \"fs.unlinkSync('a.txt')\"",
            "node -e \"process.chdir('..'); require('fs').promises.rm('x')\"",
            "node -e \"require('fs').renameSync('a', 'b')\"",
            "node --input-type=module -e \"import {rm} from 'node:fs/promises'; await rm('x')\"",
            "deno eval \"Deno.removeSync('x')\"",
            "bun -e \"await Bun.file('x').delete()\"",
            "perl -e 'unlink \"a.txt\"'",
            "perl -MFile::Path -e 'remove_tree(\"dist\")'",
            "perl -e 'rename \"a\", \"b\"'",
            "ruby -e 'File.delete(\"a.txt\")'",
            "ruby -rfileutils -e 'FileUtils.rm_rf(\"dist\")'",
            "ruby -e 'File::delete(\"a.txt\")'",
            "ruby -e 'File::rename \"a\", \"b\"'",
            "ruby -e 'File::unlink \"a\"'",
            "ruby -e 'Dir::delete \"src/empty\"'",
            "ruby -e 'Dir::rmdir \"src/empty\"'",
            "ruby -e 'Dir::unlink \"src/empty\"'",
            "ruby -rpathname -e 'Pathname.new(\"a.txt\").delete'",
            "ruby -rpathname -e 'Pathname(\"a.txt\").rename(\"b\")'",
            "dart run x.dart <<'EOF'\nFile('a.txt').deleteSync();\nEOF",
            "kotlinc -e 'java.io.File(\"dist\").deleteRecursively()'",
            "jshell - <<'EOF'\nFiles.deleteIfExists(p)\nEOF",
            "jshell - <<'EOF'\nFiles.delete(p)\nEOF",
            "jshell - <<'EOF'\nFiles.move(p, q)\nEOF",
            "csharp -e 'File.Move(\"a\", \"b\")'",
            "csharp -e 'Directory.Delete(\"dist\", true)'",
            "csharp -e 'Directory.Move(\"a\", \"b\")'",
            "php -r 'unlink(\"a.txt\");'",
            "bash -c 'rm -rf dist'",
            "sh -c \"cd .. && rm -rf x\"",
            "eval 'rm -rf dist'",
            "osascript -e 'tell app \"Finder\" to delete file \"x\"'",
            "swift -e 'try FileManager.default.removeItem(atPath: \"x\")'",
        ],
    );
}

#[test]
fn no_way_to_write_a_name_hides_it() {
    for text in [
        "r\\m x",
        "r\"\"m x",
        "'rm' x",
        "\"r\"'m' x",
        "r\\\nm x",
        "$'\\x72m' x",
        "$'\\162m' x",
        "/bin/rm x",
        "RM x",
        "echo x|rm y",
        "echo $(rm x)",
        "echo `rm x`",
        "x=rm; $x y",
        "alias x=rm",
        "a&&rm b",
        "{rm,-rf,x}",
        "/bin/r? x",
        "/usr/bin/[r]m x",
        "find . -de\\lete",
    ] {
        assert!(mentions_removal(text), "{text}");
    }
}

#[test]
fn the_folders_for_temporary_files_are_open() {
    let files = Files::new();
    let asks = |command: &str| removal(command, Some(&files.project), &files.project);
    let name = files.root.file_name().unwrap().to_str().unwrap();
    assert_eq!(asks(&format!("rm -rf /tmp/{name}-x")), None);
    assert_eq!(asks(&format!("rm -rf /private/tmp/{name}-x")), None);
    assert_eq!(asks("rm -rf /tmp"), Some(Outside));
    assert_eq!(asks("rm -rf /private/tmp"), Some(Outside));
    assert_eq!(asks("rm -rf /usr/x"), Some(Outside));
}
