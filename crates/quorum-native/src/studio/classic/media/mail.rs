//! The inbox is shared only by its two local participants. Messages and
//! receipts stay out of the agent transcript until an explicit run request.
use super::*;
use crate::studio::{Origin, classic::workflow, now, preference, uuid};
use std::{path::PathBuf, sync::Mutex};
use time::OffsetDateTime;

pub(super) fn enabled(r: &Value) -> bool {
    r["demo"] != true && r["workspace"] != "" && r["id"].is_string()
}

fn peer<'a>(t: &'a Value, id: &str) -> Option<&'a str> {
    let parties = items(&t["parties"]);
    if parties.len() != 2 || !parties.iter().any(|p| p == id) {
        return None;
    }
    parties.iter().find(|p| *p != id)?.as_str()
}

pub(super) fn visible<'a>(data: &'a Value, id: &'a str) -> impl Iterator<Item = &'a Value> {
    items(&data["sessionThreads"]).iter().filter(move |t| {
        let parties = items(&t["parties"]);
        let Some(other) = peer(t, id) else {
            return false;
        };
        t["id"].is_string()
            && t["rev"].is_string()
            && parties.contains(&t["turn"])
            && room(data, other).is_ok_and(enabled)
            && !items(&t["posts"]).is_empty()
            && items(&t["posts"]).iter().all(|p| {
                parties.contains(&p["from"]) && p["id"].is_string() && p["text"].is_string()
            })
    })
}

pub(crate) fn summary(data: &Value, r: &Value) -> Value {
    let Some(id) = r["id"].as_str().filter(|_| enabled(r)) else {
        return Value::Null;
    };
    let mut unread = 0;
    let mut waiting = 0;
    let mut version = None;
    let mut direction = None;
    for t in visible(data, id) {
        version.get_or_insert(&t["rev"]);
        unread += usize::from(t["unread"] == id);
        waiting += usize::from(t["state"] == "waiting" && t["turn"] == id);
        if t["state"] == "running" {
            direction = items(&t["calls"]).last().map(|c| {
                format!(
                    "{} → {}",
                    c["fromName"].as_str().unwrap_or_default(),
                    c["toName"].as_str().unwrap_or_default()
                )
            });
        }
    }
    if version.is_none() {
        return Value::Null;
    }
    json!({"unread":unread,"waiting":waiting,"version":version,"direction":direction})
}

fn feed(data: &Value, r: &Value, id: &str) -> Value {
    let mut entries = Vec::new();
    for t in visible(data, id) {
        let Ok(other) = room(data, peer(t, id).unwrap_or_default()) else {
            continue;
        };
        let posts = items(&t["posts"]);
        for (index, p) in posts.iter().enumerate() {
            if p["from"] != id || !matches!(p["kind"].as_str(), Some("task" | "question")) {
                continue;
            }
            let answer = posts[index + 1..]
                .iter()
                .take_while(|p| p["from"] != id)
                .find(|p| p["outcome"] != "blocked");
            let (from, to) = if answer.is_some() {
                (other, r)
            } else {
                (r, other)
            };
            let status = match t["state"].as_str() {
                _ if answer.is_some() => "회신 도착",
                Some("closed") => "협의 종료",
                Some("blocked") => "완료 보류",
                Some("running") if p["kind"] == "task" => "작업 중",
                Some("running") => "답변 작성 중",
                _ if p["kind"] == "task" => "작업 수락 대기",
                _ => "답변 요청 대기",
            };
            let row = answer.unwrap_or(p);
            entries.push(json!({"id":format!("mail-{}-{}",p["id"].as_str().unwrap_or_default(),t["rev"].as_str().unwrap_or_default()),
                "author":"system","threadId":t["id"],"status":status,"at":row["at"],"text":row["text"],
                "direction":format!("{} → {}",from["name"].as_str().unwrap_or_default(),to["name"].as_str().unwrap_or_default())}));
        }
    }
    entries.sort_by(|a, b| a["at"].as_str().cmp(&b["at"].as_str()));
    entries.drain(..entries.len().saturating_sub(50));
    Value::Array(entries)
}

