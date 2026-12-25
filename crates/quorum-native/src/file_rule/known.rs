//! Which files the history of a project already has. The rule is milder with
//! them: hiding what every clone holds protects nothing. The index is no proof
//! of that. Anybody can stage a file, and this app announces new ones there
//! shortly before a commit.
use super::{readable, reason, unfamiliar};
use crate::{Result, git_call, tools};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// More names than fit into a command are looked up in the list of all files.
const ASKED: usize = 60_000;
const LISTED: u64 = 32 * 1024 * 1024;

/// The files of one commit for which the rule makes a difference.
#[derive(Default)]
pub(crate) struct Known(BTreeSet<String>);

impl Known {
    /// `commit` is HEAD, or what a private copy started from. Before the first
    /// commit nothing is known.
    pub(crate) async fn read<'a>(
        root: &Path,
        commit: &str,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self> {
        Self::inside(root, "", commit, paths).await
    }

    /// The same for a repository in a folder of the project. The paths are
    /// those of the project.
    pub(crate) async fn inside<'a>(
        project: &Path,
        folder: &str,
        commit: &str,
        paths: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self> {
        let start = match folder.trim_end_matches('/') {
            "" => String::new(),
            folder => format!("{folder}/"),
        };
        let asked: BTreeSet<_> = paths
            .into_iter()
            .filter(|path| depends(path))
            .filter_map(|path| path.strip_prefix(&start))
            .collect();
        let found = present(&project.join(folder), commit, &asked).await?;
        let found = found
            .into_iter()
            .map(|(name, kept)| (format!("{start}{name}"), kept))
            .collect();
        Ok(Self::among(&found))
    }

    /// The same once somebody read what the commit has.
    pub(crate) fn among(found: &BTreeMap<String, Kept>) -> Self {
        let known = found.iter().filter(|(path, kept)| {
            // The history of a link says nothing about a file in its place.
            depends(path) && (!kept.link || readable(path, false))
        });
        Self(known.map(|(path, _)| path.clone()).collect())
    }

    pub(crate) fn has(&self, path: &str) -> bool {
        self.0.contains(path)
    }

    #[cfg(test)]
    pub(crate) fn of(paths: &[&str]) -> Self {
        Self(paths.iter().map(|path| (*path).to_owned()).collect())
    }
}

/// Whether the history makes a difference for this file.
pub(crate) fn depends(path: &str) -> bool {
    unfamiliar(path, false) || reason(path, false) != reason(path, true)
}

/// What a commit has under one name.
#[derive(Clone)]
pub(crate) struct Kept {
    pub(crate) link: bool,
    /// Whether it can be run. None for what is no file.
    pub(crate) program: Option<bool>,
    /// The name that Git gave to this content.
    pub(crate) blob: String,
}

/// The files among these that a commit has.
pub(crate) async fn present(
    root: &Path,
    commit: &str,
    names: &BTreeSet<&str>,
) -> Result<BTreeMap<String, Kept>> {
    if names.is_empty() {
        return Ok(BTreeMap::new());
    }
    let verify = format!("{commit}^{{commit}}");
    let verify = ["rev-parse", "--verify", "--quiet", &verify];
    let id = match git_call::ask(root, &verify, 256).await {
        Ok((id, _)) => id,
        // Git answers, and there is no such commit.
        Err("GIT") => return Ok(BTreeMap::new()),
        Err(reason) => return Err(reason),
    };
    let id = String::from_utf8_lossy(&id);
    let mut args = vec![
        "--literal-pathspecs",
        "ls-tree",
        "-r",
        "-z",
        id.trim(),
        "--",
    ];
    if names.iter().map(|name| name.len() + 1).sum::<usize>() <= ASKED {
        args.extend(names);
    }
    let (rows, _) = git_call::ask(root, &args, LISTED).await?;
    let rows = rows.split(|byte| *byte == 0);
    Ok(rows
        .filter_map(|row| std::str::from_utf8(row).ok()?.split_once('\t'))
        .filter(|(entry, name)| !entry.starts_with("160000 ") && names.contains(name))
        .map(|(entry, name)| {
            let link = entry.starts_with("120000 ");
            let program = match entry.split(' ').next() {
                Some("100755") => Some(true),
                Some("100644") => Some(false),
                _ => None,
            };
            let blob = entry.rsplit(' ').next().unwrap_or_default().to_owned();
            (
                name.to_owned(),
                Kept {
                    link,
                    program,
                    blob,
                },
            )
        })
        .collect())
}

