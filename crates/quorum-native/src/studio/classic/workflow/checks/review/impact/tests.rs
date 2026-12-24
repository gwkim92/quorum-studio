use super::*;
use std::fs;

fn plan(files: &[(&str, &str)], edits: &[&str]) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut names = Vec::new();
    let mut changes = Changes::default();
    for &(name, text) in files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        names.push(name.to_owned());
        if edits.contains(&name) {
            changes.include(name, "before", text);
        }
    }
    select(&root, &names, &changes, |_| true)
}

#[test]
fn node_prioritizes_edited_direct_then_transitive_tests_without_basename_matches() {
    let selection = plan(
        &[
            ("package.json", r#"{"scripts":{"test":"node --test"}}"#),
            ("lib/core.js", "export const value = 3"),
            ("lib/index.js", "export {value} from './core.js'"),
            ("other/core.js", "export const value = 0"),
            ("test/a.test.js", "import {value} from '../lib/index.js'"),
            ("test/b.test.js", "const value = require('../lib/core')"),
            ("test/c.test.js", "import '../other/core.js'"),
            ("test/d.test.js", "import '../other/core.js'"),
        ],
        &["lib/core.js", "test/d.test.js"],
    );
    assert_eq!(selection["mode"], "focused", "{selection}");
    assert_eq!(selection["changedFiles"], 2);
    assert_eq!(
        selection["commands"],
        json!(["node --test test/d.test.js test/b.test.js test/a.test.js"])
    );
    assert!(
        selection["commands"][0]
            .as_str()
            .is_some_and(crate::terminal::review_test)
    );
}

#[test]
fn imports_ignore_sample_strings_and_comments_but_include_all_real_calls() {
    let text = r#"
        /* example
           import './not-a-dependency.js'
        */
        const doc = "require('./sample.js')";
        // disabled; import './wrong.js'
        const app = [require ('./part.js'), require('./next.js')];
        export {
            run
        } from "./main.js"
    "#;
    assert_eq!(
        js_imports(text).unwrap(),
        ["./part.js", "./next.js", "./main.js"]
    );
    assert!(js_imports("import (name)").is_err());
    assert!(js_imports("require('./prefix-' + id)").is_err());
}

#[test]
fn declared_runners_are_templates_never_shell_scripts() {
    for (script, command) in [
        ("vitest run", "vitest run unit/sum.spec.ts"),
        ("jest", "jest --runTestsByPath unit/sum.spec.ts"),
    ] {
        let pkg = json!({"scripts":{"test":script}}).to_string();
        let s = plan(
            &[
                ("package.json", &pkg),
                ("src/sum.ts", "export const sum = 1"),
                ("unit/sum.spec.ts", "import {sum} from '../src/sum'"),
            ],
            &["src/sum.ts"],
        );
        assert_eq!(s["commands"], json!([command]), "{s}");
    }
    let suspicious = plan(
        &[
            (
                "package.json",
                r#"{"scripts":{"test":"node --test && echo untrusted"}}"#,
            ),
            ("x.test.js", "import 'node:test'"),
        ],
        &["x.test.js"],
    );
    assert_eq!(suspicious["mode"], "full");
    assert!(!suspicious.to_string().contains("untrusted"));
}

#[test]
fn pytest_follows_src_layout_relative_import_and_breaks_cycles() {
    let s = plan(
        &[
            ("pytest.ini", "[pytest]"),
            ("src/store/tax.py", "from .view import product"),
            ("src/store/view.py", "from .tax import rate"),
            ("tests/test_view.py", "from store.view import product"),
            ("tests/test_tax.py", "from other.tax import rate"),
        ],
        &["src/store/tax.py"],
    );
    assert_eq!(s["commands"], json!(["pytest tests/test_view.py"]), "{s}");
}

#[test]
fn go_selects_packages_with_tests_through_module_imports() {
    let s = plan(
        &[
            ("go.mod", "module example.org/sample\n"),
            ("domain/sum.go", "package domain"),
            ("domain/diff_test.go", "package domain"),
            (
                "web/app.go",
                "package web\nimport \"example.org/sample/domain\"",
            ),
            ("web/handler_test.go", "package web_test"),
            ("other/range_test.go", "package other"),
        ],
        &["domain/sum.go"],
    );
    assert_eq!(s["commands"], json!(["go test ./domain ./web"]), "{s}");
}

#[test]
fn cargo_integration_target_uses_the_checked_in_target_name() {
    let s = plan(
        &[
            ("Cargo.toml", "[package]\nname = \"sample\""),
            ("tests/retry.rs", "#[test]\nfn succeeds() {}"),
            ("tests/other.rs", "#[test]\nfn another() {}"),
        ],
        &["tests/retry.rs"],
    );
    assert_eq!(s["commands"], json!(["cargo test --test retry"]), "{s}");
}

#[test]
fn config_unknown_import_unmapped_edits_and_unsafe_operands_never_narrow_checks() {
    let base = [
        ("package.json", r#"{"scripts":{"test":"node --test"}}"#),
        ("lib/core.js", "export const x = 1"),
        ("test/ok.test.js", "import '../lib/core.js'"),
    ];
    for extra in [
        ("test/evil;touch.test.js", "import '../lib/core.js'"),
        ("--help.test.js", "import './lib/core.js'"),
        ("unrelated.js", "export const a = 1"),
        ("test/config.json", "{}"),
        ("test/late.test.js", "const test = require(path)"),
    ] {
        let files = [base[0], base[1], base[2], extra];
        let s = plan(&files, &["lib/core.js", extra.0]);
        assert_eq!(s["mode"], "full", "{extra:?} {s}");
        assert_eq!(s["requiresFull"], true);
        if matches!(extra.0, "unrelated.js" | "test/config.json") {
            assert_eq!(s["matchedFiles"], 1);
            assert_eq!(s["commands"], json!(["node --test test/ok.test.js"]));
        } else {
            assert_eq!(s["commands"], json!([]));
            assert_eq!(s["tests"], json!([]));
        }
    }
    assert_eq!(plan(&base, &["package.json"])["mode"], "full");
    assert_eq!(plan(&[("a.py", "a = 1")], &["a.py"])["mode"], "full");
}

#[test]
fn ambiguous_resolution_and_broad_impact_keep_full_validation() {
    let base = [
        ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
        ("main.js", "export const x = 1"),
        ("main.ts", "export const x = 2"),
        ("a.test.js", "import './main'"),
    ];
    assert_eq!(plan(&base, &["main.js"])["mode"], "full");
    let tests: Vec<_> = (0..180).map(|i| format!("unit{i}.test.js")).collect();
    let mut files = vec![base[0], base[1]];
    files.extend(tests.iter().map(|t| (t.as_str(), "import './main.js'")));
    let s = plan(&files, &["main.js"]);
    assert_eq!(s["mode"], "full");
    assert_eq!(s["reason"], "limit");
    assert_eq!(s["requiresFull"], true);
    assert!(!rows(&s["commands"]).is_empty());
}

#[test]
fn ninety_four_authenticated_edits_beyond_snippets_reach_verified_batches() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let store = root.join("native-rooms.json");
    let files: Vec<_> = (0..94).map(|i| format!("unit{i:03}.test.js")).collect();
    let source = "import 'node:test'";
    let paths: Vec<_> = files.iter().map(String::as_str).collect();
    let record = super::super::tests::multi_record(&store, &paths, "old", source);
    for path in &files {
        fs::write(root.join(path), source).unwrap();
    }
    let (diff, changes) = render(&store, &[record]);
    let snippets: Value = serde_json::from_str(diff.lines().last().unwrap()).unwrap();
    assert_eq!(rows(&snippets).len(), 4);
    assert!(!diff.contains("unit093"));
    let s = select(&root, &files, &changes, |_| true);
    assert_eq!(s["mode"], "focused", "{s}");
    assert_eq!(s["changedFiles"], 94);
    assert_eq!(s["matchedFiles"], 94);
    assert_eq!(s["requiresFull"], false);
    let mut selected = Vec::new();
    for command in rows(&s["commands"]).iter().map(|c| c.as_str().unwrap()) {
        assert!(command.len() <= 300 && crate::terminal::review_test(command));
        selected.extend(command.split_ascii_whitespace().skip(2));
    }
    assert_eq!(selected, paths);
    fs::write(root.join(&files[93]), "later").unwrap();
    assert_eq!(
        select(&root, &files, &changes, |_| true)["reason"],
        INCOMPLETE
    );
}

#[test]
fn broad_partial_matches_are_only_a_first_pass_and_never_clear_the_full_gate() {
    let files = [
        ("a.js", "export const a = 1"),
        ("b.js", "export const b = 1"),
        ("c.js", "export const c = 1"),
        ("d.js", "export const d = 1"),
        ("e.js", "export const e = 1"),
        ("guide.md", "edit"),
        ("run.test.js", "import 'node:test'; import './e.js'"),
    ];
    let s = plan(
        &files,
        &["a.js", "b.js", "c.js", "d.js", "e.js", "guide.md"],
    );
    assert_eq!(s["mode"], "full");
    assert_eq!(s["requiresFull"], true);
    assert_eq!(s["matchedFiles"], 1);
    assert_eq!(s["changedFiles"], 6);
    assert_eq!(s["commands"], json!(["node --test run.test.js"]));
    let mut prompt = String::new();
    guide(&mut prompt, &s);
    assert!(prompt.contains("node --test run.test.js") && prompt.contains("전체 검증"));
}

#[test]
fn truncated_or_relabelled_checkpoint_metadata_cannot_hide_a_later_edit() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().canonicalize().unwrap().join("native-rooms.json");
    let paths = ["a.js", "b.js", "c.js", "d.js", "e.js"];
    let mut record = super::super::tests::multi_record(&store, &paths, "old", "new");
    record["changes"][4]["path"] = json!("other.js");
    assert!(render(&store, &[record.clone()]).1.incomplete);
    record["changes"].as_array_mut().unwrap().pop();
    assert!(render(&store, &[record]).1.incomplete);
}

