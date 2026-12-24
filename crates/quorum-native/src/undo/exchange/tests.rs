use super::*;
use std::{
    cell::Cell,
    collections::BTreeMap,
    os::unix::fs::symlink,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

thread_local! {
    static LEFT: Cell<usize> = const { Cell::new(usize::MAX) };
}

pub(super) fn step() {
    let left = LEFT.get();
    LEFT.set(if left == 0 { usize::MAX } else { left - 1 });
    if left == 0 {
        // The process ends here.
        resume_unwind(Box::new(()));
    }
}

type Act = Box<dyn FnOnce() + Send>;
static ACTS: Mutex<BTreeMap<PathBuf, Act>> = Mutex::new(BTreeMap::new());

/// Do something right before it is the turn of this file.
pub(crate) fn interfere(root: &Path, path: &str, act: impl FnOnce() + Send + 'static) {
    ACTS.lock().unwrap().insert(root.join(path), Box::new(act));
}

pub(super) fn turning(root: &Path, path: &str) {
    let act = ACTS.lock().unwrap().remove(&root.join(path));
    if let Some(act) = act {
        act();
    }
}

/// Run something until it has made this many steps. None: it was cut off.
fn cut<T>(steps: usize, work: impl FnOnce() -> T) -> Option<T> {
    LEFT.set(steps);
    let done = catch_unwind(AssertUnwindSafe(work)).ok();
    LEFT.set(usize::MAX);
    done
}

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
}

type Tree = BTreeMap<String, String>;

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (root, data) = (dir.path().join("shop"), dir.path().join("data"));
        fs::create_dir(&root).unwrap();
        fs::create_dir(&data).unwrap();
        let world = Self {
            _dir: dir,
            root,
            data,
        };
        world.write("a.txt", "one\n");
        world.write("run.sh", "one\n");
        world.mode("run.sh", 0o755);
        world.write("gone/deep/x.txt", "one\n");
        world.write("kept/x.txt", "one\n");
        world.write("kept/other.txt", "mine\n");
        world.write("readme.md", "one\n");
        world.write("docs", "one\n");
        world.write("site/index.md", "one\n");
        symlink("a.txt", world.root.join("latest")).unwrap();
        fs::create_dir(world.root.join("module")).unwrap();
        world
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn mode(&self, path: &str, mode: u32) {
        fs::set_permissions(self.root.join(path), fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Every name with its kind and content.
    fn tree(folder: &Path) -> Tree {
        fn walk(root: &Path, folder: &Path, tree: &mut Tree) {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                let meta = path.symlink_metadata().unwrap();
                let what = if meta.is_dir() {
                    walk(root, &path, tree);
                    "folder".into()
                } else if meta.is_symlink() {
                    format!("link {:?}", fs::read_link(&path).unwrap())
                } else {
                    let mode = meta.mode() & 0o777;
                    format!("{mode:o} {}", fs::read_to_string(&path).unwrap())
                };
                tree.insert(name.to_owned(), what);
            }
        }
        let mut tree = Tree::new();
        walk(folder, folder, &mut tree);
        tree
    }

    /// One of everything that can happen to a file.
    fn staged(&self) -> Exchange {
        let mut exchange = Exchange::begin(&self.root, &self.data, true).unwrap();
        exchange.like_git();
        let image = |mode| Image {
            mode,
            bytes: b"two\n".to_vec(),
        };
        let (plain, program) = (image(0o644), image(0o755));
        for (path, there, new) in [
            ("a.txt", true, Some(&plain)),
            ("run.sh", true, Some(&program)),
            ("new/deep/y.txt", false, Some(&plain)),
            ("gone/deep/x.txt", true, None),
            ("kept/x.txt", true, None),
            ("readme.md", true, None),
            ("README.md", false, Some(&plain)),
            ("docs", true, None),
            ("docs/page.md", false, Some(&plain)),
            ("site/index.md", true, None),
            ("site", false, Some(&plain)),
        ] {
            if let Some(image) = new {
                let path = exchange.side(NEW, path);
                exchange.fill(&path, image.mode, &image.bytes).unwrap();
            }
            exchange.add(path, there, new.is_some()).unwrap();
        }
        symlink("run.sh", exchange.stock().join("latest")).unwrap();
        exchange.add("latest", true, true).unwrap();
        exchange.add_place("module", false);
        exchange.add_place("other", true);
        exchange.ready(json!({"kind":"test"})).unwrap();
        exchange
    }

    /// What the next start of the app does with a change that is not on
    /// record.
    fn settle(&self) -> Vec<String> {
        let notes = Exchange::leftovers(&self.data);
        let open = notes
            .iter()
            .filter_map(|note| Exchange::reopen(note, &self.root));
        open.flat_map(Exchange::undo).collect()
    }

    fn recovered(&self) -> Vec<String> {
        let recovery = self.data.join("recovery");
        if !recovery.exists() {
            return Vec::new();
        }
        let tree = Self::tree(&recovery);
        let files = tree.keys().filter_map(|path| Some(path.split_once('/')?.1));
        let files = files.filter(|path| recovery_file(&tree, path));
        files.map(str::to_owned).collect()
    }

    fn quiet(&self) {
        let left: Vec<_> = fs::read_dir(&self.data)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .filter(|name| name != "recovery")
            .collect();
        assert!(left.is_empty(), "{left:?}");
        assert!(
            Self::tree(&self.root)
                .keys()
                .all(|path| !path.starts_with('.'))
        );
    }
}

