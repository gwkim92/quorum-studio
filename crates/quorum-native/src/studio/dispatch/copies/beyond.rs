//! Files that the app cannot bring back, or that a run could not bring along.
//! The user reads their names in the conversation, and the card repeats them.
use super::*;

/// How many names the sentence on a card has room for.
const SHOWN: usize = 5;
/// In the record of a merge.
const LEFT_OUT: &str = "leftOut";
/// In the record of a run: files that changed without a version to go back to.
const LOST: &str = "lost";

/// Files by name. A long list loses names, but never the right number.
#[derive(Default)]
pub(in crate::studio) struct Names {
    rows: Vec<Value>,
    more: usize,
}

impl Names {
    /// What nothing brings back after these edits. An older record does not
    /// tell what may be as it was, or what a program makes again.
    pub(in crate::studio) fn lost(run: &Value, records: &[Value]) -> Self {
        let mut names = Self::of(run, LOST);
        for record in records {
            names.add(Self::unrecorded(record));
        }
        names
    }

    fn unrecorded(record: &Value) -> Self {
        let all = record[LOST].as_u64().or(record["skipped"].as_u64());
        let all = all.unwrap_or_default() as usize;
        let rows = record["unrecorded"].as_array().into_iter().flatten();
        let rows: Vec<_> = rows.take(all).cloned().collect();
        Self {
            more: all - rows.len(),
            rows,
        }
    }

    /// A list that `keep` wrote. An older one has no number beside it.
    pub(super) fn of(owner: &Value, key: &str) -> Self {
        let rows = owner[key].as_array().cloned().unwrap_or_default();
        let all = owner[number(key)].as_u64().unwrap_or_default() as usize;
        Self {
            more: all.saturating_sub(rows.len()),
            rows,
        }
    }

    /// A file that is in both counts once. Those without a name can be the
    /// same, so the number is the one that is certain.
    pub(super) fn add(&mut self, other: Self) {
        let all = self.count().max(other.count());
        for row in other.rows {
            if !self.rows.iter().any(|known| known["path"] == row["path"]) {
                self.rows.push(row);
            }
        }
        self.more = all.saturating_sub(self.rows.len());
    }

    /// What a run or a copy remembers of them.
    pub(in crate::studio::dispatch) fn keep(self, owner: &mut Value, key: &str) {
        owner[number(key)] = json!(self.count());
        owner[key] = shortened(self.rows);
    }

    pub(in crate::studio) fn count(&self) -> usize {
        self.rows.len() + self.more
    }

    pub(in crate::studio) fn rows(&self) -> &[Value] {
        &self.rows
    }

    fn listed(&self, shown: usize) -> String {
        refusal::names_of(&self.rows, shown, self.count())
    }
}

impl From<Vec<Value>> for Names {
    fn from(rows: Vec<Value>) -> Self {
        Self { rows, more: 0 }
    }
}

fn number(key: &str) -> String {
    format!("{key}Count")
}

/// Say which files an edit changed without a way back, and keep their names
/// for the card. Each one is news once. `said`: the user just heard of these.
pub(super) fn tell(room: &mut Value, record: &Value, said: &[String]) -> Result<()> {
    let run = &mut room["nativeRun"];
    let known = Names::of(run, LOST);
    let mut all = Names::of(run, LOST);
    all.add(Names::unrecorded(record));
    let grown = all.count() - known.count();
    let heard = |row: &&Value| !said.iter().any(|path| row["path"] == *path);
    let rows: Vec<_> = all.rows[known.rows.len()..].iter().filter(heard).collect();
    let rows: Vec<_> = rows.into_iter().cloned().collect();
    if all.count() > 0 {
        all.keep(run, LOST);
    }
    if grown > 0 && !rows.is_empty() {
        let new = Names {
            more: grown.saturating_sub(said.len() + rows.len()),
            rows,
        };
        let text = format!(
            "이번 작업에서 바뀐 파일 중 앱이 이전 내용을 저장하지 않은 파일은 되돌릴 수 없습니다. 직접 확인하세요. 해당 파일: {}",
            new.listed(3)
        );
        note(room, &text)?;
    }
    let rows = record["unrecorded"].as_array().into_iter().flatten();
    let unsure: Vec<_> = rows.filter(|row| row["unsure"] == true).cloned().collect();
    if unsure.is_empty() {
        return Ok(());
    }
    let text = format!(
        "파일이 너무 많거나 열 수 없어 앱이 바뀐 내용을 확인하지 못한 폴더가 있습니다. 이 폴더에서 바뀐 파일은 앱에서 되돌릴 수 없습니다. 해당 폴더: {}",
        refusal::names(&unsure)
    );
    note_once(room, &text)
}

