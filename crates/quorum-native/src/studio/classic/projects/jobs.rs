use super::*;
use crate::studio::automation::{Trigger, consensus_command};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn instant(v: &Value) -> String {
    v.as_i64()
        .and_then(|n| OffsetDateTime::from_unix_timestamp_nanos(n as i128 * 1_000_000).ok())
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}
fn last_slot(job: &Value) -> String {
    let Some(ms) = job["lastScheduledAt"].as_i64() else {
        return text(&job["previous"]["lastRunSlot"]).to_owned();
    };
    let spec = text(&job["schedule"]);
    if let Some(minutes) = spec
        .strip_prefix("interval:")
        .and_then(|v| v.strip_suffix('m'))
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|m| (5..=1440).contains(m))
    {
        return format!("int-{}", ms.div_euclid(minutes * 60_000));
    }
    let offset = job["offsetMinutes"].as_i64().unwrap_or(0).clamp(-840, 840);
    let date = instant(&json!(ms.saturating_add(offset * 60_000)));
    date.chars()
        .take(if spec == "hourly" { 13 } else { 10 })
        .collect()
}
// Use a separate namespace even when an untrusted original id happens to
// match a native job. An edited or moved template invalidates stale forms.
fn visible_job(j: &Value) -> bool {
    j.is_object()
        && j["private"] != true
        && j["hidden"] != true
        && j["internal"] != true
        && j["author"] != "mail"
}
fn imported(room: &Value) -> impl Iterator<Item = (usize, String, &Value)> {
    arr(&room["automations"])
        .iter()
        .enumerate()
        .filter(|(_, j)| visible_job(j))
        .map(|(i, j)| {
            let hash = digest(&json!([room["id"], room["workspace"], i, j]));
            (i, format!("legacy-{}", &hash[..48]), j)
        })
}

fn remove_imported(next: &mut Value, room: &str, key: &str) -> Result<()> {
    let r = find(next, room)?;
    let index = imported(r)
        .find(|(_, id, _)| id == key)
        .map(|(i, _, _)| i)
        .ok_or("AUTOMATION_NOT_FOUND")?;
    r["automations"]
        .as_array_mut()
        .ok_or("INVALID_STORE")?
        .remove(index);
    Ok(())
}

fn native(job: &Value) -> Value {
    let time = |key: &str, fallback: &str| {
        if job[key].is_number() {
            instant(&job[key])
        } else {
            text(&job["previous"][fallback]).to_owned()
        }
    };
    let mut view = json!({
        "id":job["id"],"name":job["name"],"prompt":job["prompt"],"mode":job["mode"].as_str().unwrap_or("auto"),
        "schedule":job["schedule"],"enabled":job["enabled"]==true,
        "createdAt":job["previous"]["createdAt"].as_str().map_or_else(||instant(&job["createdAt"]),String::from),
        "lastRunAt":time("lastAt","lastRunAt"),"lastRunSlot":last_slot(job),"lastStatus":text(&job["lastStatus"]),"runCount":num(&job["runCount"])
    });
    if job["autoEdit"] == true && job["mode"] == "auto" {
        view["autoEdit"] = json!(true);
    }
    if job["skippedAt"].is_number() && job["skippedAt"].as_i64() > job["lastAt"].as_i64() {
        view["skippedAt"] = json!(instant(&job["skippedAt"]));
        view["skipReason"] = job["skipReason"].clone();
    }
    view
}

pub(crate) fn detached_jobs(room: &Value) -> Vec<Value> {
    arr(&room["nativeAutomations"])
        .iter()
        .filter(|job| visible_job(job) && job["mode"].is_string())
        .map(|job| {
            let mut view = native(job);
            if let Some(fields) = view.as_object_mut() {
                fields.shift_remove("autoEdit");
            }
            view["wasEnabled"] = view["enabled"].clone();
            view["enabled"] = json!(false);
            view
        })
        .collect()
}