fn recovery_file(tree: &Tree, path: &str) -> bool {
    tree.iter()
        .any(|(name, what)| name.ends_with(&format!("/{path}")) && what != "folder")
}

fn steps(work: impl Fn(usize) -> bool) -> usize {
    let done = (0..1000).find(|&count| work(count));
    done.expect("it never came to an end")
}

#[test]
fn everything_arrives_together_and_can_go_back() {
    let world = World::new();
    let before = World::tree(&world.root);
    let mut exchange = world.staged();
    exchange.go().unwrap();
    let mut after = World::tree(&world.root);
    after.retain(|path, _| !path.starts_with('.'));
    let expected: Tree = [
        ("README.md", "644 two\n"),
        ("a.txt", "644 two\n"),
        ("docs", "folder"),
        ("docs/page.md", "644 two\n"),
        ("kept", "folder"),
        ("kept/other.txt", "644 mine\n"),
        ("latest", "link \"run.sh\""),
        ("new", "folder"),
        ("new/deep", "folder"),
        ("new/deep/y.txt", "644 two\n"),
        ("other", "folder"),
        ("run.sh", "755 two\n"),
        ("site", "644 two\n"),
    ]
    .map(|(path, what)| (path.to_owned(), what.to_owned()))
    .into();
    assert_eq!(after, expected);
    exchange.take_back().unwrap();
    assert_eq!(World::tree(&world.root), before);
    world.quiet();
    assert!(world.recovered().is_empty());
}

#[test]
fn wherever_the_process_ends_the_next_start_finds_the_way_back() {
    let total = steps(|count| {
        let world = World::new();
        let before = World::tree(&world.root);
        let mut exchange = world.staged();
        let done = cut(count, move || exchange.go().unwrap()).is_some();
        // The next start can end as well.
        let again = count % 7;
        cut(again, || world.settle());
        assert_eq!(world.settle(), [""; 0], "{count}, {again}");
        assert_eq!(World::tree(&world.root), before, "{count}, {again}");
        world.quiet();
        assert!(world.recovered().is_empty(), "{count}, {again}");
        done
    });
    assert!(total > 20, "{total}");
}