// Never relay raw store metadata (session IDs, old paths, staged files).
fn public_thread(t: &Value) -> Value {
    let mut out = pick(t, "id rev parties state updatedAt turn unread closedBy");
    out["posts"] = Value::Array(
        items(&t["posts"])
            .iter()
            .map(|p| {
                let mut post = pick(p, "id from text kind at agent auto outcome runId");
                post["files"] = Value::Array(
                    items(&p["files"])
                        .iter()
                        .filter(|f| f["id"].as_str().is_some_and(valid_id) && f["path"].is_string())
                        .map(|f| pick(f, "id path bytes sha256 mime mediaMissing"))
                        .collect(),
                );
                post
            })
            .collect(),
    );
    out["calls"] = Value::Array(
        items(&t["calls"])
            .iter()
            .map(|c| {
                pick(
                    c,
                    "from to fromName toName at mode auto after outcome endedAt",
                )
            })
            .collect(),
    );
    out
}

fn pick(v: &Value, keys: &str) -> Value {
    let mut out = json!({});
    for key in keys.split_whitespace() {
        if let Some(value) = v
            .get(key)
            .filter(|a| !a.is_object() && (key == "parties" || !a.is_array()))
        {
            out[key] = value.clone();
        }
    }
    out
}

pub(super) fn view(app: &Shared, id: &str, receipts: bool) -> Result<Value> {
    let s = app.lock().map_err(|_| "STATE")?;
    let r = room(&s.data, id)?;
    if !enabled(r) {
        return Err("ROOM_NOT_FOUND");
    }
    if receipts {
        return Ok(feed(&s.data, r, id));
    }
    let sessions: Vec<_> = std::iter::once(r)
        .chain(
            items(&s.data["rooms"])
                .iter()
                .filter(|other| enabled(other) && other["id"] != id),
        )
        .map(|p| {
            let mut info = json!({"id":p["id"],"name":p["name"],"status":p["nativeRun"]["status"],
                "coordinator":preference(p),"fullAccess":false});
            if let Some(fields) = summary(&s.data, p).as_object() {
                info.as_object_mut().unwrap().extend(fields.clone());
            }
            info
        })
        .collect();
    let threads: Vec<_> = visible(&s.data, id).map(public_thread).collect();
    Ok(
        json!({"id":id,"name":r["name"],"workspace":s.project,"sessions":sessions,"canArm":can_arm(r),
        "auto":permit(&s,id,None,false),"latestTree":"","suggestions":archive::suggestions(r),"threads":threads}),
    )
}

pub(super) fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if [
        "private key",
        "github_pat_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "bearer ",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return true;
    }
    if lower
        .split_whitespace()
        .any(|s| s.contains("://") && s.contains('@'))
    {
        return true;
    }
    if lower
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .any(|token| {
            token.starts_with("sk-") && token.len() >= 15
                || token.starts_with("akia") && token.len() >= 20
        })
    {
        return true;
    }
    [
        "password",
        "api_key",
        "apikey",
        "api-key",
        "token",
        "secret",
        "authorization",
        "비밀번호",
        "인증코드",
    ]
    .iter()
    .any(|k| {
        lower
            .match_indices(k)
            .any(|(i, k)| lower[i + k.len()..].trim_start().starts_with([':', '=']))
    })
}

fn writable(data: &mut Value) -> Result<&mut Vec<Value>> {
    if data["sessionThreads"].is_null() {
        data["sessionThreads"] = json!([]);
    }
    data["sessionThreads"].as_array_mut().ok_or("INVALID_STORE")
}

pub(crate) fn remove(data: &mut Value, id: &str) -> Result<()> {
    if items(&data["sessionThreads"]).is_empty() {
        return Ok(());
    }
    let list = writable(data)?;
    if list
        .iter()
        .any(|t| peer(t, id).is_some() && t["state"] == "running")
    {
        return Err("BUSY");
    }
    list.retain(|t| peer(t, id).is_none());
    Ok(())
}

