//! The project's own check when an agent runs it in its own shell. Codex tells
//! the host how each of its commands ended and what it printed. The result of
//! this one check counts for the files that it ran on. Nothing about any other
//! command is kept.
use super::tally::{self, Tally};
use super::*;
use crate::{
    studio::classic::{integrations::Gate, project_read},
    terminal::{review_test, script_of, summarize_test_run},
    undo::SourceState,
};
use std::{
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::task::JoinHandle;

// Codex leaves out the middle of what a command printed beyond this.
const WHOLE_OUTPUT: usize = 1024 * 1024;
// Nobody reads a longer list of tests.
const NAMED: usize = 50;
// Codex reports a start when the command has lasted for 150 ms, and later on a
// busy machine. The command may have read either version of a file that was
// saved in this time.
const REPORTED_LATE: Duration = Duration::from_millis(500);

/// The commands that an agent runs in its own shell during one attempt.
pub(crate) struct Witness {
    scene: Arc<Scene>,
    commands: Mutex<Vec<Command>>,
}

struct Scene {
    project: PathBuf,
    // The check that the user chose for the room, if there is one.
    chosen: Option<String>,
    // The checkout when the attempt began, if somebody looked.
    began: Option<Arc<SourceState>>,
}

struct Command {
    id: String,
    line: String,
    cwd: PathBuf,
    start: SystemTime,
    // Nothing as long as it runs.
    outcome: Option<JoinHandle<Outcome>>,
}

enum Outcome {
    /// It was some other command.
    Other,
    /// The project check, but nobody can say how it ended or on which files.
    Unknown,
    Seen(Box<Seen>),
}

/// One result of the project check that the agent ran.
pub(crate) struct Seen {
    at: String,
    pub(crate) result: Handover,
}

impl Witness {
    pub(crate) fn new(run: &Value, project: &Path, began: Option<&Arc<SourceState>>) -> Self {
        Self {
            scene: Arc::new(Scene {
                project: project.to_owned(),
                chosen: run["verifyCommand"].as_str().map(str::to_owned),
                began: began.cloned(),
            }),
            commands: Default::default(),
        }
    }

    /// The agent reports that this line has started, in this folder.
    pub(crate) fn started(&self, id: &str, line: &str, cwd: &str, start: SystemTime) {
        if let Ok(mut commands) = self.commands.lock() {
            commands.push(Command {
                id: id.to_owned(),
                line: line.to_owned(),
                cwd: cwd.into(),
                start,
                outcome: None,
            });
        }
    }

    pub(crate) fn ended(&self, id: &str, exit: i64, output: &str, gate: &Gate) {
        let Ok(mut commands) = self.commands.lock() else {
            return;
        };
        let Some(command) = commands.iter_mut().find(|command| command.id == id) else {
            return;
        };
        let (scene, gate) = (self.scene.clone(), gate.clone());
        let (line, cwd, start) = (command.line.clone(), command.cwd.clone(), command.start);
        let output = output.to_owned();
        command.outcome = Some(tokio::spawn(async move {
            let Some(check) = scene.project_check(&line, cwd).await else {
                return Outcome::Other;
            };
            scene.judge(check, start, (exit, &output), &gate).await
        }));
    }

    /// The last result of the project check, once the agent is done. None if it
    /// did not run the check, or if the last run leaves a doubt.
    pub(crate) async fn finish(&self) -> Option<Seen> {
        let commands = std::mem::take(&mut *self.commands.lock().ok()?);
        for command in commands.into_iter().rev() {
            let Some(outcome) = command.outcome else {
                let check = self.scene.project_check(&command.line, command.cwd);
                match check.await {
                    Some(_) => return None,
                    None => continue,
                }
            };
            match outcome.await.ok()? {
                Outcome::Other => {}
                Outcome::Unknown => return None,
                Outcome::Seen(seen) => return Some(*seen),
            }
        }
        None
    }
}

impl Scene {
    /// The name of the check if this line runs it and nothing else.
    async fn project_check(&self, line: &str, cwd: PathBuf) -> Option<String> {
        let script = script_of(line)?;
        let known = known_check(self.chosen.as_deref(), &self.project).await?;
        let project = self.project.clone();
        let here = project_read(move || Ok(cwd.canonicalize().is_ok_and(|cwd| cwd == project)));
        (script.trim() == known && here.await == Ok(true)).then_some(known)
    }

    async fn judge(
        &self,
        check: String,
        start: SystemTime,
        (exit, output): (i64, &str),
        gate: &Gate,
    ) -> Outcome {
        let ms = start.elapsed().unwrap_or_default().as_millis() as u64;
        let report = kept(&check, output);
        let told = format!("{check} · {}", told(&report, exit));
        gate.trace("executing", "프로젝트 검사", &told);
        match self.untouched_since(start).await {
            Some(state) => Outcome::Seen(Box::new(Seen {
                at: now(),
                result: Handover::of_agent(check, (exit, ms), report, Arc::new(state)),
            })),
            None => Outcome::Unknown,
        }
    }

    /// The files that a command found and left which was reported at this
    /// moment. None if somebody has saved or deleted one of them since.
    async fn untouched_since(&self, start: SystemTime) -> Option<SourceState> {
        let now = SourceState::read(&self.project).await.ok()?;
        let began = self.began.iter().flat_map(|began| began.paths());
        let gone = began.filter(|path| !now.contains(path));
        let files = now.paths().chain(gone).filter(|path| !output(path));
        let files: Vec<_> = files.map(|path| self.project.join(path)).collect();
        let older =
            move |path: &PathBuf| changed_at(path).is_some_and(|time| time + REPORTED_LATE < start);
        let untouched = project_read(move || Ok(files.iter().all(older))).await;
        (untouched == Ok(true)).then_some(now)
    }
}

/// When the content or the name of a file changed last. If it is gone, the
/// folder that it was in tells.
fn changed_at(path: &Path) -> Option<SystemTime> {
    let mut places = path.ancestors();
    let entry = places.find_map(|place| place.symlink_metadata().ok())?;
    let seconds = u64::try_from(entry.ctime()).ok()?;
    let rest = u32::try_from(entry.ctime_nsec()).ok()?;
    Some(UNIX_EPOCH + Duration::new(seconds, rest))
}

/// How many tests ran and which of them did not pass. Nothing else of the
/// output is kept.
fn kept(command: &str, output: &str) -> Value {
    let cut = output.len() >= WHOLE_OUTPUT;
    let report = match summarize_test_run(command, output.as_bytes(), b"", cut) {
        Some(report) => report,
        None if cut => json!({"format":"incomplete"}),
        // The exit code is all that this command says.
        None if review_test(command) => return json!({"format":"opaque"}),
        None => return json!({"format":"command"}),
    };
    let counted = tally::count(&report, "passed").is_some();
    let mut kept = json!({"format":if counted { "summary" } else { "incomplete" },
        "counts":{},"names":{}});
    for key in ["passed", "failed", "skipped"] {
        if let Some(count) = tally::count(&report, key) {
            kept["counts"][key] = json!(count);
        }
    }
    for key in ["failed", "skipped"] {
        let names: Vec<_> = tally::names(&report, key, false).take(NAMED + 1).collect();
        if (1..=NAMED).contains(&names.len()) {
            kept["names"][key] = json!(names);
        }
    }
    kept
}

/// A result in a few words for the activity list.
fn told(report: &Value, exit: i64) -> String {
    let tally = Tally::of(report, true, false);
    let counts = (tally.total() > 0).then(|| tally.summary());
    let code = (exit != 0).then(|| format!("종료 코드 {exit}"));
    let said: Vec<_> = counts.into_iter().chain(code).collect();
    match said.is_empty() {
        true => "통과".into(),
        false => said.join(" · "),
    }
}

impl Seen {
    /// As it is kept with the step of the agent. It counts for every later
    /// review that finds the same files.
    pub(crate) fn stored(&self, run: &Value) -> Value {
        let Handover {
            command,
            checked,
            ran,
            ..
        } = &self.result;
        let revision = Ground::of(run).saved_revision(&ran.state);
        json!({"command":command,"exitCode":checked.exit,"at":self.at,"durationMs":checked.ms,
            "report":checked.report,"revision":revision})
    }
}

/// The last result of this check that an agent of the run got on the files as
/// they are now.
pub(crate) fn witnessed(run: &Value, command: &str, now: &Arc<SourceState>) -> Option<Handover> {
    let revision = Ground::of(run).saved_revision(now);
    let known = rows(&run["steps"]).iter().map(|step| &step["agentCheck"]);
    let last = known
        .filter(|check| check["command"] == command && check["revision"] == revision)
        .max_by_key(|check| check["at"].as_str())?;
    let end = (last["exitCode"].as_i64()?, last["durationMs"].as_u64()?);
    let report = last["report"].clone();
    Some(Handover::of_agent(command.into(), end, report, now.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_counts_and_names_of_tests_are_kept() {
        let node = "server listens on 4000\n✔ 합계 (0.5ms)\n✖ 할인 (0.1ms)\nℹ tests 2\nℹ suites 0\nℹ pass 1\nℹ fail 1\nℹ cancelled 0\nℹ skipped 0\nℹ todo 0\n";
        let report = kept("npm test", node);
        assert_eq!(
            report,
            json!({"format":"summary","counts":{"passed":1,"failed":1,"skipped":0},
                "names":{"failed":["할인"]}})
        );
        assert_eq!(told(&report, 1), "통과 1 · 실패 1 · 건너뜀 0 · 종료 코드 1");
        let secret = node.replace("할인", "token sk-123456789012");
        assert!(!kept("npm test", &secret).to_string().contains("sk-"));
        let many: String = (0..60).map(|i| format!("✖ 검사 {i} (1ms)\n")).collect();
        let many = node.replace("✖ 할인 (0.1ms)\n", &many);
        let many = many
            .replace("tests 2", "tests 61")
            .replace("fail 1", "fail 60");
        let report = kept("npm test", &many);
        assert_eq!(report["counts"]["failed"], 60, "{report}");
        assert_eq!(report["names"], json!({}));
    }

    #[test]
    fn a_result_that_leaves_a_doubt_is_no_complete_one() {
        // Nobody can say how many tests Go left out here.
        let packages = "ok  \texample.com/shop/one\t0.2s\n";
        assert_eq!(kept("go test ./...", packages)["format"], "incomplete");
        let long = "x".repeat(WHOLE_OUTPUT);
        assert_eq!(kept("npm test", &long)["format"], "incomplete");
        assert_eq!(kept("make check", &long)["format"], "incomplete");
        // A script of its own only has an exit code.
        assert_eq!(kept("npm test", "fine")["format"], "opaque");
        assert_eq!(kept("make check", "fine")["format"], "command");
        assert_eq!(told(&json!({"format":"opaque"}), 0), "통과");
        assert_eq!(told(&json!({"format":"opaque"}), 2), "종료 코드 2");
    }
}
