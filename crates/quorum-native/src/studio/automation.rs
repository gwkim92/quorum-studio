//! Only an authenticated local user can persist a job. The current run and
//! the next deadline are committed together before starting the provider.
use super::*;
use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

pub(super) fn clock() -> i64 {
    i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or_default()
}

// Copying a store, changing the owner or replacing the project directory must
// never turn a saved instruction into authority on the new workspace.
fn scope(file: &Path, project: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(
        std::env::var_os("HOME")
            .unwrap_or_default()
            .as_encoded_bytes(),
    );
    for path in [file.parent().ok_or("DATA_DIR")?, project] {
        let meta = path.symlink_metadata().map_err(|_| "WRONG_PROJECT")?;
        if !meta.is_dir() || path.canonicalize().as_deref().ok() != Some(path) {
            return Err("WRONG_PROJECT");
        }
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update(meta.uid().to_le_bytes());
        hash.update(meta.dev().to_le_bytes());
        hash.update(meta.ino().to_le_bytes());
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub(super) fn reopen(room: &mut Value, file: &Path, project: &Path) -> Result<()> {
    if room["nativeAutomations"].is_array() && room["nativeScheduleScope"] != scope(file, project)?
    {
        room["nativeAutomations"] = json!([]);
        room["nativeScheduleScope"] = Value::Null;
    }
    // A restart is never a trigger, even if many jobs became due just
    // seconds ago. Advance each missed occurrence directly to the future.
    let at = clock();
    for job in room["nativeAutomations"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if job["enabled"] == true && job["nextAt"].as_i64().is_some_and(|due| due <= at) {
            job["skippedAt"] = job["nextAt"].clone();
            job["skipReason"] = json!("missed");
            advance(job, at);
        }
    }
    Ok(())
}

fn advance(job: &mut Value, at: i64) {
    if job["schedule"] != "once" {
        if let Ok(Some(next)) = next_at(job, at) {
            job["nextAt"] = json!(next);
            return;
        }
    }
    job["enabled"] = json!(false);
    job["nextAt"] = Value::Null;
}

fn next_at(job: &Value, at: i64) -> Result<Option<i64>> {
    let offset = job["offsetMinutes"]
        .as_i64()
        .filter(|m| (-840..=840).contains(m))
        .ok_or("INVALID_INPUT")?
        * MINUTE;
    let local = at + offset;
    let next = match job["schedule"].as_str().ok_or("INVALID_INPUT")? {
        "manual" => return Ok(None),
        "once" => job["atMs"]
            .as_i64()
            .filter(|ms| *ms > at && *ms <= at + 366 * DAY)
            .ok_or("INVALID_INPUT")?,
        "interval:30m" => at + 30 * MINUTE,
        "hourly" => (local.div_euclid(HOUR) + 1) * HOUR - offset,
        value => {
            let (pattern, time) = value.split_once(':').ok_or("INVALID_INPUT")?;
            if !matches!(pattern, "daily" | "weekdays") {
                return Err("INVALID_INPUT");
            }
            let (h, m) = time.split_once(':').ok_or("INVALID_INPUT")?;
            let part = |text: &str, limit: i64| {
                text.parse::<i64>()
                    .ok()
                    .filter(|v| {
                        text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit()) && *v < limit
                    })
                    .ok_or("INVALID_INPUT")
            };
            let mut day = local.div_euclid(DAY);
            let time = part(h, 24)? * HOUR + part(m, 60)? * MINUTE;
            if day * DAY + time <= local {
                day += 1;
            }
            // 1970-01-01 was a Thursday.
            while pattern == "weekdays" && (day + 3).rem_euclid(7) >= 5 {
                day += 1;
            }
            day * DAY + time - offset
        }
    };
    Ok(Some(next))
}

fn allowed(body: &Value, keys: &[&str]) -> Result<()> {
    if body
        .as_object()
        .is_some_and(|obj| obj.keys().all(|key| keys.contains(&key.as_str())))
    {
        Ok(())
    } else {
        Err("INVALID_INPUT")
    }
}

fn create(body: &Value, at: i64) -> Result<Value> {
    allowed(
        body,
        &[
            "action",
            "name",
            "prompt",
            "schedule",
            "offsetMinutes",
            "atMs",
            "provider",
            "profiles",
            "confirmed",
        ],
    )?;
    let provider = field(body, "provider", 12)?;
    if !matches!(provider, "auto" | "codex" | "claude") || body["confirmed"] != true {
        return Err("INVALID_INPUT");
    }
    let mut profiles = crate::profiles::validate(&body["profiles"])?;
    if let Some(map) = profiles.as_object_mut() {
        map.retain(|key, _| provider == "auto" || key == provider);
    }
    let mut job = json!({"id":uuid(),"name":field(body,"name",240)?,"prompt":field(body,"prompt",16000)?,
        "schedule":field(body,"schedule",20)?,"provider":provider,"offsetMinutes":body["offsetMinutes"],
        "profiles":profiles,"createdAt":at,"enabled":true});
    if job["schedule"] == "once" {
        job["atMs"] = body["atMs"].clone();
    }
    job["nextAt"] = json!(next_at(&job, at)?);
    Ok(job)
}

fn lookup<'a>(room: &'a mut Value, key: &str) -> Result<&'a mut Value> {
    room["nativeAutomations"]
        .as_array_mut()
        .and_then(|list| list.iter_mut().find(|job| job["id"] == key))
        .ok_or("INVALID_INPUT")
}

