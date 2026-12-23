//! Node's built-in TAP omits the file of a passing or skipped test. Observe
//! source locations from the same invocation, without changing its selection.
use super::{Outcome, Report, TEST_REPORT_BYTES, Value, json};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::{
    process::Command,
    time::{Duration, Instant, timeout_at},
};

// The version call answers within milliseconds.
const ANSWER: Duration = Duration::from_secs(5);

pub(crate) struct NodeCoverage(PathBuf);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Events {
    // The bytes of the report that these cases belong to.
    digest: String,
    bytes: usize,
    // A source fingerprint, a digest of the displayed full name and the file.
    passed: Vec<(String, String, String)>,
    skipped: Vec<(String, String, String)>,
    failed: Vec<(String, String, String)>,
    files: Vec<String>,
    #[serde(default)]
    passed_files: Vec<String>,
}

impl NodeCoverage {
    /// Adds the reporter to a command before it starts, or nothing if these
    /// tests have to run as they are.
    pub(crate) async fn prepare(
        cmd: &mut Command,
        home: &Path,
        checkout: &Path,
        command: &str,
        deadline: Instant,
    ) -> crate::Result<Option<Self>> {
        if !super::super::review_test(command)
            || super::requests_inventory(command)
            || !super::script::takes_reporter(checkout, command)
        {
            return Ok(None);
        }
        let Ok(node) = crate::tools::locate("node") else {
            return Ok(None);
        };
        let option = Self::install(home, checkout)?;
        let deadline = deadline.min(Instant::now() + ANSWER);
        if !accepts(&node, cmd, checkout, &option, deadline).await {
            return Ok(None);
        }
        cmd.env("NODE_OPTIONS", option);
        Ok(Some(Self(home.join("node-events.json"))))
    }

    fn install(home: &Path, checkout: &Path) -> crate::Result<String> {
        // The private temporary home is created by the host for this child.
        // Never import an argument supplied by the project or the provider.
        let module = home.join("node-reporter.mjs");
        // A package script may chdir before invoking Node. Always hash paths
        // relative to the host-validated checkout, even in nested packages.
        let root = json!(checkout.to_str().ok_or("WRONG_PROJECT")?);
        let source = format!("const root = {root};\n{}", include_str!("node.mjs"));
        quorum_files::create_bytes(&module, source.as_bytes())?;
        let mut option = String::from("--test-reporter=file://");
        for &b in module.as_os_str().as_encoded_bytes() {
            if b.is_ascii_alphanumeric() || b"/._-~".contains(&b) {
                option.push(char::from(b));
            } else {
                option.push_str(&format!("%{b:02X}"));
            }
        }
        Ok(option)
    }

    /// The report with a fingerprint of every single test. The reporter has
    /// none if it cannot tell the tests apart, for example when a loop defines
    /// one test several times. The report itself is then as good as any other.
    pub(crate) fn review_report(
        &self,
        command: &str,
        stdout: &[u8],
        stderr: &[u8],
        truncated: bool,
    ) -> Option<Value> {
        let located = (!truncated).then(|| self.located(stdout, stderr)).flatten();
        located.or_else(|| super::review_report(command, stdout, stderr, truncated))
    }

    fn located(&self, stdout: &[u8], stderr: &[u8]) -> Option<Value> {
        let meta = self.0.symlink_metadata().ok()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return None;
        }
        let stdout = std::str::from_utf8(stdout).ok()?;
        let stderr = std::str::from_utf8(stderr).ok()?;
        let text = quorum_files::read_bounded(&self.0, TEST_REPORT_BYTES as u64).ok()?;
        let events: Events = serde_json::from_str(&text).ok()?;
        let start = stdout.find("TAP version 13\n")?;
        let end = start.checked_add(events.bytes)?;
        let own = stdout.get(start..end)?;
        // The tests of another report have no fingerprint.
        let alone = [&stdout[..start], &stdout[end..], stderr]
            .iter()
            .all(|text| {
                let mut other = Report::default();
                other.read(text);
                !text.contains(['\0', '\u{fffd}']) && !other.found()
            });
        if !alone || own.contains(['\0', '\u{fffd}']) || digest(own) != events.digest {
            return None;
        }
        events.attach(super::tap::document(own)?)
    }
}

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

