use super::*;

pub(super) fn decode(raw: &str) -> Value {
    let mut clean = raw.trim();
    if let Some(fenced) = clean
        .strip_prefix("```")
        .and_then(|s| s.strip_suffix("```"))
    {
        clean = fenced.strip_prefix("json").unwrap_or(fenced).trim();
    }
    if let Ok(v) = serde_json::from_str::<Value>(clean) {
        if v.is_object()
            && (v["message"].is_string()
                || v["action"].is_string()
                || v["questions"].is_array()
                || v["consultations"].is_array())
        {
            return v;
        }
    }
    let mut lines = clean.lines().collect::<Vec<_>>();
    let mut out = json!({});
    while let Some(line) = lines.last() {
        let line = line.trim().trim_matches(['`', '*', '_']);
        if line.is_empty() {
            lines.pop();
            continue;
        }
        let Some((tag, value)) = line.split_once(char::is_whitespace) else {
            break;
        };
        match tag {
            "HABLYU_RESULT" => {
                let mut parts = value.split_whitespace();
                let status = parts.next().unwrap_or("");
                if !matches!(status, "done" | "blocked" | "unverified") {
                    break;
                }
                out["status"] = json!(status);
                out["reason"] = json!(parts.next().unwrap_or("other"));
                out["need"] = json!(parts.next());
            }
            "HABLYU_DECISION" | "HABLYU_CONSULT" | "HABLYU_QUESTIONS" | "HABLYU_BRIEF"
            | "HABLYU_TASKS" => {
                let Ok(v) = serde_json::from_str::<Value>(value.trim()) else {
                    break;
                };
                if tag == "HABLYU_DECISION" {
                    if !v.is_object() {
                        break;
                    }
                    out = v;
                } else {
                    let key = match tag {
                        "HABLYU_CONSULT" => "consultations",
                        "HABLYU_QUESTIONS" => "questions",
                        "HABLYU_TASKS" => "tasks",
                        _ => "brief",
                    };
                    out[key] = v;
                }
            }
            _ => break,
        }
        lines.pop();
    }
    if out.as_object().is_none_or(|o| o.is_empty()) {
        return Value::Null;
    }
    if !out["message"].is_string() {
        out["message"] = json!(lines.join("\n").trim());
    }
    out
}

fn compact(v: &Value, limit: usize) -> String {
    let source = v
        .as_str()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if source.encode_utf16().count() <= limit {
        return source;
    }
    let mut left = limit - 1;
    let mut result: String = source
        .chars()
        .take_while(|c| {
            if let Some(next) = left.checked_sub(c.len_utf16()) {
                left = next;
                true
            } else {
                false
            }
        })
        .collect();
    result.push('…');
    result
}
pub(super) fn questions(row: &mut Value, d: &Value) {
    let raw = rows(&d["questions"]);
    let aligned = rows(&d["questionOptions"]).len() == raw.len();
    let mut questions = Vec::new();
    let mut choices = Vec::new();
    for (i, q) in raw.iter().enumerate() {
        let text = compact(if q.is_string() { q } else { &q["question"] }, 500);
        if text.is_empty() || questions.contains(&text) {
            continue;
        }
        let opts = if q.is_object() {
            rows(&q["options"])
        } else if aligned {
            rows(&d["questionOptions"][i])
        } else {
            &[]
        };
        let mut list = Vec::new();
        for option in opts {
            let text = compact(option, 40);
            if !text.is_empty() && !list.contains(&text) {
                list.push(text);
            }
            if list.len() == 3 {
                break;
            }
        }
        questions.push(text);
        choices.push(list);
        if questions.len() == 3 {
            break;
        }
    }
    if !questions.is_empty() {
        row["questions"] = json!(questions);
    }
    if choices.iter().any(|v| !v.is_empty()) {
        row["questionOptions"] = json!(choices);
    }
}

pub(crate) fn plan_question(raw: &str) -> bool {
    let d = decode(raw);
    !rows(&d["questions"]).is_empty() && rows(&d["tasks"]).is_empty()
}
pub(crate) fn ask_plan(
    room: &mut Value,
    index: usize,
    raw: &str,
    usage: Option<Value>,
) -> Result<()> {
    let d = decode(raw);
    let n = &mut room["nativeRun"];
    let mut row = message(
        input(&n["steps"][index], "agent", 12)?,
        &bounded(&d["message"], 48000),
    );
    questions(&mut row, &d);
    if rows(&row["questions"]).is_empty() {
        return Err("INVALID_PLAN");
    }
    row["runId"] = n["id"].clone();
    row["coordinator"] = json!(true);
    if let Some(usage) = usage {
        row["nativeUsage"] = usage;
    }
    n["steps"][index]["status"] = json!("done");
    n["awaitingReply"] = json!(true);
    array(&mut room["messages"])?.push(row);
    sync(room)
}