pub(super) fn sync_status(room: &mut Value) {
    let run = &room["nativeRun"];
    let Some(key) = run["automationId"].as_str().map(str::to_owned) else {
        return;
    };
    let status = run["status"].clone();
    if let Ok(job) = lookup(room, &key) {
        job["lastStatus"] = status;
    }
}

fn request(job: &Value) -> Result<Value> {
    // Build a fresh allowlisted request. Do not copy capabilities, media,
    // messages or other fields from the stored record.
    let mut body =
        json!({"text":field(job,"prompt",16000)?,"auto":true,"profiles":job["profiles"]});
    match job["provider"].as_str() {
        Some("auto") => {}
        Some(name @ ("codex" | "claude")) => body["agents"] = json!([name]),
        _ => return Err("INVALID_INPUT"),
    }
    Ok(body)
}

impl Studio {
    pub(crate) fn set_shared(&mut self, mut rooms: Vec<String>) {
        rooms.sort_unstable();
        rooms.dedup();
        if self.shared_rooms != rooms {
            self.shared_rooms = rooms;
            self.revision += 1;
        }
    }

    pub(super) fn remote_room(&self, room: &Value) -> bool {
        room["nativeRun"]["remote"] == true
            || self.shared_rooms.iter().any(|id| room["id"] == id.as_str())
    }

    pub(super) fn validate_scheduled_retry(&self, room: &Value) -> Result<()> {
        if self.remote_room(room) {
            return Err("BUSY");
        }
        if room["nativeScheduleScope"] != scope(&self.file, &self.project)? {
            return Err("WRONG_PROJECT");
        }
        Ok(())
    }

    pub(super) fn automation(
        &mut self,
        shared: &Shared,
        mut next: Value,
        id: &str,
        body: &Value,
    ) -> Result<Value> {
        let room = find(&mut next, id)?;
        let action = field(body, "action", 12)?;
        let at = clock();
        let current_scope = scope(&self.file, &self.project)?;
        if room["nativeScheduleScope"].is_string() && room["nativeScheduleScope"] != current_scope {
            return Err("WRONG_PROJECT");
        }
        if action == "create" {
            let job = create(body, at)?;
            let result = json!({"id":job["id"]});
            room["nativeScheduleScope"] = json!(current_scope);
            if room["nativeAutomations"].is_null() {
                room["nativeAutomations"] = json!([]);
            }
            let jobs = room["nativeAutomations"]
                .as_array_mut()
                .filter(|jobs| jobs.len() < 24)
                .ok_or("INVALID_INPUT")?;
            jobs.push(job);
            self.commit(next)?;
            return Ok(result);
        }
        let key = field(body, "id", 64)?;
        let job = lookup(room, key)?;
        match action {
            "run" if body["confirmed"] == true => {
                allowed(body, &["action", "id", "confirmed"])?;
                return self.launch_job(shared, next, id, key, None);
            }
            "enable" if body["enabled"].is_boolean() => {
                allowed(body, &["action", "id", "enabled"])?;
                if job["schedule"] == "once" && job["lastAt"].is_number() && body["enabled"] == true
                {
                    return Err("INVALID_INPUT");
                }
                if job["enabled"] != body["enabled"] {
                    let due = if body["enabled"] == true {
                        next_at(job, at)?
                    } else {
                        None
                    };
                    job["nextAt"] = json!(due);
                    job["enabled"] = body["enabled"].clone();
                }
            }
            "delete" if body["confirmed"] == true => {
                allowed(body, &["action", "id", "confirmed"])?;
                room["nativeAutomations"]
                    .as_array_mut()
                    .ok_or("INVALID_STORE")?
                    .retain(|j| j["id"] != key);
            }
            _ => return Err("INVALID_INPUT"),
        }
        self.commit(next)?;
        Ok(json!({"ok":true}))
    }

    pub(crate) fn tick(shared: &Shared) -> Result<()> {
        let mut s = shared.lock().map_err(|_| "STATE")?;
        if s.fault || s.recovery.available_permits() == 0 {
            return Ok(());
        }
        let now = clock();
        let due = s.data["rooms"]
            .as_array()
            .ok_or("INVALID_STORE")?
            .iter()
            .find_map(|room| {
                let id = room["id"].as_str()?;
                let job = room["nativeAutomations"].as_array()?.iter().find(|job| {
                    job["enabled"] == true && job["nextAt"].as_i64().is_some_and(|ms| ms <= now)
                })?;
                Some((id.to_owned(), job["id"].as_str()?.to_owned()))
            });
        if let Some((id, key)) = due {
            let next = s.data.clone();
            s.launch_job(shared, next, &id, &key, Some(now))?;
        }
        Ok(())
    }

