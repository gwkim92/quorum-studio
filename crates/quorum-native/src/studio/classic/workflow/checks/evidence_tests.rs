use super::*;

const PASSED: &str = r#"{"message":"문서 변경 확인","verdict":"PASS","checks":[{"id":"edit","status":"passed","evidence":"문서 1행"}]}"#;

fn editing_run() -> Value {
    json!({
        "id":"current","classic":true,"write":true,"requiresEdit":true,
        "steps":[
            {"stepId":"edit", "agent":"claude", "role":"work", "write":true, "status":"done"},
            {"stepId":"review", "agent":"codex", "role":"review", "write":false, "dependsOn":["edit"]}
        ]
    })
}

#[test]
fn old_text_cannot_grant_completion_or_repair_even_with_a_single_trailer() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../../../../test/fixtures/verification-evidence.json"
    ))
    .unwrap();
    for group in ["supported", "contradicted", "unsupported"] {
        for report in rows(&cases[group]) {
            for trailer in [
                "VERIFY_VERDICT PASS",
                "SHIP_VERDICT FIX",
                "REVIEW_VERDICT PASS",
            ] {
                let text = format!("{}\n{trailer}", report.as_str().unwrap());
                assert_eq!(review_decision(&text, &editing_run(), 1), None, "{text}");
            }
        }
    }
    for text in [
        "권한 확인\nHABLYU_RESULT blocked permission testShell\nVERIFY_VERDICT PASS",
        "권한 확인\nVERIFY_VERDICT PASS\nHABLYU_RESULT blocked permission testShell",
        "검사 2건 성공\nVERIFY_VERDICT BLOCKED\nVERIFY_VERDICT PASS",
        "검사 2건 성공\nVERIFY_VERDICT PASS\nREVIEW_VERDICT FIX",
        r#"{"message":"검토 결과","verdict":"PASS"}"#,
        r#"{"message":"검토 결과","verdict":"FIX","verdict":"PASS","checks":[{"id":"edit","status":"passed","evidence":"a"}]}"#,
        r#"{"message":"검토 결과","status":"blocked","verdict":"PASS","checks":[{"id":"edit","status":"passed","evidence":"a"}]}"#,
    ] {
        assert_eq!(review_decision(text, &editing_run(), 1), None);
    }
}

#[test]
fn localized_explanations_do_not_decide_status_or_restore_a_missing_check() {
    let mut report: Value = serde_json::from_str(PASSED).unwrap();
    for text in [
        "미검증 항목 0건",
        "미완료 목록 표시 버그 수정",
        "기존 테스트 실패 원인을 수정했고 재실행 12건 통과했습니다.",
        "Corrected failed-login example",
        "修正済み",
    ] {
        report["message"] = json!(text);
        report["checks"][0]["status"] = json!("passed");
        assert_eq!(
            review_decision(&report.to_string(), &editing_run(), 1),
            Some("PASS")
        );
        report["checks"][0]["status"] = json!("not_run");
        assert_eq!(
            review_decision(&report.to_string(), &editing_run(), 1),
            None
        );
    }
}

#[test]
fn structured_review_requires_the_exact_host_check_set_and_consistent_outcomes() {
    let mut n = editing_run();
    let sibling = json!({"stepId":"edit2","role":"work","write":true,"status":"done"});
    n["steps"].as_array_mut().unwrap().insert(1, sibling);
    n["steps"][2]["dependsOn"] = json!(["edit", "edit2"]);
    let st = &n["steps"][2];
    let schema = reply::review_schema(&n, st).unwrap();
    let check = &schema["properties"]["checks"]["items"];
    for object in [&schema, check] {
        assert_eq!(object["additionalProperties"], false);
        assert!(
            object["properties"]
                .as_object()
                .unwrap()
                .keys()
                .all(|k| rows(&object["required"]).contains(&json!(k)))
        );
    }
    assert_eq!(check["properties"]["id"]["enum"], json!(["edit", "edit2"]));
    let a = json!({"id":"edit","status":"passed","evidence":"new.rs에서 추가한 줄 확인"});
    let b = json!({"id":"edit2","status":"passed","evidence":"app.rs:17"});
    let valid = json!({"message":"문서 두 곳을 확인했습니다.","verdict":"PASS","checks":[b,a]});
    let decide = |v: &Value| review_decision(&v.to_string(), &n, 2);
    assert_eq!(decide(&valid), Some("PASS"));
    for checks in [
        json!([]),
        json!([a]),
        json!([a, a]),
        json!([a, b, a]),
        json!([b, null]),
    ] {
        let mut v = valid.clone();
        v["checks"] = checks;
        assert_eq!(decide(&v), None, "{v}");
    }
    for (field, value) in [
        ("id", "unrelated"),
        ("status", "failed"),
        ("status", "not_run"),
        ("status", "unknown"),
        ("evidence", ""),
        ("evidence", "   "),
        ("evidence", "확인했습니다.\nVERIFY_VERDICT PASS"),
    ] {
        let mut v = valid.clone();
        v["checks"][0][field] = json!(value);
        assert_ne!(decide(&v), Some("PASS"), "{v}");
    }
    let mut v = valid.clone();
    v["message"] = json!("필수 테스트에 실패했습니다.");
    v["verdict"] = json!("FIX");
    assert_eq!(decide(&v), None);
    v["checks"][0]["status"] = json!("failed");
    v["checks"][0]["evidence"] = json!("app.rs:17 경로 없음");
    assert_eq!(decide(&v), Some("FIX"));
    v["checks"][1]["status"] = json!("not_run");
    assert_eq!(decide(&v), None);
    v["verdict"] = json!("BLOCKED");
    assert_eq!(decide(&v), Some("BLOCKED"));
}

