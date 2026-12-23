//! A decision or a plan has a fixed form. A slip that changes nothing about
//! the work is put right here, unless the answer would start something that
//! its run may not do yet. Everything else goes back to its author once, with
//! the exact field. After that the host asks the user, answers without any
//! edit, or runs a team's request as one step: a slip in the form must not end
//! a run before any work.
use super::automatic_turn::{
    consultations, limited_agents, parse_participants, parse_temporary_roles,
};
use super::*;
use std::collections::{HashMap, HashSet};

const TASKS: usize = 8;
const TITLE: usize = 100;
const INSTRUCTION: usize = 2000;
const SUMMARY: usize = 800; // As the shared plan parser accepts it.
const QUESTION: usize = 500;
const ANSWER: usize = 16_000;
const LISTED: usize = 12;
const EDIT: &str = "파일을 수정할까요, 확인만 할까요?";

/// Names that the host gives to its own steps and checks.
fn reserved(id: &str) -> bool {
    ["repair", "steer-", "added-"]
        .iter()
        .any(|prefix| id.starts_with(prefix))
        || matches!(id, "plan" | "decide" | "review" | "final-review")
}

pub(super) fn usable(id: &str) -> bool {
    coordinator::valid_id(id) && !reserved(id)
}

fn entries<'a>(d: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    d.get_mut(key)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
}

fn edits(task: &Value) -> bool {
    task["phase"] != "verify" && task["write"] != false
}

/// Put right what changes nothing about the work: names, lengths, labels.
pub(super) fn tidy(n: &Value, d: &mut Value) {
    name_agents(d);
    entries(d, "tasks")
        .filter(|t| t.is_object())
        .for_each(tidy_texts);
    rename_steps(d);
    let steps = [rows(&d["tasks"]), rows(&n["steps"])].concat();
    if let Some(items) = d.get_mut("requirements").and_then(Value::as_array_mut) {
        name_requirements(items, &steps);
    }
    let action = d["action"].as_str().unwrap_or_default().to_owned();
    match action.as_str() {
        "plan" => d["write"] = json!(false), // It never edits before its approval.
        "ask" if rows(&d["questions"]).is_empty() => {
            let question = bounded(&d["message"], QUESTION + 1);
            if (1..=QUESTION).contains(&question.chars().count()) {
                d["questions"] = json!([question]);
                d["message"] = json!("");
            }
        }
        _ => {}
    }
    // The list belongs to the tasks of this answer. Other actions have none.
    if !matches!(action.as_str(), "" | "work" | "plan") && d.get("requirements").is_some() {
        d["requirements"] = json!([]);
    }
}

fn name_agents(d: &mut Value) {
    fn name(value: &mut Value) {
        if let Some(id) = value.as_str().and_then(agent_id) {
            *value = json!(id);
        }
    }
    for key in ["tasks", "consultations", "temporaryRoles"] {
        entries(d, key)
            .filter_map(|row| row.get_mut("agent"))
            .for_each(name);
    }
    entries(d, "participants").for_each(name);
}

fn printable(text: &str) -> String {
    text.chars().filter(|c| !coordinator::hidden(*c)).collect()
}

fn tidy_texts(task: &mut Value) {
    if let Some(text) = task["instruction"].as_str().map(printable) {
        task["instruction"] = json!(text);
    }
    let title = task["title"].as_str().filter(|s| !s.trim().is_empty());
    let first_line = || task["instruction"].as_str()?.trim().lines().next();
    if let Some(text) = title.or_else(first_line).map(printable) {
        task["title"] = json!(reply::compact(&json!(text), TITLE));
    }
}