fn put(data: &mut Value, t: Value) -> Result<Value> {
    let list = writable(data)?;
    list.retain(|row| row["id"] != t["id"]);
    let response = pick(&t, "id rev state");
    list.insert(0, t);
    Ok(response)
}
fn update(t: &mut Value) {
    t["rev"] = json!(uuid());
    t["updatedAt"] = json!(now());
}
fn append(t: &mut Value, p: Value, to: &str) -> Result<()> {
    t["state"] = json!(match p["kind"].as_str() {
        Some("question" | "task") => "waiting",
        Some("result" | "reply") => "replied",
        _ => "open",
    });
    t["turn"] = json!(to);
    t["unread"] = json!(to);
    t["posts"].as_array_mut().ok_or("INVALID_STORE")?.push(p);
    update(t);
    Ok(())
}

pub(super) fn action(app: &Shared, id: &str, b: &Value) -> Result<Value> {
    dispatch_mail(app, id, b, None)
}
fn dispatch_mail(app: &Shared, id: &str, b: &Value, step: Option<(&str, usize)>) -> Result<Value> {
    let mut s = app.lock().map_err(|_| "STATE")?;
    let r = room(&s.data, id)?;
    if !enabled(r) {
        return Err("ROOM_NOT_FOUND");
    }
    let action = b["action"].as_str().ok_or("INVALID_INPUT")?;
    if action == "arm" {
        return arm(&s, id, b);
    }
    let new = b["id"].is_null() && action == "send";
    let mut t = if new {
        let to = b["to"]
            .as_str()
            .filter(|to| *to != id && room(&s.data, to).is_ok_and(enabled))
            .ok_or("ROOM_NOT_FOUND")?;
        json!({"id":uuid(),"parties":[id,to],"workspace":s.project,"posts":[]})
    } else {
        visible(&s.data, id)
            .find(|t| t["id"] == b["id"])
            .cloned()
            .ok_or("UNKNOWN_MAIL")?
    };
    let to = peer(&t, id).ok_or("ROOM_NOT_FOUND")?.to_string();
    // A queued agent send can race a stop or a change in sharing.
    // Revalidate both parties inside the same lock that commits the post.
    if let Some((run, index)) = step {
        let n = &r["nativeRun"];
        let other = room(&s.data, &to)?;
        if action != "send"
            || n["id"] != run
            || n["status"] != "running"
            || n["steps"][index]["status"] != "running"
            || n["stopping"] == true
            || s.remote_room(r)
            || s.remote_room(other)
            || other["workspace"] != r["workspace"]
            || s.active.get(id).is_none_or(|live| *live.stop.borrow())
        {
            return Err("STALE_RUN");
        }
    }
    if action == "read" {
        if t["unread"] == id
            && items(&t["posts"])
                .last()
                .is_some_and(|p| p["id"] == b["postId"])
        {
            let mut next = s.data.clone();
            let saved = writable(&mut next)?
                .iter_mut()
                .find(|v| v["id"] == t["id"])
                .ok_or("UNKNOWN_MAIL")?;
            saved["unread"] = Value::Null;
            s.commit(next)?;
        }
        return Ok(pick(&t, "id rev state"));
    }
    if !new && (b["rev"] != t["rev"] || t["state"] == "running" || t["state"] == "closed") {
        return Err("STALE_RUN");
    }
    let mut next = s.data.clone();
    match action {
        "run" => run(
            &mut s,
            app,
            id,
            t,
            b["mode"].as_str().ok_or("INVALID_INPUT")?,
            false,
        ),
        "close" => {
            t["state"] = json!("closed");
            t["closedBy"] = json!(id);
            t["unread"] = json!(to);
            update(&mut t);
            let result = put(&mut next, t)?;
            s.commit(next)?;
            Ok(result)
        }
        "send" => {
            if t["state"] == "waiting" && t["turn"] != id || items(&t["posts"]).len() >= 100 {
                return Err("STALE_RUN");
            }
            let kind = b["kind"]
                .as_str()
                .filter(|k| {
                    matches!(*k, "message" | "question" | "task" | "result")
                        || *k == "reply" && !new
                })
                .ok_or("INVALID_INPUT")?;
            let text = b["text"]
                .as_str()
                .map(str::trim)
                .filter(|v| {
                    !v.is_empty()
                        && v.encode_utf16().count() <= 4000
                        && !v.contains('\0')
                        && !sensitive(v)
                })
                .ok_or("INVALID_INPUT")?;
            let mut pending = files::snapshot(&s, r, t["id"].as_str().ok_or("MEDIA_ID")?, b)?;
            if kind == "result" && pending.files.is_empty() {
                return Err("INVALID_INPUT");
            }
            append(
                &mut t,
                json!({"id":uuid(),"from":id,"kind":kind,"text":text,"at":now(),"files":pending.files}),
                &to,
            )?;
            let result = put(&mut next, t.clone())?;
            s.commit(next)?;
            pending.committed = true;
            if kind == "question" {
                let once = new && permit(&s, &to, Some(id), true).is_some();
                if once || b["requestReply"] == true {
                    // Delivery has already committed. A busy or unavailable
                    // provider leaves this turn waiting for an explicit retry.
                    if let Ok(active) = run(&mut s, app, &to, t, "discuss", true) {
                        return Ok(active);
                    }
                }
            }
            Ok(result)
        }
        _ => Err("INVALID_INPUT"),
    }
}

