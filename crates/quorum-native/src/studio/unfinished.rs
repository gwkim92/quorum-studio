//! Files that were changing when the work was cut off. Until the change is on
//! record, the files go back to what they were: a result that nobody can see
//! or undo must not stay in a project.
use super::*;
use crate::{isolation, refusal, undo::Exchange};

/// Asked before anything else changes files of this project, and right after
/// that did not work. Usually there is nothing to do.
pub(crate) async fn settle(shared: &Shared) {
    let Ok((project, data)) = shared
        .lock()
        .map(|s| (s.project.clone(), s.file.parent().map(Path::to_owned)))
    else {
        return;
    };
    let Some(data) = data else { return };
    classic::devtools::settle_commits(&project, &data).await;
    let looked = data.clone();
    let notes = tokio::task::spawn_blocking(move || Exchange::leftovers(&looked)).await;
    for note in notes.unwrap_or_default() {
        let project = project.clone();
        let found = tokio::task::spawn_blocking(move || Exchange::reopen(&note, &project));
        if let Ok(Some(exchange)) = found.await {
            settle_one(shared, exchange).await;
        }
    }
}

async fn settle_one(shared: &Shared, exchange: Exchange) {
    let about = exchange.about().clone();
    let recovery = exchange.recovery();
    let room = shared.lock().ok().and_then(|s| {
        let id = about["room"].as_str()?;
        s.draft_room(id).ok()
    });
    if exchange.signed(room.as_ref()) {
        let _ = tokio::task::spawn_blocking(move || exchange.close(|_| false)).await;
        return;
    }
    // A deleted session cannot tell any more whether the change was saved.
    let known = room.is_some() || about["room"].is_null();
    let same = if known {
        isolation::unwind(exchange.root(), &about).await
    } else {
        Some(false)
    };
    // The note stays for the next look.
    let Some(same) = same else { return };
    let left = tokio::task::spawn_blocking(move || {
        if same {
            exchange.undo()
        } else {
            exchange.leave()
        }
    });
    let Ok(left) = left.await else { return };
    let Some(text) = explain(about["kind"].as_str(), same, &left, &recovery) else {
        return;
    };
    let told = shared.lock().map_err(|_| "STATE").and_then(|mut s| {
        let id = about["room"].as_str().ok_or("ROOM_NOT_FOUND")?;
        let mut room = s.draft_room(id)?;
        let messages = room["messages"].as_array_mut().ok_or("INVALID_STORE")?;
        messages.push(message("system", &text));
        s.commit_room(id, room)
    });
    if let Err(code) = told {
        eprintln!("quorum-native: cannot tell about restored files: {code}");
    }
}