/// The changed files whose content a diff must not show. `base` is what the
/// diff compares with: HEAD, or --cached before the first commit.
pub(crate) async fn withheld(project: &Path, base: &str) -> Result<Vec<String>> {
    let args = [
        "diff",
        "--name-only",
        "--relative",
        "-z",
        "--no-renames",
        base,
        "--",
        ".",
    ];
    let (names, _) = tools::git_bytes(project, &args, LISTED).await?;
    let names = String::from_utf8_lossy(&names);
    let names: Vec<_> = names.split_terminator('\0').collect();
    let known = Known::read(project, "HEAD", names.iter().copied()).await?;
    let hidden = names.iter().filter(|name| !readable(name, known.has(name)));
    Ok(hidden.map(|name| (*name).to_owned()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_call::tests::{repository, run, save};
    use std::fs;

    #[tokio::test]
    async fn only_the_history_makes_a_file_known() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap().join("shop");
        fs::create_dir_all(root.join(".tool")).unwrap();
        let names = [
            ".npmrc",
            ".tool/kept.json",
            ".tool/new.json",
            "prod.tfvars",
            "lib.txt",
        ];
        let known = async |commit: &str| {
            let known = Known::read(&root, commit, names).await.unwrap();
            names.map(|name| known.has(name))
        };
        // Neither the index nor an announcement there counts, and before the
        // first commit there is no history.
        run(temp.path(), &["init", "-q", "-b", "main", "shop"]);
        for name in &names[..4] {
            fs::write(root.join(name), "x\n").unwrap();
        }
        run(&root, &["add", ".npmrc", ".tool/kept.json"]);
        run(&root, &["add", "--intent-to-add", "prod.tfvars"]);
        assert_eq!(known("HEAD").await, [false; 5]);

        run(&root, &["reset", "-q"]);
        fs::remove_file(root.join(".tool/new.json")).unwrap();
        fs::remove_file(root.join("prod.tfvars")).unwrap();
        repository(&root);
        // Names of which the rule thinks the same either way are not asked.
        assert_eq!(known("HEAD").await, [true, true, false, false, false]);
        run(&root, &["rm", "-q", "--cached", ".npmrc"]);
        assert!(known("HEAD").await[0]);

        // An older commit answers for a copy that started there.
        run(&root, &["commit", "-qm", "without"]);
        assert!(!known("HEAD").await[0] && known("HEAD~1").await[0]);
        // A link in the history had no content of its own.
        fs::remove_file(root.join(".npmrc")).unwrap();
        for name in [".npmrc", ".tool/new.json"] {
            std::os::unix::fs::symlink("elsewhere", root.join(name)).unwrap();
        }
        save(&root);
        assert_eq!(known("HEAD").await, [false, true, true, false, false]);
    }

    #[tokio::test]
    async fn a_repository_inside_answers_for_its_own_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap().join("shop");
        for dir in ["libs/common", ""] {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join(".npmrc"), "x\n").unwrap();
        }
        repository(&root.join("libs/common"));
        run(&root, &["init", "-q", "-b", "main"]);
        let paths = [".npmrc", "libs/common/.npmrc"];
        for (folder, expected) in [("", [false, false]), ("libs/common", [false, true])] {
            let known = Known::inside(&root, folder, "HEAD", paths).await.unwrap();
            assert_eq!(paths.map(|path| known.has(path)), expected, "{folder}");
        }
    }

    #[tokio::test]
    async fn a_whole_diff_names_what_it_does_not_show() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("apps/web")).unwrap();
        for name in [".npmrc", "apps/prod.tfvars"] {
            fs::write(root.join(name), "x\n").unwrap();
        }
        repository(&root);
        let secret = ["apps/web/.npmrc", "apps/new.tfvars", "apps/.env"];
        for name in secret {
            fs::write(root.join(name), "a token\n").unwrap();
        }
        for name in [".npmrc", "apps/prod.tfvars", "apps/[a]*.txt"] {
            fs::write(root.join(name), "a word\n").unwrap();
        }
        run(&root, &["add", "-A"]);
        // The project can be a folder of the repository.
        for (project, start, words) in [("", "", 3), ("apps", "apps/", 2)] {
            let shown = tools::git(&root.join(project), true).await.unwrap();
            let text = shown["text"].as_str().unwrap();
            assert!(!text.contains("a token"), "{text}");
            assert_eq!(text.matches("+a word").count(), words, "{text}");
            for name in secret {
                let name = name.strip_prefix(start).unwrap();
                assert!(text.contains(&format!("\n{name}: 비밀 정보")), "{text}");
            }
        }
    }

    #[tokio::test]
    async fn more_names_than_a_command_can_take_are_found_as_well() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        repository(&root);
        let folder = format!(".tool/{}", "long".repeat(40));
        fs::create_dir_all(root.join(&folder)).unwrap();
        let names: Vec<_> = (0..400).map(|n| format!("{folder}/{n}.json")).collect();
        for name in &names[1..] {
            fs::write(root.join(name), "x\n").unwrap();
        }
        save(&root);
        let asked = names.iter().map(String::as_str);
        assert!(asked.clone().map(str::len).sum::<usize>() > ASKED);
        let known = Known::read(&root, "HEAD", asked).await.unwrap();
        assert!(!known.has(&names[0]) && names[1..].iter().all(|name| known.has(name)));
    }
}
