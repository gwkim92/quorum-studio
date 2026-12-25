//! Global queries read the open stores and only project fields consumed by
//! the client. Hidden messages and private session metadata stay server-side.
use super::*;
use std::{cell::OnceCell, cmp::Reverse};
use time::{Duration, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

pub(in crate::studio::classic) fn offset() -> UtcOffset {
    // The standalone build has no timezone database. Capture the user's
    // current offset, just as the native schedule dialog does.
    let Ok(out) = std::process::Command::new("/bin/date").arg("+%z").output() else {
        return UtcOffset::UTC;
    };
    let z = String::from_utf8_lossy(&out.stdout);
    let n = z
        .trim()
        .parse::<i32>()
        .unwrap_or_default()
        .clamp(-1400, 1400);
    UtcOffset::from_whole_seconds((n / 100 * 60 + n % 100) * 60).unwrap_or(UtcOffset::UTC)
}
fn at(v: &Value) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text(v), &Rfc3339).ok()
}
fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn clip(s: &str, n: usize) -> String {
    let mut v: String = s.chars().take(n).collect();
    if v.len() < s.len() {
        v.pop();
        v.push('…');
    }
    v
}
fn contains(s: &str, q: &str) -> bool {
    words(s).to_lowercase().contains(q)
}
fn snippet(s: &str, q: &str) -> String {
    let s = words(s);
    let lower = s.to_lowercase();
    let n = lower
        .find(q)
        .map(|i| lower[..i].chars().count())
        .unwrap_or(0)
        .saturating_sub(90);
    if n == 0 {
        return clip(&s, 300);
    }
    clip(&format!("…{}", s.chars().skip(n).collect::<String>()), 300)
}
fn history(r: &Value) -> impl Iterator<Item = &Value> {
    let h = arr(&r["history"]);
    h.iter().chain(
        std::iter::once(current(r))
            .filter(|n| n["id"].is_string() && !active(r) && !h.iter().any(|v| v["id"] == n["id"])),
    )
}
fn status(v: &Value) -> &str {
    if super::super::workflow::blocked(v) {
        "blocked"
    } else if v["status"] == "failed" {
        "error"
    } else {
        text(&v["status"])
    }
}
/// A run that the words lead to. The last one stays in the record until the
/// next begins, and its files and commits are read as they will be put away
/// then. That takes time, so it waits until the run is about to be shown.
struct Found<'a> {
    room: &'a Value,
    run: &'a Value,
    /// The words are in the request or in the name of the session.
    named: bool,
    files: bool,
    commits: bool,
    last: bool,
    whole: OnceCell<Value>,
}
impl<'a> Found<'a> {
    fn new(room: &'a Value, run: &'a Value, matched: bool, q: &str) -> Self {
        let path = |f: &Value| contains(text(&f["path"]), q);
        let n = &room["nativeRun"];
        let own = n["classic"] == true && !active(room) && n["id"] == run["id"];
        let merged = arr(&n["mergedChanges"]["files"]).iter();
        let mut changes = arr(&room["nativeCheckpoints"])
            .iter()
            .flat_map(|c| arr(&c["changes"]))
            .chain(merged);
        let commit = |list: &Value| arr(list).iter().any(|v| is_commit(v, q));
        let (mut files, mut commits) = (
            own && changes.any(path),
            own && commit(&n["facts"]["commits"]),
        );
        let last = files || commits;
        if !last {
            files = super::super::workflow::changed(room, run).any(|s| contains(s, q));
            commits = commit(&run["outcome"]["commits"]);
        }
        Self {
            room,
            run,
            named: matched || contains(request(run), q),
            files,
            commits,
            last,
            whole: OnceCell::new(),
        }
    }
    fn filed(&self) -> &Value {
        if !self.last {
            return self.run;
        }
        let whole = self.whole.get_or_init(|| rooms::run(self.room));
        if whole["id"] == self.run["id"] {
            whole
        } else {
            self.run
        }
    }
    fn row(&self, q: &str) -> Option<Value> {
        let (r, run) = (self.room, self.run);
        let mut paths = Vec::new();
        if self.files {
            let changed = super::super::workflow::changed(r, self.filed());
            let hits = changed.filter(|s| contains(s, q)).take(5);
            paths.extend(hits.map(|s| clip(s, 200)));
        }
        (self.named || !paths.is_empty()).then(|| {
            json!({"roomId":r["id"],"roomName":r["name"],"runId":run["id"],"request":clip(&words(request(run)),300),
                "status":status(run),"mode":text(&run["mode"]),"startedAt":text(&run["startedAt"]),"matchedPaths":paths})
        })
    }
    fn commit_rows(&self, q: &str) -> Vec<Value> {
        let (r, run) = (self.room, self.run);
        let made = arr(&self.filed()["outcome"]["commits"]).iter();
        made.filter(|v| is_commit(v, q))
            .map(|v| {
                json!({"roomId":r["id"],"runId":run["id"],"sha":v["sha"],
                "subject":clip(&words(text(&v["subject"])),300),"at":ended(run)})
            })
            .collect()
    }
}
fn request(run: &Value) -> &str {
    run["request"]
        .as_str()
        .unwrap_or_else(|| text(&run["text"]))
}
fn ended(run: &Value) -> &str {
    run["endedAt"].as_str().unwrap_or(text(&run["startedAt"]))
}
type Rows = Vec<(Option<OffsetDateTime>, Value)>;
/// Add the rows of what was found, the newest first, until so many rows are as
/// new that no further one is shown.
fn add<'a, T>(
    rows: &mut Rows,
    most: usize,
    found: impl Iterator<Item = (&'a str, T)>,
    mut read: impl FnMut(T) -> Vec<Value>,
) {
    let time = |s| OffsetDateTime::parse(s, &Rfc3339).ok();
    let mut found: Vec<_> = found.map(|(at, x)| (time(at), x)).collect();
    found.sort_by_key(|(at, _)| Reverse(*at));
    for (at, x) in found {
        if rows.iter().filter(|(other, _)| *other >= at).count() >= most {
            break;
        }
        rows.extend(read(x).into_iter().map(|row| (at, row)));
    }
}
fn newest(mut rows: Rows, most: usize) -> Vec<Value> {
    rows.sort_by_key(|(at, _)| Reverse(*at));
    rows.into_iter().map(|(_, row)| row).take(most).collect()
}
/// The first characters of the hash, or every word somewhere in the message.
fn is_commit(commit: &Value, q: &str) -> bool {
    let sha = text(&commit["sha"]).to_lowercase();
    let hash = q.len() >= 4 && q.bytes().all(|b| b.is_ascii_hexdigit());
    let subject = text(&commit["subject"]).to_lowercase();
    // The record has the short hash, but a whole one can be pasted.
    hash && (sha.starts_with(q) || sha.len() >= 7 && q.starts_with(&sha))
        || q.split(' ').all(|word| subject.contains(word))
}
fn search(c: &Call<'_>) -> Result<Value> {
    let q = words(&c.param("q"))
        .chars()
        .take(120)
        .collect::<String>()
        .trim()
        .to_lowercase();
    let runs_only = c.path == "/api/runs/search";
    // Only the page of this computer asks for commits. A paired device may
    // send nothing but the words, so its answer has no such list.
    let with_commits = !runs_only && c.param("commits") == "1";
    let mut runs = Rows::new();
    let mut commits = Rows::new();
    let mut rooms = Vec::new();
    let mut messages = Rows::new();
    if !q.is_empty() {
        for p in c.projects.entries()? {
            let s = p.app.lock().map_err(|_| "STATE")?;
            let (mut found, mut said) = (Vec::new(), Vec::new());
            for r in arr(&s.data["rooms"]) {
                let matched = contains(text(&r["name"]), &q);
                if !runs_only
                    && rooms.len() < 12
                    && (matched
                        || r["workspace"] != ""
                            && r["demo"] != true
                            && contains(project(&s.data), &q))
                {
                    rooms.push(rooms::summary(&s, r));
                }
                let own = history(r).filter(|v| v["id"].is_string());
                found.extend(own.map(|run| Found::new(r, run, matched, &q)));
                if runs_only {
                    continue;
                }
                for m in arr(&r["messages"]) {
                    if !m["id"].is_string()
                        || matches!(text(&m["author"]), "system" | "mail")
                        || ["hidden", "internal", "private", "error", "pending"]
                            .iter()
                            .any(|k| m[*k] == true)
                    {
                        continue;
                    }
                    if contains(text(&m["text"]), &q) {
                        said.push((text(&m["at"]), (r, m)));
                    }
                }
            }
            add(&mut messages, 20, said.into_iter(), |(r, m)| {
                vec![
                    json!({"roomId":r["id"],"roomName":r["name"],"messageId":m["id"],
                    "author":m["author"].as_str().unwrap_or("user"),"text":snippet(text(&m["text"]),&q),"at":m["at"]}),
                ]
            });
            let hits = found.iter().filter(|x| x.named || x.files);
            let hits = hits.map(|x| (text(&x.run["startedAt"]), x));
            add(&mut runs, 30, hits, |x| x.row(&q).into_iter().collect());
            // More than one attempt can name the same commit.
            let mut seen = BTreeSet::new();
            let made = found.iter().filter(|x| with_commits && x.commits);
            add(&mut commits, 10, made.map(|x| (ended(x.run), x)), |x| {
                let mut rows = x.commit_rows(&q);
                rows.retain(|v| seen.insert((v["roomId"].to_string(), v["sha"].to_string())));
                rows
            });
        }
    }
    let runs = newest(runs, 30);
    if runs_only {
        return Ok(json!({"results":runs}));
    }
    let messages = newest(messages, 20);
    let mut out = json!({"rooms":rooms,"runs":runs,"messages":messages});
    if with_commits {
        out["commits"] = json!(newest(commits, 10));
    }
    Ok(out)
}

