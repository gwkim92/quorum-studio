use super::*;

#[test]
fn a_short_commit_name_only_counts_with_its_subject() {
    let full = "a1b2c3d4".repeat(5);
    let read = |id: &str, subject: Value| Commit::read(&json!(id), &subject);
    let whole = read(&full, Value::Null).unwrap();
    assert!(whole.is(&full, "anything"));
    assert!(!whole.is(&full.replace('a', "b"), "anything"));
    let short = read(&full[..8], json!("Fix the total")).unwrap();
    assert!(short.is(&full, "Fix the total"));
    assert!(!short.is(&full, "Add a coupon"));
    assert!(!short.is(&full.replace('a', "b"), "Fix the total"));
    assert!(read(&full[..8], Value::Null).is_none());
    // Nothing that Git could take for something else than a commit.
    for id in [
        "",
        "a1b2c3",
        "HEAD",
        "--all",
        "main..old",
        &full.replace('a', "x"),
    ] {
        assert!(read(id, json!("Fix the total")).is_none(), "{id}");
    }
}

#[test]
fn the_name_of_a_folder_stays_a_name_in_the_question() {
    assert_eq!(
        question(r#"a" || b*?'\"#),
        r#"kMDItemFSName == "a\" || b\*\?\'\\" && kMDItemContentTypeTree == "public.folder""#
    );
}

#[test]
fn the_folder_of_a_repository_is_the_one_around_its_git_folder() {
    let main = |path: &str| main_folder(Path::new(path));
    assert_eq!(main("/work/shop/.git"), Some("/work/shop".into()));
    assert_eq!(main("/work/shop.git"), None);
}

#[test]
fn the_surest_three_are_shown() {
    let place = |name: &str, same, main, remembered, time| Place {
        path: name.into(),
        same,
        main,
        remembered,
        time,
        ..Place::default()
    };
    let shown = surest(vec![
        place("name", false, true, false, 9),
        place("worktree", true, false, false, 8),
        place("clone", true, true, false, 7),
        place("old clone", true, true, false, 6),
        place("remembered", true, true, true, 5),
    ]);
    let names: Vec<_> = shown.iter().map(|p| p.path.to_str().unwrap()).collect();
    assert_eq!(names, ["remembered", "clone", "old clone"]);
}

#[test]
fn only_folders_that_could_be_connected_are_looked_at() {
    use std::{fs, os::unix::fs::DirBuilderExt};
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (host, lost) = (base.join("app/host"), base.join("lost/shop"));
    fs::create_dir_all(base.join("app/general/shop")).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&host).unwrap();
    let grant = |root: &Path| json!({"root":root,"edits":true});
    let config = json!({"port":0,"projects":[grant(&lost), grant(&base.join("other/shop"))]});
    fs::write(host.join("host.json"), config.to_string()).unwrap();
    for name in [
        "other/shop",
        "plain/shop",
        "repository/shop/.git",
        "two\nlines/shop",
    ] {
        fs::create_dir_all(base.join(name)).unwrap();
    }
    fs::create_dir_all(host.join("copies/shop")).unwrap();
    fs::create_dir(base.join("file")).unwrap();
    fs::write(base.join("file/shop"), "").unwrap();
    std::os::unix::fs::symlink(base.join("plain/shop"), base.join("link")).unwrap();
    let names = [
        "plain/shop",
        "app/general/shop",
        "app/host/copies/shop",
        "other/shop",
        "file/shop",
        "gone/shop",
        "link",
        "two\nlines/shop",
        "plain/shop",
        "repository/shop",
    ];
    let paths = names.map(|name| base.join(name)).to_vec();
    let found = usable(&host, &lost, paths).unwrap();
    assert_eq!(
        found,
        [base.join("repository/shop"), base.join("plain/shop")]
    );
    let many = (0..20).map(|n| base.join(format!("many/{n}")));
    let many: Vec<_> = many.inspect(|p| fs::create_dir_all(p).unwrap()).collect();
    assert_eq!(usable(&host, &lost, many).unwrap().len(), COMPARED);
}