// Step names only connect the parts of one answer. A bad one is replaced
// wherever it is used, unless two tasks share it.
fn rename_steps(d: &mut Value) {
    let ids: Vec<String> = rows(&d["tasks"])
        .iter()
        .filter_map(|t| t["stepId"].as_str().map(str::to_owned))
        .collect();
    let mut names = HashMap::new();
    for id in &ids {
        if usable(id) || ids.iter().filter(|other| *other == id).count() > 1 {
            continue;
        }
        let free = |next: &String| !ids.contains(next) && !names.values().any(|n| n == next);
        if let Some(next) = (1..).map(|i| format!("task{i}")).find(free) {
            names.insert(id.clone(), next);
        }
    }
    let rename = |value: &mut Value| {
        if let Some(next) = value.as_str().and_then(|id| names.get(id)) {
            *value = json!(next);
        }
    };
    for task in entries(d, "tasks") {
        task.get_mut("stepId").into_iter().for_each(rename);
        entries(task, "dependsOn").for_each(rename);
    }
    for item in entries(d, "requirements") {
        entries(item, "stepIds").for_each(rename);
    }
}

/// Give every requirement a name of its own. Nothing else in an answer
/// refers to it.
pub(super) fn name_requirements(items: &mut [Value], steps: &[Value]) {
    let mut taken: HashSet<String> = steps
        .iter()
        .flat_map(|st| [&st["stepId"], &st["agent"]])
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();
    for item in items.iter_mut().filter(|item| item.is_object()) {
        let free = |id: &String| usable(id) && !taken.contains(id);
        let given = item["id"].as_str().map(str::to_owned).filter(free);
        let next = given.or_else(|| (1..).map(|i| format!("R{i}")).find(free));
        if let Some(id) = next {
            item["id"] = json!(id);
            taken.insert(id);
        }
    }
}

fn step_id(task: &Value, staged: bool) -> &Value {
    &task[if staged { "stepId" } else { "agent" }]
}

/// Without any step names, as in older answers, each agent has one task.
pub(super) fn staged(tasks: &[Value]) -> bool {
    tasks.iter().any(|t| t.get("stepId").is_some())
}

/// Every rule that the tasks of an answer break, by field.
pub(super) fn tasks(d: &Value, pool: &[String]) -> Vec<String> {
    let tasks = rows(&d["tasks"]);
    if !(1..=TASKS).contains(&tasks.len()) {
        return vec![format!(
            "tasks: 과제가 {}개입니다. 1~{TASKS}개로 나누세요.",
            tasks.len()
        )];
    }
    let staged = staged(tasks);
    let named = |id: &Value| tasks.iter().filter(|t| step_id(t, staged) == id).count();
    let clear = |t: &Value, key: &str, limit: usize| {
        input(t, key, limit).is_ok_and(|text| !text.contains(coordinator::hidden))
    };
    let mut faults = Vec::new();
    for (i, t) in tasks.iter().enumerate() {
        let id = step_id(t, staged);
        let deps = rows(&t["dependsOn"]);
        let known = |dep: &Value| {
            dep != id
                && named(dep) == 1
                && deps.iter().filter(|other| *other == dep).count() == 1
                && !tasks.iter().any(|other| {
                    step_id(other, staged) == dep
                        && other["phase"] == "verify"
                        && t["phase"] != "verify"
                })
        };
        let rules = [
            (
                pool.iter().any(|p| t["agent"] == p.as_str()),
                "agent",
                format!("참여자 ID {} 중 하나를 쓰세요.", pool.join(", ")),
            ),
            (
                id.as_str().is_some_and(usable) && named(id) == 1,
                "stepId",
                "다른 과제와 겹치지 않는 ID를 쓰세요.".into(),
            ),
            (
                clear(t, "title", TITLE),
                "title",
                format!("{TITLE}자 이내로 쓰고 제어 문자는 빼세요."),
            ),
            (
                clear(t, "instruction", INSTRUCTION),
                "instruction",
                format!("{INSTRUCTION}자 이내로 쓰고 제어 문자는 빼세요. 더 길면 과제를 나누세요."),
            ),
            (
                matches!(t["phase"].as_str(), Some("implement" | "verify")),
                "phase",
                "implement 또는 verify를 쓰세요.".into(),
            ),
            (
                t["scope"] == "workspace" || t["scope"].is_null() && !edits(t),
                "scope",
                "workspace만 실행할 수 있습니다. 배포·푸시 같은 외부 작업은 tasks에서 빼고 message에 안내하세요.".into(),
            ),
            (
                t.get("computerUse").is_none_or(|v| *v == false),
                "computerUse",
                "false를 쓰세요.".into(),
            ),
            (
                t.get("write").is_none_or(Value::is_boolean),
                "write",
                "true 또는 false를 쓰세요.".into(),
            ),
            (
                t.get("dependsOn").is_none_or(Value::is_array) && deps.iter().all(known),
                "dependsOn",
                "tasks에 있는 다른 과제의 ID만 한 번씩 넣으세요. implement는 verify에 의존할 수 없습니다.".into(),
            ),
        ];
        let broken = rules.into_iter().filter(|(kept, ..)| !kept);
        faults.extend(broken.map(|(_, field, hint)| format!("tasks[{i}].{field}: {hint}")));
    }
    let graph: Vec<_> = tasks
        .iter()
        .map(|t| json!({"stepId":step_id(t, staged),"dependsOn":rows(&t["dependsOn"])}))
        .collect();
    if faults.is_empty() && coordinator::order(&graph).is_err() {
        faults.push("tasks: dependsOn이 서로 순환하지 않게 하세요.".into());
    }
    faults
}

