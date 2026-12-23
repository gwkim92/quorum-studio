//! Files that the user sent with an earlier message of this room. A run that
//! goes on with that request gets them again. Every other run learns only
//! their names, and its coordinator can ask for the ones it needs.
use super::*;
use std::borrow::Cow;

const OFFERED: usize = 8;

fn by_user(messages: &Value) -> impl Iterator<Item = &Value> {
    rows(messages).iter().filter(|m| {
        m["author"] == "user"
            && ["private", "hidden", "internal"]
                .iter()
                .all(|key| m[*key] != true)
    })
}

fn listed(files: &[Value], file: &Value) -> bool {
    files.iter().any(|f| f["id"] == file["id"])
}

// Newest first. A file that was used again is listed once.
fn sent(room: &Value) -> Vec<Value> {
    let mut messages: Vec<_> = std::iter::once(room)
        .chain(rows(&room["tasks"]))
        .flat_map(|thread| by_user(&thread["messages"]))
        .collect();
    messages.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
    let mut files: Vec<Value> = Vec::new();
    for file in messages.into_iter().flat_map(|m| rows(&m["nativeMedia"])) {
        if file["id"].is_string() && !listed(&files, file) {
            files.push(file.clone());
        }
    }
    files
}

/// A message as later turns read it. Of the user's messages they also learn
/// which files came along and whether the text was chosen from a list.
pub(crate) fn for_agents(m: &Value) -> Cow<'_, str> {
    let text = m["text"].as_str().unwrap_or_default();
    let names: Vec<_> = rows(&m["nativeMedia"])
        .iter()
        .filter_map(|f| f["name"].as_str())
        .collect();
    let files = (!names.is_empty()).then(|| format!("(첨부 파일: {})", names.join(", ")));
    let chosen = answers::remark(m).map(str::to_owned);
    let remarks: Vec<_> = chosen.into_iter().chain(files).collect();
    if m["author"] != "user" || remarks.is_empty() {
        return text.into();
    }
    format!("{text}\n{}", remarks.join("\n")).into()
}

/// The files of the request that created a task, and of its own thread.
pub(super) fn of_task(room: &Value, id: &Value) -> Vec<Value> {
    let Some(t) = rows(&room["tasks"]).iter().find(|t| t["id"] == *id) else {
        return Vec::new();
    };
    let batch = &t["workflowId"];
    let latest = &room["nativeRun"];
    let runs: Vec<_> = rows(&room["history"])
        .iter()
        .map(|run| (&run["lineageId"], &run["id"]))
        .chain([(&latest["batch"], &latest["id"])])
        .filter(|(of, _)| batch.is_string() && *of == batch)
        .map(|(_, run)| run)
        .collect();
    by_user(&room["messages"])
        .filter(|m| runs.contains(&&m["runId"]))
        .chain(by_user(&t["messages"]))
        .flat_map(|m| rows(&m["nativeMedia"]))
        .cloned()
        .collect()
}

/// What a new message brings along besides its own files: those of the
/// request it goes on with and of the task it is for. Without a coordinator
/// that could ask, calling a file by its name is enough.
pub(super) fn expect(room: &Value, n: &mut Value) {
    let mut files = rows(&n["carriedFiles"]).to_vec();
    if n["target"].is_string() {
        files.extend(of_task(room, &n["target"]));
    }
    if n["requestedMode"] != "auto" {
        let text = n["text"].as_str().unwrap_or_default().to_lowercase();
        let mut names = std::collections::HashSet::new();
        files.extend(sent(room).into_iter().filter(|f| {
            let name = f["name"].as_str().unwrap_or_default().to_lowercase();
            name.contains('.') && text.contains(&name) && names.insert(name)
        }));
    }
    n["carriedFiles"] = json!(files);
}

// As an upload is checked: room, hash and size. One that is gone or no
// longer fits must not stop the message itself.
fn checked(files: Vec<Value>, root: &Path) -> Vec<Value> {
    let mut kept: Vec<Value> = Vec::new();
    for file in files {
        if listed(&kept, &file) {
            continue;
        }
        kept.push(file);
        if crate::media::resolve_room(root, &kept).is_err() {
            kept.pop();
        }
    }
    kept
}