/// The usual macOS volume has one folder for both names, others have two.
#[test]
fn a_folder_changes_its_spelling_together_with_its_files() {
    let staged = |world: &World, tidy: bool| {
        for (path, text) in [("deep/x.md", "one\n"), ("y.md", "one\n"), ("own", "mine\n")] {
            world.write(&format!("lib/{path}"), text);
        }
        let mut exchange = Exchange::begin(&world.root, &world.data, true).unwrap();
        exchange.tidy = tidy;
        let image = Image {
            mode: 0o644,
            bytes: b"two\n".to_vec(),
        };
        for path in ["lib/deep/x.md", "lib/y.md"] {
            exchange.add(path, true, false).unwrap();
        }
        for path in ["Lib/Deep/x.md", "Lib/y.md"] {
            exchange.swap(path, None, Some(&image)).unwrap();
        }
        exchange.ready(json!({"kind":"test"})).unwrap();
        exchange
    };
    for tidy in [false, true] {
        let world = World::new();
        let mut exchange = staged(&world, tidy);
        let one = world.root.join("LIB").exists();
        exchange.go().unwrap();
        let mut after = World::tree(&world.root);
        after.retain(|path, what| path.to_lowercase().starts_with("lib") && what != "folder");
        let own = if one { "Lib/own" } else { "lib/own" };
        let expected: Tree = [
            ("Lib/Deep/x.md", "644 two\n"),
            ("Lib/y.md", "644 two\n"),
            (own, "644 mine\n"),
        ]
        .map(|(path, what)| (path.to_owned(), what.to_owned()))
        .into();
        assert_eq!(after, expected, "{tidy}");
        drop(exchange);

        let total = steps(|count| {
            (0..12).all(|again| {
                let world = World::new();
                let mut exchange = staged(&world, tidy);
                let mut before = World::tree(&world.root);
                before.retain(|path, _| !path.starts_with('.'));
                let done = cut(count, move || exchange.go().unwrap()).is_some();
                cut(again, || world.settle());
                assert_eq!(world.settle(), [""; 0], "{tidy}, {count}, {again}");
                assert_eq!(World::tree(&world.root), before, "{tidy}, {count}, {again}");
                world.quiet();
                done
            })
        });
        assert!(total > 5, "{total}");
    }
}

#[test]
fn a_change_on_record_stays_wherever_the_process_ends() {
    let total = steps(|count| {
        let world = World::new();
        let mut exchange = world.staged();
        exchange.go().unwrap();
        let mut room = json!({});
        exchange.sign(&mut room);
        let done = cut(count, move || exchange.close(|path| path == "a.txt")).is_some();
        for note in Exchange::leftovers(&world.data) {
            let exchange = Exchange::reopen(&note, &world.root).unwrap();
            assert!(exchange.signed(Some(&room)), "{count}");
            exchange.close(|_| false);
        }
        world.quiet();
        let tree = World::tree(&world.root);
        assert_eq!(tree["a.txt"], "644 two\n");
        assert_eq!(tree["docs/page.md"], "644 two\n");
        // Every earlier version that is not on record is in one folder.
        let mut kept = world.recovered();
        kept.retain(|path| path != "a.txt");
        let replaced = [
            "docs",
            "gone/deep/x.txt",
            "kept/x.txt",
            "latest",
            "readme.md",
            "run.sh",
            "site/index.md",
        ];
        assert_eq!(kept, replaced, "{count}");
        let sets = fs::read_dir(world.data.join("recovery")).unwrap().count();
        assert_eq!(sets, 1, "{count}");
        done
    });
    assert!(total > 5, "{total}");
}

#[test]
fn a_file_that_cannot_be_replaced_leaves_all_others_as_they_were() {
    let world = World::new();
    let before = World::tree(&world.root);
    let mut exchange = world.staged();
    world.mode("kept", 0o555);
    let result = exchange.go();
    drop(exchange);
    world.mode("kept", 0o755);
    assert_eq!(result, Err(Trouble::Write));
    assert_eq!(World::tree(&world.root), before);
    world.quiet();
}

#[test]
fn a_file_saved_in_the_last_moment_stays_and_stops_everything() {
    for (path, text) in [("run.sh", "mine\n"), ("new/deep/y.txt", "mine\n")] {
        let world = World::new();
        let mut exchange = world.staged();
        world.write(path, text);
        let before = World::tree(&world.root);
        let result = exchange.go();
        assert_eq!(result, Err(Trouble::Changed(vec![path.to_owned()])));
        let mut after = World::tree(&world.root);
        after.retain(|name, _| before.contains_key(name));
        drop(exchange);
        assert_eq!(World::tree(&world.root).get(path), before.get(path));
        assert_eq!(after.get("a.txt").unwrap(), "644 one\n");
        world.quiet();
    }
}