// Node checks its options even for this question, and an old one refuses this
// option. The version can depend on the folder, so ask in the same place.
async fn accepts(
    node: &Path,
    cmd: &Command,
    checkout: &Path,
    option: &str,
    deadline: Instant,
) -> bool {
    let environment = cmd.as_std().get_envs();
    let mut question = Command::new(node);
    question
        .env_clear()
        .envs(environment.filter_map(|(name, value)| Some((name, value?))))
        .env("NODE_OPTIONS", option)
        .arg("--version")
        .current_dir(checkout)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let answer = timeout_at(deadline, question.status()).await;
    answer.is_ok_and(|status| status.is_ok_and(|status| status.success()))
}

fn safe_hint(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 256
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with(['.', '-'])
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_.-@".contains(c))
        })
        && !crate::studio::classic::rooms::contains_credential(path)
}

impl Events {
    fn attach(self, report: Report) -> Option<Value> {
        if report.len() == 0 || self.files.len() > 32.min(report.skipped.len()) {
            return None;
        }
        let passed_count = report.passed.len();
        let mut observed = HashMap::new();
        let mut cases = json!({});
        let mut located = Report::default();
        for (key, points, names, outcome) in [
            ("passed", self.passed, &report.passed, Outcome::Pass),
            ("skipped", self.skipped, &report.skipped, Outcome::Skip),
            ("failed", self.failed, &report.failed, Outcome::Fail),
        ] {
            if points.len() != names.len() {
                return None;
            }
            let mut ids = Vec::with_capacity(points.len());
            for ((id, label, path), name) in points.into_iter().zip(names) {
                if id.len() != 64
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    || label != digest(name)
                    || observed
                        .insert(id.clone(), name)
                        .is_some_and(|old| old != name)
                {
                    return None;
                }
                located.record(format!("{path}: {name}"), outcome);
                ids.push(id);
            }
            cases[key] = json!(ids);
        }
        let mut value = if report.unusable.is_empty() {
            json!({"format":"tap","passed":report.passed,"skipped":report.skipped,
                "failed":report.failed})
        } else {
            let mut value = cases.clone();
            value["format"] = json!("node-events");
            value
        };
        value["cases"] = cases;
        // The position of a test moves with every edit of its file. The file
        // and the name stay the same from one run to the next.
        value["names"] = located.names();
        if !self.passed_files.is_empty() {
            if self.passed_files.len() > 64.min(passed_count)
                || self
                    .passed_files
                    .iter()
                    .any(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return None;
            }
            value["passedFileIds"] = json!(self.passed_files);
        }
        let files: Vec<_> = self.files.into_iter().filter(|f| safe_hint(f)).collect();
        if !files.is_empty() {
            value["caseFiles"] = json!(files);
        }
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const TAP: &str = "TAP version 13\nok 1 - first\nok 2 - second # SKIP\n1..2\n# tests 2\n# suites 0\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 1\n# todo 0\n";

    fn sample() -> Value {
        json!({
            "digest":digest(TAP), "bytes":TAP.len(),
            "passed":[[digest("a"),digest("first"),"suite/a.test.mjs"]],
            "skipped":[[digest("b"),digest("second"),"suite/b.test.mjs"]],
            "failed":[],
            "files":["suite/b.test.mjs"]
        })
    }

    async fn prepare(cmd: &mut Command, home: &Path, command: &str) -> crate::Result<bool> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let prepared = NodeCoverage::prepare(cmd, home, home, command, deadline).await?;
        let option = cmd
            .as_std()
            .get_envs()
            .any(|(key, _)| key == "NODE_OPTIONS");
        assert_eq!(prepared.is_some(), option);
        Ok(option)
    }

    fn ordinary(text: &str) -> Value {
        super::super::review_report("npm test", text.as_bytes(), b"", false).unwrap()
    }

