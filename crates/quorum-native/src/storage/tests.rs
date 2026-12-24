use super::*;
use std::os::unix::fs::DirBuilderExt;
use tempfile::tempdir;

fn selection(root: &Path, name: &str) -> Selection {
    let project = root.join(name);
    let data = root.join("projects").join(folder_key(&project));
    fs::create_dir_all(&data).unwrap();
    Selection {
        root: project,
        data,
        edits: false,
        import: None,
    }
}
fn row(id: &str, path: &Path) -> Value {
    json!({"id":id,"name":id,"messages":[],"tasks":[],"workspace":path})
}
fn store(root: &Path, id: &str) -> Value {
    json!({"version":1,"nativeProject":root,"rooms":[row(id,root)]})
}

#[test]
fn normal_write_retries_do_not_initialize_a_db_on_an_unopened_target() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let file = root.join("native-rooms.json");
    let mut state = Store::new(&file);
    assert_eq!(state.open(&root, false), Ok(None));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    state.failed("ENOSPC");
    assert!(!state.save_error.is_empty());
    let data = store(&root, "r");
    quorum_files::write(&file, &crate::encode(data.clone(), false).unwrap()).unwrap();
    state.saved(&data);
    assert!(state.save_error.is_empty());
    // Written by another program as far as this store knows.
    assert_eq!(state.verify_retry(), Err("SAVE_FAILED"));
    state.persist(&data).unwrap();
    assert_eq!(state.verify_retry(), Ok(()));
    // A write can reach the disk and fail afterwards. It is still our own.
    let landed = crate::encode(store(&root, "landed"), false).unwrap();
    quorum_files::write(&file, &landed).unwrap();
    assert_eq!(state.verify_retry(), Err("SAVE_FAILED"));
    state.attempted = fingerprint(&landed);
    assert_eq!(state.verify_retry(), Ok(()));
    quorum_files::write(&file, &crate::encode(data.clone(), false).unwrap()).unwrap();
    assert_eq!(crate::load(&file).unwrap(), data);
    assert!(root.join("quorum.sqlite").exists());
    assert!(!root.join("backups").exists());
    assert_eq!(state.open(&root, true), Err("NOT_EMPTY"));
    fs::write(&file, "broken").unwrap();
    let recovered = state.open(&root, false).unwrap().unwrap();
    assert_eq!(recovered["rooms"], data["rooms"]);
    assert!(recovered["recoveredBackupAt"].is_string());
    assert!(fs::read_dir(&root).unwrap().flatten().any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("native-rooms.corrupt-")
            && fs::read_to_string(e.path()).unwrap() == "broken"
    }));
    fs::write(&file, r#"{"version":2,"rooms":[]}"#).unwrap();
    assert_eq!(state.open(&root, false), Err("STORE_VERSION"));
}
#[test]
fn group_mirrors_only_registered_projects_and_recovers_the_matching_slice() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let selections = [selection(&root, "one"), selection(&root, "two")];
    let _group = register_host(&root, &selections).unwrap();
    let mut states = vec![];
    for (i, s) in selections.iter().enumerate() {
        let file = s.data.join("native-rooms.json");
        let data = store(&s.root, &format!("room-{i}"));
        quorum_files::write(&file, &crate::encode(data.clone(), false).unwrap()).unwrap();
        let mut state = Store::new(&file);
        state.saved(&data);
        states.push(state);
    }
    let v = status(&root).unwrap();
    assert_eq!(v["engine"], "sqlite-wal");
    assert_eq!(v["journalMode"], "wal");
    assert_eq!(v["roomCount"], 2);
    assert_eq!(v["cloudBackup"], "disabled");
    assert_eq!(
        crate::load(&root.join("rooms.json")).unwrap()["rooms"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(v["backups"].as_array().unwrap().len(), 1);
    let first = v["backups"][0]["name"].as_str().unwrap();
    let raw = download(&root, first).unwrap();
    backup(&root, &raw).unwrap();
    assert_eq!(
        status(&root).unwrap()["backups"].as_array().unwrap().len(),
        1
    );
    let second = &selections[1];
    fs::remove_file(second.data.join("native-rooms.json")).unwrap();
    assert!(recover(&root, &second.root, true).is_some());
    let restored = states[1].open(&second.root, false).unwrap().unwrap();
    assert_eq!(restored["rooms"], json!([row("room-1", &second.root)]));
}
#[test]
fn journal_rotates_hourly_and_ignores_corrupt_or_unrelated_data() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let _mirror = sqlite::Mirror::open(&root.join("quorum.sqlite")).unwrap();
    let mut catalog = snapshots::Catalog::open(&root);
    let now = OffsetDateTime::now_utc();
    assert!(catalog.due(now));
    assert!(!catalog.due(now + time::Duration::minutes(59)));
    assert!(catalog.due(now + time::Duration::hours(1)));
    for i in 0..5 {
        let raw = crate::encode(store(&root, &format!("r{i}")), true).unwrap();
        assert!(catalog.create(&root, &raw, Kind::Automatic).unwrap());
        assert!(!catalog.create(&root, &raw, Kind::Automatic).unwrap());
    }
    assert_eq!(catalog.status().len(), 5);
    let db = rusqlite::Connection::open(root.join("quorum.sqlite")).unwrap();
    db.execute(
        "UPDATE native_revisions SET body='bad' WHERE seq=(SELECT MAX(seq) FROM native_revisions)",
        [],
    )
    .unwrap();
    for _ in 0..2 {
        let name = format!(
            "rooms-2026-12-14T12-33-44-123Z-{}.json",
            uuid::Uuid::new_v4()
        );
        db.execute(
            "INSERT INTO native_revisions(name,body) VALUES (?,'bad')",
            [&name],
        )
        .unwrap();
    }
    assert_eq!(
        snapshots::recover(&root, &root).unwrap()["rooms"][0]["id"],
        "r3"
    );
    assert!(snapshots::recover(&root, Path::new("/other")).is_none());
    for i in 5..12 {
        let raw = crate::encode(store(&root, &format!("r{i}")), true).unwrap();
        assert!(catalog.create(&root, &raw, Kind::Automatic).unwrap());
    }
    let bad: i64 = db
        .query_row(
            "SELECT count(*) FROM native_revisions WHERE body='bad'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(bad, 3);
    assert_eq!(catalog.status().len(), 6);
    // A wrong clock must not stop the backups until its time has come.
    let mut catalog = snapshots::Catalog::open(&root);
    assert!(!catalog.due(now + time::Duration::minutes(30)));
    assert!(catalog.due(now - time::Duration::days(1)));
}

fn journal(root: &Path) -> (sqlite::Mirror, snapshots::Catalog) {
    let mirror = sqlite::Mirror::open(&root.join("quorum.sqlite")).unwrap();
    (mirror, snapshots::Catalog::open(root))
}

fn names(catalog: &snapshots::Catalog, kind: &str) -> Vec<String> {
    let rows = catalog.status().into_iter();
    rows.filter(|row| row["kind"] == kind)
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_full_backup_folder_of_an_earlier_version_never_stops_new_backups() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let old = root.join("backups");
    fs::DirBuilder::new().mode(0o700).create(&old).unwrap();
    let name = |minute: u32| {
        let id = uuid::Uuid::new_v4();
        format!("rooms-2026-12-14T00-{minute}-00-000Z-{id}.json")
    };
    let large = old.join(name(10));
    let file = fs::File::create(&large).unwrap();
    file.set_len(snapshots::BUDGET - 1000).unwrap();
    let valid = name(11);
    let raw = crate::encode(store(&root, "old"), true).unwrap();
    quorum_files::create(&old.join(&valid), &raw).unwrap();

    let (_mirror, mut catalog) = journal(&root);
    let raw = crate::encode(store(&root, "new"), true).unwrap();
    assert!(catalog.create(&root, &raw, Kind::Automatic).unwrap());
    assert_eq!(catalog.error, "");
    let listed = names(&catalog, "automatic");
    assert_eq!((listed.len(), &listed[1]), (2, &valid));
    assert!(large.exists() && old.join(&valid).exists());
}

/// Most programs take the journal files away when they close the database last.
fn close_elsewhere(root: &Path) {
    let db = rusqlite::Connection::open(root.join("quorum.sqlite")).unwrap();
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    drop(db);
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(root.join(format!("quorum.sqlite{end}")));
    }
}

