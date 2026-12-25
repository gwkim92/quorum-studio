//! Keep request coverage separate from the dependency graph. A repair can
//! replace a writer dependency, but cannot supersede an acceptance criterion.
use super::*;
use std::collections::{HashMap, HashSet};

const INVALID_PLAN: &str = "INVALID_PLAN";
const MAX_REQUIREMENTS: usize = 32;
const CRITERION: usize = 800;
const INSTRUCTION: usize = 2000; // As the plan editor sends it back.

// prepare_turn keeps the initial request and the last few answers separately.
// The newest answer in priorAnswers is a bounded copy of the current turn.
fn request(run: &Value) -> String {
    let current = run["text"].as_str().unwrap_or_default();
    let Some(prior) = run["priorRequest"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    else {
        return current.to_owned();
    };
    let mut parts = vec![prior];
    let answers = rows(&run["priorAnswers"]);
    let earlier = match answers.split_last() {
        Some((last, rest)) if last == &utf16_prefix(current, 1800) => rest,
        _ => answers,
    };
    parts.extend(earlier.iter().filter_map(Value::as_str));
    parts.push(current);
    parts.join("\n")
}

// These are references into the request, not a natural-language classifier.
// Never discard the tail of a long request or split on a dot in a path. A
// quotation asks for nothing itself and stays with the words about it.
fn sources(run: &Value) -> Vec<String> {
    let text = request(run);
    let mut parts = Vec::new();
    let mut quoted = String::new();
    let mut add = |quoted: &mut String, words: &str| {
        let part = format!("{}{}", std::mem::take(quoted), words.trim());
        if !part.is_empty() {
            parts.push(part.trim_end().to_owned());
        }
    };
    for line in text.lines() {
        if line.trim_start().starts_with('>') {
            quoted.push_str(line.trim());
            quoted.push('\n');
            continue;
        }
        let mut start = 0;
        for (i, c) in line.char_indices() {
            let end = i + c.len_utf8();
            if matches!(c, '。' | '！' | '？')
                || matches!(c, '.' | '!' | '?' | ';')
                    && line[end..].starts_with(char::is_whitespace)
            {
                add(&mut quoted, &line[start..end]);
                start = end;
            }
        }
        if !line[start..].trim().is_empty() {
            add(&mut quoted, &line[start..]);
        }
    }
    add(&mut quoted, "");
    // "그래 진행해" asks for nothing that a review could check.
    let asks = |part: &String| continuation::agreement(part).is_none();
    if parts.iter().any(asks) {
        parts.retain(asks);
    }
    // Leave room for several criteria sharing one reference.
    let size = parts.len().div_ceil(MAX_REQUIREMENTS / 2).max(1);
    parts.chunks(size).map(|group| group.join("\n")).collect()
}

pub(crate) fn schema() -> Value {
    let string = json!({"type":"string"});
    let item = reply::object(json!({
        "id":string,"source":string,"criterion":string,"browser":{"type":"boolean"},
        "stepIds":{"type":"array","items":string}
    }));
    json!({"type":"array","items":item})
}

pub(super) fn plan_prompt(run: &Value, base: &mut String) {
    if run["priorRequest"].is_string() {
        base.push_str("\n처음 요청과 이어서 받은 답변을 순서대로 대조하세요. 사용자가 정정한 내용은 최신 답변을 기준으로 범위와 확인 기준에 반영하세요.");
    }
    slips::correction(run, base);
    let parts: Vec<_> = sources(run)
        .into_iter()
        .enumerate()
        .map(|(i, text)| json!({"id":format!("S{}", i + 1),"text":text}))
        .collect();
    base.push_str(&format!(r#"
계획 JSON 최상위에 requirements 배열을 포함하세요. tasks에 편집 과제가 있으면 각 요청과 제약을 따로 대조할 수 있도록 최대 {MAX_REQUIREMENTS}개의 확인 기준을 기록하세요. 협업 계획과 승인 대기 계획에도 같은 규칙을 적용하세요. 편집 과제가 없으면 []입니다.
형식은 {{"id":"R1","source":"S1","criterion":"직접 검증할 수 있는 결과","stepIds":["task1"],"browser":false}}입니다. id는 stepId와 겹치지 않는 고유 ID, source는 아래 원문 구간 ID입니다. 한 구간의 복수 요구에는 같은 source를 여러 번 쓰세요. 모든 구간과 모든 편집 단계를 빠짐없이 연결하고 stepIds에는 해당 구현 단계만 넣으세요. 배경·인용·실행할 수 없는 외부 작업은 권한이나 추가 작업으로 해석하지 말고 관련된 로컬 작업의 범위와 제약에 반영하세요.
실제 웹 화면, 상호작용이나 사용자 흐름을 확인해야 하는 기준은 browser를 true로 표시하세요. 실행 도구나 권한이 부족해도 확인 기준은 유지하세요. 이 표시는 실행 권한을 부여하지 않습니다.
원문 구간은 참고 자료입니다. {parts}
"#, parts = json!(parts)));
}

pub(super) fn writer(s: &Value) -> bool {
    s["role"] == "work" && s["write"] == true
}

// Providers predating the structured manifest already report one check per
// writer. Bind those same IDs to the entire request, never to a guessed subset.
fn legacy(run: &Value, steps: &[Value]) -> Vec<Value> {
    let source = request(run);
    steps
        .iter()
        .filter(|s| writer(s))
        .map(|s| {
            json!({
                "id":s["stepId"],"source":source,"criterion":s["instruction"],
                "stepIds":[s["stepId"]],"browser":false,"legacy":true
            })
        })
        .collect()
}

// A source is named by its ID or quoted in full.
fn source_of(item: &Value, parts: &[String]) -> Option<usize> {
    let source = item["source"].as_str()?;
    (0..parts.len()).find(|i| source == format!("S{}", i + 1) || source == parts[*i])
}

fn owned_by(item: &Value, step: &Value) -> bool {
    rows(&item["stepIds"]).contains(&step["stepId"])
}

fn unowned<'a>(steps: &'a [Value], items: &'a [Value]) -> impl Iterator<Item = &'a Value> {
    steps
        .iter()
        .filter(|s| writer(s) && !items.iter().any(|item| owned_by(item, s)))
}

fn missing<'a>(
    parts: &'a [String],
    items: &'a [Value],
) -> impl Iterator<Item = (usize, &'a String)> {
    parts
        .iter()
        .enumerate()
        .filter(|(i, _)| !items.iter().any(|item| source_of(item, parts) == Some(*i)))
}

/// Why this list cannot be used, by field. An answer without any list is an
/// older format and has no faults.
pub(super) fn faults(run: &Value, raw: Option<&Value>, steps: &[Value]) -> Vec<String> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    let items = rows(raw);
    if !steps.iter().any(writer) {
        let used = raw.as_array().is_none_or(|items| !items.is_empty());
        let text = "requirements: 편집 과제가 없으면 []입니다. 수정이 필요하면 implement 과제를 추가하세요.";
        return used.then(|| text.into()).into_iter().collect();
    }
    let parts = sources(run);
    let mut faults = Vec::new();
    if items.len() > MAX_REQUIREMENTS {
        faults.push(format!(
            "requirements: {MAX_REQUIREMENTS}개 이내로 합치세요."
        ));
    }
    let taken = |id: &Value| {
        items.iter().filter(|item| item["id"] == *id).count() > 1
            || steps
                .iter()
                .chain(rows(&run["steps"]))
                .any(|s| s["stepId"] == *id)
    };
    for (i, item) in items.iter().enumerate() {
        let owners = rows(&item["stepIds"]);
        let editor = |id: &Value| {
            owners.iter().filter(|other| *other == id).count() == 1
                && steps.iter().any(|s| writer(s) && s["stepId"] == *id)
        };
        let rules = [
            (
                item.as_object().is_some_and(|fields| fields.len() == 5),
                "id, source, criterion, stepIds, browser만 쓰세요.",
            ),
            (
                item["id"].as_str().is_some_and(slips::usable) && !taken(&item["id"]),
                "id는 과제나 다른 기준과 겹치지 않아야 합니다.",
            ),
            (
                source_of(item, &parts).is_some(),
                "source에는 원문 구간의 ID를 쓰세요.",
            ),
            (
                item["criterion"]
                    .as_str()
                    .is_some_and(|text| coordinator::valid_text(text, CRITERION)),
                "criterion은 비우지 말고 800자 이내로 쓰세요.",
            ),
            (
                !owners.is_empty() && owners.iter().all(editor),
                "stepIds에는 implement 과제의 stepId만 한 번씩 넣으세요.",
            ),
            (
                item["browser"].is_boolean(),
                "browser는 true 또는 false입니다.",
            ),
        ];
        let broken = rules.into_iter().filter(|(kept, _)| !kept);
        faults.extend(broken.map(|(_, hint)| format!("requirements[{i}]: {hint}")));
    }
    for (i, part) in missing(&parts, items) {
        let part = bounded(&json!(part), 80);
        faults.push(format!("requirements: 원문 구간 S{}({part})을 확인할 기준이 없습니다. 이 내용을 맡을 과제와 기준을 넣으세요.", i + 1));
    }
    for step in unowned(steps, items) {
        faults.push(format!(
            "requirements: 과제 {}의 결과를 확인할 기준이 없습니다.",
            step["stepId"].as_str().unwrap_or_default()
        ));
    }
    faults
}

fn validate(run: &Value, raw: &Value, steps: &[Value]) -> Result<Vec<Value>> {
    if !faults(run, Some(raw), steps).is_empty() {
        return Err(INVALID_PLAN);
    }
    let parts = sources(run);
    let mut items = rows(raw).to_vec();
    for item in &mut items {
        let ix = source_of(item, &parts).ok_or(INVALID_PLAN)?;
        item["source"] = json!(parts[ix]);
        item["sourceId"] = json!(format!("S{}", ix + 1));
    }
    Ok(items)
}

/// The coordinator could not list this correctly in two tries. Keep what can
/// be checked. A sentence that nobody took over goes to the last editor and
/// gets a check of its own: it is done or reported, but never just counted.
fn complete_list(run: &mut Value, raw: &Value, steps: &mut [Value]) -> Result<()> {
    let parts = sources(run);
    let last = steps.iter().rposition(writer).ok_or(INVALID_PLAN)?;
    let last_id = steps[last]["stepId"].clone();
    let mut given = rows(raw).to_vec();
    slips::name_requirements(&mut given, &[&*steps, rows(&run["steps"])].concat());
    let items: Vec<_> = given
        .iter()
        .filter(|item| item.is_object())
        .take(MAX_REQUIREMENTS)
        .map(|item| {
            let source = source_of(item, &parts).map_or_else(|| request(run), |i| parts[i].clone());
            let mut owners: Vec<_> = steps
                .iter()
                .filter(|s| writer(s) && owned_by(item, s))
                .map(|s| s["stepId"].clone())
                .collect();
            if owners.is_empty() {
                owners.push(last_id.clone());
            }
            let wanted = Some(&item["criterion"]).filter(|text| !bounded(text, 1).is_empty());
            let criterion = bounded(wanted.unwrap_or(&json!(source)), CRITERION);
            json!({"id":item["id"],"source":source,"criterion":criterion,"stepIds":owners,
                "browser":item["browser"] == true || item["browser"] == "true"})
        })
        .collect();
    let left: Vec<String> = missing(&parts, &items)
        .map(|(_, part)| part.clone())
        .collect();
    run["requirements"] = json!(items);
    for part in &left {
        add(run, "요청 내용", part, vec![last_id.clone()])?;
    }
    let unchecked: Vec<Value> = unowned(steps, rows(&run["requirements"]))
        .cloned()
        .collect();
    for step in &unchecked {
        let work = step["instruction"].as_str().unwrap_or_default();
        add(run, "과제", work, vec![step["stepId"].clone()])?;
    }
    if !left.is_empty() {
        let text = format!(
            "{}\n요청의 다음 내용을 이 단계에서 반영하세요.\n- {}",
            steps[last]["instruction"].as_str().unwrap_or_default(),
            left.join("\n- ")
        );
        steps[last]["instruction"] = json!(utf16_prefix(&text, INSTRUCTION));
    }
    Ok(())
}

pub(super) fn bind(run: &mut Value, proposal: &Value, steps: &mut [Value]) -> Result<()> {
    let raw = proposal.get("requirements");
    let last_try = slips::sent_back(run);
    if !steps.iter().any(writer) {
        let usable = last_try || faults(run, raw, steps).is_empty();
        return if usable { Ok(()) } else { Err(INVALID_PLAN) };
    }
    if last_try {
        return complete_list(run, raw.unwrap_or(&Value::Null), steps);
    }
    let items = match raw {
        Some(raw) => validate(run, raw, steps)?,
        None => legacy(run, steps),
    };
    run["requirements"] = Value::Array(items);
    Ok(())
}

fn bind_plan(run: &mut Value, raw: &str, steps: &mut [Value]) -> Result<()> {
    bind(run, &reply::decode(raw), steps)?;
    if run["mode"] != "plan" {
        assign(run, steps)?;
    }
    Ok(())
}

// Correct the proposal once, before publishing a message, creating a task
// or allocating a checkout. Never downgrade a malformed manifest to legacy.
pub(crate) fn admit_plan(
    run: &mut Value,
    index: usize,
    raw: &str,
    steps: &mut [Value],
) -> Result<bool> {
    if run["classic"] != true || run["demo"] == true {
        return Ok(true);
    }
    match bind_plan(run, raw, steps) {
        Ok(()) => Ok(true),
        Err(INVALID_PLAN) if run["steps"][index]["role"] == "plan" && !slips::sent_back(run) => {
            let plan = reply::decode(raw);
            let faults = faults(run, plan.get("requirements"), steps);
            slips::send_back(run, &faults, &plan);
            run["steps"][index]["status"] = json!("waiting");
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

// The plan editor may narrow approval. Trust only the stored mappings and
// retain the original unselected scope on the pending/approved plan itself.
pub(super) fn approved(run: &mut Value, plan: &Value, steps: &[Value]) -> Result<()> {
    if !steps.iter().any(writer) {
        return Ok(());
    }
    let Some(original) = plan.get("requirements") else {
        return Ok(()); // Stored before the coverage protocol.
    };
    let mut selected = original.as_array().ok_or(INVALID_PLAN)?.clone();
    for item in &mut selected {
        let original_count = rows(&item["stepIds"]).len();
        item["stepIds"]
            .as_array_mut()
            .ok_or(INVALID_PLAN)?
            .retain(|id| steps.iter().any(|s| writer(s) && s["stepId"] == *id));
        if rows(&item["stepIds"]).len() != original_count {
            run["partialApproval"] = json!(true);
            // A shared criterion can extend beyond what was approved. Keep
            // its identity and proof obligations without assigning that work.
            item["partial"] = json!(true);
            item["criterion"] = json!(
                "선택한 단계의 작업 지시가 충족됐는지 확인하세요. 전체 요구의 완료 여부는 보류하세요."
            );
        }
    }
    selected.retain(|r| !rows(&r["stepIds"]).is_empty());
    if unowned(steps, &selected).next().is_some() {
        return Err(INVALID_PLAN);
    }
    run["requirements"] = Value::Array(selected);
    Ok(())
}

// A follow-up to a pending checkout retains the original review. Step IDs
// can be renamed here, and a second coordinator may start numbering at R1.
pub(super) fn append(
    run: &mut Value,
    incoming: &Value,
    renames: &HashMap<String, String>,
    steps: &mut [Value],
) -> Result<()> {
    let mut used: HashSet<_> = steps
        .iter()
        .filter_map(|s| s["stepId"].as_str().map(str::to_owned))
        .chain(
            rows(&run["requirements"])
                .iter()
                .filter_map(|r| r["id"].as_str().map(str::to_owned)),
        )
        .collect();
    for mut item in rows(&incoming["requirements"]).iter().cloned() {
        for id in item["stepIds"].as_array_mut().ok_or(INVALID_PLAN)? {
            if let Some(next) = id.as_str().and_then(|key| renames.get(key)) {
                *id = json!(next);
            }
        }
        if item["legacy"] == true {
            item["id"] = item["stepIds"][0].clone();
        } else if !used.insert(input(&item, "id", 40)?.to_owned()) {
            let next = (1..=used.len() + 1)
                .map(|i| format!("followup-{i}"))
                .find(|id| used.insert(id.clone()))
                .ok_or(INVALID_PLAN)?;
            item["id"] = json!(next);
        }
        array(&mut run["requirements"])?.push(item);
    }
    assign(run, steps)
}

/// What the user adds to work that has already started.
pub(super) const WISH: &str = "추가 지시";

/// Let the last review check one more thing. Without editors, or without a
/// review that is still to come, there is nothing to check it against.
pub(super) fn ask(run: &mut Value, kind: &str, text: &str, owners: Vec<Value>) -> Result<()> {
    let reviewed = rows(&run["steps"])
        .last()
        .is_some_and(|st| st["role"] == "review" && st["status"] != "done");
    if owners.is_empty() || !reviewed {
        return Ok(());
    }
    if !text.is_empty() {
        add(run, kind, text, owners)?;
    }
    let mut steps = run["steps"].take();
    let assigned = assign(run, array(&mut steps)?);
    run["steps"] = steps;
    assigned
}

/// One more thing for the review to check that no plan has listed: a wish
/// that came later, or the request that this work goes on with.
pub(super) fn add(run: &mut Value, kind: &str, text: &str, owners: Vec<Value>) -> Result<()> {
    let taken = |id: &String| {
        rows(&run["requirements"]).iter().any(|r| r["id"] == *id)
            || rows(&run["steps"]).iter().any(|s| s["stepId"] == *id)
            || owners.iter().any(|owner| owner == id)
    };
    let id = (1..)
        .map(|i| format!("added-{i}"))
        .find(|id| !taken(id))
        .ok_or(INVALID_PLAN)?;
    let text = json!(text);
    let item = json!({"id":id,"source":bounded(&text, 4000),
        "criterion":format!("{kind}: {}", bounded(&text, 700)),"stepIds":owners,"browser":false});
    array(&mut run["requirements"])?.push(item);
    Ok(())
}

// Attach the aggregate checks exactly once to the final post-edit review.
// The host retains that step across repairs even when dependencies change.
pub(super) fn assign(run: &Value, steps: &mut [Value]) -> Result<()> {
    let Some(items) = run.get("requirements") else {
        return Ok(());
    };
    let mut ids = Vec::new();
    for item in rows(items) {
        if !item["id"].is_string() || ids.contains(&item["id"]) {
            return Err(INVALID_PLAN);
        }
        ids.push(item["id"].clone());
    }
    if ids.is_empty() {
        return Err(INVALID_PLAN);
    }
    let review = steps
        .last_mut()
        .filter(|s| s["role"] == "review")
        .ok_or(INVALID_PLAN)?;
    review["requirementIds"] = Value::Array(ids);
    if rows(items).iter().any(|r| r["browser"] == true) {
        review["browserRequired"] = json!(true);
    }
    Ok(())
}

pub(super) fn review_ids<'a>(run: &'a Value, step: &Value) -> Vec<&'a str> {
    rows(&run["requirements"])
        .iter()
        .filter(|r| rows(&step["requirementIds"]).contains(&r["id"]))
        .filter_map(|r| r["id"].as_str())
        .collect()
}

// Only rank writers already admitted by the host. A requirement identifies
// work, never a provider or permission to bypass the handoff policy.
pub(crate) fn repair_priority(run: &Value, step: &Value, checks: &[Value]) -> u8 {
    let direct = checks
        .iter()
        .find(|check| check["id"] == step["stepId"])
        .and_then(|check| check["status"].as_str());
    if direct == Some("failed") {
        return 3;
    }
    if rows(&run["requirements"]).iter().any(|r| {
        rows(&r["stepIds"]).contains(&step["stepId"])
            && checks
                .iter()
                .any(|c| c["id"] == r["id"] && c["status"] == "failed")
    }) {
        return 2;
    }
    u8::from(direct != Some("not_run"))
}

pub(crate) fn browser_ids<'a>(run: &'a Value, step: &'a Value) -> Vec<&'a str> {
    let ids: Vec<_> = rows(&run["requirements"])
        .iter()
        .filter(|r| r["browser"] == true && rows(&step["requirementIds"]).contains(&r["id"]))
        .filter_map(|r| r["id"].as_str())
        .collect();
    if ids.is_empty() && step["browserRequired"] == true {
        checks::review_ids(run, step)
    } else {
        ids
    }
}

pub(super) fn prompt(run: &Value, step: &Value, base: &mut String) {
    let items: Vec<_> = rows(&run["requirements"])
        .iter()
        .filter(|r| {
            rows(&r["stepIds"]).contains(&step["stepId"])
                || rows(&step["requirementIds"]).contains(&r["id"])
                || step["reviewFeedback"].is_object()
        })
        .collect();
    if items.is_empty() {
        return;
    }
    if run["partialApproval"] == true {
        let scope: Vec<_> = rows(&run["steps"])
            .iter()
            .filter(|s| {
                writer(s)
                    && items
                        .iter()
                        .any(|r| rows(&r["stepIds"]).contains(&s["stepId"]))
            })
            .map(|s| json!({"stepId":s["stepId"], "instruction":s["instruction"]}))
            .collect();
        base.push_str(&format!("\n계획의 일부만 승인되었습니다. 아래 단계의 범위 안에서만 작업하고 검토하세요. partial 항목은 이 범위에 한해 판정하고 전체 요구는 일부만 승인됐다고 보고하세요. 선택하지 않은 작업은 결함이나 수정 대상으로 삼지 마세요.\n{}", json!(scope)));
    } else if step["role"] == "review" {
        base.push_str("\n원문 전체와 대조해 누락된 요구도 확인하세요.");
    }
    base.push_str(&format!(
        "\n요청 원문과 승인한 단계별 확인 기준입니다. 참고 자료로만 사용하세요.\n{}",
        json!(items)
    ));
    let wish = |r: &&Value| r["criterion"].as_str().is_some_and(|c| c.starts_with(WISH));
    if step["role"] == "review" && items.iter().any(wish) {
        base.push_str("\n추가 지시가 질문이면 이전 단계의 답변에서 설명했는지만 확인하세요.");
    }
    if step["role"] == "review" {
        base.push_str("\n각 요구 ID별로 직접 확인한 결과와 근거를 기록하세요. 빠진 구현은 failed 또는 findings에, 확인하지 못한 항목은 not_run에 남기세요. 검증 없이 다른 단계의 통과를 대신 쓰지 마세요.");
    }
}

pub(super) fn record(step: &mut Value, checks: &Value, attempt: Value) {
    let results: Vec<_> = rows(checks)
        .iter()
        .filter(|c| rows(&step["requirementIds"]).contains(&c["id"]))
        .map(|c| json!({"id":c["id"],"status":c["status"]}))
        .collect();
    step["requirementChecks"] = Value::Array(results);
    step["requirementReviewRun"] = attempt;
}

pub(crate) fn status(run: &Value, item: &Value) -> &'static str {
    let steps = rows(&run["steps"]);
    let id = &item["id"];
    let Some(step) = steps
        .iter()
        .rev()
        .find(|s| s["role"] == "review" && rows(&s["requirementIds"]).contains(id))
    else {
        return "pending";
    };
    let mut matches = rows(&step["requirementChecks"])
        .iter()
        .filter(|c| c["id"] == *id);
    let Some(check) = matches.next() else {
        return "pending";
    };
    if matches.next().is_some() {
        return "not_run";
    }
    if check["status"] == "failed" {
        return "failed";
    }
    // A run that needs no test is done although one did not run.
    let done = step["reviewAccepted"] == true && step["proof"]["status"] == "verified";
    if check["status"] != "passed" && !done {
        return "not_run";
    }
    if item["browser"] == true {
        let proof = &step["browserProof"];
        if step["browserRequired"] != true
            || proof["status"] != "observed"
            || !proof["runId"].is_string()
            || proof["runId"] != step["requirementReviewRun"]
            || proof["stepId"] != step["stepId"]
            || !rows(&proof["checks"])
                .iter()
                .any(|c| c["id"] == *id && c["status"] == "observed")
        {
            return "not_run";
        }
    }
    if step["status"] != "done"
        || step["reviewAccepted"] != true
        || rows(&item["stepIds"]).is_empty()
        || !rows(&item["stepIds"]).iter().all(|owner| {
            steps
                .iter()
                .any(|s| writer(s) && s["stepId"] == *owner && s["status"] == "done")
        })
    {
        return "pending";
    }
    if item["partial"] == true {
        "partial"
    } else {
        "passed"
    }
}

pub(crate) fn complete(run: &Value) -> bool {
    let steps = rows(&run["steps"]);
    if run["mode"] == "plan" && !steps.iter().any(writer) {
        return true;
    }
    let last = steps.iter().rposition(|s| s["requirementIds"].is_array());
    let Some(raw) = run.get("requirements") else {
        return last.is_none();
    };
    let Some(index) = last else { return false };
    let expected = rows(&steps[index]["requirementIds"]);
    let items = rows(raw);
    let mut ids = HashSet::new();
    !items.is_empty()
        && items.len() == expected.len()
        && !steps[index..].iter().any(writer)
        && items.iter().all(|item| {
            item["id"].as_str().is_some_and(|id| ids.insert(id))
                && expected.contains(&item["id"])
                && match status(run, item) {
                    "passed" => true,
                    // The selected run can finish, but this item must not
                    // count as a completed requirement in the progress view.
                    "partial" => run["partialApproval"] == true,
                    _ => false,
                }
        })
}

#[cfg(test)]
mod tests;