    #[tokio::test]
    async fn opt_in_never_loads_a_user_reporter_or_follows_an_existing_link() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let mut cmd = Command::new("node");
        for plain in [
            "cargo test",
            "npm run build",
            "npm test",
            "npm test -- --list",
            "npm test -- --test-reporter=tap",
            "node --test --test-reporter-destination=path",
        ] {
            assert_eq!(prepare(&mut cmd, &home, plain).await, Ok(false), "{plain}");
        }
        let module = home.join("node-reporter.mjs");
        assert!(!module.exists());
        symlink("other.mjs", &module).unwrap();
        assert!(prepare(&mut cmd, &home, "node --test").await.is_err());
        assert!(!home.join("other.mjs").exists());
        fs::remove_file(&module).unwrap();
        assert_eq!(prepare(&mut cmd, &home, "node --test").await, Ok(true));
    }

    #[tokio::test]
    async fn an_old_or_silent_node_runs_the_tests_as_they_are() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().canonicalize().unwrap();
        let mut cmd = Command::new("node");
        cmd.env_clear().env("PATH", "/usr/bin:/bin");
        let node = folder.join("node");
        for (script, seconds, expected) in [
            ("[ -z \"$NODE_OPTIONS\" ] || exit 9", 30, false),
            ("exec sleep 60", 1, false),
            (
                "[ \"$1\" = --version ] && [ \"$PATH\" = /usr/bin:/bin ]",
                30,
                true,
            ),
        ] {
            fs::write(&node, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
            let started = Instant::now();
            let deadline = started + Duration::from_secs(seconds);
            let answer = accepts(&node, &cmd, &folder, "--test-reporter=x", deadline).await;
            assert_eq!(answer, expected, "{script}");
            assert!(started.elapsed() < Duration::from_secs(30));
        }
    }

    #[test]
    fn changing_package_directories_does_not_alias_sibling_tests() {
        let checkout = tempfile::tempdir().unwrap();
        let root = checkout.path().canonicalize().unwrap();
        let run = |package: &str| {
            let cwd = root.join(package);
            fs::create_dir(&cwd).unwrap();
            fs::write(
                cwd.join("same.mjs"),
                "import {test} from 'node:test'; test.skip('same',()=>{});",
            )
            .unwrap();
            let home = tempfile::tempdir().unwrap();
            let mut cmd = Command::new(crate::tools::locate("node").unwrap());
            let command = "node --test same.mjs";
            let option = NodeCoverage::install(home.path(), &root).unwrap();
            let reporter = NodeCoverage(home.path().join("node-events.json"));
            let output = cmd
                .as_std_mut()
                .current_dir(cwd)
                .env("NODE_OPTIONS", option)
                .args(["--test", "same.mjs"])
                .output()
                .unwrap();
            assert!(output.status.success());
            let report = reporter
                .review_report(command, &output.stdout, &output.stderr, false)
                .unwrap();
            assert_eq!(report["caseFiles"], json!([format!("{package}/same.mjs")]));
            report["cases"]["skipped"][0].as_str().unwrap().to_owned()
        };
        assert_ne!(run("a"), run("b"));
    }

    #[test]
    fn ordinary_tap_retains_names_and_only_bound_events_add_case_ids() {
        let home = tempfile::tempdir().unwrap();
        let cmd = "npm test";
        let node = NodeCoverage(home.path().join("node-events.json"));
        let stdout = format!("> package test\n> node wrapper.mjs\n\n{TAP}");
        let run = || {
            node.review_report(cmd, stdout.as_bytes(), b"", false)
                .unwrap()
        };
        let plain = ordinary(TAP);
        assert_eq!(run(), plain);
        fs::write(&node.0, sample().to_string()).unwrap();
        let mut report = run();
        assert_eq!(
            report.as_object_mut().unwrap().remove("cases"),
            Some(json!({"passed":[digest("a")],"skipped":[digest("b")],"failed":[]}))
        );
        assert_eq!(
            report.as_object_mut().unwrap().remove("caseFiles"),
            Some(json!(["suite/b.test.mjs"]))
        );
        assert_eq!(
            report.as_object_mut().unwrap().remove("names"),
            Some(json!({"skipped":["suite/b.test.mjs: second"]}))
        );
        assert_eq!(report, plain);
        for path in [
            "/private/key",
            ".config/key",
            "../path",
            "a/../b",
            "path\nfile",
            "a\\b",
        ] {
            let mut data = sample();
            data["files"] = json!([path]);
            fs::write(&node.0, data.to_string()).unwrap();
            assert!(run().get("caseFiles").is_none());
        }
    }

    #[test]
    fn repeats_keep_their_multiplicity_and_get_names_from_their_files() {
        let home = tempfile::tempdir().unwrap();
        let node = NodeCoverage(home.path().join("node-events.json"));
        let text = TAP.replace("second", "first");
        let run = || {
            node.review_report("npm test", text.as_bytes(), b"", false)
                .unwrap()
        };
        assert_eq!(run()["counts"]["skipped"], 1);
        for (file, names) in [
            ("a", Value::Null),
            ("b", json!(["suite/b.test.mjs: first"])),
        ] {
            let mut data = sample();
            data["digest"] = json!(digest(&text));
            data["bytes"] = json!(text.len());
            let path = format!("suite/{file}.test.mjs");
            data["skipped"] = json!([[digest(file), digest("first"), path]]);
            fs::write(&node.0, data.to_string()).unwrap();
            let report = run();
            assert_eq!(report["format"], "node-events");
            assert_eq!(report["passed"], json!([digest("a")]));
            assert_eq!(report["skipped"], json!([digest(file)]));
            assert_eq!(report["cases"]["skipped"], report["skipped"]);
            assert_eq!(report["names"]["skipped"], names);
        }
    }

    // The report then stands on its own, as if there were no reporter.
    #[test]
    fn mismatches_and_untrusted_files_give_no_test_an_identity() {
        let home = tempfile::tempdir().unwrap();
        let node = NodeCoverage(home.path().join("node-events.json"));
        let run = |stdout: &str, stderr: &[u8], cut| {
            node.review_report("npm test", stdout.as_bytes(), stderr, cut)
                .unwrap()
        };
        let trusted = || run(TAP, b"", false).get("cases").is_some();
        fs::write(&node.0, sample().to_string()).unwrap();
        assert!(trusted());
        for around in [format!("built\n{TAP}"), format!("{TAP}done\n")] {
            assert!(run(&around, b"warning", false).get("cases").is_some());
        }
        let second = run(&format!("{TAP}{TAP}"), b"", false);
        assert_eq!(second["counts"]["passed"], 2);
        assert_eq!(run(TAP, TAP.as_bytes(), false), second);
        assert_eq!(run(TAP, b"", true)["format"], "incomplete");
        for (field, value) in [
            ("digest", json!(digest("different TAP"))),
            ("bytes", json!(TAP.len() - 1)),
            ("bytes", json!(TAP.len() + 1)),
            ("passed", json!([[digest("a"), digest("second"), "a"]])),
            ("passed", json!([[digest("b"), digest("first"), "a"]])),
            ("passed", json!([["invalid", digest("first"), "a"]])),
            ("skipped", json!([])),
            ("failed", json!([[digest("b"), digest("second"), "b"]])),
        ] {
            let mut data = sample();
            data[field] = value;
            fs::write(&node.0, data.to_string()).unwrap();
            assert_eq!(run(TAP, b"", false), ordinary(TAP), "{field}");
        }
        // The reporter gave up.
        fs::write(&node.0, "").unwrap();
        assert!(!trusted());
        fs::remove_file(&node.0).unwrap();
        let other = home.path().join("other.json");
        fs::write(&other, sample().to_string()).unwrap();
        symlink(&other, &node.0).unwrap();
        assert!(!trusted());
        fs::remove_file(&node.0).unwrap();
        fs::hard_link(&other, &node.0).unwrap();
        assert!(!trusted());
    }

    // Tests to do and groups that are skipped have a place as well.
    #[test]
    fn a_test_that_is_left_out_keeps_its_place() {
        let checkout = tempfile::tempdir().unwrap();
        let root = checkout.path().canonicalize().unwrap();
        fs::write(
            root.join("left.mjs"),
            "import test, { describe } from 'node:test';
             test('works', () => {}); test.todo('later');
             test('half done', { todo: true }, () => { throw Error('x'); });
             describe.skip('hidden group', () => { test('inside', () => {}); });",
        )
        .unwrap();
        let home = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(crate::tools::locate("node").unwrap())
            .current_dir(&root)
            .env(
                "NODE_OPTIONS",
                NodeCoverage::install(home.path(), &root).unwrap(),
            )
            .args(["--test", "left.mjs"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let node = NodeCoverage(home.path().join("node-events.json"));
        let report = node
            .review_report("node --test", &output.stdout, &output.stderr, false)
            .unwrap();
        assert_eq!(
            report["skipped"],
            json!(["later", "half done", "hidden group"])
        );
        assert_eq!(report["cases"]["skipped"].as_array().unwrap().len(), 3);
        assert_eq!(
            report["names"]["skipped"],
            json!([
                "left.mjs: later",
                "left.mjs: half done",
                "left.mjs: hidden group"
            ])
        );
    }
}