#[test]
fn backups_stay_within_reach_after_another_program_closed_the_database() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mirror = snapshots::open_mirror(&root).unwrap();
    let mut catalog = snapshots::Catalog::open(&root);
    let mut create = |id: &str| {
        let raw = crate::encode(store(&root, id), true).unwrap();
        catalog.create(&root, &raw, Kind::Automatic)
    };
    assert_eq!(create("one"), Ok(true));
    drop(mirror);
    close_elsewhere(&root);
    let listed = snapshots::Catalog::open(&root);
    assert_eq!(names(&listed, "automatic").len(), 1);

    close_elsewhere(&root);
    let found = snapshots::recover(&root, &root).unwrap();
    assert_eq!(found["rooms"][0]["id"], "one");

    close_elsewhere(&root);
    let _mirror = snapshots::open_mirror(&root).unwrap();
    assert_eq!(create("two"), Ok(true));
    assert_eq!(
        names(&snapshots::Catalog::open(&root), "automatic").len(),
        2
    );
}

#[test]
fn a_database_of_another_program_is_never_used() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let file = root.join("quorum.sqlite");
    for tables in ["CREATE TABLE notes(text);", "CREATE TABLE meta(key,value);"] {
        let db = rusqlite::Connection::open(&file).unwrap();
        db.execute_batch(&format!("PRAGMA journal_mode=WAL; {tables}"))
            .unwrap();
        drop(db);
        close_elsewhere(&root);
        let before = fs::read(&file).unwrap();
        assert_eq!(snapshots::open_mirror(&root).err(), Some("UNSAFE"));
        assert!(snapshots::Catalog::open(&root).status().is_empty());
        assert_eq!(fs::read(&file).unwrap(), before);
        fs::remove_file(&file).unwrap();
    }
}

