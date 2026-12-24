//! What an agent's answer may start. A decision that begins edits, external
//! work or a wider scope counts only as the whole answer in the known form.
//! Words around an object can quote it, show it as an example or take it
//! back, so such an object may only do what every read-only turn may do.
use super::*;
use std::ops::Deref;

const ONE_OBJECT: &str = "응답 전체를 JSON 객체 하나로만 쓰세요. 앞뒤에 다른 말을 붙이거나 같은 필드를 두 번 쓰지 마세요.";

// A line with one of these introduces somebody else's object.
const SHOWN: [&str; 14] = [
    "예시",
    "예를 들",
    "인용",
    "원문",
    "템플릿",
    "파일에 있",
    "파일 내용",
    "example",
    "e.g.",
    "quot",
    "sample",
    "template",
    "in the file",
    "from the file",
];

/// A decision that passed `decide`. No other code can turn an answer into
/// one, so nothing that carries out a decision gets around that gate.
#[derive(Debug)]
pub(super) struct Decision(Value);

impl Deref for Decision {
    type Target = Value;

    fn deref(&self) -> &Value {
        &self.0
    }
}

/// The form of a decision. An unknown or a repeated field breaks it.
#[derive(Default, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Form {
    action: Value,
    message: Value,
    write: Value,
    computer_use: Value,
    tasks: Value,
    requirements: Value,
    consultations: Value,
    questions: Value,
    question_options: Value,
    plan_task_ids: Value,
    task_id: Value,
    preset: Value,
    participants: Value,
    temporary_roles: Value,
    files: Value,
    commit: Value,
    brief: Value,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Intent {
    Direct,
    Decline,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Github {
    None,
    Push,
    Publish,
    Merge,
}

/// Whether the user's own words ask for an external change, and how far.
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Intention {
    action: Intent,
    github: Github,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FollowUp {
    write: bool,
    message: String,
}

fn object(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok().filter(Value::is_object)
}

// Serde also accepts a list for a struct. A decision is an object.
fn whole<T: serde::de::DeserializeOwned>(raw: &str) -> Option<T> {
    let text = reply::content(raw);
    text.starts_with('{')
        .then(|| serde_json::from_str(text).ok())
        .flatten()
}

fn known(raw: &str) -> Option<Value> {
    let mut d = json!(whole::<Form>(raw)?);
    d.as_object_mut()?.retain(|_, value| !value.is_null());
    Some(d)
}

/// The only object of an answer, at its end and below the words that lead to
/// it. A quotation, an example or a copy of what the user sent is no answer.
fn last_object<'a>(n: &Value, raw: &'a str) -> Option<&'a str> {
    let text = raw.trim();
    let (lead, rest) = text.split_at(text.find('{')?);
    let (lead, body) = match rest.strip_suffix("```") {
        Some(body) => {
            let (lead, language) = lead.rsplit_once("```")?;
            matches!(language.trim(), "" | "json").then_some((lead, body))?
        }
        None => (lead.strip_suffix("HABLYU_DECISION ").unwrap_or(lead), rest),
    };
    let above = lead.trim_end().lines().last().unwrap_or_default();
    let above = above.to_lowercase();
    let bare = |text: &str| text.split_whitespace().collect::<String>();
    let sent = |key: &str| bare(n[key].as_str().unwrap_or_default()).contains(&bare(body));
    (object(body).is_some()
        && (lead.is_empty() || lead.ends_with('\n'))
        && !lead.contains("```")
        && !SHOWN.iter().any(|word| above.contains(word))
        && !sent("text")
        && !sent("priorRequest"))
    .then(|| body.trim())
}

/// Nothing in it asks for more than a read-only turn holds. The host never
/// lets a plan edit before its approval, whatever the plan says.
fn ordinary(d: &Value) -> bool {
    let off = |v: &Value| v.is_null() || *v == false;
    let plan = d["action"] == "plan";
    let inside = |t: &Value| {
        (t["scope"].is_null() || t["scope"] == "workspace")
            && off(&t["computerUse"])
            && (plan || off(&t["write"]))
    };
    matches!(
        d["action"].as_str(),
        Some("answer" | "ask" | "consult" | "consensus" | "plan" | "work")
    ) && (plan || off(&d["write"]))
        && off(&d["computerUse"])
        && off(&d["commit"])
        && rows(&d["files"]).is_empty()
        && rows(&d["tasks"]).iter().all(inside)
}

fn wrong_form(raw: &str) -> String {
    let fields = json!(Form::default());
    let extra = object(reply::content(raw)).and_then(|d| {
        let mut names = d.as_object()?.keys();
        names.find(|name| fields.get(name).is_none()).cloned()
    });
    match extra {
        Some(name) => format!(
            "{}: 결정에 없는 필드입니다. 빼세요.",
            bounded(&json!(name), 40)
        ),
        None => ONE_OBJECT.into(),
    }
}

/// The decision in an answer, or what its author has to change first.
pub(super) fn decide(n: &Value, raw: &str) -> std::result::Result<Decision, String> {
    if delivery::checking(n) {
        let intention = whole::<Intention>(raw).ok_or(ONE_OBJECT)?;
        return Ok(Decision(json!(intention)));
    }
    let known = known(raw);
    let found = || object(reply::content(raw)).or_else(|| object(last_object(n, raw)?));
    let mut d = known.clone().or_else(found).ok_or(ONE_OBJECT)?;
    if ordinary(&d) && !delivery::routing(n) {
        slips::tidy(n, &mut d);
    } else if known.is_none() {
        return Err(wrong_form(raw));
    }
    Ok(Decision(d))
}

/// A question of the host itself. It never starts anything.
pub(super) fn question(message: &str, question: &str, options: &[&str]) -> Decision {
    Decision(json!({"action":"ask","write":false,"message":message,
        "questions":[question],"questionOptions":[options]}))
}

/// Whether a note asks for one more edit, and the words for the user. Only
/// the whole answer can say yes.
pub(super) fn follow_up(raw: &str) -> Option<(bool, String)> {
    let (write, message) = match whole::<FollowUp>(raw) {
        Some(answer) => (answer.write, answer.message),
        None => {
            let d = object(last_object(&Value::Null, raw)?)?;
            (d["write"] == false).then(|| (false, bounded(&d["message"], 48000)))?
        }
    };
    (!message.trim().is_empty()).then_some((write, message))
}

/// The object of a plan. Its run already holds all that a plan can use.
pub(super) fn plan(n: &Value, raw: &str) -> Value {
    let d = reply::decode(raw);
    if d.is_null() {
        return last_object(n, raw).map_or(Value::Null, reply::decode);
    }
    d
}

#[cfg(test)]
mod tests;