pub(super) fn context(room: &Value, st: &Value, previous: &mut String) {
    let n = &room["nativeRun"];
    if !rows(&st["steering"]).is_empty() {
        previous.push_str(&format!(
            "\n현재 요청에 추가한 사용자 지시입니다. 기존 권한은 유지합니다.\n{}",
            st["steering"]
        ));
    }
    // Retries have a fresh run ID but retain their batch and completed
    // prerequisites. Relay each earlier opinion only to its own conclusion.
    let completed_opinion = |m: &Value| {
        n["retry"] == true
            && st["stepId"] == "conclude"
            && n["batch"].is_string()
            && m["nativeBatch"] == n["batch"]
            && m["opinion"] == true
            && m["nativeStep"] == m["stepId"]
            && m["taskId"].is_null()
            && rows(&st["dependsOn"]).contains(&m["stepId"])
            && rows(&n["steps"]).iter().any(|s| {
                s["status"] == "done" && s["stepId"] == m["stepId"] && s["agent"] == m["author"]
            })
    };
    let exchanges: Vec<_> = rows(&room["messages"]).iter().rev().filter(|m| {
        if ["private","hidden","internal","error","pending","interrupted"].iter().any(|k| m[*k] == true)
            || m["author"] == "mail" {
            return false;
        }
        m["runId"] == n["id"] && (m["opinion"] == true
            || m["stepId"].as_str().is_some_and(|s| s.starts_with("consult-"))
            || (st["role"] == "review" && m["steering"] == true))
            || completed_opinion(m)
            || n["carriedFrom"].is_string() && m["runId"] == n["carriedFrom"] && m["taskId"].is_null()
    }).take(12).map(|m|json!({"agent":m["author"],"text":bounded(&m["text"],2600),"questions":m["questions"],"questionOptions":m["questionOptions"],"observations":m["observations"]})).collect();
    if n["mode"] == "team"
        && (!rows(&n["priorOpinions"]).is_empty() || n["priorObservation"].is_string())
    {
        previous.push_str(&format!(
            "\n앞서 받은 팀 의견과 관찰 결과입니다. 현재 요청에 맞는 범위에서만 참고하세요.\n{}",
            json!({"opinions":n["priorOpinions"],"observation":n["priorObservation"]})
        ));
    }
    if !exchanges.is_empty() || n["priorRequest"].is_string() {
        previous.push_str(&format!("\n이전 요청, 팀 의견과 관찰 기록입니다. 이번 사용자 답변을 반영하고 이미 받은 답을 다시 묻지 마세요.\n{}",json!({"request":n["priorRequest"],"answers":n["priorAnswers"],"exchanges":exchanges})));
    }
    if st["role"] == "review" && (n["autoReview"] == true || n["mode"] == "ship") {
        let paths: Vec<_> = rows(&room["nativeCheckpoints"])
            .iter()
            .filter(|c| {
                c["batch"] == n["batch"]
                    && c["runId"] == n["id"]
                    && c["worktree"] == n["selectedWorktree"]
            })
            .flat_map(|c| rows(&c["changes"]))
            .filter(|v| v["undone"] != true)
            .filter_map(|v| v["path"].as_str())
            .filter(|p| {
                crate::source::allowed(p) && p.len() <= 320 && !rooms::contains_credential(p)
            })
            .take(8)
            .collect();
        previous.push_str(&format!("\n변경된 파일을 기준으로 Git Diff를 직접 확인하세요. 변경 경로 목록은 참고 자료입니다.\n{}",json!(paths)));
    }
}