/// Deleted in the copy, while the project still has it.
fn gone(row: &Value) -> bool {
    row["gone"] == true
}

/// Say which files are only in the copy, and which ones only there no more.
/// Their names are kept for the card.
pub(super) fn left_behind(room: &mut Value, names: Names) -> Result<()> {
    if names.rows.is_empty() {
        return Ok(());
    }
    let ignored = |row: &Value| row["ignored"] == true;
    let (gone, there): (Vec<_>, Vec<_>) = names.rows.iter().cloned().partition(gone);
    let (ignored, others): (Vec<_>, _) = there.into_iter().partition(ignored);
    let mut more = names.more;
    for (rows, text) in [
        (
            others,
            "비밀 파일이나 링크처럼 옮길 수 없는 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다.",
        ),
        (
            ignored,
            "Git이 무시하는 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다.",
        ),
        (
            gone,
            "비밀 파일처럼 앱이 옮기지 않는 파일은 작업 사본에서 삭제해도 프로젝트에서는 삭제하지 않습니다. 필요 없는 파일이면 직접 삭제하세요.",
        ),
    ] {
        if rows.is_empty() {
            continue;
        }
        let part = Names {
            rows,
            more: std::mem::take(&mut more),
        };
        note(room, &format!("{text} 해당 파일: {}", part.listed(3)))?;
    }
    names.keep(&mut room["nativeRun"]["merge"], LEFT_OUT);
    Ok(())
}

/// What the card of a run says about such files.
pub(in crate::studio) fn notes(run: &Value) -> Vec<String> {
    let mut notes = Vec::new();
    let lost = Names::of(run, LOST);
    if lost.count() > 0 {
        let names = lost.listed(SHOWN);
        notes.push(format!("{names} 파일은 앱에서 되돌릴 수 없습니다."));
    }
    let mut stayed = Names::of(&run["merge"], LEFT_OUT);
    let (deleted, there): (Vec<_>, _) = stayed.rows.into_iter().partition(gone);
    stayed.rows = there;
    let mut deleted = Names::from(deleted);
    if stayed.rows.is_empty() {
        std::mem::swap(&mut deleted.more, &mut stayed.more);
    }
    if deleted.count() > 0 {
        let names = deleted.listed(SHOWN);
        notes.push(format!(
            "{names} 파일 삭제는 프로젝트에 반영하지 않았습니다."
        ));
    }
    if stayed.count() > 0 {
        let names = stayed.listed(SHOWN);
        // The user can have removed the copy since.
        notes.push(if kept::trees(run).next().is_some() {
            format!("{names} 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다.")
        } else {
            format!("{names} 파일은 프로젝트에 반영하지 않았습니다.")
        });
    }
    notes
}

/// How many files a card has to count that the host did not see when it looked
/// at the project: what stayed in a copy, or all if it had no time to look.
pub(in crate::studio) fn uncounted(run: &Value) -> u64 {
    let mut count = Names::of(&run["merge"], LEFT_OUT).count();
    if run["isolated"] != true && run["facts"]["hidden"].is_null() {
        count += Names::of(run, LOST).count();
    }
    count as u64
}

#[cfg(test)]
mod tests {
    use super::super::tests::{World, said, world};
    use super::*;

    fn rows(count: usize) -> Vec<Value> {
        let row = |n| json!({"path":format!("f{n}"),"reason":"ignored","ignored":true});
        (0..count).map(row).collect()
    }

    fn merged(names: Names) -> Value {
        let mut room = json!({"messages":[],"nativeRun":{"id":"run","merge":{"head":"x"},
            "worktree":{"id":"copy"},"steps":[]}});
        left_behind(&mut room, names).unwrap();
        room
    }

