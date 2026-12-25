//! A check that writes files itself: a program that it builds, a report, a list
//! of its results. None of them is a part of the check.
use super::handed_over::result;
use super::*;
use std::process::Command;

const RULES: &str = "./verify --config vitest.config.json --limits ci/limits.json";
const JUNIT: &str = "--test-reporter=spec --test-reporter-destination=stdout --test-reporter=junit";

/// The check of the project that writes this file.
fn check(output: &str) -> (&'static str, &'static str, String) {
    if let Some(command) = match output {
        "test-results.json" => Some(format!("{CHECK} && node keep.mjs {output}")),
        _ if output.ends_with(".xml") => Some(format!(
            "node --test {JUNIT} --test-reporter-destination={output} cart.test.mjs"
        )),
        _ => None,
    } {
        let scripts = json!({"scripts":{"test":format!("{RULES} && {command}")}});
        return ("package.json", "npm test", scripts.to_string());
    }
    let rules = format!(
        ".PHONY: test\ntest: {output}\n\t{RULES}\n\t./{output}\n\n{output}: cart.js\n\tmkdir -p build\n\tnode keep.mjs {output}\n\tchmod +x {output}\n"
    );
    ("Makefile", "make test", rules)
}

/// Every run starts anew, and the files of the last one are still there.
fn begin(scene: &Scene, turn: usize) {
    scene.wait_for_the_writer();
    scene.change(|room| {
        let run = &mut room["nativeRun"];
        for field in ["declaredBefore", "testsBefore", "checkWrites", "checkFiles"] {
            run.as_object_mut().unwrap().shift_remove(field);
        }
        run["id"] = json!(format!("turn-{turn}"));
        run["batch"] = run["id"].clone();
        run["steps"][1]["status"] = json!("waiting");
    });
}

async fn turn(scene: &Scene, turn: usize, changed: &[&str], builds: Option<&str>) -> Value {
    begin(scene, turn);
    scene.measure().await.unwrap();
    assert!(scene.run()["testsBefore"].is_object(), "{}", scene.run());
    scene.write(&format!("// {turn}"));
    for path in changed {
        let old = fs::read_to_string(scene.project.join(path)).unwrap();
        let new = match *path {
            "package.json" => old.replace("&&", "&& true &&"),
            _ => format!("{old}\n"),
        };
        scene.save(path, &new);
    }
    if let Some(command) = builds {
        let mut words = command.split(' ');
        let mut own = Command::new(words.next().unwrap());
        own.args(words).current_dir(&scene.project);
        let own = own.env_remove("NODE_TEST_CONTEXT").output().unwrap();
        assert!(own.status.success(), "{own:?}");
    }
    let round = scene.review(async |r| r.receipt()).await;
    assert!(round.passed(), "{}", round.step);
    scene.proof()
}

fn project(output: &str) -> Option<Scene> {
    crate::tools::locate("make").ok()?;
    crate::tools::locate("npm").ok()?;
    let scene = Scene::with_tests(PASSES)?;
    for dir in ["build", "reports", "ci"] {
        fs::create_dir(scene.project.join(dir)).unwrap();
    }
    let (file, _, text) = check(output);
    fs::remove_file(scene.project.join("package.json")).unwrap();
    scene.save(file, &text);
    scene.save(
        "keep.mjs",
        "import fs from 'node:fs'; const cart = fs.readFileSync('cart.js', 'utf8');
fs.writeFileSync(process.argv[2], process.argv[2].endsWith('.json') ? JSON.stringify({ cart }) : `echo ${cart.length}`);",
    );
    scene.save("verify", "#!/bin/sh\nexit 0\n");
    scene.save("vitest.config.json", "{}");
    scene.save("ci/limits.json", "{}");
    let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    fs::set_permissions(scene.project.join("verify"), runs).unwrap();
    scene.git(&["init", "-q"]);
    scene.save(".gitignore", &format!("{output}\n"));
    Some(scene)
}

const OUTPUTS: &[&str] = &[
    "test_cart",
    "run_tests",
    "cart_check",
    "build/test_cart",
    "junit.xml",
    "reports/junit.xml",
    "test-results.json",
];

#[tokio::test]
async fn what_a_check_writes_is_no_part_of_the_check() {
    for output in OUTPUTS {
        for alone in [false, true] {
            let Some(scene) = project(output) else {
                return;
            };
            let builds = Some(check(output).1).filter(|_| alone);
            for n in 1..=3 {
                let proof = turn(&scene, n, &[], builds).await;
                assert!(scene.project.join(output).exists());
                let done = ("verified", "none");
                assert_eq!(result(&proof), done, "{output} {n} {alone}: {proof}");
            }
        }
    }
}

#[tokio::test]
async fn beside_what_it_writes_its_own_files_still_count() {
    for output in OUTPUTS {
        let Some(scene) = project(output) else {
            return;
        };
        let (file, own, _) = check(output);
        let files = [file, "verify", "vitest.config.json", "ci/limits.json"];
        for (n, path) in files.into_iter().enumerate() {
            let proof = turn(&scene, n, &[path], Some(own)).await;
            let state = ("unverified", "check_changed");
            assert_eq!(result(&proof), state, "{output} {path}: {proof}");
            let told = scene.told();
            assert!(told.ends_with(&format!("바뀌었습니다: {path}")), "{told}");
        }
    }
}
