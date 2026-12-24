//! Durable state of one project. A full disk or a folder that is locked for a
//! moment must not decide how a run ends: a save is tried again, and the last
//! known result is written as soon as that works.
use super::*;
use std::time::{Duration, SystemTime};

/// Long enough for a scanner or a sync client to let go of the folder.
const PAUSES: [Duration; 2] = [Duration::from_millis(100), Duration::from_millis(400)];

/// Between two attempts of a run that ended while nothing could be saved.
pub(super) fn pauses() -> impl Iterator<Item = Duration> {
    (0..5)
        .chain(std::iter::repeat(5))
        .map(|n| Duration::from_secs(1 << n).min(Duration::from_secs(30)))
}

/// The run was cut off only because its progress could not be saved.
pub(super) fn cause(shared: &Shared, code: &'static str) -> &'static str {
    let cut = matches!(
        code,
        "STOPPED" | "SAVE_FAILED" | "ENOSPC" | "EDQUOT" | "ENOENT" | "UNSAFE" | "IO"
    );
    if cut && shared.lock().is_ok_and(|s| s.fault) {
        "SAVE_FAILED"
    } else {
        code
    }
}

impl Studio {
    /// Saves the last committed state after a failure. It never replaces
    /// records that another program wrote in the meantime.
    pub(super) fn retry_persistence(&mut self) -> Result<()> {
        if !self.fault {
            return Ok(());
        }
        self.commit(self.data.clone()).map_err(|_| "SAVE_FAILED")
    }

    // Only the requested row is mutable in a room draft. Callers hold the
    // Studio lock from draft to commit, so no sibling state can be lost.
    pub(super) fn commit_room(&mut self, id: &str, draft: Value) -> Result<()> {
        if draft["id"] != id {
            return Err("INVALID_STORE");
        }
        if self.fault || classic::media::needs_settlement(&self.data, &draft) {
            // Recovery and mail delivery are cross-room transactions.
            let mut next = self.data.clone();
            *find(&mut next, id)? = draft;
            return self.commit(next);
        }
        let position = self.data["rooms"]
            .as_array()
            .ok_or("INVALID_STORE")?
            .iter()
            .position(|r| r["id"] == id)
            .ok_or("ROOM_NOT_FOUND")?;
        let previous = std::mem::replace(&mut self.data["rooms"][position], draft);
        if let Err(e) = self.save_current() {
            self.data["rooms"][position] = previous;
            return Err(e);
        }
        self.transcripts.remove(id);
        Ok(())
    }

    pub(super) fn commit(&mut self, mut next: Value) -> Result<()> {
        let mut expired = Vec::new();
        if self.fault {
            self.storage.verify_retry()?;
            self.settle_ended(&mut next)?;
            for (id, edits) in &self.unsaved_edits {
                if let Ok(room) = find(&mut next, id) {
                    expired.extend(edits.enter(room, &self.file)?);
                }
            }
        }
        classic::media::settle(&mut next);
        let previous = std::mem::replace(&mut self.data, next);
        if let Err(e) = self.save_current() {
            self.data = previous;
            return Err(e);
        }
        self.unsaved_edits.clear();
        dispatch::copies::discard(&self.file, expired);
        self.transcripts = Default::default();
        Ok(())
    }

    // Cancellation may have completed while there was no room to persist its
    // terminal state. Do not resurrect a stopped job.
    fn settle_ended(&self, next: &mut Value) -> Result<()> {
        for room in next["rooms"].as_array_mut().ok_or("INVALID_STORE")? {
            let id = room["id"].as_str().ok_or("INVALID_STORE")?;
            if room["nativeRun"]["status"] != "running" || self.active.contains_key(id) {
                continue;
            }
            let saved = self.data["rooms"]
                .as_array()
                .ok_or("INVALID_STORE")?
                .iter()
                .find(|old| old["id"] == id)
                .map(|old| &old["nativeRun"]);
            if saved.is_some_and(|old| {
                old["status"] == "running" && old["id"] == room["nativeRun"]["id"]
            }) {
                settle_interrupted(room, "SAVE_FAILED", &self.project, &self.file)?;
            }
        }
        Ok(())
    }

    // The candidate is installed only under the exclusive Studio lock.
    // The caller restores the previous value before releasing that lock.
    fn save_current(&mut self) -> Result<()> {
        if self.lock.is_none() {
            let stand_in = self.folder == Some(folder::Problem::Store);
            return Err(if stand_in {
                "PROJECT_CLOSED"
            } else {
                "PROJECT_MISSING"
            });
        }
        // A known failure is retried from outside, without holding the lock.
        let pauses = if self.fault { &[][..] } else { &PAUSES };
        let mut result = self.write_records();
        for pause in pauses {
            if matches!(result, Ok(_) | Err("INVALID_STORE")) {
                break;
            }
            blocking(|| std::thread::sleep(*pause));
            result = self.write_records();
        }
        match result {
            Ok(saved_at) => {
                self.fault = false;
                self.last_saved = Some(saved_at);
                self.changed();
                Ok(())
            }
            // The refused draft is gone and the saved records are intact.
            Err("INVALID_STORE") => Err("INVALID_STORE"),
            Err(e) => {
                self.storage.failed(e);
                if !self.fault {
                    self.fault = true;
                    self.stop_all();
                    self.changed();
                }
                Err(if e == "ENOSPC" { e } else { "SAVE_FAILED" })
            }
        }
    }

    // Keep the project lock and the original durability order. Let the
    // installed host schedule unrelated requests during fsync and SQLite.
    fn write_records(&mut self) -> Result<SystemTime> {
        blocking(|| {
            self.storage.persist(&self.data)?;
            Ok(fs::symlink_metadata(&self.file)
                .and_then(|f| f.modified())
                .unwrap_or_else(|_| SystemTime::now()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Project {
        _tmp: tempfile::TempDir,
        app: Shared,
        file: PathBuf,
    }

    fn project() -> Project {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        fs::create_dir(&root).unwrap();
        let app = Studio::open(&tmp.path().join("data"), &root, false, None).unwrap();
        let mut s = app.lock().unwrap();
        let mut data = s.data.clone();
        data["rooms"] = json!([{"id":"id","name":"kept","messages":[],"tasks":[],
            "nativeRun":{"id":"job","status":"running","steps":[{"status":"running"}]}}]);
        s.commit(data).unwrap();
        let file = s.file.clone();
        drop(s);
        Project {
            _tmp: tmp,
            app,
            file,
        }
    }

    fn rename(s: &mut Studio, name: &str) -> Result<()> {
        let mut draft = s.draft_room("id")?;
        draft["name"] = json!(name);
        s.commit_room("id", draft)
    }

    /// Runs with a folder in the place of the records, so that no save works.
    fn unwritable(file: &Path, work: impl FnOnce()) {
        let held = file.with_extension("held");
        fs::rename(file, &held).unwrap();
        fs::create_dir(file).unwrap();
        work();
        fs::remove_dir(file).unwrap();
        fs::rename(held, file).unwrap();
    }

    #[test]
    fn progress_that_was_never_saved_does_not_block_later_saves() {
        let p = project();
        let mut s = p.app.lock().unwrap();
        // Tool activity reaches memory first and is saved with the next step.
        s.data["rooms"][0]["nativeRun"]["steps"][0]["trace"] = json!(["tool"]);
        unwritable(&p.file, || {
            assert!(rename(&mut s, "lost").is_err());
            assert!(s.fault);
        });
        s.retry_persistence().unwrap();
        assert!(!s.fault);
        let run = &crate::load(&p.file).unwrap()["rooms"][0]["nativeRun"];
        assert_eq!(run["status"], "stopped");
        assert_eq!(run["error"], "SAVE_FAILED");
        rename(&mut s, "next").unwrap();
    }

    #[test]
    fn a_short_interruption_does_not_even_stop_the_run() {
        let p = project();
        let mut s = p.app.lock().unwrap();
        let (stop, rx) = watch::channel(false);
        s.active.insert("id".into(), Live::new(stop));
        let held = p.file.with_extension("held");
        fs::rename(&p.file, &held).unwrap();
        fs::create_dir(&p.file).unwrap();
        let file = p.file.clone();
        let back = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            fs::remove_dir(&file).unwrap();
        });
        rename(&mut s, "saved").unwrap();
        back.join().unwrap();
        assert!(!s.fault && !*rx.borrow());
        assert_eq!(crate::load(&p.file).unwrap()["rooms"][0]["name"], "saved");
    }

    #[test]
    fn records_of_another_program_are_never_replaced_after_a_failure() {
        let p = project();
        let mut s = p.app.lock().unwrap();
        unwritable(&p.file, || assert!(rename(&mut s, "lost").is_err()));
        let mut other = crate::load(&p.file).unwrap();
        other["rooms"][0]["name"] = json!("of another program");
        let text = crate::encode(&other, false).unwrap();
        fs::write(&p.file, &text).unwrap();
        assert_eq!(s.retry_persistence(), Err("SAVE_FAILED"));
        assert_eq!(fs::read_to_string(&p.file).unwrap(), text);
    }

    #[test]
    fn a_refused_draft_is_no_failure_of_the_disk() {
        let p = project();
        let mut s = p.app.lock().unwrap();
        let mut draft = s.draft_room("id").unwrap();
        draft["messages"] = json!("none");
        assert_eq!(s.commit_room("id", draft), Err("INVALID_STORE"));
        assert!(!s.fault);
    }
}