#[test]
fn backups_of_the_user_are_kept_apart_from_the_automatic_ones() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (_mirror, mut catalog) = journal(&root);
    let mut create = |id: &str, kind| {
        let raw = crate::encode(store(&root, id), true).unwrap();
        catalog.create(&root, &raw, kind).unwrap()
    };
    assert!(create("mine", Kind::Manual));
    for n in 0..9 {
        assert!(create(&format!("auto-{n}"), Kind::Automatic));
    }
    // Nothing changed since the last automatic one. It becomes the user's.
    let raw = crate::encode(store(&root, "auto-8"), true).unwrap();
    assert!(!catalog.create(&root, &raw, Kind::Manual).unwrap());
    let mut catalog = snapshots::Catalog::open(&root);
    assert_eq!(names(&catalog, "automatic").len(), 5);
    let mine = names(&catalog, "manual");
    assert_eq!(mine.len(), 2);
    let sent = snapshots::download(&root, &mine[0]).unwrap();
    assert_eq!(
        crate::encode(store(&root, "auto-8"), false).unwrap(),
        crate::encode(
            &quorum_store::validate_backup(&sent).unwrap()["data"],
            false
        )
        .unwrap()
    );
    for n in 0..9 {
        let raw = crate::encode(store(&root, &format!("mine-{n}")), true).unwrap();
        assert!(catalog.create(&root, &raw, Kind::Manual).unwrap());
    }
    assert_eq!(names(&catalog, "automatic").len(), 5);
    let last = names(&catalog, "manual");
    assert_eq!(last.len(), 10);
    assert!(last.contains(&mine[0]) && !last.contains(&mine[1]));
}

