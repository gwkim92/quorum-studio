//! A project whose own check writes into the project whenever it runs.
use super::handed_over::declare_tests;
use super::*;

/// The tests count their runs and write this file again each time.
fn writes(file: &str) -> String {
    format!(
        "import test from 'node:test'; import fs from 'node:fs';
const at = name => new URL(name, import.meta.url);
fs.appendFileSync(at('runs.log'), 'x');
fs.appendFileSync(at('{file}'), '\\n');
const cart = fs.readFileSync(at('cart.js'), 'utf8');
test('합계', () => {{ if (cart === 'broken') throw new Error('new'); }});"
    )
}

/// The run has not begun, and the reviewer may run tests.
fn project(file: &str) -> Option<Scene> {
    let scene = Scene::with_tests(&writes(file))?;
    declare_tests(&scene);
    begin(&scene, file);
    Some(scene)
}

fn begin(scene: &Scene, file: &str) {
    fs::create_dir_all(scene.project.join(file).parent().unwrap()).unwrap();
    scene.save(file, "[]");
    scene.save("runs.log", "");
    scene.wait_for_the_writer();
}

#[tokio::test]
async fn data_that_the_check_writes_itself_ends_no_review() {
    // The writer may have run the tests, too. Then the file is one of the run.
    for edited in [vec!["cart.js"], vec!["cart.js", "orders.json"]] {
        let Some(scene) = project("orders.json") else {
            return;
        };
        scene.measure().await.unwrap();
        assert!(scene.run()["testsBefore"].is_object());
        scene.write("two");
        let edits = edited.iter().map(|path| json!({"path":path,"status":"M"}));
        let edits = edits.collect::<Vec<_>>();
        scene.change(|room| room["nativeRun"]["steps"][0]["editedFiles"] = json!(edits));
        let round = scene
            .review(async |r| {
                let given = r.given().unwrap();
                assert_eq!(given["verification"]["complete"], true, "{given}");
                // A test of the reviewer writes the file once more.
                let own = r.runs(CHECK).await;
                assert_eq!(own["verification"]["complete"], true, "{own}");
                r.receipt()
            })
            .await;
        assert!(round.passed(), "{edited:?} {}", round.step);
        // Before the first edit, before the review and by the reviewer.
        assert_eq!(scene.runs(), 3, "{edited:?}");
        let proof = scene.proof();
        assert_eq!(proof["status"], "verified");
        assert!(notes(&proof).contains("orders.json"), "{proof}");
    }
}

#[tokio::test]
async fn a_check_that_writes_data_still_tells_what_the_run_broke() {
    let Some(scene) = project("orders.json") else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("broken");
    let round = scene
        .review(async |r| {
            let given = r.given().unwrap();
            let told = &given["verification"]["beforeTheRun"];
            assert_eq!(told["newFailures"], json!(["합계"]));
            None
        })
        .await;
    assert!(!round.passed(), "{}", round.step);
}

#[tokio::test]
async fn data_that_moves_in_one_run_only_was_saved_by_somebody() {
    let Some(scene) = project("orders.json") else {
        return;
    };
    scene.measure().await.unwrap();
    scene.write("two");
    let quiet = writes("runs.log");
    scene.save("cart.test.mjs", &quiet);
    let round = scene
        .review(async |r| {
            r.scene.save("orders.json", "[1]");
            r.receipt()
        })
        .await;
    assert!(round.starts_over_for(&["orders.json"]), "{}", round.step);
}

#[tokio::test]
async fn a_build_that_somebody_starts_during_the_review_costs_one_more_review() {
    // The project keeps what it builds in Git.
    for file in ["dist/app.js", "src/generated/api.js", ".next/page.js"] {
        let Some(scene) = project("orders.json") else {
            return;
        };
        begin(&scene, file);
        scene.git(&["init", "-q"]);
        scene.git(&["add", "-A"]);
        scene.measure().await.unwrap();
        scene.write("two");
        let review = async |text: &str| {
            let review = scene.review(async |r| {
                r.scene.save(file, text);
                r.receipt()
            });
            review.await
        };
        let round = review("built").await;
        assert!(round.starts_over_for(&[file]), "{file} {}", round.step);
        // The same build writes the same file.
        let round = review("built").await;
        assert!(round.passed(), "{file} {}", round.step);
        assert!(notes(&scene.proof()).contains(file), "{file}");
    }
}

#[tokio::test]
async fn only_data_can_be_an_output_of_the_check() {
    for file in ["api.js", "fixtures/orders.json", "notes"] {
        for measured in [true, false] {
            let Some(scene) = Scene::with_project_check(&writes(file)) else {
                return;
            };
            begin(&scene, file);
            if measured {
                scene.measure().await.unwrap();
            }
            scene.write("two");
            scene.check().await.unwrap();
            // It moved twice in a row. Trying at once again would not help.
            let runs = scene.runs();
            scene.offer().await.unwrap();
            assert_eq!(scene.runs(), runs);
            let round = scene.review(async |_| None).await;
            assert!(round.ended_by(&[file]), "{file} {}", round.step);
            // A person who saved the file may have stopped until the review
            // ends. If it moved three times before, only the check does that.
            let expected = if measured { 3 } else { 4 };
            assert_eq!(scene.runs(), expected, "{file}");
        }
    }
}