#[test]
fn files_saved_while_others_were_exchanged_are_not_a_problem_of_the_disk() {
    for (path, kept) in [("a.txt", "old"), ("new/deep/y.txt", "new")] {
        let world = World::new();
        let before = World::tree(&world.root);
        let mut exchange = world.staged();
        let (first, last) = (world.root.join(path), world.root.join("run.sh"));
        // The first one has its new version already, the other is next.
        interfere(&world.root, "run.sh", move || {
            for path in [&first, &last] {
                fs::write(path, "mine\n").unwrap();
            }
        });
        let result = exchange.go();
        let edited = vec![path.to_owned(), "run.sh".to_owned()];
        assert_eq!(result, Err(Trouble::Edited(edited)), "{path}");
        drop(exchange);
        assert_eq!(world.settle(), [path]);
        let mut after = World::tree(&world.root);
        assert_eq!(after.remove("run.sh").unwrap(), "755 mine\n");
        assert_eq!(after.remove(path).unwrap(), "644 mine\n");
        let others = after.iter().filter(|(name, _)| before.contains_key(*name));
        assert!(others.count() > 10);
        assert!(
            after
                .iter()
                .all(|(name, what)| before.get(name).is_none_or(|was| was == what))
        );
        let recovered: &[&str] = if kept == "old" { &[path] } else { &[] };
        assert_eq!(world.recovered(), recovered);
        world.quiet();
    }
}

#[test]
fn a_file_changed_after_the_crash_keeps_its_content_and_its_earlier_version() {
    let world = World::new();
    let mut exchange = world.staged();
    // Everything has arrived, but nothing was recorded.
    exchange.go().unwrap();
    drop(exchange);
    world.write("a.txt", "written since\n");
    assert_eq!(world.settle(), ["a.txt"]);
    let tree = World::tree(&world.root);
    assert_eq!(tree["a.txt"], "644 written since\n");
    assert_eq!(tree["run.sh"], "755 one\n");
    assert_eq!(world.recovered(), ["a.txt"]);
    world.quiet();
}

#[test]
fn a_file_written_through_an_open_editor_is_not_thrown_away() {
    let world = World::new();
    let mut editor = fs::OpenOptions::new()
        .append(true)
        .open(world.root.join("a.txt"))
        .unwrap();
    let mut exchange = world.staged();
    exchange.go().unwrap();
    editor.write_all(b"typed meanwhile\n").unwrap();
    exchange.close(|_| true);
    assert_eq!(world.recovered(), ["a.txt"]);
    world.quiet();
}

#[test]
fn notes_without_a_folder_or_from_another_version_do_no_harm() {
    let world = World::new();
    let before = World::tree(&world.root);
    // Ended while the new versions were written.
    let exchange = Exchange::begin(&world.root, &world.data, true).unwrap();
    let place = world.root.join(exchange.place());
    exchange
        .fill(&exchange.side(NEW, "a.txt"), 0o644, b"tw")
        .unwrap();
    std::mem::forget(exchange);
    ALIVE.lock().unwrap().clear();
    assert!(place.exists());
    assert_eq!(world.settle(), [""; 0]);
    assert_eq!(World::tree(&world.root), before);
    world.quiet();

    // The project is on a disk that is not connected right now.
    let mut exchange = world.staged();
    exchange.go().unwrap();
    drop(exchange);
    let notes = Exchange::leftovers(&world.data);
    assert!(Exchange::reopen(&notes[0], &world.root.join("away")).is_none());
    assert_eq!(Exchange::leftovers(&world.data), notes);
    let text = fs::read_to_string(&notes[0]).unwrap();
    fs::write(&notes[0], text.replace("\"version\":1", "\"version\":2")).unwrap();
    assert!(Exchange::reopen(&notes[0], &world.root).is_none());
    fs::write(&notes[0], text).unwrap();
    world.settle();
    assert_eq!(World::tree(&world.root), before);
}