#[test]
fn the_journal_of_an_earlier_version_is_read_and_continued() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (_mirror, _) = journal(&root);
    let db = rusqlite::Connection::open(root.join("quorum.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE native_revisions(
            seq INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, body TEXT NOT NULL
        );",
    )
    .unwrap();
    let old = crate::encode(store(&root, "old"), true).unwrap();
    let name = format!(
        "rooms-2026-12-14T12-33-44-123Z-{}.json",
        uuid::Uuid::new_v4()
    );
    db.execute(
        "INSERT INTO native_revisions(name,body) VALUES (?1,?2)",
        [&name, &old],
    )
    .unwrap();
    let mut catalog = snapshots::Catalog::open(&root);
    assert_eq!(names(&catalog, "automatic"), [&*name]);
    assert!(!catalog.create(&root, &old, Kind::Manual).unwrap());
    assert_eq!(names(&catalog, "manual"), [&*name]);
    let mut long = store(&root, "new");
    long["rooms"][0]["messages"] = json!([{"text":"기록 ".repeat(20_000)}]);
    let raw = crate::encode(&long, true).unwrap();
    assert!(catalog.create(&root, &raw, Kind::Automatic).unwrap());
    let stored: i64 = db
        .query_row(
            "SELECT max(length(body)) FROM native_revisions WHERE typeof(body)='blob'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(stored * 10 < i64::try_from(raw.len()).unwrap());
    // Both forms are read again after a restart, and give the same text back.
    let catalog = snapshots::Catalog::open(&root);
    let latest = names(&catalog, "automatic");
    assert_eq!(snapshots::download(&root, &latest[0]).unwrap(), raw);
    assert_eq!(snapshots::download(&root, &name).unwrap(), old);
    assert!(catalog.holds(&root, &long["rooms"][0]));
    assert!(!catalog.holds(&root, &store(&root, "new")["rooms"][0]));
}

#[test]
fn restart_retains_interrupted_run_even_with_a_recent_revision() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let selections = [selection(&root, "one"), selection(&root, "two")];
    let group = register_host(&root, &selections).unwrap();
    {
        let mut state = group.lock().unwrap();
        assert!(state.catalog.due(OffsetDateTime::now_utc()));
    }
    for (i, project) in selections.iter().enumerate() {
        let file = project.data.join("native-rooms.json");
        let mut data = store(&project.root, &format!("r{i}"));
        if i == 0 {
            data["rooms"][0]["nativeRun"] = json!({"status":"running","id":"in-progress"});
        }
        quorum_files::write(&file, &crate::encode(data, false).unwrap()).unwrap();
        let mut state = Store::new(&file);
        let mut settled = state.open(&project.root, false).unwrap().unwrap();
        if i == 0 {
            settled["rooms"][0]["nativeRun"]["status"] = json!("stopped");
        }
        quorum_files::write(&file, &crate::encode(settled.clone(), false).unwrap()).unwrap();
        state.saved(&settled);
    }
    let live = crate::load(&root.join("rooms.json")).unwrap();
    assert_eq!(live["rooms"][0]["nativeRun"]["status"], "stopped");
    let before = snapshots::recover(&root, &selections[0].root).unwrap();
    assert_eq!(before["rooms"][0]["nativeRun"]["status"], "running");
    assert_eq!(
        snapshots::recover(&root, &selections[1].root).unwrap()["rooms"][0]["id"],
        "r1"
    );
}
#[test]
fn split_is_preflighted_and_does_not_activate_interrupted_records() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut selections = [
        selection(&root, "one"),
        selection(&root, "two"),
        selection(&root, "general"),
    ];
    let source = root.join("input.json");
    prepare_import(&source, &mut selections).unwrap();
    let mut data = json!({"version":1,"rooms":[row("a",&selections[0].root),row("b",&selections[1].root),row("demo",Path::new(""))]});
    data["rooms"][0]["run"] = json!({"id":"turn","mode":"work","status":"running"});
    data["rooms"][0]["messages"] = json!([{"pending":true,"text":"","partialText":"part"}]);
    fs::write(&source, crate::encode(data.clone(), false).unwrap()).unwrap();
    let mut split = import::split(&source, &selections).unwrap();
    assert_eq!(split[&selections[2].root]["rooms"][0]["id"], "demo");
    let mut first = split.remove(&selections[0].root).unwrap();
    let r = &mut first["rooms"][0];
    import_room(r).unwrap();
    assert_eq!(r["history"][0]["status"], "stopped");
    assert!(
        r["messages"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("part")
    );
    data["rooms"][0]["workspace"] = json!("/unapproved");
    fs::write(&source, crate::encode(data, false).unwrap()).unwrap();
    assert_eq!(import::split(&source, &selections), Err("WRONG_PROJECT"));
    assert!(
        selections
            .iter()
            .all(|s| s.data.read_dir().unwrap().next().is_none())
    );
    fs::write(selections[1].data.join("unrelated"), "keep").unwrap();
    assert_eq!(prepare_import(&source, &mut selections), Err("NOT_EMPTY"));
}