    async fn save_all(root: &Path) {
        for args in [
            "init -q",
            "add .",
            "-c user.name=t -c user.email=t@localhost commit -qm all",
        ] {
            let args: Vec<_> = args.split(' ').collect();
            let done = crate::tools::git_bytes(root, &args, 4096).await;
            done.unwrap();
        }
    }

    /// A run that edits the project itself. In there is a repository of its own
    /// that Git cannot read any more.
    async fn editing(ignored: &str) -> World {
        let world = world().await;
        let vendor = world.project.join("vendor");
        fs::create_dir_all(vendor.join("dist")).unwrap();
        fs::write(vendor.join("lib.js"), "mine\n").unwrap();
        save_all(&vendor).await;
        fs::write(world.project.join(".gitignore"), ignored).unwrap();
        save_all(&world.project).await;
        fs::remove_file(vendor.join(".git/HEAD")).unwrap();
        world.app.lock().unwrap().data["rooms"] = json!([{"id":"r","name":"R","workspace":world.project,
            "messages":[],"tasks":[],"history":[],"nativeRun":{"id":"run","batch":"b","classic":true,
                "write":true,"status":"running","startedAt":"2020-01-01T00:00:00Z","steps":[
                    {"stepId":"edit","role":"work","write":true,"agent":"claude","status":"done"}]}}]);
        world
    }

    /// One writing step of it, as the host records it.
    async fn step(world: &World, work: impl FnOnce(&Path)) {
        let run = run_record(&world.app, "r").unwrap();
        facts::begin(&world.app, "r", &world.project, &run)
            .await
            .unwrap();
        let before = undo::snapshot(&world.project).await;
        // The time of a file has to tell a change apart.
        tokio::time::sleep(Duration::from_millis(20)).await;
        work(&world.project);
        let (touched, root) = (undo::Touched::default(), &world.project);
        let ended = undo::finish(before, root, root, &world.file, &touched).await;
        let (record, unchanged) = ended.unwrap();
        let files = !record.row["changes"].as_array().unwrap().is_empty();
        update(&world.app, "r", |room| {
            let changed = (files || unchanged).then_some(files);
            room["nativeRun"]["steps"][0]["changed"] = json!(changed);
            Ok(())
        })
        .unwrap();
        let edits = Edits {
            run: json!("run"),
            index: 0,
            agent: json!("claude"),
            record: Ok(record),
            changed: Value::Null,
            note: None,
        };
        edits.save(&world.app, "r").unwrap();
    }

    /// Whether an "accept" would still be about the files on the card.
    async fn compared(world: &World) -> facts::Files {
        let ended = {
            let s = world.app.lock().unwrap();
            let room = s.draft_room("r").unwrap();
            facts::Ended::of(&s, &room, &room["nativeRun"])
        };
        ended.compare().await.unwrap()
    }

    /// The card of the ended run.
    async fn card(world: &World) -> Value {
        facts::record(&world.app, "r").await;
        let mut room = world.room();
        room["nativeRun"]["status"] = json!("done");
        classic::rooms::run(&room)["outcome"].take()
    }

    #[tokio::test]
    async fn a_file_that_nothing_brings_back_is_named_although_there_is_no_undo() {
        let world = editing(".env\n").await;
        fs::write(world.project.join(".env"), "MINE=1\n").unwrap();
        step(&world, |root| {
            fs::write(root.join(".env"), "TOKEN=1\n").unwrap()
        })
        .await;
        let text = "이번 작업에서 바뀐 파일 중 앱이 이전 내용을 저장하지 않은 파일은 되돌릴 수 없습니다. 직접 확인하세요.";
        assert_eq!(said(&world.room()), [format!("{text} 해당 파일: .env")]);
        let result = card(&world).await;
        assert_eq!(
            result["notes"],
            json!([".env 파일은 앱에서 되돌릴 수 없습니다."])
        );
        assert_eq!(result["files"]["hidden"], 1);
        assert_eq!(result["files"]["count"], 0);

        // The same file again is no news. Another one is.
        step(&world, |root| {
            fs::write(root.join(".env"), "TOKEN=22\n").unwrap();
            fs::write(root.join(".npmrc"), "x=1\n").unwrap();
            fs::write(root.join("a.txt"), "agent\n").unwrap();
        })
        .await;
        let room = world.room();
        assert_eq!(said(&room).len(), 2);
        assert!(said(&room)[1].ends_with("해당 파일: .npmrc"));
        let result = card(&world).await;
        assert_eq!(result["files"]["hidden"], 2);
        assert_eq!(result["files"]["count"], 1);
        assert_eq!(
            result["notes"],
            json!([".env, .npmrc 파일은 앱에서 되돌릴 수 없습니다."])
        );
    }

