use super::*;

#[test]
fn distinguish_test_totals_and_read_only_reviews_from_missing_checks() {
    for positive in [
        "호스트 검사 253건 통과. 실패·취소·건너뜀 모두 0",
        "검사 13건 통과. 실패 11건이 통과로 처리되지 않는지 확인하는 사례가 있습니다.",
        "테스트 12건 통과. 커밋·푸시·배포는 수행하지 않았습니다.",
    ] {
        assert!(supported_pass(positive), "{positive}");
    }
    for negative in [
        "호스트 검사 253건 통과. 실패·취소·건너뜀 모두 10",
        "실패 11건. 통과로 처리되지 않는지 확인하는 사례가 있습니다.",
        "검사 12건 통과. 배포 검증은 수행하지 않았습니다.",
    ] {
        assert!(!supported_pass(negative), "{negative}");
    }
}

#[test]
fn strict_reviews_match_the_shared_node_cases() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../../../../test/fixtures/verification-evidence.json"
    ))
    .unwrap();
    for (group, expected) in [
        ("unsupported", None),
        ("contradicted", None),
        ("supported", Some("PASS")),
    ] {
        for report in cases[group].as_array().unwrap() {
            let text = format!("{}\nVERIFY_VERDICT PASS", report.as_str().unwrap());
            assert_eq!(review_decision(&text, true), expected, "{text}");
        }
    }
    assert_eq!(review_decision("검사 2개 성공", true), None);
    assert_eq!(
        review_decision(
            "검사 2개 성공\nVERIFY_VERDICT PASS\nREVIEW_VERDICT FIX",
            true
        ),
        None
    );
    assert_eq!(
        review_decision("라우팅 3건 통과\n**REVIEW_VERDICT PASS**", true),
        Some("PASS")
    );
}

#[test]
fn only_explicit_fix_authorizes_repair() {
    for tag in ["FIX", "BLOCKED"] {
        let text = format!("라우팅 3건 실패\nVERIFY_VERDICT {tag}");
        assert_eq!(review_decision(&text, true), Some(tag));
    }
    assert_eq!(
        review_decision(
            r#"{"status":"unverified","message":"라우팅 3건 실패","verdict":"FIX"}"#,
            true
        ),
        Some("BLOCKED")
    );
    assert_eq!(
        review_decision(
            r#"{"status":"done","message":"검증 완료","verdict":"PASS"}"#,
            true
        ),
        None
    );
    assert_eq!(
        review_decision(
            "검증 완료\n[검토 범위 밖] 배포는 미실행\nVERIFY_VERDICT PASS",
            true
        ),
        None
    );
}