#[test]
fn an_unrelated_sqlite_file_is_never_replaced_or_pruned() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let path = root.join("quorum.sqlite");
    let mut prior = sqlite::Mirror::open(&path).unwrap();
    prior.sync_all(&store(&root, "foreign"), &now()).unwrap();
    drop(prior);
    let mut group = Group::new(&root);
    group
        .sync(
            &root.join("native-rooms.json"),
            &store(&root, "new"),
            Encoded::default(),
        )
        .unwrap();
    assert!(group.mirror.is_none());
    let rows = sqlite::Mirror::open(&path)
        .unwrap()
        .request("readRooms", Value::Null)
        .unwrap();
    assert_eq!(rows["rooms"][0]["id"], "foreign");
}

#[test]
fn status_reads_snapshot_without_group_lock_and_combined_uses_cached_stores() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let selections = [selection(&root, "one"), selection(&root, "two")];
    let group = register_host(&root, &selections).unwrap();
    let mut states = vec![];
    for (i, s) in selections.iter().enumerate() {
        let file = s.data.join("native-rooms.json");
        let data = store(&s.root, &format!("room-{i}"));
        quorum_files::write(&file, &crate::encode(data.clone(), false).unwrap()).unwrap();
        let mut state = Store::new(&file);
        state.saved(&data);
        states.push(state);
    }

    let held = group.lock().unwrap();
    let snap = status(&root).unwrap();
    assert_eq!(snap["engine"], "sqlite-wal");
    assert_eq!(snap["roomCount"], 2);
    assert_eq!(snap["backups"].as_array().unwrap().len(), 1);
    drop(held);

    fs::remove_file(selections[1].data.join("native-rooms.json")).unwrap();
    let updated = store(&selections[0].root, "room-0-updated");
    quorum_files::write(
        &selections[0].data.join("native-rooms.json"),
        &crate::encode(updated.clone(), false).unwrap(),
    )
    .unwrap();
    states[0].saved(&updated);
    let combined = crate::load(&root.join("rooms.json")).unwrap();
    let ids: Vec<_> = combined["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, vec!["room-0-updated", "room-1"]);
}

#[test]
fn failed_aggregate_writes_keep_all_committed_changes_for_export_and_retry() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let selections = [selection(&root, "one"), selection(&root, "two")];
    let _group = register_host(&root, &selections).unwrap();
    let mut stores = selections
        .each_ref()
        .map(|s| Store::new(&s.data.join("native-rooms.json")));
    let mut first = store(&selections[0].root, "a");
    first["rooms"]
        .as_array_mut()
        .unwrap()
        .push(row("b", &selections[0].root));
    first["rooms"][1]["nativeRun"] = json!({"id":"active","status":"running"});
    first["sessionThreads"] = json!([{"id":"mail-1"}]);
    let mut second = store(&selections[1].root, "c");
    second["sessionThreads"] = json!([{"id":"mail-2"},{"id":"mail-3"}]);
    let save = |s: &mut Store, data: &Value| {
        quorum_files::write(&s.file, &crate::encode(data, false).unwrap()).unwrap();
        s.saved(data);
    };
    save(&mut stores[0], &first);
    save(&mut stores[1], &second);
    let aggregate = root.join("rooms.json");
    fs::rename(&aggregate, root.join("held")).unwrap();
    fs::create_dir(&aggregate).unwrap();
    first["rooms"][0]["name"] = json!("renamed");
    first["rooms"][1]["nativeRun"] = json!({"status":"running","id":"active"});
    first["sessionThreads"][0]["posts"] = json!([{"id":"reply"}]);
    save(&mut stores[0], &first);
    assert_eq!(status(&root).unwrap()["mirrorError"], true);
    assert_eq!(crate::load(&stores[0].file).unwrap(), first);
    fs::remove_file(&stores[0].file).unwrap();
    let backup = quorum_store::validate_backup(&export(&root).unwrap()).unwrap();
    let mut live = backup["data"].clone();
    for (s, expected) in selections.iter().zip([&first, &second]) {
        let restored = extract(&mut live, &s.root).unwrap();
        for key in ["rooms", "sessionThreads"] {
            // Compare canonical bytes, including a key-order-only mutation in b.
            assert_eq!(
                quorum_store::stringify(&restored[key]),
                quorum_store::stringify(&expected[key])
            );
        }
    }
    fs::remove_dir(&aggregate).unwrap();
    save(&mut stores[1], &second);
    assert_eq!(status(&root).unwrap()["mirrorError"], false);
    assert_eq!(
        fs::read_to_string(aggregate).unwrap(),
        crate::encode(&live, false).unwrap()
    );
}