#[tokio::test]
async fn a_person_who_stops_saving_costs_one_more_run() {
    // Somebody works on this file while the check runs before the review.
    let count = tempfile::tempdir().unwrap();
    let count = count.path().join("runs");
    let body = format!(
        "import test from 'node:test'; import fs from 'node:fs';
const runs = fs.existsSync({count:?}) ? fs.readFileSync({count:?}, 'utf8').length : 0;
fs.writeFileSync({count:?}, 'x'.repeat(runs + 1));
if (runs < 2) fs.appendFileSync(new URL('api.js', import.meta.url), '\\n');
test('합계', () => {{}});"
    );
    fs::create_dir_all(count.parent().unwrap()).unwrap();
    let Some(scene) = Scene::with_project_check(&body) else {
        return;
    };
    scene.check().await.unwrap();
    let round = scene.review(async |_| None).await;
    assert!(round.passed(), "{}", round.step);
    assert_eq!(fs::read_to_string(&count).unwrap().len(), 3);
    assert!(notes(&scene.proof()).contains("api.js"));
}

#[tokio::test]
async fn data_that_the_user_asks_for_is_no_output_of_the_check() {
    let Some(scene) = Scene::with_project_check(&writes("orders.json")) else {
        return;
    };
    begin(&scene, "orders.json");
    scene.change(|room| room["nativeRun"]["text"] = json!("orders.json에 주문을 추가해 줘"));
    scene.measure().await.unwrap();
    scene.write("two");
    scene.check().await.unwrap();
    let round = scene.review(async |_| None).await;
    assert!(round.ended_by(&["orders.json"]), "{}", round.step);
}

// Nobody compares what Git ignores and what is behind a link.
#[tokio::test]
async fn a_reviewer_that_writes_where_nobody_looks_leaves_a_note() {
    const EDITED: &str = "파일 수정 도구를 썼지만";
    const OUTSIDE: &str = "프로젝트 밖으로 연결된 항목은 비교하지 않았습니다: shared";
    let elsewhere = tempfile::tempdir().unwrap();
    for (edits, linked) in [(false, false), (true, false), (false, true)] {
        let scene = Scene::new();
        scene.save(".gitignore", "local.json");
        scene.save("local.json", "{}");
        let link = |target: &Path, name: &str| {
            std::os::unix::fs::symlink(target, scene.project.join(name)).unwrap();
        };
        link(Path::new("cart.js"), "inside.js");
        if linked {
            link(elsewhere.path(), "shared");
        }
        scene.git(&["init", "-q"]);
        let round = scene
            .review(async |r| {
                let trace = json!([{"kind":"editing","label":"파일 수정","detail":"local.json"}]);
                if edits {
                    r.scene.save("local.json", "[]");
                    let edit = |room: &mut Value| room["nativeRun"]["steps"][1]["trace"] = trace;
                    r.scene.change(edit);
                }
                None
            })
            .await;
        assert!(round.passed(), "{}", round.step);
        let told = notes(&scene.proof());
        assert_eq!(told.contains(EDITED), edits, "{told}");
        assert_eq!(told.contains(OUTSIDE), linked, "{told}");
    }
}

#[tokio::test]
async fn a_result_that_cannot_be_used_is_no_secret() {
    let Some(scene) = project("api.js") else {
        return;
    };
    scene.write("two");
    let round = scene
        .review(async |r| {
            assert!(r.given().is_none());
            assert!(r.prompt.contains("api.js"), "{}", r.prompt);
            None
        })
        .await;
    assert!(round.passed(), "{}", round.step);
    let proof = scene.proof();
    assert_eq!(proof["status"], "unverified");
    assert_eq!(proof["cause"], "source_changed");
    assert!(
        proof["detail"].as_str().unwrap().contains("api.js"),
        "{proof}"
    );
}

#[tokio::test]
async fn a_check_that_fails_while_others_save_a_file_runs_once_more() {
    let count = tempfile::tempdir().unwrap();
    let count = count.path().join("runs");
    // While it runs for the first time, somebody saves a file that is not
    // finished yet.
    let body = |file: &str| {
        format!(
            "import test from 'node:test'; import fs from 'node:fs';
const first = !fs.existsSync({count:?});
fs.appendFileSync({count:?}, 'x');
if (first) fs.appendFileSync(new URL('{file}', import.meta.url), '\\n');
test('합계', () => {{ if (first) throw new Error('half'); }});"
        )
    };
    let runs = || fs::read_to_string(&count).unwrap().len();
    fs::create_dir_all(count.parent().unwrap()).unwrap();
    let Some(scene) = Scene::with_project_check(&body("api.js")) else {
        return;
    };
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "passed", "{result}");
    assert_eq!(runs(), 2);

    // A failure that ends with a changed test is still one.
    fs::remove_file(&count).unwrap();
    let scene = Scene::with_project_check(&body("cart.test.mjs")).unwrap();
    let result = scene.check().await.unwrap().unwrap();
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(runs(), 2);
}
