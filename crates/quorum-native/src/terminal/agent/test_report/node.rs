//! Node's built-in TAP omits the file of a passing or skipped test. Observe
//! source locations from the same invocation, without changing its selection.
use super::{Outcome, Report, TEST_REPORT_BYTES, Value, incomplete, json};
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
    digest: String,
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

    pub(crate) fn review_report(
        &self,
        command: &str,
        stdout: &[u8],
        stderr: &[u8],
        truncated: bool,
    ) -> Option<Value> {
        let ordinary = || super::review_report(command, stdout, stderr, truncated);
        match self.0.symlink_metadata() {
            // A non-Node wrapper may never load the reporter. Its ordinary
            // report can still stand on its own, never for individual cases.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return ordinary(),
            // The reporter leaves its file empty when it cannot tell the tests
            // apart, for example if a loop defines one test several times.
            Ok(meta) if meta.is_file() && meta.nlink() == 1 && meta.len() == 0 => {
                return ordinary();
            }
            Ok(meta) if meta.is_file() && meta.nlink() == 1 && !truncated => {}
            _ => return Some(incomplete()),
        }
        Some(
            self.validated(command, stdout, stderr)
                .unwrap_or_else(incomplete),
        )
    }

    fn validated(&self, command: &str, stdout: &[u8], stderr: &[u8]) -> Option<Value> {
        if stdout.len().max(stderr.len()) > TEST_REPORT_BYTES {
            return None;
        }
        let stdout = std::str::from_utf8(stdout).ok()?;
        let stderr = std::str::from_utf8(stderr).ok()?;
        if stdout.contains(['\0', '\u{fffd}'])
            || stderr.contains(['\0', '\u{fffd}'])
            || super::looks_like_report(stderr)
            || super::summary::parse(command, stderr).is_some()
        {
            return None;
        }
        let text = quorum_files::read_bounded(&self.0, TEST_REPORT_BYTES as u64).ok()?;
        let events: Events = serde_json::from_str(&text).ok()?;
        // Exclude only package-manager launch banners from the byte binding.
        let mut lines = stdout
            .lines()
            .filter(|s| !s.is_empty())
            .skip_while(|s| s.starts_with("> "));
        let raw = &stdout[stdout.find("TAP version 13")?..];
        if lines.next()? != "TAP version 13" || events.digest != digest(raw) {
            return None;
        }
        let mut report = Report::default();
        super::tap(lines, &mut report)?;
        events.attach(report)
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
            report.named("tap")
        } else {
            let mut value = cases.clone();
            value["format"] = json!("node-events");
            value
        };
        value["cases"] = cases;
        // The position of a test moves with every edit of its file. The file
        // and the name stay the same from one run to the next.
        value["names"] = json!({"skipped":located.identities(&located.skipped),
            "failed":located.identities(&located.failed)});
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
            "digest":digest(TAP),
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
        for (script, expected) in [
            ("[ -z \"$NODE_OPTIONS\" ] || exit 9", false),
            ("exec sleep 20", false),
            (
                "[ \"$1\" = --version ] && [ \"$PATH\" = /usr/bin:/bin ]",
                true,
            ),
        ] {
            fs::write(&node, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
            let started = Instant::now();
            let deadline = started + Duration::from_secs(1);
            let answer = accepts(&node, &cmd, &folder, "--test-reporter=x", deadline).await;
            assert_eq!(answer, expected, "{script}");
            assert!(started.elapsed() < Duration::from_secs(5));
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
        assert_eq!(run(), super::super::parse(TAP).unwrap());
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
            Some(json!({"skipped":["suite/b.test.mjs: second"],"failed":[]}))
        );
        assert_eq!(report, super::super::parse(TAP).unwrap());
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

    #[test]
    fn mismatches_truncation_and_untrusted_files_fail_closed() {
        let home = tempfile::tempdir().unwrap();
        let node = NodeCoverage(home.path().join("node-events.json"));
        let run = |stderr: &[u8], cut| {
            node.review_report("npm test", TAP.as_bytes(), stderr, cut)
                .unwrap()
        };
        fs::write(&node.0, sample().to_string()).unwrap();
        assert_eq!(run(TAP.as_bytes(), false), incomplete());
        assert_eq!(run(b"", true), incomplete());
        for (field, value) in [
            ("digest", json!(digest("different TAP"))),
            ("passed", json!([[digest("a"), digest("second"), "a"]])),
            ("passed", json!([[digest("b"), digest("first"), "a"]])),
            ("passed", json!([["invalid", digest("first"), "a"]])),
            ("skipped", json!([])),
            ("failed", json!([[digest("b"), digest("second"), "b"]])),
        ] {
            let mut data = sample();
            data[field] = value;
            fs::write(&node.0, data.to_string()).unwrap();
            assert_eq!(run(b"", false), incomplete());
        }
        // The reporter gave up. The report itself is as good as any other.
        fs::write(&node.0, "").unwrap();
        assert_eq!(run(b"", false), super::super::parse(TAP).unwrap());
        fs::remove_file(&node.0).unwrap();
        let other = home.path().join("other.json");
        fs::write(&other, sample().to_string()).unwrap();
        symlink(&other, &node.0).unwrap();
        assert_eq!(run(b"", false), incomplete());
        fs::remove_file(&node.0).unwrap();
        fs::hard_link(&other, &node.0).unwrap();
        assert_eq!(run(b"", false), incomplete());
    }
}