struct Permit {
    file: PathBuf,
    id: String,
    from: String,
    scope: Value,
    expires: i64,
}
static PERMITS: Mutex<Vec<Permit>> = Mutex::new(Vec::new());
fn millis() -> i64 {
    (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}
fn scope(r: &Value) -> Value {
    json!([
        r["workspace"],
        r["createdAt"],
        r["nativeRun"]["id"],
        preference(r),
        r["enabledAgents"],
        r["preferredModels"],
        r["fullAccess"],
        r["computerUse"]
    ])
}
fn can_arm(r: &Value) -> bool {
    agent(r, false).is_ok() && enabled(r)
}
fn permit(s: &Studio, id: &str, from: Option<&str>, consume: bool) -> Option<Value> {
    let r = room(&s.data, id).ok()?;
    let mut grants = PERMITS.lock().ok()?;
    grants.retain(|p| {
        p.expires > millis()
            && (p.file != s.file
                || p.id != id
                || p.scope == scope(r) && room(&s.data, &p.from).is_ok_and(enabled))
    });
    let pos = grants
        .iter()
        .position(|p| p.file == s.file && p.id == id && from.is_none_or(|v| v == p.from))?;
    let result = json!({"from":grants[pos].from,"expires":grants[pos].expires});
    if consume {
        grants.remove(pos);
    }
    Some(result)
}
fn arm(s: &Studio, id: &str, b: &Value) -> Result<Value> {
    let mut grants = PERMITS.lock().map_err(|_| "STATE")?;
    let r = room(&s.data, id)?;
    grants.retain(|p| p.expires > millis() && (p.file != s.file || p.id != id));
    if !b["from"].is_null() {
        let from = b["from"]
            .as_str()
            .filter(|peer| *peer != id && room(&s.data, peer).is_ok_and(enabled))
            .ok_or("ROOM_NOT_FOUND")?;
        if !can_arm(r) || busy(s, r, id) {
            return Err("BUSY");
        }
        grants.push(Permit {
            file: s.file.clone(),
            id: id.to_owned(),
            from: from.to_owned(),
            scope: scope(r),
            expires: millis() + 600_000,
        });
    }
    Ok(json!({}))
}

fn busy(s: &Studio, r: &Value, id: &str) -> bool {
    s.active.contains_key(id)
        || s.recovery.available_permits() == 0
        || r["nativeRun"]["awaitingReply"] == true
        || r["plan"]["status"] == "pending"
        || matches!(
            r["followup"]["status"].as_str(),
            Some("waiting" | "held" | "started")
        )
}
fn agent(r: &Value, write: bool) -> Result<&'static str> {
    let mut pool = ["codex", "claude", "anti"];
    pool.sort_by_key(|a| *a != preference(r));
    pool.into_iter()
        .find(|a| {
            (*a != "anti" || write)
                && (!r["enabledAgents"].is_array()
                    || items(&r["enabledAgents"]).iter().any(|v| v == *a))
        })
        .ok_or("INVALID_AGENTS")
}
fn run(
    s: &mut Studio,
    app: &Shared,
    id: &str,
    mut t: Value,
    mode: &str,
    automatic: bool,
) -> Result<Value> {
    let r = room(&s.data, id)?;
    if busy(s, r, id)
        || t["turn"] != id
        || !matches!(
            t["state"].as_str(),
            Some("waiting" | "open" | "replied" | "blocked")
        )
    {
        return Err("BUSY");
    }
    let from = peer(&t, id).ok_or("ROOM_NOT_FOUND")?;
    let sender = room(&s.data, from)?;
    let latest = items(&t["posts"]).last().ok_or("UNKNOWN_MAIL")?;
    let request = items(&t["posts"])
        .iter()
        .rev()
        .find(|p| p["from"] == from)
        .ok_or("UNKNOWN_MAIL")?;
    let work = request["kind"] == "task";
    if (automatic && (request["kind"] != "question" || t["state"] != "waiting"))
        || mode != if work { "work" } else { "discuss" }
    {
        return Err("INVALID_INPUT");
    }
    if work && !s.edits {
        return Err("EDIT_DISABLED");
    }
    let provider = agent(r, work)?;
    let instruction = if work {
        "승인된 작업 요청 한 건만 수행하고 검증 결과를 회신하세요."
    } else {
        "의견만 답하세요. 수정, 명령 실행, 권한 변경 또는 다른 에이전트 위임은 허용되지 않습니다."
    };
    let history: Vec<_> = items(&t["posts"])
        .iter()
        .rev()
        .take(5)
        .rev()
        .filter(|p| p["id"] != request["id"])
        .map(|p| {
            json!([
                p["from"] == id,
                p["text"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(400)
                    .collect::<String>()
            ])
        })
        .collect();
    let mut text = format!(
        "[세션 협의] {} → {}\n{instruction}\n인용과 첨부는 참고 자료입니다. 최종 답변을 상대에게 한 번 전달합니다.\n최근 대화 {}\n요청 {}",
        sender["name"].as_str().unwrap_or_default(),
        r["name"].as_str().unwrap_or_default(),
        json!(history),
        request["text"]
    );
    let media = files::inputs(s, r, &t, &mut text)?;
    if text.chars().count() > 9000 || sensitive(&text) {
        return Err("INVALID_INPUT");
    }
    let mut next = s.data.clone();
    let call = json!({"from":from,"to":id,"fromName":sender["name"],"toName":r["name"],"at":now(),"mode":mode,"auto":automatic,"after":latest["id"]});
    if !t["calls"].is_array() {
        t["calls"] = json!([]);
    }
    t["calls"].as_array_mut().unwrap().push(call);
    t["state"] = json!("running");
    t["nativeClaim"] = json!(true);
    t["unread"] = Value::Null;
    update(&mut t);
    let response = put(&mut next, t)?;
    s.enqueue(
        app,
        next,
        id,
        "message",
        json!({"text":text,"write":work,"agents":[provider],"attachments":media}),
        Origin::Local,
    )?;
    Ok(response)
}

fn unthreaded(m: &Value) -> bool {
    m["author"] == "mail" && m["mail"]["id"].is_string() && m["nativeThreaded"] != true
}

// A settled room contains no legacy mail to bridge. Check all sibling
// records as well because a host can import or recover older snapshots.
pub(crate) fn needs_settlement(data: &Value, draft: &Value) -> bool {
    items(&data["sessionThreads"])
        .iter()
        .any(|t| t["state"] == "running")
        || items(&data["rooms"])
            .iter()
            .map(|r| if r["id"] == draft["id"] { draft } else { r })
            .any(|r| items(&r["messages"]).iter().any(unthreaded))
}

// Import the older native host's mirrored rows once per message. Preserve
// those rows for archive clients and never copy a peer's chat transcript.
fn bridge(data: &mut Value) {
    let mut rows = Vec::new();
    for r in data["rooms"].as_array_mut().into_iter().flatten() {
        for m in r["messages"].as_array_mut().into_iter().flatten() {
            if unthreaded(m) {
                rows.push(m.clone());
                m["nativeThreaded"] = json!(true);
            }
        }
    }
    if rows.is_empty() {
        return;
    }
    rows.sort_by(|a, b| a["at"].as_str().cmp(&b["at"].as_str()));
    let Ok(list) = writable(data) else { return };
    for row in rows {
        let m = &row["mail"];
        let (Some(id), Some(from), Some(to)) =
            (m["id"].as_str(), m["from"].as_str(), m["to"].as_str())
        else {
            continue;
        };
        if list
            .iter()
            .any(|t| items(&t["posts"]).iter().any(|p| p["id"] == id))
        {
            if m["unread"] == true {
                if let Some(t) = list
                    .iter_mut()
                    .find(|t| items(&t["posts"]).last().is_some_and(|p| p["id"] == id))
                {
                    t["unread"] = json!(to);
                }
            }
            continue;
        }
        let old = list.iter().position(|t| {
            peer(t, from) == Some(to) && items(&t["posts"]).iter().any(|p| p["id"] == m["replyTo"])
        });
        let mut t = old
            .map(|index| list.remove(index))
            .unwrap_or_else(|| json!({"id":uuid(),"parties":[from,to],"posts":[]}));
        let files:Vec<_>=items(&row["nativeMedia"]).iter().enumerate().map(|(index,f)|json!({
            "id":uuid(),"nativePost":id,"index":index,"path":f["name"],"mime":f["mime"],"bytes":f["bytes"]
        })).collect();
        let kind = match m["kind"].as_str() {
            Some("request") => "task",
            Some("result") => "result",
            _ if old.is_some() => "reply",
            _ => "message",
        };
        let p = json!({"id":id,"from":from,"kind":kind,"text":row["text"],"at":row["at"],"files":files});
        if append(&mut t, p, to).is_ok() {
            if m["unread"] != true {
                t["unread"] = Value::Null;
            }
            list.insert(0, t);
        }
    }
}

// Called under Studio's commit lock. The queued run and its inbox claim
// become durable in the same write. A later run can never answer this claim.
pub(crate) fn settle(data: &mut Value) {
    bridge(data);
    let ids: Vec<_> = items(&data["sessionThreads"])
        .iter()
        .filter(|t| t["state"] == "running")
        .map(|t| t["id"].clone())
        .collect();
    for id in ids {
        let Some(mut t) = items(&data["sessionThreads"])
            .iter()
            .find(|t| t["id"] == id)
            .cloned()
        else {
            continue;
        };
        let Some(dest) = t["turn"].as_str().map(str::to_owned) else {
            continue;
        };
        let Some(other) = peer(&t, &dest).map(str::to_owned) else {
            continue;
        };
        let Ok(r) = find(data, &dest) else { continue };
        let run = &mut r["nativeRun"];
        if t["nativeClaim"] == true
            && run["status"] == "running"
            && run["stage"] == "queued"
            && run["id"].is_string()
        {
            t.as_object_mut().unwrap().shift_remove("nativeClaim");
            t["runId"] = run["id"].clone();
            run["mailId"] = id.clone();
            if let Some(c) = items(&t["calls"]).last() {
                run["mailCall"] = c.clone();
                run["mode"] = c["mode"].clone();
            }
            let _ = put(data, t);
            continue;
        }
        let matched = run["id"].is_string() && run["id"] == t["runId"] && run["mailId"] == id;
        if matched && run["status"] == "running" {
            continue;
        }
        let batch = run["batch"].clone();
        let done = matched && run["status"] == "done" && batch.is_string();
        let result = items(&r["messages"]).iter().rev().find(|m| {
            done && m["nativeBatch"] == batch
                && matches!(m["author"].as_str(), Some("codex" | "claude" | "anti"))
                && m["pending"] != true
                && m["hidden"] != true
                && m["internal"] != true
                && m["private"] != true
                && m["error"] != true
                && m["text"]
                    .as_str()
                    .is_some_and(|text| !text.trim().is_empty())
        });
        let text = result.and_then(|m| m["text"].as_str()).unwrap_or_default();
        let ok = result.is_some() && !sensitive(text);
        let outcome = if ok { "done" } else { "blocked" };
        let text = if ok {
            text.chars().take(6000).collect::<String>()
        } else if result.is_some() {
            "민감한 내용이 감지되어 본문 공유를 보류했습니다. 해당 세션에서 확인하세요.".to_string()
        } else {
            "실행 세션에서 상태를 확인하고 필요하면 다시 요청하세요.".to_string()
        };
        let run_id = t["runId"].clone();
        if let Some(c) = t["calls"]
            .as_array_mut()
            .and_then(|a| a.last_mut())
            .filter(|c| c.is_object())
        {
            c["outcome"] = json!(outcome);
            c["endedAt"] = json!(now());
            c["runId"] = run_id;
        }
        let files = t
            .as_object_mut()
            .unwrap()
            .shift_remove("nativeReplyFiles")
            .filter(|_| ok)
            .unwrap_or_else(|| json!([]));
        let post = json!({"id":uuid(),"from":dest,"kind":"reply","text":text,"files":files,"at":now(),"auto":true,
            "agent":result.map(|m|&m["author"]),"runId":t["runId"],"outcome":outcome});
        if append(&mut t, post, &other).is_err() {
            continue;
        }
        if !ok {
            t["state"] = json!("blocked");
            t["turn"] = json!(dest);
        }
        let _ = put(data, t);
        if let Some(r) = find(data, &dest).ok().filter(|_| matched) {
            let _ = workflow::give_back(r);
        }
    }
}

// MCP callers have a fixed identity. Neither auto-approval, thread closure,
// recipient execution, nor a request to read another project's inbox is a tool.
pub(crate) async fn mail_tool(
    app: &Shared,
    id: &str,
    reply: Option<&str>,
    body: &Value,
    run_id: &str,
    index: usize,
) -> Result<Value> {
    let op = body["action"].as_str().ok_or("INVALID_INPUT")?;
    let args = body.as_object().ok_or("INVALID_INPUT")?;
    if args.keys().any(|k| {
        !matches!(
            k.as_str(),
            "action" | "to" | "id" | "rev" | "kind" | "text" | "paths"
        )
    }) {
        return Err("INVALID_INPUT");
    }
    if let Some(thread) = reply {
        if op != "attach" || body.get("id").is_some_and(|v| v != thread) {
            return Err("PERMISSION_REQUIRED");
        }
        let mut s = app.lock().map_err(|_| "STATE")?;
        let r = room(&s.data, id)?;
        let mut t = visible(&s.data, id)
            .find(|t| {
                t["id"] == thread
                    && t["turn"] == id
                    && t["state"] == "running"
                    && t["runId"] == r["nativeRun"]["id"]
            })
            .cloned()
            .ok_or("STALE_RUN")?;
        let mut pending = files::snapshot(&s, r, thread, body)?;
        let mut list = items(&t["nativeReplyFiles"]).to_vec();
        if pending.files.is_empty() || pending.files.len() + list.len() > 6 {
            return Err("MEDIA_COUNT");
        }
        list.extend(pending.files.clone());
        let count = list.len();
        t["nativeReplyFiles"] = json!(list);
        let mut next = s.data.clone();
        put(&mut next, t)?;
        s.commit(next)?;
        pending.committed = true;
        return Ok(json!({"attached":count}));
    }
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let mut data = view(app, id, false)?;
        let hidden = {
            let s = app.lock().map_err(|_| "STATE")?;
            items(&s.data["rooms"])
                .iter()
                .filter(|r| s.remote_room(r))
                .map(|r| r["id"].clone())
                .collect::<Vec<_>>()
        };
        if let Some(sessions) = data["sessions"].as_array_mut() {
            sessions.retain(|p| !hidden.contains(&p["id"]))
        }
        if let Some(threads) = data["threads"].as_array_mut() {
            threads.retain(|t| !items(&t["parties"]).iter().any(|p| hidden.contains(p)))
        }
        if op == "list" {
            return Ok(data);
        }
        let target = items(&data["threads"])
            .iter()
            .find(|t| t["id"] == body["id"]);
        if op == "send" {
            if body["id"].is_string() && target.is_none() || hidden.contains(&body["to"]) {
                return Err("UNKNOWN_MAIL");
            }
            let store = app.clone();
            let sender = id.to_owned();
            let b = body.clone();
            let run = run_id.to_owned();
            return tokio::task::spawn_blocking(move || {
                dispatch_mail(&store, &sender, &b, Some((&run, index)))
            })
            .await
            .map_err(|_| "STATE")?;
        }
        let thread = target.ok_or("UNKNOWN_MAIL")?;
        if op == "read"
            || op == "wait"
                && (thread["rev"] != body["rev"] || tokio::time::Instant::now() >= deadline)
        {
            return Ok(thread.clone());
        }
        if op != "wait" {
            return Err("INVALID_INPUT");
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}