#[tokio::test]
async fn an_edit_in_an_inner_repository_leaves_the_plan_open() {
    let project = crate::undo::inner::Inner::new();
    let head = crate::tools::git_bytes(&project.root, &["rev-parse", "HEAD"], 100).await;
    let head = String::from_utf8(head.unwrap().0).unwrap();
    project.edit(200);
    fs::write(project.root.join("cart.js"), "two\n").unwrap();
    let changes = isolated_changes(&project.root, head.trim()).await.unwrap();
    assert_eq!(project.started(), [""; 0]);
    assert_eq!(changes.edits.keys().collect::<Vec<_>>(), ["cart.js"]);
    let run = |edited: Value| json!({"steps":[{"role":"work","write":true,"editedFiles":edited}]});
    let (own, inner) = (
        json!({"path":"cart.js","status":"M"}),
        json!({"path":"sub/part.txt","status":"M"}),
    );
    assert!(!changes.leave_out(&run(json!([own]))));
    assert!(changes.leave_out(&run(json!([own, inner]))));
}

#[tokio::test]
async fn isolated_diff_uses_the_pinned_base_and_includes_new_nonignored_tests() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let git = |args: &'static [&'static str]| crate::tools::git_bytes(&root, args, 4096);
    git(&["init", "-q", "--template="]).await.unwrap();
    fs::write(root.join("amount.js"), "export const value=1").unwrap();
    fs::write(root.join(".gitignore"), "ignored.test.js\n").unwrap();
    git(&["add", "--", "."]).await.unwrap();
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-qm",
        "base",
    ])
    .await
    .unwrap();
    let base = String::from_utf8(git(&["rev-parse", "HEAD"]).await.unwrap().0).unwrap();
    fs::write(root.join("amount.js"), "export const value=2").unwrap();
    fs::write(
        root.join("new.test.js"),
        "import 'node:test'; import './amount.js'",
    )
    .unwrap();
    fs::write(root.join("ignored.test.js"), "ignored").unwrap();
    let stamp = crate::undo::verification_stamp(&root).await.unwrap();
    let changes = isolated_changes(&root, base.trim()).await.unwrap();
    assert_eq!(
        changes.edits.keys().map(String::as_str).collect::<Vec<_>>(),
        ["amount.js", "new.test.js"]
    );
    fs::remove_file(root.join("amount.js")).unwrap();
    assert!(isolated_changes(&root, base.trim()).await.is_err());
    assert_ne!(stamp, crate::undo::verification_stamp(&root).await.unwrap());
    let run = json!({"isolated":true,"batch":"test","worktree":{"path":root,"id":"test","base":base.trim()}});
    let plan = isolated(&root, &root, &root.join("state.json"), &run, true).await;
    assert_eq!(plan["mode"], "full");
    assert_eq!(plan["commands"], json!([]));
    assert_eq!(
        isolated(&root, &root, &root.join("state.json"), &run, false).await["mode"],
        "restricted"
    );
}

