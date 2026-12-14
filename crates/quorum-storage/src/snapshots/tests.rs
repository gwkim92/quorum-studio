use super::*;
use tempfile::tempdir;

// Produced by JSON.stringify and node:crypto on a fixture whose integer-like
// keys were inserted after z. The expected bytes are independent of Rust.
const BODY: &str = r#"{"version":1,"rooms":[{"id":"a","name":"세션 🥝","messages":[{"text":"확인"}],"tasks":[],"sessions":{"codex":"session-1"}}],"extra":{"2":0.000001,"11":1e+21,"z":1e-7}}"#;
const SHA: &str = "ce6557dabbabbb022f6fb40f3c5b3f31851d083250426ef1c80577df3344564f";
const NOW: &str = "2026-12-14T00:00:00.123Z";

fn fixture() -> Value {
    serde_json::from_str(BODY).unwrap()
}

fn saved(dir: &Path) -> Snapshots {
    let (mut store, loaded) = Snapshots::open(dir).unwrap();
    assert!(loaded.is_none());
    assert!(store.save(&fixture(), NOW).unwrap());
    store
}

fn path_of(dir: &Path, entry: &Value) -> PathBuf {
    dir.join("backups").join(entry["name"].as_str().unwrap())
}

#[test]
fn snapshot_and_export_match_javascript_bytes_and_survive_reopening() {
    let root = tempdir().unwrap();
    let store = saved(root.path());
    let bytes = fs::read_to_string(root.path().join("rooms.json")).unwrap();
    assert_eq!(
        bytes,
        format!(
            r#"{},"checksum":"{}"}}"#,
            BODY.strip_suffix('}').unwrap(),
            SHA
        )
    );
    let now = OffsetDateTime::parse(NOW, &Rfc3339).unwrap();
    assert_eq!(
        store.export(now).unwrap(),
        format!(r#"{{"backupVersion":1,"createdAt":"{NOW}","sha256":"{SHA}","data":{BODY}}}"#)
    );
    let (mut reopened, loaded) = Snapshots::open(root.path()).unwrap();
    assert_eq!(loaded.unwrap(), fixture());
    assert!(!reopened.save(&fixture(), NOW).unwrap());
    assert_eq!(reopened.sha, SHA);
}

#[test]
fn legacy_migration_and_failed_saves_keep_the_last_durable_export() {
    let root = tempdir().unwrap();
    let path = root.path().join("rooms.json");
    fs::write(&path, BODY.replace("\"version\":1,", "")).unwrap();
    let (mut store, loaded) = Snapshots::open(root.path()).unwrap();
    let mut data = loaded.unwrap();
    assert_eq!(data["version"], 1);
    assert_eq!(data["rooms"][0]["sessions"]["codex"], "session-1");
    assert!(store.save(&data, NOW).unwrap());
    let time = OffsetDateTime::now_utc();
    let backup = store.export(time).unwrap();
    let previous = root.path().join("previous");
    fs::rename(&path, &previous).unwrap();
    fs::create_dir(&path).unwrap();
    data["rooms"][0]["name"] = json!("not saved");
    assert!(store.save(&data, "later").is_err());
    assert_eq!(store.export(time).unwrap(), backup);
    assert_eq!(store.last_saved, NOW);
    fs::remove_dir(&path).unwrap();
    fs::rename(previous, &path).unwrap();
    assert!(store.save(&data, NOW).unwrap());
    assert_ne!(store.export(time).unwrap(), backup);
}

#[test]
fn changed_downloads_and_damaged_or_removed_duplicates_are_rechecked() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let mut store = saved(dir);
    let first = store.create_backup().unwrap();
    assert_eq!(store.create_backup().unwrap(), first);
    let path = path_of(dir, &first);
    let name = first["name"].as_str().unwrap();
    let mut changed = read_backup(&path).unwrap();
    changed["createdAt"] = json!("2001-02-03T04:05:06.000Z");
    fs::write(&path, stringify(&changed)).unwrap();
    assert_eq!(store.download(name), Err("INVALID_BACKUP"));
    assert_eq!(store.download("../rooms.json"), Err("NOT_FOUND"));
    fs::write(&path, "truncated").unwrap();
    let next = store.create_backup().unwrap();
    assert_ne!(next["name"], first["name"]);
    assert_eq!(read_backup(&path_of(dir, &next)).unwrap()["sha256"], SHA);
    fs::remove_file(path_of(dir, &next)).unwrap();
    let last = store.create_backup().unwrap();
    assert_ne!(last["name"], next["name"]);
    assert_eq!(store.status()["backups"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read_to_string(path).unwrap(), "truncated");
}

#[test]
fn restore_checks_body_and_digest_before_creating_a_destination() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let mut store = saved(dir);
    let path = path_of(dir, &store.create_backup().unwrap());
    let backup = read_backup(&path).unwrap();
    let target = dir.join("restore");
    for key in ["data", "sha256"] {
        let mut altered = backup.clone();
        if key == "data" {
            altered["data"]["rooms"][0]["name"] = json!("altered");
        } else {
            altered["sha256"] = json!("bad digest");
        }
        fs::write(&path, stringify(&altered)).unwrap();
        assert_eq!(restore(&path, &target), Err("INVALID_BACKUP"));
        assert!(!target.exists());
    }
    fs::write(&path, stringify(&backup)).unwrap();
    assert_eq!(restore(&path, &target), Ok(1));
    assert_eq!(Snapshots::open(&target).unwrap().1.unwrap(), fixture());
    assert_eq!(restore(&path, &target), Err("NOT_EMPTY"));
}