#[test]
fn aggregate_returns_borrowed_rows_on_partial_and_full_validation_errors() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut members = [
        Member::new(&root, root.join("one")),
        Member::new(&root, root.join("two")),
    ];
    let mut first = store(&root, "first");
    first["rooms"][0]["messages"] = json!([{"text":"long transcript".repeat(1000)}]);
    first["sessionThreads"] = json!([{"id":"thread"}]);
    members[0].remember(&first);
    let mut second = store(&root, "second");
    members[1].remember(&second);
    let text_address = |v: &Value| {
        v["rooms"][0]["messages"][0]["text"]
            .as_str()
            .unwrap()
            .as_ptr()
    };
    let original = text_address(Combined::new(&mut members, HashMap::new()).unwrap().data());
    first["rooms"][0]["name"] = json!("changed");
    members[0].remember(&first);
    second["nativePendingRoomMove"] = json!({});
    members[1].remember(&second);
    assert_eq!(
        Combined::new(&mut members, HashMap::new()).err(),
        Some("BUSY")
    );
    members[1].remember(&store(&root, "first"));
    assert_eq!(
        Combined::new(&mut members, HashMap::new()).err(),
        Some("INVALID_STORE")
    );
    members[1].remember(&store(&root, "second"));
    let view = Combined::new(&mut members, HashMap::new()).unwrap();
    assert_eq!(text_address(view.data()), original);
    assert_eq!(view.data()["rooms"][0], first["rooms"][0]);
    assert_eq!(view.data()["sessionThreads"], first["sessionThreads"]);
}

#[test]
fn canonical_rooms_reuse_only_unchanged_ordered_rows() {
    let root = Path::new("/project");
    let mut member = Member::new(root, root.join("store"));
    let mut value = store(root, "a");
    value["rooms"].as_array_mut().unwrap().push(row("b", root));
    value["rooms"][0]["messages"] = json!([{"text":"🧭\n\"]},\"rooms\":[", "checksum":"nested"}]);
    value["rooms"][1]["options"] = json!({"z":1,"a":2});
    value["\n\""] = json!({"b":4,"2":1,"1":0,"escaped":"\t", "small":1e-7});
    let save = |member: &mut Member, data: &Value| {
        let rooms = data["rooms"].as_array().unwrap();
        let encoded = Encoded::prepare(rooms, member.reusable(rooms), encoding::MAX_CACHED_BYTES);
        if rooms.len() > 1 {
            let over = Encoded::prepare(rooms, member.reusable(rooms), encoded.bytes() - 1);
            assert_eq!(over.bytes(), 0);
            assert_eq!(
                over.envelope(data).unwrap(),
                crate::encode(data, false).unwrap()
            );
        }
        assert_eq!(
            encoded.envelope(data).unwrap(),
            crate::encode(data, false).unwrap()
        );
        member.accept(data, encoded)
    };
    assert_eq!(save(&mut member, &value), None);
    value["rooms"][0]["name"] = json!("edited");
    assert_eq!(save(&mut member, &value).as_deref(), Some("a"));
    // Value equality alone ignores the insertion order used by JS checksums.
    value["rooms"][1]["options"] = json!({"a":2,"z":1});
    assert_eq!(save(&mut member, &value).as_deref(), Some("b"));
    value["rooms"][0]["name"] = json!("edited again");
    value["rooms"][1]["nativeRun"] = json!({"health":"ok"});
    assert_eq!(save(&mut member, &value), None);
    value["rooms"].as_array_mut().unwrap().swap(0, 1);
    value["9"] = json!("index");
    assert_eq!(save(&mut member, &value), None);
    value["rooms"].as_array_mut().unwrap().clear();
    assert_eq!(save(&mut member, &value), None);
}