fn inc(v: &mut Value, k: &str) {
    v[k] = json!(num(&v[k]) + 1);
}
fn count() -> Value {
    json!({"runs":0,"done":0,"partial":0,"stopped":0,"blocked":0,"error":0})
}
fn failure<'a>(row: &'a Value, id: &Value) -> &'a str {
    let mut result = "none";
    for m in arr(&row["messages"]).iter().filter(|m| m["runId"] == *id) {
        if let Some(kind) = super::super::workflow::message_kind(m) {
            return kind;
        }
        if m["error"] == true {
            result = "unclassified"
        }
    }
    result
}
#[derive(Default)]
struct Metrics {
    days: BTreeMap<String, Value>,
    totals: Value,
    actions: BTreeMap<String, (Value, Vec<i64>)>,
    agents: BTreeMap<String, Value>,
    causes: BTreeMap<(String, String), u64>,
    retries: usize,
}
impl Metrics {
    fn agent(&mut self, name: &str) -> &mut Value {
        self.agents
            .entry(name.into())
            .or_insert_with(|| json!({"agent":name,"runs":0,"tasks":{}}))
    }
    fn room(&mut self, r: &Value, offset: UtcOffset) {
        let mut runs: Vec<_> = history(r)
            .filter(|v| {
                matches!(
                    status(v),
                    "done" | "stopped" | "partial" | "blocked" | "error"
                )
            })
            .filter_map(|v| Some((at(&v["startedAt"]).or_else(|| at(&v["endedAt"]))?, v)))
            .collect();
        runs.sort_by_key(|(t, _)| *t);
        for (i, (start, run)) in runs.iter().copied().enumerate() {
            let date = start.to_offset(offset).date().to_string();
            let Some(day) = self.days.get_mut(&date) else {
                continue;
            };
            let result = status(run);
            for entry in [day, &mut self.totals] {
                inc(entry, "runs");
                inc(entry, result);
            }
            let action = run["action"]
                .as_str()
                .or(run["mode"].as_str())
                .unwrap_or("unknown");
            let (entry, durations) = self
                .actions
                .entry(action.into())
                .or_insert_with(|| (json!({"action":action,"runs":0,"done":0}), vec![]));
            inc(entry, "runs");
            if result == "done" {
                inc(entry, "done")
            }
            if let (Some(a), Some(b)) = (at(&run["startedAt"]), at(&run["endedAt"])) {
                if b >= a {
                    durations.push((b - a).whole_milliseconds() as i64);
                }
            }
            let mut ids: BTreeSet<_> = arr(&run["agents"]).iter().map(text).collect();
            if let Some(a) = run["agents"].as_object() {
                ids.extend(a.keys().map(String::as_str));
            }
            ids.extend(arr(&run["steps"]).iter().map(|t| text(&t["agent"])));
            for id in ids.into_iter().filter(|s| !s.is_empty()) {
                inc(self.agent(id), "runs");
            }
            let results = if run["taskResults"].is_array() {
                arr(&run["taskResults"])
            } else {
                arr(&run["steps"])
            };
            let common = failure(r, &run["id"]);
            for t in results {
                let id = t.get("taskId").unwrap_or(&t["id"]);
                let task = arr(&r["tasks"])
                    .iter()
                    .find(|x| id.is_string() && x["id"] == *id)
                    .unwrap_or(t);
                let status = if t["resultStatus"] == "blocked" {
                    "blocked"
                } else {
                    t["status"].as_str().unwrap_or("unknown")
                };
                if let Some(agent) = task["agent"].as_str() {
                    inc(&mut self.agent(agent)["tasks"], status);
                }
                if status == "done" {
                    continue;
                }
                let reason = t["reason"]
                    .as_str()
                    .or(t["blockedReason"].as_str())
                    .or_else(|| {
                        (task["status"] == "blocked" && status == "blocked")
                            .then(|| task["blockedReason"].as_str())
                            .flatten()
                    })
                    .unwrap_or("unclassified");
                let kind = failure(task, &run["id"]);
                let kind = if kind == "none" { common } else { kind };
                *self.causes.entry((reason.into(), kind.into())).or_default() += 1;
            }
            if results.is_empty() && result != "done" {
                *self
                    .causes
                    .entry(("unclassified".into(), common.into()))
                    .or_default() += 1;
            }
            if i > 0 {
                let prior = runs[i - 1].1;
                if prior["status"] != "done"
                    && (action == "resume"
                        || run["action"].is_null()
                            && arr(&prior["taskResults"]).iter().any(|t| {
                                t["status"] != "done" && arr(&run["taskIds"]).contains(&t["id"])
                            }))
                {
                    self.retries += 1;
                }
            }
        }
    }
    fn report(mut self) -> Value {
        let n = num(&self.totals["runs"]);
        self.totals["completionRate"] = json!(
            (n > 0)
                .then(|| (1000.0 * num(&self.totals["done"]) as f64 / n as f64).round() / 1000.0)
        );
        let mut actions: Vec<_> = self
            .actions
            .into_values()
            .map(|(mut row, mut samples)| {
                samples.sort_unstable();
                let n = samples.len();
                row["medianMinutes"] = json!((n > 0).then(|| {
                    ((samples[(n - 1) / 2] + samples[n / 2]) as f64 / 12000.0).round() / 10.0
                }));
                row
            })
            .collect();
        let mut agents: Vec<_> = self.agents.into_values().collect();
        let mut causes: Vec<_> = self
            .causes
            .into_iter()
            .map(
                |((reason, kind), count)| json!({"reason":reason,"failureKind":kind,"count":count}),
            )
            .collect();
        for list in [&mut actions, &mut agents] {
            list.sort_by_key(|x| Reverse(num(&x["runs"])));
        }
        causes.sort_by_key(|x| Reverse(num(&x["count"])));
        json!({"days":self.days.len(),"from":self.days.keys().next(),"to":self.days.keys().next_back(),
            "totals":self.totals,"byDay":self.days.values().collect::<Vec<_>>(),"causes":causes,"byAgent":agents,"byAction":actions,"retries":self.retries})
    }
}
fn metrics(c: &Call<'_>) -> Result<Value> {
    let n = c
        .param("days")
        .parse::<i64>()
        .ok()
        .filter(|d| *d > 0)
        .unwrap_or(14)
        .min(90);
    let offset = offset();
    let today = OffsetDateTime::now_utc().to_offset(offset).date();
    let mut m = Metrics {
        totals: count(),
        ..Default::default()
    };
    for i in 0..n {
        let date = (today - Duration::days(i)).to_string();
        let mut day = count();
        day["date"] = json!(date);
        m.days.insert(date, day);
    }
    for p in c.projects.entries()? {
        let s = p.app.lock().map_err(|_| "STATE")?;
        for r in non_demo(&s.data) {
            m.room(r, offset);
        }
    }
    Ok(m.report())
}
fn reputation(c: &Call<'_>, reset: bool) -> Result<Value> {
    let key = text(&c.body["modelId"])
        .trim()
        .to_lowercase()
        .chars()
        .take(80)
        .collect::<String>();
    let projects = c.projects.entries()?;
    let mut stores = projects
        .iter()
        .map(|p| p.app.lock().map_err(|_| "STATE"))
        .collect::<Result<Vec<_>>>()?;
    if reset && stores.iter().any(|s| !s.idle() || s.fault) {
        return Err("BUSY");
    }
    let mut models = BTreeMap::new();
    let mut telemetry = json!({"totalDecisions":0,"fastPathCount":0,"fastPathRate":0,"reachedCount":0,"deadlockCount":0,"humanOverrides":0});
    for s in &mut stores {
        if reset {
            let mut next = s.data.clone();
            if key.is_empty() {
                next["reputation"] = json!({});
            } else if let Some(map) = next["reputation"].as_object_mut() {
                map.shift_remove(&key);
            }
            if s.data != next {
                s.commit(next)?;
            }
        }
        for r in non_demo(&s.data) {
            for v in arr(&r["decisionChain"]).iter().filter(|v| v.is_object()) {
                if v["type"] == "human-decision" {
                    inc(&mut telemetry, "humanOverrides");
                    continue;
                }
                inc(&mut telemetry, "totalDecisions");
                if v["fastPath"] == true {
                    inc(&mut telemetry, "fastPathCount")
                }
                if v["status"] == "reached" {
                    inc(&mut telemetry, "reachedCount")
                }
                if v["status"] == "deadlock" {
                    inc(&mut telemetry, "deadlockCount")
                }
            }
        }
        if let Some(map) = s.data["reputation"].as_object() {
            for (id, model) in map {
                // Imported stores may contain the same historical global map.
                let row = models.entry(id.clone()).or_insert(Value::Null);
                if row.is_null() || at(&model["updatedAt"]) > at(&row["updatedAt"]) {
                    *row = model.clone();
                }
            }
        }
    }
    let rows = model_rows(models);
    let n = num(&telemetry["totalDecisions"]);
    telemetry["fastPathRate"] = json!(
        (num(&telemetry["fastPathCount"]) * 100 + n / 2)
            .checked_div(n)
            .unwrap_or_default()
    );
    if reset {
        Ok(json!({"models":rows}))
    } else {
        Ok(json!({"models":rows,"telemetry":telemetry}))
    }
}
pub(super) fn handle(c: &Call<'_>) -> Result<Value> {
    match (c.method, c.path) {
        ("GET", "/api/search" | "/api/runs/search") => search(c),
        ("GET", "/api/metrics") => metrics(c),
        ("GET", "/api/reputation") => reputation(c, false),
        ("POST", "/api/reputation/reset") => reputation(c, true),
        _ => Err("METHOD"),
    }
}