    #[tokio::test]
    async fn a_card_counts_every_file_of_a_long_change() {
        let world = editing("").await;
        step(&world, |root| {
            fs::create_dir(root.join("gen")).unwrap();
            for n in 0..300 {
                fs::write(root.join(format!("gen/{n:03}.txt")), "x\n").unwrap();
            }
        })
        .await;
        let result = card(&world).await;
        let files = &result["files"];
        assert_eq!(
            (&files["count"], &files["hidden"]),
            (&json!(250), &json!(50))
        );
        assert_eq!(
            result["notes"],
            json!([
                "gen/250.txt, gen/251.txt, gen/252.txt, gen/253.txt, gen/254.txt 외 45개 파일은 앱에서 되돌릴 수 없습니다."
            ])
        );
        assert!(
            said(&world.room())[0]
                .ends_with("해당 파일: gen/250.txt, gen/251.txt, gen/252.txt 외 47개")
        );
    }

    #[tokio::test]
    async fn accepting_notices_a_later_change_of_a_file_without_a_version() {
        type Work = fn(&Path);
        let cases: [(&str, Work); 6] = [
            (".npmrc", |root| {
                fs::write(root.join(".npmrc"), "x=1\n").unwrap()
            }),
            // Git ignores it, but a password is no file that programs write.
            (".env", |root| {
                fs::write(root.join(".env"), "TOKEN=1\n").unwrap()
            }),
            ("big.sql", |root| {
                let big = fs::File::create(root.join("big.sql")).unwrap();
                big.set_len(9 * 1024 * 1024).unwrap();
            }),
            ("gen/260.txt", |root| {
                fs::create_dir(root.join("gen")).unwrap();
                for n in 0..300 {
                    fs::write(root.join(format!("gen/{n:03}.txt")), "x\n").unwrap();
                }
            }),
            // More than the list has names.
            ("gen/390.txt", |root| {
                fs::create_dir(root.join("gen")).unwrap();
                for n in 0..400 {
                    fs::write(root.join(format!("gen/{n:03}.txt")), "x\n").unwrap();
                }
            }),
            // Git cannot read this repository, so only its folder has a name.
            ("vendor/lib.js", |root| {
                fs::write(root.join("vendor/lib.js"), "agent\n").unwrap()
            }),
        ];
        for (path, work) in cases {
            let world = editing(".env\nlocal.db\n").await;
            step(&world, |root| {
                fs::write(root.join("a.txt"), "agent\n").unwrap();
                fs::write(root.join("local.db"), "agent\n").unwrap();
                work(root);
            })
            .await;
            facts::record(&world.app, "r").await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            // A program of the user goes on with its ignored data.
            fs::write(world.project.join("local.db"), "program\n").unwrap();
            assert_eq!(compared(&world).await, facts::Files::Same, "{path}");
            fs::write(world.project.join(path), "somebody else\n").unwrap();
            assert_eq!(compared(&world).await, facts::Files::Changed, "{path}");
        }
    }

    #[tokio::test]
    async fn a_large_new_file_of_a_private_copy_is_named_when_it_arrives() {
        let world = world().await;
        let large = "x".repeat(9 * 1024 * 1024);
        let run = world.edited_with(&[("large.sql", &large)]).await;
        world.publish(&run).await.unwrap();
        let room = world.room();
        assert_eq!(said(&room).len(), 1);
        assert!(said(&room)[0].ends_with("해당 파일: large.sql"));
        let result = card(&world).await;
        assert_eq!(
            result["notes"],
            json!(["large.sql 파일은 앱에서 되돌릴 수 없습니다."])
        );
        // It is in the list, so nothing is hidden.
        let files = &result["files"];
        assert_eq!((&files["count"], &files["hidden"]), (&json!(2), &json!(0)));
    }

