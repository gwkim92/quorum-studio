//! A review that owes a look at the screen and has no page.
use super::*;

const TOLD: &str = "이번 검토에서는 화면을 열 수 없습니다.";

#[tokio::test]
async fn a_reviewer_without_a_page_is_told_so() {
    let scene = Scene::new();
    let asked = scene.review(async |r| {
        assert!(!r.prompt.contains(TOLD), "{}", r.prompt);
        None
    });
    assert!(asked.await.passed());

    scene.change(|room| room["nativeRun"]["steps"][1]["browserRequired"] = json!(true));
    let round = scene
        .review(async |r| {
            assert!(r.prompt.contains(TOLD), "{}", r.prompt);
            None
        })
        .await;
    // Its pass by reading is only a claim there.
    assert!(!round.passed() && !round.goes_on);
    assert_eq!(round.step["reviewStop"], "browser");
    let proof = scene.proof();
    assert_eq!(
        (&proof["status"], &proof["cause"]),
        (&json!("unverified"), &json!("browser_check"))
    );
    assert_eq!(proof["open"].as_array().map(Vec::len), Some(1));
    assert_eq!(proof["open"][0]["evidence"], proof["detail"]);
}