pub(crate) fn automations(room: &Value) -> Value {
    let native = arr(&room["nativeAutomations"])
        .iter()
        .filter(|job| visible_job(job))
        .map(native);
    let templates=imported(room).map(|(_,id,j)| {
        let field=|key:&str,limit|text(&j[key]).chars().take(limit).collect::<String>();
        json!({"id":id,"imported":true,"requiresApproval":true,"enabled":false,"wasEnabled":j["wasEnabled"]==true,
            "name":field("name",60),"prompt":field("prompt",4000),"mode":field("mode",16),"schedule":field("schedule",32),
            "createdAt":field("createdAt",40),"lastRunAt":field("lastRunAt",40),"lastRunSlot":field("lastRunSlot",40),
            "lastStatus":field("lastStatus",32),"runCount":num(&j["runCount"])})
    });
    Value::Array(native.chain(templates).collect())
}
fn stage(
    s: &Studio,
    r: &mut Value,
    body: &Value,
    write_confirmed: bool,
    history: Option<&Value>,
) -> Result<Value> {
    let name = text(&body["name"])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect::<String>();
    let prompt = text(&body["prompt"])
        .trim()
        .chars()
        .take(4000)
        .collect::<String>();
    let mode = match text(&body["mode"]) {
        "auto" | "" => "auto",
        "discuss" => "discuss",
        "consensus" => "consensus",
        mode @ ("work" | "team") => {
            if !s.edits || r["workspace"].as_str() != s.project.to_str() || !write_confirmed {
                return Err("AUTOMATION_READ_ONLY");
            }
            mode
        }
        _ => return Err("INVALID_INPUT"),
    };
    // Batch reactivation and legacy templates never import editing
    // authority. A fresh registration needs both the option and confirmation.
    let mode = if body["autoEdit"] == true {
        if mode != "auto"
            || !write_confirmed
            || history.is_some()
            || !s.edits
            || r["workspace"].as_str() != s.project.to_str()
        {
            return Err("AUTOMATION_READ_ONLY");
        }
        "auto-edit"
    } else {
        mode
    };
    let mut schedule = text(&body["schedule"]).trim().to_ascii_lowercase();
    if let Some(interval) = schedule
        .strip_prefix("interval:")
        .and_then(|s| s.strip_suffix('m'))
        .filter(|s| s.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|s| s.parse::<u32>().ok())
    {
        schedule = format!("interval:{interval}m");
    }
    if schedule == "once" {
        return Err("INVALID_INPUT");
    }
    let pool = enabled(r);
    let provider = match (pool.contains(&"codex"), pool.contains(&"claude")) {
        (true, true) => "auto",
        (true, false) => "codex",
        (false, true) => "claude",
        _ if matches!(mode, "work" | "team")
            && consensus_command(&prompt).is_none()
            && pool.contains(&"anti") =>
        {
            "auto"
        }
        _ => return Err("INVALID_AGENTS"),
    };
    if (mode == "consensus" || consensus_command(&prompt).is_some()) && provider != "auto" {
        return Err("INVALID_AGENTS");
    }
    let input = json!({"name":name,"prompt":prompt,"schedule":if schedule.is_empty(){"manual"}else{&schedule},
            "offsetMinutes":reports::offset().whole_minutes(),"provider":provider,"profiles":crate::profiles::active()?,"confirmed":true});
    s.stage_classic_job(r, &input, mode, body["enabled"] != false, &pool, history)
}

// The client reviews the projected entries and submits opaque, content-bound
// keys. Resolve every key before removing anything (keys include the index).
// A stale form, disabled template or invalid mode aborts the entire transaction.
fn reactivate(s: &Studio, r: &mut Value, body: &Value) -> Result<Vec<Value>> {
    let ids = arr(&body["ids"]);
    if body["confirmed"] != true || ids.is_empty() || ids.len() > 12 {
        return Err("AUTOMATION_APPROVAL_REQUIRED");
    }
    let mut positions = BTreeSet::new();
    let mut selected = Vec::new();
    let view = automations(r);
    for key in ids {
        let (i, _, original) = imported(r)
            .find(|(_, id, _)| key == id.as_str())
            .ok_or("AUTOMATION_NOT_FOUND")?;
        if !positions.insert(i) || original["wasEnabled"] != true {
            return Err("AUTOMATION_APPROVAL_REQUIRED");
        }
        let mut row = arr(&view)
            .iter()
            .find(|v| v["imported"] == true && v["id"] == *key)
            .ok_or("AUTOMATION_NOT_FOUND")?
            .clone();
        if ["mode", "prompt", "schedule", "name"]
            .iter()
            .any(|k| row[*k] != original[*k] || text(&row[*k]).trim().is_empty())
        {
            return Err("INVALID_INPUT");
        }
        row["enabled"] = json!(true);
        selected.push(row);
    }
    let mut activated = vec![];
    for row in selected {
        activated.push(stage(
            s,
            r,
            &row,
            body["writeConfirmed"] == true,
            Some(&row),
        )?);
    }
    let list = r["automations"].as_array_mut().ok_or("INVALID_STORE")?;
    for i in positions.into_iter().rev() {
        list.remove(i);
    }
    Ok(activated)
}