/// Why a decision cannot run, by field. It can be empty: rules that depend on
/// the room are checked where they are applied.
pub(super) fn faults(n: &Value, d: &Value, pool: &[String]) -> Vec<String> {
    let actions = offered(n);
    let action = d["action"].as_str().unwrap_or_default();
    if !actions.contains(&action) {
        return vec![format!(
            "action: {} 중 하나를 고르세요.",
            actions.join(", ")
        )];
    }
    if action == "direct" {
        return vec!["direct: write는 true로 쓰고 taskId, preset과 모든 배열은 비우세요.".into()];
    }
    let Ok(named) = parse_participants(d, pool) else {
        return vec![format!(
            "participants: 참여자 ID {}만 쓰세요.",
            pool.join(", ")
        )];
    };
    let people = if named.is_empty() { pool } else { &named };
    let write = d["write"] == true;
    let (plans, edits) = (
        matches!(action, "work" | "plan"),
        rows(&d["tasks"]).iter().any(edits),
    );
    let rules = [
        (
            d.get("write").is_none_or(Value::is_boolean),
            "write: true 또는 false를 쓰세요.",
        ),
        (
            d.get("computerUse").is_none_or(|v| *v == false),
            "computerUse: false를 쓰세요.",
        ),
        (
            plans || rows(&d["requirements"]).is_empty(),
            "requirements: 이 행동에서는 []로 두세요.",
        ),
        (
            action != "answer" || !bounded(&d["message"], 1).is_empty(),
            "message: 사용자에게 보여 줄 답변을 쓰세요.",
        ),
        (
            action != "ask" || !rows(&d["questions"]).is_empty(),
            "questions: 사용자에게 물을 내용을 쓰세요.",
        ),
        (
            action != "consult" || consultations(n, d).is_ok(),
            "consultations: 진행자를 뺀 참여자의 ID와 1200자 이내의 질문을 쓰세요.",
        ),
        (
            !matches!(action, "team" | "consensus") || named.len() != 1,
            "participants: 두 명 이상을 넣거나 비우세요.",
        ),
        (
            parse_temporary_roles(d, people).is_ok(),
            "temporaryRoles: 이번에 참여하는 참여자의 ID와 160자 이내의 역할을 쓰세요.",
        ),
        (
            !write || matches!(action, "work" | "team" | "approve" | "resume"),
            "write: 이 행동에서는 false를 쓰세요. 변경이 필요하면 변경하는 행동을 고르세요.",
        ),
        (
            !write || n["mayEdit"] == true,
            "write: 이번 요청에서는 편집할 수 없습니다. false를 쓰세요.",
        ),
        (
            write || action != "team",
            "write: team은 변경할 때만 고르고 true를 쓰세요. 의견만 필요하면 consult나 consensus를 고르세요.",
        ),
        (
            write || action != "work" || !edits,
            "write: false인데 implement 과제가 있습니다. 사용자가 변경을 요청했으면 true로 쓰고, 확인만 원하면 과제를 verify로 바꾸세요.",
        ),
        (
            !write || action != "work" || edits,
            "tasks: write가 true이면 implement 과제가 하나 이상 있어야 합니다.",
        ),
        (
            action != "resume",
            "taskId: 이어갈 세션의 ID를 쓰고, write는 그 세션에서 가능한 값으로 쓰세요.",
        ),
    ];
    let broken = rules.into_iter().filter(|(kept, _)| !kept);
    let mut faults: Vec<String> = broken.map(|(_, text)| text.into()).collect();
    if plans {
        faults.extend(tasks(d, people));
        faults.extend(list_faults(n, d));
    }
    faults
}