// Not sent with the message that started this run. The screen tells such a
// file from a new one.
fn carried(files: &[Value]) -> impl Iterator<Item = Value> {
    files.iter().cloned().map(|mut file| {
        file["carried"] = json!(true);
        file
    })
}

/// Give a new run its expected files, and name the others to a coordinator.
pub(super) fn bind(room: &Value, n: &mut Value, root: &Path) {
    let mut files = rows(&n["attachments"]).to_vec();
    files.extend(carried(rows(&n["carriedFiles"].take())));
    let files = checked(files, root);
    if n["deciding"] == true {
        let mut others = sent(room);
        others.retain(|file| !listed(&files, file));
        others.truncate(OFFERED);
        n["earlierFiles"] = json!(others);
    }
    n["attachments"] = json!(files);
}

/// The names a decision can choose from.
pub(super) fn offered(n: &Value) -> Vec<Value> {
    rows(&n["earlierFiles"])
        .iter()
        .map(|f| json!({"id":f["id"],"name":f["name"]}))
        .collect()
}

pub(super) const HINT: &str = "\n- 이전 첨부 파일(earlierFiles): 사용자가 앞선 메시지에 첨부했지만 이번 요청에는 연결하지 않은 파일입니다. 내용을 추측하지 마세요. 이번 요청에 필요하면 결정에 files 배열을 추가하고 해당 id를 넣으세요. 답변에 필요하면 호스트가 파일을 연결한 뒤 다시 묻고, 작업에 필요하면 담당자와 검토자에게 전달합니다. 필요하지 않으면 files를 비우세요.";

/// Add files for the rest of this run. They are checked before it goes on.
pub(super) fn join(n: &mut Value, files: &[Value]) {
    let mut all = rows(&n["attachments"]).to_vec();
    all.extend(carried(files).filter(|file| !listed(rows(&n["attachments"]), file)));
    if all.len() > rows(&n["attachments"]).len() {
        n["filesAdded"] = json!(true);
        if !n["attachmentRunId"].is_string() {
            n["attachmentRunId"] = n["id"].clone();
        }
    }
    n["attachments"] = json!(all);
}

/// An earlier run goes on because of the message of run `n`. What was just
/// sent comes first, in case that not everything fits.
pub(super) fn take_over(earlier: &mut Value, n: &Value) {
    let mut files = rows(&n["attachments"]).to_vec();
    files.extend(carried(rows(&earlier["attachments"])));
    earlier["filesAdded"] = json!(!files.is_empty());
    earlier["attachments"] = json!(files);
}

/// Take over the files that a decision asks for. An answer cannot be right
/// without their content, so it has to be given once more.
pub(super) fn requested(n: &mut Value, d: &Value) -> bool {
    let wanted = rows(&d["files"]);
    let (files, others): (Vec<_>, Vec<_>) = rows(&n["earlierFiles"])
        .iter()
        .cloned()
        .partition(|f| wanted.contains(&f["id"]) || wanted.contains(&f["name"]));
    if files.is_empty() {
        return false;
    }
    // Each file can be asked for once, even if it cannot be opened.
    n["earlierFiles"] = json!(others);
    join(n, &files);
    matches!(d["action"].as_str(), Some("answer" | "ask"))
}

/// Check the added files and show them with the message they are used for.
pub(super) fn settle(room: &mut Value, root: &Path) {
    let n = &mut room["nativeRun"];
    if n["filesAdded"] != true {
        return;
    }
    if let Some(fields) = n.as_object_mut() {
        fields.shift_remove("filesAdded");
    }
    let files = checked(rows(&n["attachments"]).to_vec(), root);
    n["attachments"] = json!(files);
    let run = n["id"].clone();
    show(&mut room["messages"], &run, &files);
    for task in room["tasks"].as_array_mut().into_iter().flatten() {
        show(&mut task["messages"], &run, &files);
    }
}

fn show(messages: &mut Value, run: &Value, files: &[Value]) {
    for m in messages.as_array_mut().into_iter().flatten() {
        if m["runId"] == *run && m["author"] == "user" && m["steering"] != true {
            m["nativeMedia"] = json!(files);
        }
    }
}

#[cfg(test)]
mod tests;