fn key(agent: &str, model: &str) -> String {
    let raw = if model.trim().is_empty() {
        agent
    } else {
        model
    };
    raw.trim().to_lowercase().chars().take(80).collect()
}
fn rounded(n: f64) -> f64 {
    (n * 100.).round() / 100.
}
fn adjusted(m: &Value, domain: &str) -> f64 {
    let mut score = m["score"].as_f64().unwrap_or_default();
    if !domain.is_empty() {
        if let Some(local) = m["domains"][domain].as_f64() {
            score = 0.7 * score + 0.3 * local;
        }
    }
    let days = at(&m["updatedAt"]).map_or(0., |ts| {
        (OffsetDateTime::now_utc() - ts).as_seconds_f64() / 86400.
    });
    let decay = 0.5f64.powf((days - 30.).max(0.) / 90.);
    rounded((1. + (score * decay / 6.).tanh() * 0.85).clamp(0.5, 2.))
}
pub(crate) fn weight(data: &Value, agent: &str, model: &str, preset: &str) -> f64 {
    adjusted(
        &data["reputation"][key(agent, model)],
        &preset.trim().to_lowercase(),
    )
}
fn model_rows(models: BTreeMap<String, Value>) -> Vec<Value> {
    let mut rows:Vec<_>=models.into_iter().map(|(id,m)|{
        let mut events=json!({});
        for k in ["verifyPass","verifyFail","escalationFix","critiqueAdopted","humanAdopted","humanRejected","rollback"]{
            events[k]=json!(num(&m["events"][k]));
        }
        let mut domains=json!({});
        if let Some(map)=m["domains"].as_object(){
            for(k,v)in map{if let Some(n)=v.as_f64(){domains[k]=json!(rounded(n));}}
        }
        json!({"modelId":id,"score":rounded(m["score"].as_f64().unwrap_or_default()),
            "weight":adjusted(&m,""),"events":events,"domains":domains,"updatedAt":m["updatedAt"].as_str()})
    }).collect();
    rows.sort_by(|a, b| {
        b["weight"]
            .as_f64()
            .partial_cmp(&a["weight"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b["score"]
                    .as_f64()
                    .partial_cmp(&a["score"].as_f64())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    rows
}
pub(crate) fn record_decision(data: &mut Value, id: &str, q: &Value) -> Result<Value> {
    let r = arr(&data["rooms"])
        .iter()
        .find(|r| r["id"] == id)
        .ok_or("ROOM_NOT_FOUND")?;
    let demo = r["demo"] == true;
    let preferred = r["preferredModels"].clone();
    let mut seen = BTreeSet::new();
    let mut domain = text(&q["preset"]).trim().to_lowercase();
    if domain.is_empty() {
        domain = "general".to_string();
    }
    let decision = &q["humanDecision"];
    let favored = arr(&decision["favoredAgents"]);
    if data["reputation"].is_null() {
        data["reputation"] = json!({});
    }
    let map = data["reputation"].as_object_mut().ok_or("INVALID_STORE")?;
    for v in arr(&q["votes"]).iter().filter(|_| !demo) {
        let agent = text(&v["agent"]);
        let model = v["modelId"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| text(&preferred[agent]));
        let name = key(agent, model);
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let adopted = if !favored.is_empty() {
            favored.contains(&v["agent"])
        } else if decision["decision"] == "reject" {
            v["vote"] != "approve"
        } else if v["vote"] == "concern" {
            continue;
        } else {
            v["vote"] == "approve"
        };
        let (event, delta) = if adopted {
            ("humanAdopted", 1.)
        } else {
            (
                "humanRejected",
                match text(&v["confidence"]) {
                    "high" => -1.2,
                    "low" => -0.6,
                    _ => -0.8,
                },
            )
        };
        let entry = map
            .entry(name.clone())
            .or_insert_with(|| json!({"modelId":name,"events":{},"domains":{}}));
        if !entry.is_object()
            || !entry["events"].is_null() && !entry["events"].is_object()
            || !entry["domains"].is_null() && !entry["domains"].is_object()
        {
            return Err("INVALID_STORE");
        }
        let add = |value: &Value| {
            json!(rounded(
                (value.as_f64().unwrap_or_default() + delta).clamp(-20., 20.)
            ))
        };
        entry["score"] = add(&entry["score"]);
        entry["domains"][&domain] = add(&entry["domains"][&domain]);
        entry["events"][event] = json!(num(&entry["events"][event]).saturating_add(1));
        entry["updatedAt"] = json!(now());
        entry["weight"] = json!(adjusted(entry, ""));
    }
    Ok(Value::Array(model_rows(
        map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(day: usize) -> Value {
        let at = format!("2026-01-{day:02}T00:00:00Z");
        json!({"id":format!("r{day}"),"name":"Shop","history":[],"nativeRun":{"id":format!("n{day}"),"batch":"b",
                "classic":true,"status":"done","mode":"work","text":"Go on","steps":[],"startedAt":at,"endedAt":at,
                "facts":{"files":[],"commits":[{"sha":format!("abc12{day:02}"),"subject":"Round every price"}]}},
            "nativeCheckpoints":[{"id":"c","batch":"b","index":0,"changes":[{"path":"src/price.js","kind":"modify"}]}]})
    }

    #[test]
    fn a_whole_run_is_read_only_for_a_row_that_is_shown() {
        let search = |days: std::ops::Range<usize>, q: &str, rows: &mut Rows| {
            let mut rooms: Vec<_> = days.map(session).collect();
            // The file of the newest one was taken back since.
            if let Some(newest) = rooms.iter_mut().find(|r| r["id"] == "r28") {
                newest["nativeCheckpoints"][0]["changes"][0]["undone"] = json!(true);
            }
            let runs = rooms.iter().flat_map(|r| history(r).map(move |v| (r, v)));
            let found: Vec<_> = runs.map(|(r, v)| Found::new(r, v, false, q)).collect();
            let hits = found.iter().filter(|x| x.files);
            let hits = hits.map(|x| (text(&x.run["startedAt"]), x));
            add(rows, 10, hits, |x| x.row(q).into_iter().collect());
            found.iter().filter(|x| x.whole.get().is_some()).count()
        };
        let mut rows = Rows::new();
        assert_eq!(search(15..29, "price.js", &mut rows), 11);
        assert_eq!(search(1..15, "price.js", &mut rows), 0, "all are older");
        let shown = newest(rows, 10);
        let ids: Vec<_> = shown.iter().map(|v| text(&v["runId"])).collect();
        assert_eq!((shown.len(), ids[0], ids[9]), (10, "n27", "n18"));
        assert_eq!(shown[0]["matchedPaths"], json!(["src/price.js"]));
        assert_eq!(search(1..29, "round", &mut Rows::new()), 0, "no such file");
    }
}