/// Its author can answer only once more, so the list is checked even while a
/// task of the same answer is still wrong.
fn list_faults(n: &Value, d: &Value) -> Vec<String> {
    let tasks = rows(&d["tasks"]);
    let staged = staged(tasks);
    let steps: Vec<_> = tasks
        .iter()
        .map(|t| json!({"stepId":step_id(t, staged),"role":"work","write":edits(t)}))
        .collect();
    if steps.is_empty() {
        return Vec::new();
    }
    requirements::faults(n, d.get("requirements"), &steps)
}

/// Give an answer back to its author, once, with what to change in it.
pub(super) fn send_back(n: &mut Value, faults: &[String], answer: &Value) {
    let mut faults = faults.to_vec();
    faults.truncate(LISTED);
    if faults.is_empty() {
        faults.push("허용된 행동과 아래 형식을 확인하세요.".into());
    }
    let short = answer.to_string().chars().count() <= ANSWER;
    n["refused"] =
        json!({"faults":faults,"answer":if short { answer.clone() } else { Value::Null }});
}

/// Its author had the second try. Now the host has to finish it.
pub(crate) fn sent_back(n: &Value) -> bool {
    n["refused"].is_object()
}

pub(super) fn correction(n: &Value, base: &mut String) {
    if !sent_back(n) {
        return;
    }
    let refused = &n["refused"];
    let what = if n["deciding"] == true {
        "결정이"
    } else {
        "계획이"
    };
    base.push_str(&format!("\n직전 {what} 검증을 통과하지 못했습니다. 아직 시작한 작업은 없습니다. 다음 항목을 고쳐 전체를 다시 반환하세요."));
    for fault in rows(&refused["faults"]) {
        base.push_str(&format!("\n- {}", fault.as_str().unwrap_or_default()));
    }
    if refused["answer"].is_object() {
        base.push_str(&format!(
            "\n직전 답은 참고 자료입니다. {}",
            refused["answer"]
        ));
    }
    base.push('\n');
}

/// The request itself as one step, for work that nobody could plan in two
/// tries. The list of requirements is empty, so every sentence of the request,
/// its limits included, goes into the instruction and gets its own check.
fn plain(n: &Value, d: &Value, pool: &[String]) -> Option<Value> {
    let tasks = rows(&d["tasks"]);
    if tasks.iter().any(|t| t["scope"] == "external") {
        return None;
    }
    let limited = limited_agents(n, pool);
    let able = |id: &&String| !limited.contains(&id.as_str());
    let chosen = tasks
        .iter()
        .filter(|t| edits(t))
        .find_map(|t| pool.iter().find(|p| t["agent"] == p.as_str()))
        .filter(able);
    let agent = chosen.or_else(|| pool.iter().find(able)).or(pool.first())?;
    let mut plain = if d.is_object() { d.clone() } else { json!({}) };
    plain["tasks"] = json!([{"agent":agent,"stepId":"request","title":"요청한 작업",
        "instruction":"사용자 요청 전체를 한 단계로 처리하세요.","phase":"implement",
        "scope":"workspace","dependsOn":[],"computerUse":false}]);
    plain["requirements"] = json!([]);
    if bounded(&plain["message"], 1).is_empty() {
        plain["message"] = json!("요청 전체를 한 단계로 진행합니다.");
    }
    Some(plain)
}

