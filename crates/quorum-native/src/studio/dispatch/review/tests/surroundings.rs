//! A test that needs the user's own home folder or terminal. The host runs
//! every check without them.
use super::*;

const NEEDS_BOTH: &str = "import test from 'node:test'; import fs from 'node:fs';
import { homedir } from 'node:os'; import { join } from 'node:path';
test('합계', () => {});
test('저장소', () => { fs.readFileSync(join(homedir(), '.cache/shop/data.txt')); });
test('주소', () => { if (!process.env.SHOP_API_URL) throw new Error('SHOP_API_URL is not set'); });
";
const TOLD: &str = "빈 홈 폴더와 기본 환경 변수로 실행해 실패했을 수 있습니다. 없는 항목: 홈 폴더의 .cache/shop/data.txt, 환경 변수 SHOP_API_URL";

fn told(proof: &Value) -> bool {
    let notes = proof["notes"].as_array().unwrap();
    notes.contains(&json!(TOLD))
}

#[tokio::test]
async fn a_project_check_tells_what_it_missed_in_its_environment() {
    let Some(scene) = Scene::with_project_check(NEEDS_BOTH) else {
        return;
    };
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "failed", "{result}");
    let row = gate::row(&scene.run(), &result)["text"].to_string();
    assert!(row.contains(TOLD) && row.contains("저장소"), "{row}");
    scene.change(|room| workflow::prove_project_check(&mut room["nativeRun"]));
    assert!(told(&scene.proof()), "{}", scene.proof());

    scene.save("cart.test.mjs", PASSES);
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "passed");
    assert!(result["notes"].is_null(), "{result}");
}

#[tokio::test]
async fn a_reviewer_learns_what_a_test_missed_in_its_environment() {
    let Some(scene) = Scene::with_tests(NEEDS_BOTH) else {
        return;
    };
    let round = scene
        .reported(async |r| {
            let result = r.runs(CHECK).await;
            assert_eq!(result["environment"], TOLD, "{result}");
            report("PARTIAL", "not_run", "command", "")
        })
        .await;
    assert!(!round.passed());
    assert!(told(&scene.proof()), "{}", scene.proof());
}