pub(super) fn handle(c: &Call<'_>) -> Result<Value> {
    let shared = &c.entry.app;
    let mut s = shared.lock().map_err(|_| "STATE")?;
    let r = get(&s.data, c.room)?;
    if c.method == "GET" && c.action == "automations" {
        let editable = s.edits && r["workspace"].as_str() == s.project.to_str();
        return Ok(
            json!({"automations":automations(r),"readOnly":!editable,"canReactivate":true,"canAutoEdit":editable}),
        );
    }
    if c.method != "POST" {
        return Err("METHOD");
    }
    if r["demo"] == true {
        return Err("INVALID_INPUT");
    }
    if s.recovery.available_permits() == 0 {
        return Err("BUSY");
    }
    let body = c.body;
    let mut next = s.data.clone();
    let key = if c.action == "automations" {
        if body.get("replaceImportedId").is_some() {
            if body["confirmed"] != true
                || !["name", "prompt", "mode", "schedule"]
                    .iter()
                    .all(|k| !text(&body[*k]).trim().is_empty())
            {
                return Err("AUTOMATION_APPROVAL_REQUIRED");
            }
            // Only fresh fields from the review form are used. Creation
            // validates them before committing both changes atomically.
            remove_imported(&mut next, c.room, field(body, "replaceImportedId", 64)?)?;
        }
        let key = stage(
            &s,
            find(&mut next, c.room)?,
            body,
            body["writeConfirmed"] == true,
            None,
        )?;
        s.commit(next)?;
        key
    } else if c.action == "automations/reactivate" {
        let ids = reactivate(&s, find(&mut next, c.room)?, body)?;
        s.commit(next)?;
        return Ok(
            json!({"ok":true,"activated":ids,"room":rooms::view(&s,c.room)?,"automations":automations(get(&s.data,c.room)?)}),
        );
    } else if let Some(key) = c
        .action
        .strip_prefix("automations/")
        .and_then(|s| s.strip_suffix("/trigger"))
    {
        if key.starts_with("legacy-") {
            return Err(if imported(r).any(|(_, id, _)| id == key) {
                "AUTOMATION_APPROVAL_REQUIRED"
            } else {
                "AUTOMATION_NOT_FOUND"
            });
        }
        if !arr(&r["nativeAutomations"]).iter().any(|j| j["id"] == key) {
            return Err("AUTOMATION_NOT_FOUND");
        }
        s.launch_job(shared, next, c.room, key, Trigger::ClassicManual)?;
        json!(key)
    } else {
        if !matches!(c.action, "automations/toggle" | "automations/delete") {
            return Err("UNKNOWN_ROUTE");
        }
        let key = field(body, "id", 64)?.trim();
        if key.starts_with("legacy-") {
            remove_imported(&mut next, c.room, key)?;
            if c.action != "automations/delete" {
                return Err("AUTOMATION_APPROVAL_REQUIRED");
            }
            s.commit(next)?;
            json!(key)
        } else {
            let old = arr(&r["nativeAutomations"])
                .iter()
                .find(|j| j["id"] == key)
                .ok_or("AUTOMATION_NOT_FOUND")?;
            let input = if c.action == "automations/toggle" {
                json!({"action":"enable","id":key,"enabled":body["enabled"].as_bool().unwrap_or(old["enabled"]!=true)})
            } else {
                json!({"action":"delete","id":key,"confirmed":true})
            };
            s.automation(shared, next, c.room, &input)?;
            input["id"].clone()
        }
    };
    let all = automations(get(&s.data, c.room)?);
    let selected = arr(&all).iter().find(|j| j["id"] == key);
    let mut response = json!({"ok":true,"room":rooms::view(&s,c.room)?,"automations":all});
    if let Some(v) = selected {
        response["automation"] = v.clone()
    } else {
        response["deletedId"] = key;
    }
    Ok(response)
}