    fn launch_job(
        &mut self,
        shared: &Shared,
        mut next: Value,
        id: &str,
        key: &str,
        deadline: Option<i64>,
    ) -> Result<Value> {
        let room = find(&mut next, id)?;
        let run = &room["nativeRun"];
        let blocked =
            if scope(&self.file, &self.project).is_ok_and(|s| room["nativeScheduleScope"] == s) {
                if self.remote_room(room) {
                    Some("remote")
                } else if !self.idle() {
                    Some("busy")
                } else if !run.is_null() && run["status"] != "done" {
                    Some("held")
                } else {
                    None
                }
            } else {
                Some("scope")
            };
        let job = lookup(room, key)?;
        if job["enabled"] != true {
            return Err("INVALID_INPUT");
        }
        if let Some(at) = deadline {
            let due = job["nextAt"].as_i64().ok_or("INVALID_INPUT")?;
            // Missed occurrences are audited, never queued or replayed.
            advance(job, at);
            if let Some(reason) =
                blocked.or_else(|| (at.saturating_sub(due) > MINUTE).then_some("missed"))
            {
                if reason == "scope" {
                    job["enabled"] = json!(false);
                    job["nextAt"] = Value::Null;
                }
                job["skippedAt"] = json!(due);
                job["skipReason"] = json!(reason);
                self.commit(next)?;
                return Ok(json!({"skipped":true}));
            }
        } else if blocked.is_some() {
            return Err("BUSY");
        }
        let body = request(job)?;
        job["lastAt"] = json!(clock());
        if job["schedule"] == "once" {
            job["enabled"] = json!(false);
            job["nextAt"] = Value::Null;
        }
        let result = self.enqueue(shared, next, id, "message", body, Origin::Schedule(key));
        if deadline.is_some() && result.is_err() && !self.fault {
            // If an account was removed, require local intervention. Never
            // replace it with the default account or keep retrying every tick.
            let mut next = self.data.clone();
            let job = lookup(find(&mut next, id)?, key)?;
            job["nextAt"] = Value::Null;
            job["enabled"] = json!(false);
            job["skippedAt"] = json!(deadline);
            job["skipReason"] = json!("invalid");
            self.commit(next)?;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_rooms_skip_claims_and_cannot_launch_or_retry() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let app = Studio::open(&dir.path().join("data"), &project, false, None).unwrap();
        let room = Studio::change(&app, "/api/rooms", json!({"name":"test"})).unwrap();
        let id = room["id"].as_str().unwrap();
        let path = format!("/api/rooms/{id}/automation");
        let job=Studio::change(&app,&path,json!({"action":"create","confirmed":true,
            "name":"read","prompt":"check","schedule":"hourly","offsetMinutes":0,"provider":"codex"})).unwrap();
        {
            let mut s = app.lock().unwrap();
            s.set_shared(vec![id.to_owned()]);
            let r = find(&mut s.data, id).unwrap();
            r["nativeAutomations"][0]["nextAt"] = json!(clock() - 1);
        }
        Studio::tick(&app).unwrap();
        let row = &app.lock().unwrap().state()["rooms"][0];
        assert_eq!(row["automations"][0]["skipReason"], "remote");
        assert!(row["run"].is_null());
        assert_eq!(
            Studio::change(
                &app,
                &path,
                json!({"action":"run","id":job["id"],"confirmed":true})
            ),
            Err("BUSY")
        );
        let mut s = app.lock().unwrap();
        let room = &s.data["rooms"][0];
        assert_eq!(s.validate_scheduled_retry(room), Err("BUSY"));
        s.set_shared(vec![]);
        assert!(s.validate_scheduled_retry(&s.data["rooms"][0]).is_ok());
    }

    #[test]
    fn calendar_uses_recorded_offset_and_skips_weekends() {
        let mut job = json!({"schedule":"weekdays:09:00","offsetMinutes":540});
        assert_eq!(next_at(&job, DAY), Ok(Some(4 * DAY)));
        assert_eq!(next_at(&job, 4 * DAY - 1), Ok(Some(4 * DAY)));
        job["schedule"] = json!("daily:00:15");
        assert_eq!(next_at(&job, 0), Ok(Some(15 * HOUR + 15 * MINUTE)));
        job["schedule"] = json!("hourly");
        job["offsetMinutes"] = json!(-210);
        assert_eq!(next_at(&job, 0), Ok(Some(30 * MINUTE)));
        for invalid in [
            "daily:24:00",
            "daily:12:60",
            "daily:-1:00",
            "weekly:04:05",
            "once",
        ] {
            job["schedule"] = json!(invalid);
            assert!(next_at(&job, 0).is_err());
        }
    }
}