#[test]
fn no_command_for_stale_or_linked_files_or_missing_tools() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let file = "unit.test.js";
    let source = "import 'node:test'";
    fs::write(root.join(file), source).unwrap();
    let names = [file.to_owned()];
    let mut changes = Changes::default();
    changes.include(file, "before", source);
    assert_eq!(select(&root, &names, &changes, |_| true)["mode"], "focused");
    assert_eq!(
        select(&root, &names, &changes, |_| false)["reason"],
        "runner_unavailable"
    );
    fs::write(root.join(file), "changed").unwrap();
    assert_eq!(select(&root, &names, &changes, |_| true)["mode"], "full");
    fs::rename(root.join(file), root.join("redirect.js")).unwrap();
    std::os::unix::fs::symlink(root.join("redirect.js"), root.join(file)).unwrap();
    assert_eq!(select(&root, &names, &changes, |_| true)["mode"], "full");
}

#[test]
fn shared_imports_keep_per_edit_coverage_distance_and_visit_budget() {
    let edits: Vec<_> = (0..250).map(|i| format!("src/{i}.js")).collect();
    let start = std::time::Instant::now();
    let mut graph = Graph::default();
    for edit in &edits[..249] {
        graph.edge(edit, "shared.js");
    }
    graph.edge("shared.js", "loop.js");
    graph.edge("loop.js", "shared.js");
    graph.edge("loop.js", "a.test.js");
    graph.test("a.test.js", "a.test.js");
    graph.edge(&edits[0], "z.test.js");
    graph.test("z.test.js", "z.test.js");
    for i in 0..1200 {
        graph.edge("shared.js", &format!("src/consumer-{i}.js"));
    }
    let (tests, matched) = graph.affected(&edits).unwrap();
    assert_eq!(tests, ["z.test.js", "a.test.js"]);
    assert_eq!(matched, 249);
    eprintln!(
        "review graph with 250 edits and 1200 consumers: {:?}",
        start.elapsed()
    );
    for i in 0..1200 {
        graph.edge("loop.js", &format!("src/consumer-{i}.js"));
    }
    assert_eq!(graph.affected(&edits), Err(LIMIT));
}

#[test]
fn edits_in_one_package_each_count_towards_the_exact_visit_limit() {
    let edits = vec!["pkg".to_owned(); 250];
    let mut graph = Graph::default();
    graph.test("pkg", "pkg/z_test.go");
    graph.test("dep0", "dep0/b_test.go");
    graph.test("dep0", "dep0/a_test.go");
    for i in 0..999 {
        let dep = format!("dep{i}");
        graph.edge("pkg", &dep);
        graph.edge("dep0", &dep);
    }
    graph.edge("dep0", "pkg");
    // 250 edits times one starting visit and 1,999 edges, including cycles.
    let (tests, matched) = graph.affected(&edits).unwrap();
    assert_eq!(matched, 250);
    assert_eq!(tests, ["pkg/z_test.go", "dep0/a_test.go", "dep0/b_test.go"]);
    graph.edge("dep1", "pkg");
    assert_eq!(graph.affected(&edits), Err(LIMIT));
}