    #[tokio::test]
    async fn nobody_claims_a_change_in_a_folder_that_cannot_be_compared() {
        let world = editing("").await;
        let closed = world.project.join("vendor/dist");
        let allow = |mode| {
            let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
            fs::set_permissions(&closed, mode).unwrap();
        };
        allow(0o000);
        for text in ["one\n", "two\n"] {
            step(&world, |root| fs::write(root.join("a.txt"), text).unwrap()).await;
        }
        let result = card(&world).await;
        allow(0o755);
        assert_eq!(
            said(&world.room()),
            [
                "파일이 너무 많거나 열 수 없어 앱이 바뀐 내용을 확인하지 못한 폴더가 있습니다. 이 폴더에서 바뀐 파일은 앱에서 되돌릴 수 없습니다. 해당 폴더: vendor"
            ]
        );
        assert_eq!(result["notes"], json!([]));
        assert_eq!(result["files"]["hidden"], 0);
    }

    #[tokio::test]
    async fn a_secret_that_was_deleted_in_the_copy_is_not_said_to_be_there() {
        for other in [false, true] {
            let world = world().await;
            fs::create_dir(world.project.join("conf")).unwrap();
            fs::write(world.project.join("conf/.env"), "A=1\n").unwrap();
            save_all(&world.project).await;
            let files = [("local.key", "mine\n")];
            let run = world.edited_with(if other { &files } else { &[] }).await;
            let copy = Path::new(run["worktree"]["path"].as_str().unwrap());
            fs::remove_file(copy.join("conf/.env")).unwrap();
            world.publish(&run).await.unwrap();
            assert!(world.project.join("conf/.env").is_file());
            let room = world.room();
            let deleted = said(&room)
                .into_iter()
                .find(|text| text.contains("conf/.env"));
            assert_eq!(
                deleted.unwrap(),
                "비밀 파일처럼 앱이 옮기지 않는 파일은 작업 사본에서 삭제해도 프로젝트에서는 삭제하지 않습니다. 필요 없는 파일이면 직접 삭제하세요. 해당 파일: conf/.env"
            );
            let mut notes = vec!["conf/.env 파일 삭제는 프로젝트에 반영하지 않았습니다."];
            if other {
                notes
                    .push("local.key 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다.");
            }
            let result = card(&world).await;
            assert_eq!(result["notes"], json!(notes));
            assert_eq!(result["files"]["hidden"], notes.len());
        }
        // Names that did not fit belong to one of the two.
        let deleted = |count: usize| {
            let row = |n| json!({"path":format!("{n}.key"),"reason":"secret","gone":true});
            (0..count).map(row).collect::<Vec<_>>()
        };
        let room = merged(Names::from(deleted(60)));
        let note =
            "0.key, 1.key, 2.key, 3.key, 4.key 외 55개 파일 삭제는 프로젝트에 반영하지 않았습니다.";
        assert_eq!(notes(&room["nativeRun"]), [note]);
    }

    #[test]
    fn a_long_list_keeps_a_few_names_and_the_right_number() {
        let mut fork = json!({});
        Names::from(rows(60)).keep(&mut fork, "stayed");
        assert_eq!(fork["stayed"].as_array().unwrap().len(), MAX_NAMED);
        let mut names = Names::from(rows(2));
        names.add(Names::of(&fork, "stayed"));
        assert_eq!(names.count(), 60);
        let room = merged(names);
        let said = room["messages"][0]["text"].as_str().unwrap();
        assert!(said.ends_with("해당 파일: f0, f1, f2 외 57개"), "{said}");
        let run = &room["nativeRun"];
        let note = &notes(run)[0];
        assert!(
            note.starts_with("f0, f1, f2, f3, f4 외 55개 파일은"),
            "{note}"
        );
        assert_eq!(uncounted(run), 60);
    }

    #[test]
    fn the_card_does_not_send_anybody_to_a_copy_that_is_gone() {
        let mut room = merged(Names::from(rows(1)));
        kept::release(&mut room, &[json!({"id":"copy"})]);
        assert_eq!(
            notes(&room["nativeRun"]),
            ["f0 파일은 프로젝트에 반영하지 않았습니다."]
        );
        // Nothing stayed behind.
        let room = merged(Names::default());
        assert!(room["messages"].as_array().unwrap().is_empty());
        assert!(notes(&room["nativeRun"]).is_empty());
        assert_eq!(uncounted(&room["nativeRun"]), 0);
    }
}