pub(super) fn prompt(n: &Value, st: &Value, base: &mut String) {
    if st["role"] == "decide" {
        return automatic_turn::prompt(n, base);
    }
    if n["mode"] == "discuss" && n["target"].is_null() {
        if n["retry"] == true && st["stepId"] == "conclude" {
            base.push_str("\n이전 실행의 결론은 자문이 누락됐을 수 있습니다. 이번에 전달된 참여자별 의견과 근거를 각각 확인하고 누락된 내용을 보완하여 결론을 다시 정리하세요.");
        }
        base.push_str("\n선택이 꼭 필요할 때만 마지막 줄에 HABLYU_QUESTIONS [{\"question\":\"질문\",\"options\":[\"후보1\",\"후보2\"]}]를 쓰세요. 질문별로 최대 세 가지 후보를 제안하세요.");
        if st["stepId"] == "answer" && rows(&n["steps"]).len() == 1 && rows(&n["pool"]).len() > 1 {
            base.push_str(&format!("\n필요하면 진행자를 제외한 참여자 {} 중 자문할 사람을 골라 마지막 줄에 HABLYU_CONSULT [{{\"agent\":\"ID\",\"question\":\"질문\"}}]를 쓰세요.",n["pool"]));
        }
    }
    if st["role"] == "plan" && matches!(st["agent"].as_str(), Some("codex" | "claude")) {
        base.push_str("\n구조화 출력 스키마가 있으면 해당 형식을 우선하세요. summary 대신 message, write 대신 phase(implement 또는 verify)를 사용하세요. computerUse는 false입니다. 사용자 결정이 필요하지 않으면 questions와 questionOptions는 빈 배열입니다.");
    }
    if n["mode"] == "team" && st["role"] == "plan" {
        base.push_str("\n사용자 결정이 꼭 필요하다면 작업은 시작하지 말고 {\"message\":\"안내\",\"tasks\":[],\"questions\":[\"질문\"],\"questionOptions\":[[\"선택지\"]]}를 반환하세요.");
    }
    if st["write"] == true {
        base.push_str("\n구조화 출력 형식이 있으면 message, status, reason, need 필드로 보고하세요. 완료 시 status는 done, reason은 none, need는 빈 문자열입니다. 구조화 출력이 없는 경우에만 다음 꼬리표를 쓰세요.");
        base.push_str("\n마지막 줄에 완료 시 HABLYU_RESULT done, 보류 시 HABLYU_RESULT blocked 뒤에 permission, external, tool, conflict, other 중 한 가지 이유를 쓰세요. 필요한 권한은 그 뒤에 testShell, fullAccess, computerUse, userAction 중 하나로 표시하세요.");
    }
    if n["mode"] == "ship" && st["role"] == "review" {
        base.push_str("\nShip 교차 검토입니다. 회귀와 검증 누락을 확인하고 구체적 근거를 적으세요. 마지막 판정은 SHIP_VERDICT PASS 또는 수정이 필요하면 SHIP_VERDICT FIX 한 줄만 쓰세요.");
    }
}

pub(super) fn interpret(room: &mut Value, index: usize, row: &mut Value) -> Result<()> {
    let n = &mut room["nativeRun"];
    if n["classic"] != true || n["demo"] == true || n["mode"] == "consensus" {
        return Ok(());
    }
    let st = n["steps"][index].clone();
    let raw = row["text"].as_str().unwrap_or("").trim().to_owned();
    let d = decode(&raw);
    if d["message"].is_string() {
        row["text"] = json!(bounded(&d["message"], 48000));
    }
    if st["stepId"]
        .as_str()
        .is_some_and(|s| s.starts_with("consult-"))
    {
        row["opinion"] = json!(true);
        row["relayed"] = json!(true);
    }
    if n["mode"] == "discuss" && n["target"].is_null() && row["opinion"] != true {
        row["coordinator"] = json!(true);
        if st["stepId"] == "answer"
            && rows(&n["steps"]).len() == 1
            && !rows(&d["consultations"]).is_empty()
        {
            let next = automatic_turn::consultations(n, &d)?;
            array(&mut n["steps"])?.extend(next);
        } else {
            questions(row, &d);
            n["awaitingReply"] = json!(!rows(&row["questions"]).is_empty());
            let peers: Vec<_> = rows(&n["steps"])
                .iter()
                .filter(|s| {
                    s["status"] == "done"
                        && s["stepId"]
                            .as_str()
                            .is_some_and(|s| s.starts_with("consult-"))
                })
                .map(|s| s["agent"].clone())
                .collect();
            if !peers.is_empty() {
                row["reviewedBy"] = json!(peers);
            }
        }
    }
    if st["role"] == "review" {
        let body = row["text"].as_str().unwrap_or("").trim();
        if let Some((evidence, last)) = body.rsplit_once('\n') {
            if ["SHIP_VERDICT", "VERIFY_VERDICT", "REVIEW_VERDICT"]
                .iter()
                .any(|p| last.trim_start_matches(['`', '*', '_', ' ']).starts_with(p))
            {
                row["text"] = json!(evidence.trim());
            }
        }
        if row["nativeReview"] == true {
            for step in array(&mut n["steps"])? {
                if step["resultStatus"] == "unverified" && step["status"] == "done" {
                    step["resultStatus"] = json!("done");
                }
            }
        } else if n["requiresEdit"] == true && row["nativeReview"].is_null() {
            n["steps"][index]["resultStatus"] = json!("unverified");
            row["taskStatus"] = json!("unverified");
        }
    }
    if st["write"] != true {
        return Ok(());
    }
    let status = d["status"].as_str().unwrap_or("");
    let incomplete = [
        "미완료",
        "미검증",
        "완료하지 못",
        "작업을 마치지 못",
        "not completed",
        "incomplete",
        "unverified",
    ]
    .iter()
    .any(|k| raw.to_lowercase().contains(k));
    let step = &mut n["steps"][index];
    if status == "blocked" {
        let reason = d["reason"]
            .as_str()
            .filter(|v| {
                matches!(
                    *v,
                    "permission" | "external" | "tool" | "conflict" | "other"
                )
            })
            .unwrap_or("other");
        row["blockedReason"] = json!(reason);
        step["blockedReason"] = json!(reason);
        let need = d["need"]
            .as_str()
            .or_else(|| d["blockedNeed"].as_str())
            .filter(|v| {
                matches!(
                    *v,
                    "testShell" | "fullAccess" | "computerUse" | "userAction"
                )
            });
        if let Some(need) = need {
            step["blockedNeed"] = json!(need);
            row["blockedNeed"] = json!(need);
        }
        step["resultStatus"] = json!("blocked");
        row["taskStatus"] = json!("blocked");
    } else if status != "done" || incomplete {
        step["resultStatus"] = json!("unverified");
        row["taskStatus"] = json!("unverified");
        step["incomplete"] = json!(incomplete || d.get("status").is_some());
    } else {
        step["resultStatus"] = json!("done");
    }
    Ok(())
}