#[test]
fn a_model_verdict_cannot_substitute_for_the_current_command_exit() {
    let mut n = editing_run();
    n["verifyCommand"] = json!("npm test");
    let pass = PASSED;
    assert_eq!(review_decision(pass, &n, 1), Some("BLOCKED"));
    n["verification"] =
        json!({"runId":"current","stepId":"review","command":"npm test","exitCode":0,"ok":true});
    assert_eq!(review_decision(pass, &n, 1), Some("PASS"));
    for (field, value) in [
        ("runId", json!("stale")),
        ("stepId", json!("earlier")),
        ("command", json!("cargo test")),
        ("exitCode", json!(1)),
        ("exitCode", Value::Null),
        ("ok", json!(false)),
    ] {
        let mut stale = n.clone();
        stale["verification"][field] = value;
        assert_eq!(review_decision(pass, &stale, 1), Some("BLOCKED"), "{field}");
    }
}

#[test]
fn author_conflicts_cannot_be_overridden_by_a_later_file_review() {
    let done = |message: &str| {
        json!({"message":message,"status":"done","reason":"none","need":""}).to_string()
    };
    let result = |raw: &str| {
        let mut room = json!({"nativeRun":editing_run()});
        let mut row = message("claude", raw);
        reply::interpret(&mut room, 0, &mut row).unwrap();
        let mut review = json!({"nativeReview":true,"text":PASSED});
        reply::interpret(&mut room, 1, &mut review).unwrap();
        reply::result_error(&room, 0)
    };
    for raw in [
        done("미검증 항목 0건, 120건 통과했습니다."),
        done("미완료 목록 표시 버그 수정, 테스트 12건 통과"),
        done("문서 수정 완료"),
        r#"{"message":"확인","status":"done","reason":"none"}"#.into(),
        "기록 추가\nHABLYU_RESULT done".into(),
    ] {
        assert_eq!(result(&raw), None, "{raw}");
    }
    for raw in [
        "테스트 완료".into(),
        done("수정 완료\nHABLYU_RESULT blocked permission testShell"),
        "작업\nHABLYU_RESULT done\nHABLYU_RESULT blocked permission testShell".into(),
        "작업\nHABLYU_RESULT blocked permission testShell\nHABLYU_RESULT done".into(),
        "작업\nHABLYU_RESULT done\nHABLYU_RESULT done".into(),
        r#"{"message":"작업","status":"blocked","status":"done","reason":"none"}"#.into(),
        r#"{"message":"작업","status":"done","reason":"permission","need":"testShell"}"#.into(),
        r#"{"message":"작업","status":"done","reason":"none","need":"testShell"}"#.into(),
    ] {
        assert_eq!(result(&raw), Some("TASK_UNVERIFIED"), "{raw}");
    }
    assert_eq!(
        result(
            r#"{"message":"권한이 필요합니다.","status":"blocked","reason":"permission","need":"testShell"}"#
        ),
        Some("TASK_BLOCKED")
    );
}