/// What only the user can settle once a decision was refused twice. Nobody
/// may guess an edit or an external change. A question that was just answered
/// would not help again.
pub(super) fn question(room: &Value, n: &Value, d: &Value) -> Option<authority::Decision> {
    if delivery::routing(n) {
        return Some(authority::question(
            "요청한 외부 작업은 아직 시작하지 않았습니다.",
            "무엇을 어디까지 반영할까요?",
            &[],
        ));
    }
    let tasks = rows(&d["tasks"]);
    let edit = d["write"] == true || tasks.iter().any(edits);
    let outside = tasks.iter().any(|t| t["scope"] == "external");
    let asked = rows(&room["messages"]).iter().any(|m| {
        m["runId"].is_string()
            && m["runId"] == n["carriedFrom"]
            && rows(&m["questions"]).contains(&json!(EDIT))
    });
    (n["mayEdit"] == true && edit && !outside && !asked).then(|| {
        authority::question(
            "작업 계획을 완성하지 못해 아직 아무것도 바꾸지 않았습니다.",
            EDIT,
            &["수정해 주세요", "확인만 해 주세요"],
        )
    })
}

/// A team plan as the shared parser reads it. Older formats stay as they are.
pub(crate) fn plan(n: &Value, raw: &str) -> String {
    const FIELDS: [&str; 5] = [
        "message",
        "tasks",
        "requirements",
        "questions",
        "questionOptions",
    ];
    const TASK: [&str; 9] = [
        "stepId",
        "agent",
        "title",
        "instruction",
        "dependsOn",
        "phase",
        "scope",
        "computerUse",
        "write",
    ];
    let mut d = authority::plan(n, raw);
    if !d.is_object() {
        return raw.to_owned();
    }
    tidy(n, &mut d);
    if rows(&d["tasks"]).is_empty() {
        return d.to_string(); // A question.
    }
    let message = reply::compact(&d["message"], SUMMARY);
    d["message"] = json!(if message.is_empty() {
        "작업 계획입니다."
    } else {
        &message
    });
    for task in entries(&mut d, "tasks") {
        if task["phase"].is_null() && task.is_object() {
            task["phase"] = json!("implement");
        }
        let repeats = task["write"] == (task["phase"] != "verify");
        if let Some(fields) = task.as_object_mut() {
            fields.retain(|key, _| TASK.contains(&key.as_str()) && !(key == "write" && repeats));
        }
    }
    if let Some(fields) = d.as_object_mut() {
        fields.retain(|key, _| FIELDS.contains(&key.as_str()));
    }
    d.to_string()
}

/// Why a team plan cannot run, by field.
pub(crate) fn plan_faults(plan: &str, pool: &[String], parsed: bool) -> Vec<String> {
    let d = reply::decode(plan);
    let mut faults = Vec::new();
    if d.is_object() {
        faults = tasks(&d, pool);
        if !rows(&d["questions"]).is_empty() {
            faults.push("questions: 물을 것이 있으면 tasks를 비우고, 바로 진행할 수 있으면 questions를 비우세요.".into());
        }
        if rows(&d["tasks"]).iter().any(|t| t.get("write").is_some()) {
            faults
                .push("tasks: write 대신 phase를 쓰세요. 확인만 하는 과제는 verify입니다.".into());
        }
    }
    if faults.is_empty() && !parsed {
        faults.push("message, tasks, requirements, questions, questionOptions로 된 JSON 객체 하나만 반환하세요.".into());
    }
    faults
}

/// Ask for the plan once more, before anything has been started.
pub(crate) fn refuse_plan(
    room: &mut Value,
    index: usize,
    faults: &[String],
    plan: &str,
) -> Result<()> {
    let n = &mut room["nativeRun"];
    send_back(n, faults, &reply::decode(plan));
    n["steps"][index]["status"] = json!("waiting");
    sync(room)
}

/// The request as one step, when the second plan cannot run either.
pub(crate) fn plain_plan(n: &Value, plan: &str, pool: &[String]) -> Result<String> {
    if n["mode"] == "plan" || n["write"] != true {
        return Err("INVALID_PLAN");
    }
    let mut plain = plain(n, &reply::decode(plan), pool).ok_or("INVALID_PLAN")?;
    plain["questions"] = json!([]);
    Ok(self::plan(n, &plain.to_string()))
}

/// The planner's own words. Only the shared parser limits their length.
pub(crate) fn plan_message(n: &Value, raw: &str) -> Option<String> {
    Some(bounded(&authority::plan(n, raw)["message"], 48000)).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests;