/// `same`: Git still stands where it stood, so the files went back except for
/// those in `left`. Otherwise `left` are the files that keep their new content.
fn explain(kind: Option<&str>, same: bool, left: &[String], recovery: &str) -> Option<String> {
    let (what, before, again) = match kind? {
        "result" => (
            "작업 결과를 프로젝트에 반영하다가 중간에 끊겼습니다.",
            "반영하기 전",
            "다시 시도하면 결과를 반영합니다.",
        ),
        "undo" => (
            "파일을 되돌리다가 중간에 끊겼습니다.",
            "되돌리기 전",
            "필요하면 다시 되돌리세요.",
        ),
        "redo" => (
            "되돌린 파일을 다시 바꾸다가 중간에 끊겼습니다.",
            "바꾸기 전",
            "필요하면 다시 시도하세요.",
        ),
        _ => return None,
    };
    let rows = left.iter().map(|path| json!({"path":path})).collect();
    let text = match (same, left.is_empty()) {
        (true, true) => return Some(format!("{what} 파일은 {before} 상태로 두었습니다. {again}")),
        (true, false) => format!(
            "{what} 그사이 다시 바뀐 파일은 그대로 두고, 나머지는 {before} 상태로 두었습니다. 그대로 둔 파일의 {before} 내용은 앱 데이터 폴더의 {recovery}에 있습니다."
        ),
        (false, _) => format!(
            "{what} 그 뒤에 커밋이 바뀌어 파일을 그대로 두었습니다. {before} 내용은 앱 데이터 폴더의 {recovery}에 있습니다."
        ),
    };
    Some(refusal::sentence(
        &text,
        &vec![("paths", Value::Array(rows))],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::Restore;

    struct World {
        _tmp: tempfile::TempDir,
        app: Shared,
        project: PathBuf,
        data: PathBuf,
    }

    impl World {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let project = tmp.path().join("workspace");
            fs::create_dir(&project).unwrap();
            fs::write(project.join("a.txt"), "mine\n").unwrap();
            let app = Studio::open(&tmp.path().join("data"), &project, true, None).unwrap();
            let mut s = app.lock().unwrap();
            let mut data = s.data.clone();
            data["rooms"] = json!([{"id":"r","name":"R","messages":[],"tasks":[]}]);
            s.commit(data).unwrap();
            let data = s.file.parent().unwrap().to_owned();
            drop(s);
            Self {
                _tmp: tmp,
                app,
                project,
                data,
            }
        }

        /// The app ends right after the files were written. `room` is the
        /// session that keeps the change, if it was saved.
        async fn cut_off(&self, about: Value, room: Option<&str>) {
            let next = Some((0o644, b"agent\n".to_vec()));
            let file = Restore::of_current(&self.project, "a.txt", next).unwrap();
            let done = undo::apply(&self.project, &self.data, true, vec![file], about);
            let done = done.await.unwrap();
            assert_eq!(self.text(), "agent\n");
            if let Some(id) = room {
                let mut s = self.app.lock().unwrap();
                let mut room = s.draft_room(id).unwrap();
                done.sign(&mut room);
                s.commit_room(id, room).unwrap();
            }
        }

        fn text(&self) -> String {
            fs::read_to_string(self.project.join("a.txt")).unwrap()
        }

        fn said(&self) -> Vec<String> {
            let room = self.app.lock().unwrap().draft_room("r").unwrap();
            let rows = room["messages"].as_array().unwrap().iter();
            rows.map(|row| row["text"].as_str().unwrap().to_owned())
                .collect()
        }

        /// What every recovery folder has of the file.
        fn recovered(&self) -> Vec<String> {
            let sets = fs::read_dir(self.data.join("recovery"));
            let sets = sets.into_iter().flatten().flatten();
            sets.map(|set| fs::read_to_string(set.path().join("a.txt")).unwrap())
                .collect()
        }
    }

    #[tokio::test]
    async fn files_without_a_record_go_back_and_the_session_tells_it_once() {
        let world = World::new();
        for (kind, text) in [
            (
                "result",
                "작업 결과를 프로젝트에 반영하다가 중간에 끊겼습니다. 파일은 반영하기 전 상태로 두었습니다. 다시 시도하면 결과를 반영합니다.",
            ),
            (
                "undo",
                "파일을 되돌리다가 중간에 끊겼습니다. 파일은 되돌리기 전 상태로 두었습니다. 필요하면 다시 되돌리세요.",
            ),
        ] {
            world.cut_off(json!({"kind":kind,"room":"r"}), None).await;
            settle(&world.app).await;
            settle(&world.app).await;
            assert_eq!(world.text(), "mine\n");
            assert_eq!(world.said().last().unwrap(), text);
        }
        assert_eq!(world.said().len(), 2);
        assert!(world.recovered().is_empty());
    }

    #[tokio::test]
    async fn a_recorded_change_stays_without_a_word() {
        let world = World::new();
        let about = json!({"kind":"result","room":"r"});
        world.cut_off(about, Some("r")).await;
        settle(&world.app).await;
        assert_eq!(world.text(), "agent\n");
        assert!(world.said().is_empty());
        assert_eq!(world.recovered(), ["mine\n"]);
    }

    #[tokio::test]
    async fn work_of_the_user_since_then_is_kept_and_named() {
        let world = World::new();
        let about = json!({"kind":"result","room":"r"});
        world.cut_off(about, None).await;
        fs::write(world.project.join("a.txt"), "written since\n").unwrap();
        settle(&world.app).await;
        assert_eq!(world.text(), "written since\n");
        assert_eq!(world.recovered(), ["mine\n"]);
        let said = world.said().pop().unwrap();
        assert!(said.contains("앱 데이터 폴더의 recovery/"), "{said}");
        assert!(said.ends_with("해당 파일: a.txt"), "{said}");
    }

    #[tokio::test]
    async fn nothing_is_taken_back_for_a_session_that_is_gone() {
        let world = World::new();
        let about = json!({"kind":"result","room":"deleted"});
        world.cut_off(about, None).await;
        settle(&world.app).await;
        assert_eq!(world.text(), "agent\n");
        assert_eq!(world.recovered(), ["mine\n"]);
    }
}