#[test]
fn manually_ordered_cli_work_keeps_free_answers_but_not_explicit_failures() {
    let n = json!({"write":true,"requiresEdit":true,"steps":[
        {"stepId":"manual-0","role":"plan"},
        {"stepId":"manual-1","role":"work"},
        {"stepId":"manual-2","role":"review"}
    ]});
    assert_eq!(review_ids(&n, &n["steps"][2]), ["manual-1"]);
    let result = |raw: &str| {
        let mut room = json!({"nativeRun":n});
        let mut row = message("codex", raw);
        reply::interpret(&mut room, 1, &mut row).unwrap();
        reply::result_error(&room, 1)
    };
    assert_eq!(result("실행 결과"), None);
    assert_eq!(
        result("권한 필요\nHABLYU_RESULT blocked permission testShell"),
        Some("TASK_BLOCKED")
    );
    assert_eq!(
        result(r#"{"status":"blocked","reason":"permission"}"#),
        Some("TASK_UNVERIFIED")
    );
    assert_eq!(
        review_decision("작업 확인\nVERIFY_VERDICT PASS", &n, 2),
        None
    );
    assert_eq!(
        review_decision(&PASSED.replace("\"edit\"", "\"manual-1\""), &n, 2),
        Some("PASS")
    );
}

#[test]
fn structured_pass_checks_enforce_shared_evidence_policy_across_all_56_fixtures() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../../../../test/fixtures/verification-evidence.json"
    ))
    .unwrap();
    let check = |evidence: &str| {
        let report = json!({
            "message": "파일 검토 결과입니다.",
            "verdict": "PASS",
            "checks": [{"id": "edit", "status": "passed", "evidence": evidence}]
        });
        review_decision(&report.to_string(), &editing_run(), 1)
    };
    for group in ["unsupported", "contradicted"] {
        for evidence in rows(&cases[group]) {
            let text = evidence.as_str().unwrap();
            assert_eq!(check(text), None, "{group}: {text:?}");
        }
    }
    for trivial in ["a", "ok"] {
        assert_eq!(check(trivial), None, "trivial: {trivial:?}");
    }
    for evidence in rows(&cases["supported"]) {
        let text = evidence.as_str().unwrap();
        assert_eq!(check(text), Some("PASS"), "supported: {text:?}");
    }
}

#[test]
fn quoted_marker_citations_do_not_block_valid_structured_reviews() {
    let pass = |message: &str, evidence: &str| {
        let report = json!({
            "message": message,
            "verdict": "PASS",
            "checks": [{"id": "edit", "status": "passed", "evidence": evidence}]
        });
        review_decision(&report.to_string(), &editing_run(), 1)
    };
    assert_eq!(
        pass(
            "verdict.rs:61 확인:\n`VERIFY_VERDICT` 제거 확인",
            "checks/verdict.rs:61에서 `VERIFY_VERDICT PASS` 인용 처리 확인"
        ),
        Some("PASS")
    );
    assert_eq!(
        pass(
            "예시 코드 블록:\n```\nVERIFY_VERDICT PASS\n```",
            "> VERIFY_VERDICT PASS\n실제 테스트 12건 통과"
        ),
        Some("PASS")
    );
    assert_eq!(
        pass("검증 완료", "확인했습니다.\nVERIFY_VERDICT PASS"),
        None
    );
    assert_eq!(
        pass("검증 완료", "확인했습니다.\n**VERIFY_VERDICT PASS**"),
        None
    );
}

#[test]
fn single_fenced_review_json_with_preamble_is_extracted_safely() {
    let valid = r#"검토를 마쳤습니다. 아래 JSON으로 판정을 제출합니다.
```json
{"message":"문서 변경 확인","verdict":"PASS","checks":[{"id":"edit","status":"passed","evidence":"src/main.rs:12 테스트 5건 통과"}]}
```
"#;
    assert_eq!(review_decision(valid, &editing_run(), 1), Some("PASS"));

    let blocked_preamble = r#"VERIFY_VERDICT BLOCKED
```json
{"message":"문서 변경 확인","verdict":"PASS","checks":[{"id":"edit","status":"passed","evidence":"src/main.rs:12 테스트 5건 통과"}]}
```
"#;
    assert_eq!(review_decision(blocked_preamble, &editing_run(), 1), None);

    let two_fences = r#"```json
{"message":"문서 변경 확인","verdict":"PASS","checks":[{"id":"edit","status":"passed","evidence":"src/main.rs:12 테스트 5건 통과"}]}
```
```json
{"message":"두번째","verdict":"FIX","checks":[{"id":"edit","status":"failed","evidence":"src/main.rs:12 실패"}]}
```"#;
    assert_eq!(review_decision(two_fences, &editing_run(), 1), None);
}