#[test]
fn failed_project_or_mirror_writes_cannot_advance_a_partial_sqlite_baseline() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let selections = [selection(&root, "one"), selection(&root, "two")];
    let shared = register_host(&root, &selections).unwrap();
    let mut stores = selections
        .each_ref()
        .map(|s| Store::new(&s.data.join("native-rooms.json")));
    let mut a = store(&selections[0].root, "a");
    let mut b = store(&selections[1].root, "b");
    a["rooms"]
        .as_array_mut()
        .unwrap()
        .push(row("sibling", &selections[0].root));
    stores[0].persist(&a).unwrap();
    stores[1].persist(&b).unwrap();
    let check = |a: &Value, b: &Value| {
        let bytes = fs::read_to_string(root.join("rooms.json")).unwrap();
        let data = quorum_store::validate_store(&bytes).unwrap();
        let rooms = json!([a["rooms"][0], a["rooms"][1], b["rooms"][0]]);
        assert_eq!(
            quorum_store::stringify(&data["rooms"]),
            quorum_store::stringify(&rooms)
        );
        let mut host = shared.lock().unwrap();
        let mirror = host
            .mirror
            .as_mut()
            .unwrap()
            .request("readRooms", Value::Null)
            .unwrap();
        assert_eq!(
            quorum_store::stringify(&mirror["rooms"]),
            quorum_store::stringify(&rooms)
        );
    };
    check(&a, &b);
    // The attempted draft must not enter either durable mirror.
    let mut rejected = a.clone();
    rejected["rooms"][1]["name"] = json!("lost draft");
    let file = stores[0].file.clone();
    fs::rename(&file, root.join("held")).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(stores[0].persist(&rejected).is_err());
    fs::remove_dir(&file).unwrap();
    fs::rename(root.join("held"), &file).unwrap();
    b["rooms"][0]["name"] = json!("accepted");
    stores[1].persist(&b).unwrap();
    check(&a, &b);
    // A durable project edit survives a failed aggregate replacement. The
    // next project must flush BOTH changes, even with a single edited row.
    let aggregate = root.join("rooms.json");
    fs::rename(&aggregate, root.join("old")).unwrap();
    fs::create_dir(&aggregate).unwrap();
    a["rooms"][0]["name"] = json!("committed during outage");
    stores[0].persist(&a).unwrap();
    assert_eq!(status(&root).unwrap()["mirrorError"], true);
    assert_eq!(crate::load(&file).unwrap(), a);
    fs::remove_dir(&aggregate).unwrap();
    b["rooms"][0]["name"] = json!("after outage");
    stores[1].persist(&b).unwrap();
    assert_eq!(status(&root).unwrap()["mirrorError"], false);
    check(&a, &b);
    a["rooms"][0]["name"] = json!("rename");
    a["rooms"][1]["nativeRun"] = json!({"steps":[{"trace":[{"detail":"live"}]}]});
    stores[0].persist(&a).unwrap();
    check(&a, &b);
    // An external writer invalidates the fast path. The next edit rebuilds it.
    let db = rusqlite::Connection::open(root.join("quorum.sqlite")).unwrap();
    db.execute("DELETE FROM rooms WHERE id='b'", []).unwrap();
    drop(db);
    a["rooms"][0]["name"] = json!("refresh");
    stores[0].persist(&a).unwrap();
    check(&a, &b);
}