pub(crate) fn result_error(room: &Value, index: usize) -> Option<&'static str> {
    let n = &room["nativeRun"];
    let step = &n["steps"][index];
    match step["resultStatus"].as_str() {
        Some("blocked") => Some("TASK_BLOCKED"),
        Some("unverified")
            if step["write"] == true
                && (step["incomplete"] == true
                    || !rows(&n["steps"])
                        .iter()
                        .skip(index + 1)
                        .any(|s| s["role"] == "review" && s["status"] != "done")) =>
        {
            Some("TASK_UNVERIFIED")
        }
        _ => None,
    }
}

// Both structured CLIs use the same strict objects. Every nested property is
// required, including arrays which are empty for an unused action.
fn object(properties: Value) -> Value {
    let required = properties
        .as_object()
        .expect("schema fields")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
pub(super) fn schema(n: &Value, st: &Value) -> Option<Value> {
    if n["demo"] == true || n["remote"] == true || n["computerUse"] == true || st["agent"] == "anti"
    {
        return None;
    }
    let string = json!({"type":"string"});
    let strings = json!({"type":"array","items":string});
    let boolean = json!({"type":"boolean"});
    let agent = json!({"type":"string","enum":n["pool"]});
    let discussion = st["stepId"] == "answer" || st["stepId"] == "conclude";
    let deciding = st["role"] == "decide";
    if st["role"] == "plan"
        || deciding
        || discussion && n["mode"] == "discuss" && n["target"].is_null() && n["named"] != true
    {
        let mut properties = json!({"message":string,"questions":strings,"questionOptions":{"type":"array","items":strings}});
        if deciding || discussion {
            properties["consultations"] =
                json!({"type":"array","items":object(json!({"agent":agent,"question":string}))});
        }
        if deciding || st["role"] == "plan" {
            let task = object(
                json!({"agent":agent,"title":string,"instruction":string,"stepId":string,"phase":{"type":"string","enum":["implement","verify"]},"dependsOn":strings,"computerUse":boolean}),
            );
            properties["tasks"] = json!({"type":"array","items":task});
        }
        if deciding {
            properties["action"] = json!({"type":"string","enum":automatic_turn::offered(n)});
            properties["taskId"] = string;
            properties["write"] = boolean.clone();
            properties["computerUse"] = boolean;
            properties["planTaskIds"] = strings;
            properties["preset"] =
                json!({"type":"string","enum":["","general","review","architecture","redteam"]});
        }
        return Some(object(properties));
    }
    if st["write"] == true {
        return Some(object(
            json!({"message":string,"status":{"type":"string","enum":["done","blocked"]},"reason":{"type":"string","enum":["none","permission","external","tool","conflict","other"]},"need":{"type":"string","enum":["","testShell","fullAccess","computerUse","userAction"]}}),
        ));
    }
    if n["mode"] == "consensus"
        && st["stepId"]
            .as_str()
            .is_some_and(|id| id.starts_with("vote-"))
    {
        return Some(object(
            json!({"vote":{"type":"string","enum":["approve","concern","block"]},"summary":string,"confidence":{"type":"string","enum":["high","medium","low"]},"conditions":strings,"critiques":strings}),
        ));
    }
    None
}
