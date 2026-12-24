//! Only an authenticated local user can persist a job. The current run and
//! the next deadline are committed together before starting the provider.
use super::*;
use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

pub(super) fn disabled() -> bool {
    std::env::var_os("QUORUM_NO_AUTOMATIONS").is_some_and(|v| v == "1")
}

pub(super) fn clock() -> i64 {
    i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or_default()
}

// Copying a store, changing the owner or replacing the project directory must
// never turn a saved instruction into authority on the new workspace.
pub(super) fn scope(file: &Path, project: &Path) -> Result<String> {
    let folders = [file.parent().ok_or("DATA_DIR")?, project];
    bound(folders, folders)
}

// The scope of these folders under the names they have or had.
fn bound(names: [&Path; 2], folders: [&Path; 2]) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(
        std::env::var_os("HOME")
            .unwrap_or_default()
            .as_encoded_bytes(),
    );
    for (name, path) in names.into_iter().zip(folders) {
        let meta = path.symlink_metadata().map_err(|_| "WRONG_PROJECT")?;
        if !meta.is_dir() || path.canonicalize().as_deref().ok() != Some(path) {
            return Err("WRONG_PROJECT");
        }
        hash.update(name.as_os_str().as_encoded_bytes());
        hash.update(meta.uid().to_le_bytes());
        hash.update(meta.dev().to_le_bytes());
        hash.update(meta.ino().to_le_bytes());
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub(super) fn detach_classic(room: &mut Value) -> Result<()> {
    // Preserve displayable classic instructions as untrusted templates.
    // Never carry profiles, project grants or a due timestamp across a move.
    let templates = classic::projects::detached_jobs(room);
    if !templates.is_empty() {
        if room["automations"].is_null() {
            room["automations"] = json!([]);
        }
        room["automations"]
            .as_array_mut()
            .ok_or("INVALID_STORE")?
            .extend(templates);
    }
    Ok(())
}

pub(super) fn reopen(room: &mut Value, file: &Path, project: &Path) -> Result<()> {
    // A Node record is an inert template in the local copy. It is never
    // inserted into nativeAutomations or considered for a timer claim.
    for row in room["automations"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|j| j.is_object())
    {
        if row["enabled"] == true {
            row["wasEnabled"] = json!(true);
        }
        row["enabled"] = json!(false);
    }
    // Follow-ups are process-local approvals. A saved, copied or imported
    // instruction cannot arm itself by reopening a store.
    if room["followup"]["status"] == "waiting" {
        room["followup"]["status"] = json!("held");
        room["followup"]["reason"] = json!("서버 재시작 또는 복원 후 다시 승인하세요.");
    } else if room["followup"]["status"] == "started" {
        room["followup"]["status"] = json!("stopped");
        room["followup"]["reason"] = json!("이전 실행 기록을 확인하세요.");
    }
    // While the folder is away nothing can be decided. A job never starts
    // without its own check of the scope.
    let current = scope(file, project);
    if room["nativeAutomations"].is_array()
        && current.is_ok_and(|current| room["nativeScheduleScope"] != current)
    {
        detach_classic(room)?;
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

fn interval(spec: &str) -> Result<i64> {
    spec.strip_prefix("interval:")
        .and_then(|s| s.strip_suffix('m'))
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| (5..=1440).contains(n))
        .map(|n| n * MINUTE)
        .ok_or("INVALID_INPUT")
}

// Node tests the current wall-clock minute, or the complete UTC interval
// bucket. On wake, an older missed deadline must not hide a new open slot.
fn current_slot(job: &Value, at: i64) -> Option<i64> {
    let due = job["nextAt"].as_i64().filter(|due| *due <= at)?;
    if !job["classicGrant"].is_string() {
        return (at.saturating_sub(due) <= MINUTE).then_some(due);
    }
    let spec = job["schedule"].as_str()?;
    let start = if spec.starts_with("interval:") {
        at - at.rem_euclid(interval(spec).ok()?)
    } else {
        let minute = at - at.rem_euclid(MINUTE);
        if next_at(job, minute - 1).ok().flatten() != Some(minute) {
            return None;
        }
        minute
    };
    (start >= due
        && job["lastScheduledAt"]
            .as_i64()
            .is_none_or(|last| last < start))
    .then_some(start)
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
        spec if spec.starts_with("interval:") => {
            let period = interval(spec)?;
            // Classic interval slots are UTC buckets. Schedule the next
            // boundary, never replay the current slot upon import/restart.
            if job["mode"].is_string() {
                at + period - at.rem_euclid(period)
            } else {
                at + period
            }
        }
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
    classic::projects::sync_followup(room);
    let run = &room["nativeRun"];
    let Some(key) = run["automationId"].as_str().map(str::to_owned) else {
        return;
    };
    let status = run["status"].clone();
    if let Ok(job) = lookup(room, &key) {
        job["lastStatus"] = status;
    }
}

// Only built-in read-only consensus commands are expanded. Never delegate
// to a workspace slash command, whose definition could change after approval.
pub(super) fn consensus_command(prompt: &str) -> Option<(&'static str, &str)> {
    let prompt = prompt.trim();
    let (cmd, rest) = prompt
        .split_once(char::is_whitespace)
        .unwrap_or((prompt, ""));
    let preset = match cmd.to_ascii_lowercase().as_str() {
        "/review" => "review",
        "/arch" => "architecture",
        "/redteam" => "redteam",
        "/consensus" => "general",
        _ => return None,
    };
    Some((
        preset,
        if rest.trim().is_empty() {
            "현재 프로젝트의 변경 사항과 위험을 검토하세요."
        } else {
            rest.trim()
        },
    ))
}

pub(super) fn message_text(room: &Value, id: &str, text: &str) -> String {
    if let Some(job) = room["nativeAutomations"]
        .as_array()
        .and_then(|rows| rows.iter().find(|j| j["id"] == id && j["mode"].is_string()))
    {
        if consensus_command(job["prompt"].as_str().unwrap_or_default()).is_some() {
            return text.to_owned();
        }
        return format!(
            "[자동화: {}] {text}",
            job["name"].as_str().unwrap_or_default()
        );
    }
    format!("[예약 작업] {text}")
}

// Only the authenticated classic registration path issues this snapshot.
// In particular a legacy mode, a stored write flag or a changed workspace
// alone never grants an edit or permits a run during sharing.
fn approval(room: &Value, job: &Value) -> String {
    let fields = json!([
        room["nativeScheduleScope"],
        room["id"],
        room["workspace"],
        job["id"],
        job["name"],
        job["prompt"],
        job["schedule"],
        job["mode"],
        job["provider"],
        job["profiles"],
        job["providers"],
        job["offsetMinutes"]
    ]);
    // Preserve the exact old read-only digest. Only a fresh host approval
    // can bind edit authority to an automatic decision.
    let fields = if job["autoEdit"] == true {
        json!([fields, "auto-edit"])
    } else {
        fields
    };
    format!("{:x}", Sha256::digest(fields.to_string()))
}
fn approved(room: &Value, job: &Value) -> bool {
    job["mode"].is_string()
        && job["classicGrant"].is_string()
        && job["classicGrant"] == approval(room, job)
}
/// The same store and project folder have new names. Only a job that was
/// approved for exactly these folders stays approved.
pub(super) fn rebind(room: &mut Value, old: [&Path; 2], new: [&Path; 2]) -> Result<()> {
    let known = room["nativeScheduleScope"] == bound(old, new)?;
    let valid: Vec<_> = room["nativeAutomations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|job| known && approved(room, job))
        .collect();
    room["workspace"] = json!(new[1].to_str().ok_or("PROJECT")?);
    if known {
        room["nativeScheduleScope"] = json!(bound(new, new)?);
    }
    for index in (0..valid.len()).filter(|i| valid[*i]) {
        let grant = approval(room, &room["nativeAutomations"][index]);
        room["nativeAutomations"][index]["classicGrant"] = json!(grant);
    }
    Ok(())
}
fn writes(job: &Value) -> bool {
    (matches!(job["mode"].as_str(), Some("work" | "team"))
        || (job["mode"] == "auto" && job["autoEdit"] == true))
        && consensus_command(job["prompt"].as_str().unwrap_or_default()).is_none()
}

pub(super) fn configure_run(room: &mut Value, id: &str) -> Result<()> {
    let job = room["nativeAutomations"]
        .as_array()
        .and_then(|rows| rows.iter().find(|j| j["id"] == id))
        .ok_or("INVALID_INPUT")?;
    let Some(mode) = job["mode"].as_str() else {
        return Ok(());
    };
    let command = consensus_command(field(job, "prompt", 16000)?);
    let preset = command
        .map(|(p, _)| p)
        .or_else(|| (mode == "consensus").then_some("general"));
    let mode = if preset.is_some() {
        "consensus"
    } else if matches!(mode, "auto" | "discuss" | "work" | "team") {
        mode
    } else {
        return Err("INVALID_INPUT");
    };
    let write = writes(job);
    if write && !approved(room, job) {
        return Err("AUTOMATION_READ_ONLY");
    }
    let enabled = room["enabledAgents"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mode = mode.to_owned();
    let n = &mut room["nativeRun"];
    let pool = n["pool"]
        .as_array()
        .ok_or("INVALID_AGENTS")?
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|a| matches!(*a, "codex" | "claude") || (write && *a == "anti"))
                .map(str::to_owned)
                .ok_or("INVALID_AGENTS")
        })
        .collect::<Result<Vec<_>>>()?;
    // Changes to the room may revoke providers, but cannot add one to a job.
    if !enabled.is_empty()
        && pool
            .iter()
            .any(|p| !enabled.iter().any(|a| a == p.as_str()))
    {
        return Err("INVALID_AGENTS");
    }
    n["routeByHistory"] = json!(false);
    if mode == "auto" {
        // Reuse the classic coordinator without exposing room history,
        // resumable tasks, pending plans or any ability to approve edits.
        n["mayEdit"] = json!(write);
        n["deciding"] = json!(true);
        n["requestedMode"] = json!("auto");
    }
    n["classic"] = json!(true);
    n["write"] = json!(write);
    if write && pool.len() > 1 {
        n["discover"] = json!(true);
    }
    n["mode"] = json!(if mode == "auto" { "discuss" } else { &mode });
    n["preset"] = json!(preset);
    n["coordinator"] = json!(pool.first().ok_or("INVALID_AGENTS")?);
    classic::workflow::schedule(n, &pool)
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
    if let Some(mode) = job["mode"].as_str() {
        if !matches!(mode, "auto" | "discuss" | "consensus" | "work" | "team") {
            return Err("INVALID_INPUT");
        }
        if writes(job) {
            if !job["classicGrant"].is_string() || !job["providers"].is_array() {
                return Err("AUTOMATION_READ_ONLY");
            }
            body["agents"] = job["providers"].clone();
            body["write"] = json!(true);
        }
        let command = consensus_command(field(job, "prompt", 16000)?);
        if mode == "consensus" || command.is_some() {
            if job["provider"] != "auto" {
                return Err("INVALID_AGENTS");
            }
            body["agents"] = json!(["codex", "claude"]);
            if let Some((_, text)) = command {
                body["text"] = json!(text);
            }
        }
    }
    Ok(body)
}

pub(super) enum Trigger {
    Manual,
    ClassicManual,
    Scheduled(i64),
}

impl Studio {
    pub(crate) fn set_shared(&mut self, mut rooms: Vec<String>) {
        rooms.sort_unstable();
        rooms.dedup();
        if self.shared_rooms != rooms {
            // An unsent private prompt must not be revived by unpairing later.
            // Its proof is process-local and cannot survive store reopening.
            for r in self.data["rooms"].as_array_mut().into_iter().flatten() {
                if rooms.iter().any(|id| r["id"] == id.as_str()) {
                    if let Some(run) = r.get_mut("nativeRun").and_then(Value::as_object_mut) {
                        run.shift_remove("nativeResumeRequest");
                    }
                }
            }
            self.shared_rooms = rooms;
            self.changed();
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
        let run = &room["nativeRun"];
        let Some(id) = run["automationId"].as_str() else {
            return Ok(());
        };
        if !run["mcp"].is_null()
            || run["isolated"] == true
            || [
                "nativeAccess",
                "computerUse",
                "verifyCommand",
                "selectedWorktree",
            ]
            .iter()
            .any(|k| !run[*k].is_null())
        {
            return Err("AUTOMATION_READ_ONLY");
        }
        let write = run["write"] == true
            || run["steps"]
                .as_array()
                .is_some_and(|steps| steps.iter().any(|st| st["write"] == true));
        if write {
            let job = room["nativeAutomations"]
                .as_array()
                .and_then(|rows| rows.iter().find(|j| j["id"] == id))
                .ok_or("AUTOMATION_NOT_FOUND")?;
            let pool = job["providers"].as_array().ok_or("INVALID_AGENTS")?;
            if !self.edits
                || !writes(job)
                || !approved(room, job)
                || room["workspace"].as_str() != self.project.to_str()
                || job["prompt"] != run["text"]
                || (job["mode"] != run["mode"]
                    && !(job["mode"] == "auto"
                        && job["autoEdit"] == true
                        && run["requestedMode"] == "auto"
                        && (matches!(run["mode"].as_str(), Some("work" | "team"))
                            || run["deciding"] == true)))
                || run["pool"].as_array().is_none_or(|agents| {
                    agents.iter().any(|a| {
                        !pool.contains(a)
                            || a.as_str()
                                .is_none_or(|p| job["profiles"][p] != run["profiles"][p])
                    })
                })
                || run["steps"]
                    .as_array()
                    .is_none_or(|steps| steps.iter().any(|st| !pool.contains(&st["agent"])))
            {
                return Err("AUTOMATION_READ_ONLY");
            }
        }
        Ok(())
    }

    pub(super) fn stage_classic_job(
        &self,
        r: &mut Value,
        body: &Value,
        mode: &str,
        enabled: bool,
        providers: &[&str],
        history: Option<&Value>,
    ) -> Result<Value> {
        let current = scope(&self.file, &self.project)?;
        if r["nativeScheduleScope"].is_string() && r["nativeScheduleScope"] != current {
            return Err("WRONG_PROJECT");
        }
        let at = clock();
        let mut job = create(body, at)?;
        if mode == "auto-edit" {
            if !self.edits || r["workspace"].as_str() != self.project.to_str() {
                return Err("AUTOMATION_READ_ONLY");
            }
            job["mode"] = json!("auto");
            if consensus_command(field(&job, "prompt", 16000)?).is_none() {
                job["autoEdit"] = json!(true);
            }
        } else {
            job["mode"] = json!(mode);
        }
        if enabled {
            job["nextAt"] = json!(next_at(&job, at)?);
        } else {
            job["enabled"] = json!(false);
            job["nextAt"] = Value::Null;
        }
        let id = job["id"].clone();
        r["nativeScheduleScope"] = json!(current);
        if writes(&job) {
            if !self.edits
                || r["workspace"].as_str() != self.project.to_str()
                || providers.is_empty()
            {
                return Err("EDIT_DISABLED");
            }
            let mut providers = providers.to_vec();
            if job["mode"] == "auto" {
                // The coordinator is always read-only, including on a run
                // where a later subtask may edit files.
                providers.retain(|a| matches!(*a, "codex" | "claude"));
                if providers.is_empty() {
                    return Err("INVALID_AGENTS");
                }
            }
            providers.sort_by_key(|p| *p != preference(r));
            job["providers"] = json!(providers);
        }
        if let Some(history) = history {
            for k in [
                "runCount",
                "lastRunSlot",
                "lastRunAt",
                "lastStatus",
                "createdAt",
            ] {
                job["previous"][k] = history[k].clone();
            }
            job["runCount"] = json!(history["runCount"].as_u64().unwrap_or_default());
            job["lastStatus"] = history["lastStatus"].clone();
        }
        job["classicGrant"] = json!(approval(r, &job));
        if r["nativeAutomations"].is_null() {
            r["nativeAutomations"] = json!([]);
        }
        r["nativeAutomations"]
            .as_array_mut()
            .filter(|rows| rows.len() < 12)
            .ok_or("BUSY")?
            .push(job);
        Ok(id)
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
                return self.launch_job(shared, next, id, key, Trigger::Manual);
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

    fn job_busy(&self, id: &str, job: &Value) -> bool {
        self.admit(id, writes(job), None) == Err("BUSY")
    }

    fn job_blocked(
        &self,
        id: &str,
        room: &Value,
        job: &Value,
        reviewed: bool,
    ) -> Option<&'static str> {
        let run = &room["nativeRun"];
        if !scope(&self.file, &self.project).is_ok_and(|s| room["nativeScheduleScope"] == s)
            || (job["classicGrant"].is_string() && !reviewed)
            || (writes(job)
                && (!reviewed
                    || !self.edits
                    || room["workspace"].as_str() != self.project.to_str()))
        {
            Some("scope")
        } else if room["demo"] == true || (self.remote_room(room) && !reviewed) {
            Some("remote")
        } else if self.job_busy(id, job) {
            Some("busy")
        } else if (!run.is_null()
            && run["status"] != "done"
            && !(reviewed
                && room["acknowledgedFailureRunId"].is_string()
                && room["acknowledgedFailureRunId"] == run["id"]))
            || (reviewed && room["plan"]["status"] == "pending")
        {
            Some("held")
        } else {
            None
        }
    }
    // The first sweep, like Node's setInterval, follows a full period.
    // Skip expired ticks after wake. current_slot checks only the open slot.
    pub(crate) fn classic_timer() -> tokio::time::Interval {
        let period = std::time::Duration::from_secs(30);
        let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        timer
    }

    pub(crate) fn tick(shared: &Shared, ephemeral_host: bool) -> Result<()> {
        Self::tick_jobs(shared, ephemeral_host, false)
    }

    pub(crate) fn tick_classic(shared: &Shared, ephemeral_host: bool) -> Result<()> {
        Self::tick_jobs(shared, ephemeral_host, true)
    }

    fn tick_jobs(shared: &Shared, ephemeral_host: bool, classic_sweep: bool) -> Result<()> {
        if disabled() {
            return Ok(());
        }
        let mut s = shared.lock().map_err(|_| "STATE")?;
        if s.retry_persistence().is_err() || s.recovery.available_permits() == 0 {
            return Ok(());
        }
        if !classic_sweep {
            classic::projects::tick_followups(&mut s, shared)?;
        }
        if ephemeral_host || std::env::var_os("PORT").is_some_and(|v| v == "0") {
            return Ok(());
        }
        let now = clock();
        let mut due = Vec::new();
        'rooms: for room in s.data["rooms"].as_array().ok_or("INVALID_STORE")? {
            let Some(id) = room["id"].as_str() else {
                continue;
            };
            for job in room["nativeAutomations"].as_array().into_iter().flatten() {
                let Some(key) = job["id"].as_str() else {
                    continue;
                };
                if job["mode"].is_string() != classic_sweep
                    || job["enabled"] != true
                    || job["nextAt"].as_i64().is_none_or(|ms| ms > now)
                    || (approved(room, job)
                        && current_slot(job, now).is_some()
                        && s.job_busy(id, job))
                {
                    continue;
                }
                due.push((id.to_owned(), key.to_owned()));
                // Only classic schedules require a full room sweep. The
                // native one-shot queue has an independent one-second timer.
                if !classic_sweep {
                    break 'rooms;
                }
            }
        }
        let mut error = None;
        for (id, key) in due {
            // launch_job rechecks permissions and room activity after each
            // preceding claim. One invalid schedule cannot starve other rooms.
            let next = s.data.clone();
            if let Err(e) = s.launch_job(shared, next, &id, &key, Trigger::Scheduled(now)) {
                error.get_or_insert(e);
                if s.fault {
                    break;
                }
            }
        }
        error.map_or(Ok(()), Err)
    }

    pub(super) fn launch_job(
        &mut self,
        shared: &Shared,
        mut next: Value,
        id: &str,
        key: &str,
        trigger: Trigger,
    ) -> Result<Value> {
        let deadline = match trigger {
            Trigger::Scheduled(at) => Some(at),
            _ => None,
        };
        let room = find(&mut next, id)?;
        let job = room["nativeAutomations"]
            .as_array()
            .and_then(|jobs| jobs.iter().find(|j| j["id"] == key))
            .ok_or("INVALID_INPUT")?;
        let reviewed = approved(room, job);
        if writes(job) && matches!(trigger, Trigger::Manual) {
            return Err("AUTOMATION_READ_ONLY");
        }
        let blocked = self.job_blocked(id, room, job, reviewed);
        let job = lookup(room, key)?;
        // A local “run now” does not toggle the timer. Never re-arm a native
        // once-only grant or relax the dedicated native API's enable check.
        let manual_override = matches!(trigger, Trigger::ClassicManual)
            && job["mode"].is_string()
            && job["schedule"] != "once";
        if job["enabled"] != true && !manual_override {
            return Err("INVALID_INPUT");
        }
        if let Some(at) = deadline {
            let due = job["nextAt"].as_i64().ok_or("INVALID_INPUT")?;
            let current = current_slot(job, at);
            // Busy classic jobs remain eligible within the same clock minute
            // or interval bucket. A later bucket never replays an earlier one.
            if reviewed && current.is_some() && blocked == Some("busy") {
                return Ok(json!({"waiting":true}));
            }
            advance(job, at);
            if current.is_some_and(|start| start > due) {
                job["skippedAt"] = json!(due);
                job["skipReason"] = json!("missed");
            }
            if let Some(reason) = blocked.or_else(|| current.is_none().then_some("missed")) {
                if reason == "scope" {
                    job["enabled"] = json!(false);
                    job["nextAt"] = Value::Null;
                }
                job["skippedAt"] = json!(current.unwrap_or(due));
                job["skipReason"] = json!(reason);
                self.commit(next)?;
                return Ok(json!({"skipped":true}));
            }
        } else if blocked.is_some() {
            return Err("BUSY");
        }
        let body = request(job);
        if let Some(at) = deadline {
            job["lastScheduledAt"] = json!(at);
        }
        job["lastAt"] = json!(clock());
        job["runCount"] = json!(
            job["runCount"]
                .as_u64()
                .unwrap_or_default()
                .saturating_add(1)
        );
        if job["schedule"] == "once" {
            job["enabled"] = json!(false);
            job["nextAt"] = Value::Null;
        }
        let result = body.and_then(|body| {
            self.enqueue(shared, next, id, "message", body, Origin::Schedule(key))
        });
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
    #[tokio::test(flavor = "current_thread")]
    async fn classic_timer_waits_thirty_seconds_and_skips_missed_ticks() {
        let mut tick = Studio::classic_timer();
        assert_eq!(tick.period(), std::time::Duration::from_secs(30));
        assert_eq!(
            tick.missed_tick_behavior(),
            tokio::time::MissedTickBehavior::Skip
        );
        tokio::select! {
            biased;
            _ = tick.tick() => panic!("an immediate startup sweep would replay a missed slot"),
            _ = std::future::ready(()) => (),
        }
    }

    #[test]
    fn one_classic_sweep_visits_every_room_without_running_a_busy_or_held_job() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let app = Studio::open(&dir.path().join("data"), &project, false, None).unwrap();
        for name in ["busy", "held1", "held2"] {
            Studio::change(&app, "/api/rooms", json!({"name":name})).unwrap();
        }
        let busy;
        {
            let mut s = app.lock().unwrap();
            let mut next = s.data.clone();
            let rooms = next["rooms"].as_array_mut().unwrap();
            busy = rooms[0]["id"].as_str().unwrap().to_owned();
            for room in rooms {
                room["workspace"] = json!(s.project);
                room["enabledAgents"] = json!(["claude"]);
                room["plan"] = json!({"status":"pending"});
                let body = json!({"name":"review","prompt":"read","schedule":"interval:5m","offsetMinutes":0,
                    "provider":"claude","confirmed":true});
                s.stage_classic_job(room, &body, "discuss", true, &["claude"], None)
                    .unwrap();
                room["nativeAutomations"][0]["nextAt"] = json!(clock() - 5 * MINUTE);
            }
            s.commit(next).unwrap();
            let (stop, _) = watch::channel(false);
            s.active.insert(busy.clone(), Live::new(stop));
        }
        Studio::tick(&app, false).unwrap();
        Studio::tick_classic(&app, true).unwrap();
        assert!(
            app.lock().unwrap().data["rooms"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["nativeAutomations"][0]["skipReason"].is_null())
        );
        Studio::tick_classic(&app, false).unwrap();
        let s = app.lock().unwrap();
        for r in s.data["rooms"].as_array().unwrap() {
            let job = &r["nativeAutomations"][0];
            if r["id"] == busy {
                assert!(job["skipReason"].is_null());
            } else {
                assert_eq!(job["skipReason"], "held");
            }
            assert!(r["nativeRun"].is_null());
        }
    }

    #[test]
    fn only_a_job_approved_for_the_same_folders_follows_them_to_new_names() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let [store, project] = ["store", "project"].map(|name| base.join(name));
        let [new_store, new_project] = ["new store", "new project"].map(|name| base.join(name));
        fs::create_dir(&store).unwrap();
        fs::create_dir(&project).unwrap();
        let mut room = json!({"id":"r","workspace":project,
            "nativeScheduleScope":scope(&store.join("file"), &project).unwrap(),
            "nativeAutomations":[{"id":"a","mode":"work"},{"id":"b","mode":"work","classicGrant":"x"}]});
        let grant = approval(&room, &room["nativeAutomations"][0]);
        room["nativeAutomations"][0]["classicGrant"] = json!(grant);
        fs::rename(&store, &new_store).unwrap();
        fs::rename(&project, &new_project).unwrap();
        let (old, new) = ([&*store, &*project], [&*new_store, &*new_project]);

        let mut copied = room.clone();
        copied["nativeScheduleScope"] = json!("of another store");
        rebind(&mut copied, old, new).unwrap();
        assert_eq!(copied["nativeScheduleScope"], "of another store");
        assert!(!approved(&copied, &copied["nativeAutomations"][0]));

        rebind(&mut room, old, new).unwrap();
        assert_eq!(room["workspace"], json!(new_project));
        let current = scope(&new_store.join("file"), &new_project).unwrap();
        assert_eq!(room["nativeScheduleScope"], current);
        assert!(approved(&room, &room["nativeAutomations"][0]));
        assert!(!approved(&room, &room["nativeAutomations"][1]));
        reopen(&mut room, &new_store.join("file"), &new_project).unwrap();
        assert_eq!(room["nativeAutomations"].as_array().unwrap().len(), 2);
        fs::remove_dir(&new_project).unwrap();
        reopen(&mut room, &new_store.join("file"), &new_project).unwrap();
        assert_eq!(room["nativeAutomations"].as_array().unwrap().len(), 2);
    }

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
        Studio::tick(&app, true).unwrap();
        assert!(
            app.lock().unwrap().data["rooms"][0]["nativeAutomations"][0]["skipReason"].is_null()
        );
        Studio::tick(&app, false).unwrap();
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
    fn locally_registered_classic_schedules_survive_sharing_and_detach_without_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let app = Studio::open(&dir.path().join("data"), &project, true, None).unwrap();
        let mut s = app.lock().unwrap();
        let mut room = json!({"id":"r","workspace":s.project,"enabledAgents":["claude"]});
        let body = json!({"name":"update","prompt":"edit","schedule":"hourly","offsetMinutes":0,
            "provider":"claude","confirmed":true});
        s.stage_classic_job(&mut room, &body, "work", true, &["claude"], None)
            .unwrap();
        s.set_shared(vec!["r".into()]);
        let job = &room["nativeAutomations"][0];
        assert_eq!(s.job_blocked("r", &room, job, approved(&room, job)), None);
        let (stop, _) = watch::channel(false);
        s.active.insert("r".into(), Live::new(stop));
        assert_eq!(
            s.job_blocked("r", &room, job, approved(&room, job)),
            Some("busy")
        );
        s.active.remove("r");
        room["nativeScheduleScope"] = json!("old store");
        reopen(&mut room, &s.file, &s.project).unwrap();
        assert_eq!(room["nativeAutomations"], json!([]));
        assert_eq!(room["automations"][0]["enabled"], false);
        assert_eq!(room["automations"][0]["wasEnabled"], true);
        assert!(room["automations"][0]["classicGrant"].is_null());
        assert_eq!(room["automations"][0]["mode"], "work");
    }

    #[test]
    fn looking_at_a_failed_run_does_not_release_the_job_that_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let app = Studio::open(&dir.path().join("data"), &project, true, None).unwrap();
        let s = app.lock().unwrap();
        let mut room = json!({"id":"r","workspace":s.project,"enabledAgents":["claude"]});
        let body = json!({"name":"update","prompt":"edit","schedule":"hourly","offsetMinutes":0,
            "provider":"claude","confirmed":true});
        s.stage_classic_job(&mut room, &body, "work", true, &["claude"], None)
            .unwrap();
        room["nativeRun"] = json!({"id":"run","status":"failed"});
        let blocked = |room: &Value| {
            let job = &room["nativeAutomations"][0];
            s.job_blocked("r", room, job, approved(room, job))
        };
        assert_eq!(blocked(&room), Some("held"));
        room["seenRunId"] = json!("run");
        assert_eq!(blocked(&room), Some("held"));
        room["acknowledgedFailureRunId"] = json!("run");
        assert_eq!(blocked(&room), None);
    }

    #[test]
    fn classic_jobs_cannot_reenable_a_revoked_provider_or_schedule_a_writer() {
        let mut job = json!({"id":"job","provider":"auto","prompt":"/arch Review","mode":"auto","write":true,"mcp":"other"});
        let body = request(&job).unwrap();
        assert_eq!(body["text"], "Review");
        assert_eq!(body["agents"], json!(["codex", "claude"]));
        assert!(body["write"].is_null() && body["mcp"].is_null());
        let mut r = json!({"enabledAgents":["codex"],"nativeAutomations":[job],"nativeRun":{"pool":body["agents"]}});
        assert_eq!(configure_run(&mut r, "job"), Err("INVALID_AGENTS"));
        r["enabledAgents"] = body["agents"].clone();
        configure_run(&mut r, "job").unwrap();
        assert_eq!(r["nativeRun"]["preset"], "architecture");
        let steps = r["nativeRun"]["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 5);
        assert!(steps.iter().all(|st| st["write"] == false));
        job["mode"] = json!("work");
        job["prompt"] = json!("Edit");
        assert_eq!(request(&job), Err("AUTOMATION_READ_ONLY"));
    }

    #[test]
    fn classic_intervals_align_to_utc_slots_without_replaying_the_current_slot() {
        let mut job = json!({"schedule":"interval:15m","mode":"discuss","offsetMinutes":330});
        assert_eq!(next_at(&job, 8 * MINUTE), Ok(Some(15 * MINUTE)));
        assert_eq!(next_at(&job, 15 * MINUTE), Ok(Some(30 * MINUTE)));
        advance(&mut job, 91 * MINUTE);
        assert_eq!(job["nextAt"], 105 * MINUTE);
        job["mode"] = Value::Null;
        assert_eq!(next_at(&job, 8 * MINUTE), Ok(Some(23 * MINUTE)));
    }

    #[test]
    fn current_slot_covers_an_interval_but_only_one_calendar_minute_and_never_replays() {
        let mut job = json!({"classicGrant":"bound","schedule":"interval:15m","mode":"team","offsetMinutes":0,"nextAt":15*MINUTE});
        assert_eq!(current_slot(&job, 29 * MINUTE), Some(15 * MINUTE));
        assert_eq!(current_slot(&job, 91 * MINUTE), Some(90 * MINUTE));
        job["lastScheduledAt"] = json!(91 * MINUTE);
        assert_eq!(current_slot(&job, 94 * MINUTE), None);
        job["nextAt"] = json!(2 * HOUR);
        job["schedule"] = json!("hourly");
        assert_eq!(current_slot(&job, 2 * HOUR + 59_999), Some(2 * HOUR));
        assert_eq!(current_slot(&job, 2 * HOUR + MINUTE), None);
        assert_eq!(current_slot(&job, 4 * HOUR), Some(4 * HOUR));
    }

    #[test]
    fn automatic_write_is_bound_to_a_fresh_grant_and_a_read_only_decision() {
        let mut r = json!({"id":"r","workspace":"/project","nativeScheduleScope":"bound",
            "enabledAgents":["claude"],"nativeRun":{"pool":["claude"]}});
        let mut job = json!({"id":"j","name":"갱신","prompt":"문서를 수정해 줘","mode":"auto",
            "schedule":"manual","provider":"claude","profiles":{},"providers":["claude"]});
        job["classicGrant"] = json!(approval(&r, &job));
        assert_ne!(request(&job).unwrap()["write"], true);
        job["autoEdit"] = json!(true);
        assert!(!approved(&r, &job));
        job["classicGrant"] = json!(approval(&r, &job));
        assert_eq!(request(&job).unwrap()["write"], true);
        r["nativeAutomations"] = json!([job]);
        configure_run(&mut r, "j").unwrap();
        assert_eq!(r["nativeRun"]["write"], true);
        assert_eq!(r["nativeRun"]["steps"][0]["role"], "decide");
        assert_eq!(r["nativeRun"]["steps"][0]["write"], false);
        assert!(r["nativeRun"]["resumable"].is_null());
        for prompt in [
            "나머지도 앞과 같은 방식으로 부탁해",
            "Die zweite Datei auch, bitte.",
        ] {
            job["prompt"] = json!(prompt);
            assert!(writes(&job));
            assert!(!approved(&r, &job));
        }
        for prompt in [
            "계획만 작성해 줘",
            "내용을 수정해도 돼?",
            "수정하지 말고 검토만 해 줘",
            "review only",
            "/review 문서 수정",
        ] {
            job["prompt"] = json!(prompt);
            // The saved edit ceiling never changes with the wording, and
            // changing the actual prompt invalidates the original grant.
            assert_eq!(writes(&job), !prompt.starts_with('/'), "{prompt}");
            assert!(!approved(&r, &job));
        }
        job["prompt"] = json!("문서를 수정해 줘");
        for mode in ["discuss", "consensus"] {
            job["mode"] = json!(mode);
            assert!(!writes(&job));
        }
        let detached = classic::projects::detached_jobs(&r);
        assert!(detached[0]["autoEdit"].is_null());
    }

    #[test]
    fn manual_or_changed_instructions_never_obtain_automatic_editing_grants() {
        let mut r = json!({"id":"r","workspace":"/project","nativeScheduleScope":"a","enabledAgents":["codex","claude"],
            "nativeRun":{"pool":["codex","claude"]}});
        let mut job = json!({"id":"j","mode":"team","name":"Daily","prompt":"edit","schedule":"manual","provider":"auto",
            "providers":["codex","claude"],"profiles":{}});
        job["classicGrant"] = json!(approval(&r, &job));
        assert!(approved(&r, &job));
        assert_eq!(request(&job).unwrap()["write"], true);
        r["nativeAutomations"] = json!([job]);
        configure_run(&mut r, "j").unwrap();
        assert_eq!(r["nativeRun"]["mode"], "team");
        assert_eq!(r["nativeRun"]["steps"][0]["stepId"], "consult-claude");
        r["nativeAutomations"][0]["prompt"] = json!("changed");
        assert_eq!(configure_run(&mut r, "j"), Err("AUTOMATION_READ_ONLY"));
        r["nativeAutomations"][0]["mode"] = json!("auto");
        r["nativeRun"] = json!({"pool":["codex","claude"]});
        configure_run(&mut r, "j").unwrap();
        assert_eq!(r["nativeRun"]["steps"][0]["role"], "decide");
        assert_eq!(r["nativeRun"]["write"], false);
        assert!(r["nativeRun"]["resumable"].is_null());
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