#[test]
fn recovery_uses_newest_intact_generation_and_preserves_corrupt_original() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let mut store = saved(dir);
    let mut data = fixture();
    let mut entries = Vec::new();
    for index in 1..=5 {
        data["rooms"][0]["name"] = json!(format!("generation {index}"));
        store.save(&data, NOW).unwrap();
        entries.push(store.create_backup().unwrap());
    }
    assert_eq!(
        files::list(&dir.join("backups")).unwrap().len(),
        GENERATIONS
    );
    fs::write(path_of(dir, &entries[4]), "bad backup").unwrap();
    let file = dir.join("rooms.json");
    let damaged = fs::read_to_string(&file)
        .unwrap()
        .replace("generation 5", "altered");
    fs::write(&file, &damaged).unwrap();
    let (mut recovered, loaded) = Snapshots::open(dir).unwrap();
    let loaded = loaded.unwrap();
    assert_eq!(loaded["rooms"][0]["name"], "generation 4");
    assert_eq!(loaded["recoveredBackupAt"], entries[3]["createdAt"]);
    recovered.save(&loaded, NOW).unwrap();
    let original = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("rooms.corrupt-")
        })
        .unwrap();
    assert_eq!(fs::read_to_string(original.path()).unwrap(), damaged);
    assert_eq!(Snapshots::open(dir).unwrap().1.unwrap(), loaded);
}

#[test]
fn unsupported_store_version_is_never_replaced_even_with_good_backups() {
    let root = tempdir().unwrap();
    let dir = root.path();
    saved(dir).create_backup().unwrap();
    let file = dir.join("rooms.json");
    let future = r#"{"version":2,"rooms":[]}"#;
    fs::write(&file, future).unwrap();
    assert!(matches!(Snapshots::open(dir), Err("STORE_VERSION")));
    assert_eq!(fs::read_to_string(file).unwrap(), future);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}

#[test]
fn damaged_files_still_consume_the_backup_budget() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let mut store = saved(dir);
    let good = path_of(dir, &store.create_backup().unwrap());
    let large = dir.join("backups").join(format!(
        "rooms-2026-12-13T09-09-09-000Z-{}.json",
        Uuid::new_v4()
    ));
    fs::File::create(&large)
        .unwrap()
        .set_len(BUDGET + 1)
        .unwrap();
    let mut changed = fixture();
    changed["rooms"][0]["name"] = json!("new");
    store.save(&changed, NOW).unwrap();
    assert_eq!(store.create_backup(), Err("BACKUP_BUDGET"));
    assert_eq!(read_backup(&good).unwrap()["data"], fixture());
    assert_eq!(fs::metadata(large).unwrap().len(), BUDGET + 1);
}
