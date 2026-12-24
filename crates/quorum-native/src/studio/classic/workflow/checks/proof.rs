//! What an ended review or project check proved, in the words of the result the
//! user reads. It explains the stored verdict. It never grants anything, and
//! texts of agents in it are data.
use super::before::{self, Standing};
use super::changes::{Edits, only_documents};
use super::tally::{HIDDEN, Tally, list};
use super::verdict::UNRECORDED;
use super::*;
use crate::source;
use std::{collections::BTreeSet, path::Path};

#[cfg(test)]
mod tests;

// The project's own check, wherever it is named as open.
const PROJECT_CHECK: &str = "project-check";
const OPEN: usize = 8;
const NOTES: usize = 5;
const LABEL: usize = 160;
const EVIDENCE: usize = 240;
const DETAIL: usize = 200;

/// One bounded line without the values of keys and passwords, or nothing if no
/// other words are left.
fn line(text: &str, max: usize) -> Option<String> {
    let plain = source::hide_values(text).replace(char::is_control, " ");
    let flat = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = flat.replace(source::HIDDEN, "");
    if !words.contains(char::is_alphanumeric) {
        return None;
    }
    if flat.chars().count() <= max {
        return Some(flat);
    }
    let cut: String = flat.chars().take(max - 1).collect();
    Some(cut + "…")
}

/// Without one of its words a command is another one.
fn whole(command: &str) -> String {
    let shown = line(command, LABEL).filter(|shown| !shown.contains(source::HIDDEN));
    shown.unwrap_or_default()
}

fn words(list: &[Value]) -> BTreeSet<String> {
    let words = list.iter().filter_map(Value::as_str);
    words.map(str::to_owned).collect()
}

fn item(id: &str, kind: &str, label: &str, evidence: &str, command: &str) -> Value {
    json!({
        "id":id, "kind":kind,
        "label":line(label, LABEL).unwrap_or_else(|| HIDDEN.into()),
        "evidence":line(evidence, EVIDENCE).unwrap_or_default(),
        "command":whole(command),
    })
}

// The first sentence names the defect, the whole text explains it.
fn defect(text: &str, index: usize) -> Value {
    let end = text
        .char_indices()
        .find(|(i, c)| {
            let rest = &text[i + c.len_utf8()..];
            *c == '\n' || ".!?".contains(*c) && rest.starts_with([' ', '\n'])
        })
        .map_or(text.len(), |(i, c)| i + c.len_utf8());
    let rest = if end < text.len() { text } else { "" };
    let id = format!("finding{}", index + 1);
    item(&id, "defect", &text[..end], rest, "")
}

/// Name a check by what the user asked for, or else by the step that did it.
fn named(run: &Value, id: &str, evidence: &str, command: &str) -> Value {
    let criterion = rows(&run["requirements"])
        .iter()
        .find(|r| r["id"] == id && r["legacy"] != true)
        .and_then(|r| r["criterion"].as_str());
    if let Some(label) = criterion {
        return item(id, "requirement", label, evidence, command);
    }
    let label = rows(&run["steps"])
        .iter()
        .find(|s| s["stepId"] == id && s["role"] == "work")
        .and_then(|s| s["title"].as_str())
        .filter(|title| !title.trim().is_empty());
    item(
        id,
        "check",
        label.unwrap_or("요청한 결과"),
        evidence,
        command,
    )
}

/// Defects first, then what the user asked for. One defect often fails several
/// checks with the same words, and steps that the host named itself only say
/// something on their own.
fn distinct(mut open: Vec<Value>) -> Vec<Value> {
    let rank = |v: &Value| match v["kind"].as_str() {
        Some("defect") => 0,
        Some("requirement") => 1,
        _ => 2,
    };
    open.sort_by_key(rank);
    let mut kept: Vec<Value> = Vec::new();
    for item in open {
        let said = &item["evidence"];
        let repeated = kept.iter().any(|v| {
            let same = *said != "" && (v["evidence"] == *said || v["label"] == *said);
            let project = item["id"] == PROJECT_CHECK && v["id"] == PROJECT_CHECK;
            v["command"] == item["command"] && (same || project)
        });
        let internal = item["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("repair"));
        let redundant = internal && !kept.is_empty();
        if !repeated && !redundant {
            kept.push(item);
        }
    }
    kept.truncate(OPEN);
    kept
}

fn tests(command: &str, tally: &Tally) -> Value {
    let source = if tally.by_agent { "agent" } else { "host" };
    json!({"command":whole(command),"passed":tally.passed.unwrap_or(0),
        "failed":tally.failed.unwrap_or(0),"skipped":tally.skipped.unwrap_or(0),"source":source})
}

/// Without counts only the commands tell what was checked.
fn passes<'a>(commands: impl Iterator<Item = &'a str>) -> Option<String> {
    let commands: BTreeSet<_> = commands
        .map(whole)
        .filter(|text| !text.is_empty())
        .collect();
    (!commands.is_empty()).then(|| format!("{} 통과", list(&commands, 3)))
}

// The result that says most: a failure before a pass, and then the largest one.
fn main_result<'a>(
    results: impl Iterator<Item = (&'a str, &'a Tally)>,
) -> Option<(&'a str, &'a Tally)> {
    results
        .filter(|(_, tally)| tally.total() > 0)
        .max_by_key(|(_, tally)| {
            let says_something = tally.compared.standing != Standing::Idle;
            (tally.broken(), says_something, tally.total())
        })
}

// It takes a command to confirm this check.
fn takes_command(check: &Value) -> bool {
    check["basis"] == "command"
        || check["recheckCommand"].is_string()
        || check["status"] == "passed"
}

/// A check of the project that no result proves.
struct Untested {
    cause: &'static str,
    command: String,
    reason: String,
    told: String,
}

impl Untested {
    /// The first one is told as the detail of the whole result.
    fn item(&self, first: bool) -> Value {
        let said = if first { &self.reason } else { &self.told };
        let label = "프로젝트 검사";
        item(PROJECT_CHECK, "check", label, said, &self.command)
    }
}

struct Review<'a> {
    room: &'a Value,
    run: &'a Value,
    index: usize,
    step: &'a Value,
    judgement: &'a Judgement,
    proofs: &'a ProofView,
}

impl Review<'_> {
    // What somebody should have seen on the screen and nobody has.
    fn unseen(&self) -> impl Iterator<Item = &Value> {
        let looks = rows(&self.step["browserProof"]["checks"]).iter();
        looks.filter(|look| look["status"] != "observed")
    }

    // Without a look at the screen a pass is only a claim. The host knows why no
    // page was open, and a reviewer that had one knows why it saw nothing.
    fn unless_seen(&self, check: &Value) -> Option<Value> {
        let look = self.unseen().find(|look| look["id"] == check["id"])?;
        let evidence = match check["status"].as_str() {
            Some("failed") => return None,
            Some("not_run") if look["opened"] == true => check["evidence"].clone(),
            _ => json!(screen::unseen(self.room, self.run, self.index, look)),
        };
        let id = &check["id"];
        Some(json!({"id":id,"status":"not_run","basis":"inspection","evidence":evidence}))
    }

    // Failures, and checks that nobody has confirmed.
    fn checks(&self) -> (Vec<Value>, Vec<Value>) {
        let unproven = &self.judgement.unproven;
        let mut failed = Vec::new();
        let mut missing = Vec::new();
        for check in rows(&self.judgement.report["checks"]) {
            let id = check["id"].as_str().unwrap_or_default();
            let mut check = self.unless_seen(check).unwrap_or_else(|| check.clone());
            let broken = check["status"] != "failed" && self.proofs.failed(id);
            if check["status"] == "passed" {
                let evidence = if broken {
                    "통과했다는 보고와 달리 호스트가 실행한 검사는 실패했습니다."
                } else if unproven.iter().any(|claimed| claimed == id) || self.proofs.missing(id) {
                    UNRECORDED
                } else {
                    continue;
                };
                check["evidence"] = json!(evidence);
            }
            if broken {
                check["status"] = json!("failed");
                check["basis"] = json!("command");
            }
            // The names of the host say more than the words of a reviewer.
            if let Some(reason) = self.proofs.open_results(id).find_map(Tally::reason) {
                let said = check["evidence"].as_str().unwrap_or_default();
                check["evidence"] = match check["status"] == "failed" && !said.is_empty() {
                    true => json!(format!("{reason} · {said}")),
                    false => json!(reason),
                };
            }
            if check["status"] == "failed" {
                failed.push(check);
            } else {
                missing.push(check);
            }
        }
        (failed, missing)
    }

    // Why nobody could confirm these checks, which take a command.
    fn no_command(&self, missing: &[Value]) -> &'static str {
        let active = self.proofs.active;
        // The project has no tests, but the reviewer knows another command.
        let named = |check: &Value| {
            let command = check["recheckCommand"].as_str().unwrap_or_default();
            !command.is_empty() && !project::starts_tests(command)
        };
        let unrun = self.proofs.unrun();
        let unrun = unrun.filter(|unrun| !unrun.command.is_empty() || !missing.iter().any(named));
        let hindrance = unrun.and_then(|unrun| unrun.hindrance.as_ref());
        let untried = hindrance.is_none_or(|hindrance| hindrance.untried);
        if !active && untried && test_permission(self.room, self.run) == Some(false) {
            return "permission_tests";
        }
        let any = |says: fn(&Tally) -> bool| self.proofs.results().any(|(_, tally)| says(tally));
        let doubtful = |t: &Tally| {
            t.left_out() || matches!(t.compared.standing, Standing::Open | Standing::Idle)
        };
        if any(|tally| tally.timed_out) {
            "timeout"
        } else if self.proofs.failing() || any(doubtful) {
            "check_failed"
        } else if let Some(hindrance) = hindrance {
            hindrance.cause
        } else if !active || any(|tally| !tally.executed) {
            "tests_unavailable"
        } else {
            "report_incomplete"
        }
    }

    /// What became of the checks that the project had before the run, as far as
    /// it keeps the result open. Other tests say nothing about them.
    fn lost(&self) -> Vec<Untested> {
        let lost = self.proofs.lost();
        let open = |cause: &'static str, command: &str, told: String| Untested {
            cause,
            command: command.to_owned(),
            reason: String::new(),
            told,
        };
        let missing = lost.missing.iter().map(|command| {
            let told = format!("작업 전에 있던 프로젝트 검사({command})를 더는 찾을 수 없어 결과를 확인하지 못했습니다. 의도한 변경인지 확인해 주세요.");
            open("tests_unavailable", command, told)
        });
        let unread = self.unread().filter(|_| self.edited());
        let unread = unread.map(|told| open("tests_unavailable", "", told));
        let gone = !lost.missing.is_empty();
        let doubt = lost.doubt().filter(|_| !gone && !self.proofs.all_named());
        let doubt = doubt.map(|doubt| {
            let told = format!("{doubt}. 작업 전에 있던 테스트가 모두 그대로 통과했는지 테스트 이름으로 확인하지 못했습니다.");
            open("check_changed", self.check().unwrap_or_default(), told)
        });
        missing.chain(unread).chain(doubt).collect()
    }

    /// The check of the project, whether it ran or not.
    fn check(&self) -> Option<&str> {
        let chosen = self.run["verifyCommand"].as_str();
        let unrun = self.proofs.unrun().map(|unrun| unrun.command.as_str());
        let unrun = unrun.filter(|command| !command.is_empty());
        let known = self.proofs.lost().tests.first().map(String::as_str);
        chosen.or(unrun).or(known)
    }

    fn confirms_the_check(&self) -> bool {
        let check = self.check().unwrap_or_default();
        self.proofs.results().any(|(command, tally)| {
            let standing = tally.compared.standing;
            let proves = matches!(standing, Standing::Plain | Standing::Excused);
            tally.executed && proves && !tally.broken() && declared::same(command, check)
        })
    }

    // Nobody may say that a project has no tests while a file is unread.
    fn unread(&self) -> Option<String> {
        let unread = &self.proofs.lost().unread;
        (!unread.is_empty()).then(|| {
            let names = list(unread, 3);
            format!(
                "읽지 못한 항목이 있어 프로젝트의 테스트를 모두 확인했는지 알 수 없습니다: {names}"
            )
        })
    }

    fn edited(&self) -> bool {
        let edits = Edits::of(self.run);
        self.run["requiresEdit"] == true || edits.partial || !edits.files.is_empty()
    }

    /// The tests that the project names, that have no result and that no other
    /// text of the card names.
    fn not_run<'a>(&self, told: impl Iterator<Item = &'a str>) -> Option<String> {
        let told: Vec<_> = told.collect();
        let known = |test: &str| {
            let mut results = self.proofs.results();
            results.any(|(command, tally)| tally.executed && declared::same(command, test))
                || told.iter().any(|text| text.contains(test))
        };
        let tests = self.proofs.lost().tests.iter();
        let left: Vec<_> = tests.filter(|test| !known(test)).collect();
        (!left.is_empty()).then(|| format!("실행하지 않은 프로젝트 검사: {}", list(left, 3)))
    }

    // The project's tests have no result, although the review has one. An agent
    // may still have run them on other files or together with other commands.
    // The user only gets a note if no test could say more.
    fn untested(&self) -> (Vec<Untested>, Option<String>) {
        let mut open = self.lost();
        let Some(Unrun { command, hindrance }) = self.proofs.unrun() else {
            return (open, None);
        };
        let mut results = self.proofs.results();
        let ran =
            results.any(|(ran, tally)| tally.executed && (command.is_empty() || ran == command));
        let gone = |due: &Untested| command.is_empty() || due.command == *command;
        let mut told_already = open.iter().filter(|due| due.cause != "check_changed");
        if ran || told_already.any(gone) {
            return (open, None);
        }
        // Other tests of the reviewer can prove what the run did.
        let proves = |tally: &Tally| {
            let standing = tally.compared.standing;
            tally.executed && matches!(standing, Standing::Plain | Standing::Excused)
        };
        let only_read = !self.proofs.results().any(|(_, tally)| proves(tally));
        if command.is_empty() {
            let told = "실행할 테스트가 없어 코드만 읽고 확인했습니다.";
            return (open, Some(self.unread().unwrap_or(told.into())));
        }
        // An earlier run left something open, so the check has to say how it is.
        let due = self.run["declaredBefore"]["open"] == true && self.edited();
        // Nothing changed that tests could look at.
        if only_read && only_documents(self.run) && !due {
            let told = "문서만 바뀌어 테스트 결과 없이 확인했습니다.";
            return (open, Some(told.into()));
        }
        let reason = hindrance.as_ref().map_or("", |known| &known.reason);
        let mut told = format!("프로젝트 테스트({command}) 결과를 확인하지 못했습니다.");
        if !reason.is_empty() {
            told.push_str(&format!(" {reason}"));
        }
        let cause = self.no_command(&[]);
        if cause == "permission_tests" {
            // A private copy is gone when its card appears.
            told.push_str(if self.run["isolated"] == true {
                " 테스트·빌드 실행을 허용하면 다음 작업부터 확인합니다."
            } else {
                " 테스트·빌드 실행을 허용하면 확인할 수 있습니다."
            });
        }
        // An answer changes nothing that tests could look at.
        let changed = open.iter().any(|due| due.cause == "check_changed");
        if changed || due || only_read && self.run["requiresEdit"] == true {
            let untested = Untested {
                cause,
                command: command.clone(),
                reason: reason.to_owned(),
                told,
            };
            open.retain(|due| due.cause != "check_changed");
            open.insert(0, untested);
            return (open, None);
        }
        (open, Some(told))
    }

    // The tests of the project were broken before the first edit, too.
    fn useless_check(&self) -> Option<String> {
        let own = &self.run["testsBefore"]["command"];
        let (command, _) = self.proofs.results().find(|(command, tally)| {
            *own == **command && tally.compared.standing == Standing::Idle
        })?;
        Some(format!(
            "프로젝트 검사({command})는 작업 전부터 통과하지 못해 판정에 쓰지 않았습니다"
        ))
    }

    // The project has a check, and nobody has a result of it.
    fn lacks_result(&self) -> bool {
        let unrun = self.proofs.unrun().map(|unrun| unrun.command.as_str());
        let unrun = unrun.filter(|command| !command.is_empty());
        let ran = |command: &str| {
            let mut results = self.proofs.results();
            results.any(|(ran, tally)| tally.executed && ran == command)
        };
        unrun.is_some_and(|command| !ran(command))
    }

    fn cause(
        &self,
        defects: bool,
        failed: bool,
        missing: &[Value],
    ) -> (&'static str, &'static str) {
        let stats = &self.step["reviewStats"];
        if stats["changedFiles"].is_array() {
            ("unverified", "source_changed")
        } else if defects {
            ("failed", "defect")
        } else if failed {
            ("failed", "check_failed")
        } else if stats["unreadable"].is_string() {
            ("unverified", "user_action")
        } else if self.judgement.report.is_null() {
            ("unverified", "report_incomplete")
        } else if missing.iter().any(takes_command) {
            ("unverified", self.no_command(missing))
        } else if self.step["browserRequired"] == true
            && self.step["browserProof"]["status"] != "observed"
        {
            ("unverified", "browser_check")
        } else if let Some(lost) = self.lost().first() {
            ("unverified", lost.cause)
        } else if !missing.is_empty() && self.lacks_result() {
            ("unverified", self.no_command(missing))
        } else {
            ("unverified", "report_incomplete")
        }
    }

    fn detail(&self, cause: &str, open: &[Value]) -> Option<String> {
        let stats = &self.step["reviewStats"];
        let lost = self.lost().into_iter().find(|lost| lost.cause == cause);
        let text = match cause {
            "source_changed" => {
                let files = words(rows(&stats["changedFiles"]));
                if files.is_empty() {
                    return None;
                }
                format!("검토하는 동안 바뀐 파일: {}", list(&files, 3))
            }
            "user_action" => format!(
                "읽을 수 없는 항목이 있어 검사 결과를 확인하지 못했습니다: {}",
                stats["unreadable"].as_str()?
            ),
            "tests_unavailable" | "timeout" | "check_changed" if lost.is_some() => lost?.told,
            "tests_unavailable" | "timeout" => {
                let Unrun { command, hindrance } = self.proofs.unrun()?;
                let reason = &hindrance.as_ref()?.reason;
                match command.as_str() {
                    "" => self.unread().unwrap_or(reason.clone()),
                    _ => format!("프로젝트 검사({command}) 결과가 없습니다. {reason}"),
                }
            }
            "browser_check" => {
                let look = self.unseen().next()?;
                screen::unseen(self.room, self.run, self.index, look).to_owned()
            }
            // The words of the reviewer can say that all is well.
            "report_incomplete" if open.is_empty() => {
                match self.judgement.report["verdict"] == "PASS" {
                    true => "통과했다는 보고가 실행 기록과 맞지 않습니다.",
                    false => "검토자가 통과로 판정하지 않았지만 남은 항목을 적지 않았습니다.",
                }
                .to_owned()
            }
            _ => return None,
        };
        line(&text, DETAIL)
    }

    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        let mut note = |text: &str, names: &BTreeSet<String>| {
            if !names.is_empty() {
                notes.push(format!("{text}: {}", list(names, 3)));
            }
        };
        if let Some(files) = again::files(self.run, self.step) {
            let text = "검토하는 동안 파일이 바뀌어 처음부터 다시 검토했습니다";
            note(text, &words(files));
        }
        let repeated = self.proofs.repeated_for();
        note("파일이 바뀌어 검사를 한 번 더 실행했습니다", repeated);
        note(
            "코덱이 검사를 실행한 뒤에 파일이 바뀌어 그 결과를 쓰지 않았습니다",
            self.proofs.expired_for(),
        );
        note(
            "검사할 때마다 새로 쓰는 파일이라서 변경을 비교하지 않았습니다",
            Ground::of(self.run).written(),
        );
        note(
            "Git이 없는 프로젝트라서 생성 폴더의 변경은 비교하지 않았습니다",
            &words(rows(&self.step["reviewStats"]["leftOut"])),
        );
        note(
            "프로젝트 밖으로 연결된 항목은 비교하지 않았습니다",
            &words(rows(&self.step["reviewStats"]["outside"])),
        );
        if self.step["reviewStats"]["editsNotFound"] == true {
            let text = "검토자가 파일 수정 도구를 썼지만 바뀐 파일을 찾지 못했습니다. Git이 무시하는 파일과 프로젝트 밖은 비교하지 않습니다";
            notes.push(text.into());
        }
        notes.extend(self.proofs.lost().doubt());
        let results = self.proofs.results().map(|(_, tally)| &tally.compared);
        notes.extend(before::notes(
            results.filter(|result| result.standing != Standing::Idle),
        ));
        notes.extend(self.useless_check());
        let missed = self
            .proofs
            .results()
            .filter_map(|(_, tally)| tally.missed.clone());
        notes.extend(missed.collect::<BTreeSet<_>>());
        let words = [
            (
                "검토자가 다시 확인하고 철회한 지적",
                &self.judgement.withdrawn,
            ),
            (
                "작업 전에도 실패하던 검사라서 결함에서 뺀 지적",
                &self.judgement.overruled,
            ),
        ];
        for (text, said) in words {
            let said: BTreeSet<_> = said.iter().collect();
            notes.extend(said.into_iter().map(|said| format!("{text}: {said}")));
        }
        notes
    }

    fn prove(&self) -> Value {
        let checks = main_result(self.proofs.results()).map(|(cmd, tally)| tests(cmd, tally));
        let mut notes = self.notes();
        // What an open check says needs no note beside it.
        let leave_out = |open: &[Untested], notes: &mut Vec<String>| {
            notes.retain(|note| !open.iter().any(|due| due.told.contains(note.as_str())));
        };
        if matches!(self.judgement.outcome, ReviewOutcome::Pass) {
            let mut proof = json!({"status":"verified","cause":null,"detail":null,"open":[],
                "checks":checks});
            let (open, told) = self.untested();
            leave_out(&open, &mut notes);
            if checks.is_none() {
                let silent = self.proofs.silent_passes();
                let counts = |command: &&str| !open.iter().any(|due| due.command == *command);
                notes.splice(0..0, passes(silent.filter(counts)));
            }
            if let Some(first) = open.first() {
                proof["status"] = json!("unverified");
                proof["cause"] = json!(first.cause);
                proof["detail"] = json!(line(&first.told, DETAIL));
                let items = open.iter().enumerate();
                proof["open"] = items.map(|(i, due)| due.item(i == 0)).collect();
            }
            let commands = open.iter().map(|due| due.command.as_str());
            let not_run = self.not_run(commands.chain(told.as_deref()));
            notes.splice(0..0, told.into_iter().chain(not_run));
            proof["notes"] = json!(notes);
            return proof;
        }
        let (failed, missing) = self.checks();
        let checks = checks.filter(|_| !self.step["reviewStats"]["changedFiles"].is_array());
        let findings = rows(&self.judgement.report["findings"]);
        let wrong = |c: &Value| c["basis"] != "command";
        let defects = !findings.is_empty() || failed.iter().any(wrong);
        let (status, cause) = self.cause(defects, !failed.is_empty(), &missing);
        let mut open: Vec<_> = findings
            .iter()
            .enumerate()
            .map(|(i, f)| defect(f["evidence"].as_str().unwrap_or_default(), i))
            .collect();
        // What the user has to allow or to run, if the reviewer did not say it.
        let unrun = self.proofs.unrun().map(|unrun| unrun.command.as_str());
        let unrun = unrun.filter(|_| cause != "report_incomplete");
        open.extend(failed.iter().chain(&missing).map(|check| {
            let text = |key: &str| check[key].as_str().unwrap_or_default();
            let command = match text("recheckCommand") {
                "" if check["status"] == "failed" => self.proofs.failed_command(text("id")),
                "" if takes_command(check) => unrun,
                command => Some(command),
            };
            let command = command.unwrap_or_default();
            named(self.run, text("id"), text("evidence"), command)
        }));
        if self.judgement.report.is_null() {
            let ids = review_ids(self.run, self.step);
            open.extend(ids.into_iter().map(|id| named(self.run, id, "", "")));
        }
        let lost = self.lost();
        leave_out(&lost, &mut notes);
        open.extend(lost.iter().map(|due| due.item(false)));
        let open = distinct(open);
        let commands = open.iter().filter_map(|item| item["command"].as_str());
        notes.splice(0..0, self.not_run(commands));
        json!({"status":status,"cause":cause,"detail":self.detail(cause, &open),"open":open,
            "notes":notes,"checks":checks})
    }
}

/// Store the result of the review at this step. The statistics and the browser
/// proof of the same review are already there.
pub(crate) fn prove_review(
    room: &mut Value,
    index: usize,
    judgement: &Judgement,
    proofs: &ProofView,
) {
    let run = &room["nativeRun"];
    let review = Review {
        room,
        run,
        index,
        step: &run["steps"][index],
        judgement,
        proofs,
    };
    let proof = review.prove();
    let confirmed = review.confirms_the_check();
    let run = &mut room["nativeRun"];
    run["steps"][index]["proof"] = proof;
    combine(run);
    let proven = run["proof"]["status"] == "verified";
    let batch = run["batch"].clone();
    let record = &mut room["checksBefore"];
    if record.is_object() && record["batch"] == batch {
        record["proven"] = json!(proven);
        if proven && confirmed {
            // From here on, a failure from before a run is an old one again.
            record["declared"]["open"] = json!(false);
        }
    }
}

/// Store the result of the project's own check, which ends a run when it fails.
pub(crate) fn prove_project_check(run: &mut Value) {
    combine(run);
}

/// Starting steps take the ground from earlier results: an edit from all of
/// them and from the project check, a repeated review from its own.
pub(crate) fn outdate_proof(run: &mut Value, starting: &[usize]) {
    let edits = starting.iter().any(|&i| run["steps"][i]["write"] == true);
    let forget = |value: &mut Value| {
        value
            .as_object_mut()
            .map(|fields| fields.shift_remove("proof"));
    };
    for (i, step) in run["steps"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if edits || starting.contains(&i) {
            forget(step);
        }
    }
    forget(run);
    if !edits {
        combine(run);
    } else if let Some(check) = run["verification"].as_object_mut() {
        check.shift_remove("stepId");
    }
}

// The host ran this check itself, so its result needs no second opinion.
fn project_check(run: &Value) -> Option<Value> {
    let check = &run["verification"];
    let status = verification_status(check).filter(|_| check["runId"] == run["id"])?;
    let command = check["command"].as_str().unwrap_or_default();
    let tally = Tally::stored(&check["tests"]);
    let (state, cause) = match status {
        "passed" => ("verified", None),
        "failed" => ("failed", Some("check_failed")),
        _ if check["timedOut"] == true => ("unverified", Some("timeout")),
        _ if check["exitCode"].is_null() => ("unverified", Some("tests_unavailable")),
        _ if tally.skipped.unwrap_or(0) > 0 || check["detail"].is_string() => {
            ("unverified", Some("check_failed"))
        }
        _ => ("unverified", Some("tests_unavailable")),
    };
    let summary = tally.summary();
    let evidence = check["detail"].as_str().unwrap_or(&summary);
    let open = cause.map(|_| item(PROJECT_CHECK, "check", "프로젝트 검사", evidence, command));
    let checks = (tally.total() > 0).then(|| tests(command, &tally));
    let silent = (cause.is_none() && checks.is_none()).then_some(command);
    let passed = passes(silent.into_iter()).map(Value::from);
    let told = rows(&check["notes"]).iter();
    let told = told.filter(|note| Some(evidence) != note.as_str() || cause.is_none());
    let notes: Vec<_> = passed.iter().chain(told).collect();
    Some(
        json!({"status":state,"cause":cause,"detail":null,"open":open.as_slice(),
        "notes":notes,"checks":checks}),
    )
}

// Several reviews can judge one run. The worst result counts, everything that
// is still open stays listed.
fn combine(run: &mut Value) {
    let rank = |v: &Value| match v["status"].as_str() {
        Some("failed") => 2,
        Some("unverified") => 1,
        _ => 0,
    };
    let mut parts: Vec<_> = rows(&run["steps"])
        .iter()
        .filter(|s| s["role"] == "review" && s["proof"].is_object())
        .map(|s| s["proof"].clone())
        .collect();
    let tested: Vec<_> = parts
        .iter()
        .filter(|part| part["status"] == "verified")
        .map(|part| part["checks"]["command"].clone())
        .collect();
    for part in &mut parts {
        // One reviewer can test what another one only read. Each command needs a
        // pass of its own.
        let open = rows(&part["open"]);
        let proven =
            |check: &&Value| check["id"] == PROJECT_CHECK && tested.contains(&check["command"]);
        let left: Vec<_> = open
            .iter()
            .filter(|check| !proven(check))
            .cloned()
            .collect();
        if left.is_empty() && !open.is_empty() {
            *part = json!({"status":"verified","cause":null,"detail":null,"open":[],
                "notes":part["notes"],"checks":null});
        } else if left.len() < open.len() {
            if left[0] != open[0] {
                part["detail"] = left[0]["evidence"].clone();
            }
            part["open"] = json!(left);
        }
    }
    parts.extend(project_check(run));
    let Some(worst) = parts.iter().max_by_key(|part| rank(part)) else {
        return;
    };
    let mut proof = worst.clone();
    if proof["detail"].is_null() {
        // Another one can say more about the same cause.
        let mut same = parts.iter().filter(|p| p["cause"] == worst["cause"]);
        let told = same.find(|p| p["detail"].is_string());
        proof["detail"] = told.map_or(Value::Null, |p| p["detail"].clone());
    }
    let open = parts.iter().flat_map(|p| rows(&p["open"]).to_vec());
    proof["open"] = json!(distinct(open.collect()));
    let mut notes: Vec<Value> = Vec::new();
    for note in parts.iter().flat_map(|p| rows(&p["notes"])) {
        if let Some(text) = note.as_str().and_then(|s| line(s, LABEL)) {
            if !notes.contains(&json!(text)) {
                notes.push(json!(text));
            }
        }
    }
    notes.truncate(NOTES);
    proof["notes"] = json!(notes);
    // A result from before somebody changed a file would mislead.
    if proof["checks"].is_null() && proof["cause"] != "source_changed" {
        let known = parts.iter().map(|p| &p["checks"]).find(|v| v.is_object());
        proof["checks"] = known.cloned().unwrap_or_default();
    }
    run["proof"] = proof;
}

/// Whether the reviewer of this run may run tests. None means that no
/// permission could change that, for example in a scheduled run.
fn test_permission(room: &Value, run: &Value) -> Option<bool> {
    let possible = run["classic"] == true
        && run["demo"] != true
        && room["demo"] != true
        && run["remote"] != true
        && run["computerUse"] != true
        && run["transfer"] != true
        && !run["automationId"].is_string()
        && !run["followupId"].is_string()
        && !run["mailId"].is_string()
        && !run["mailCall"].is_object()
        && !run["selectedWorktree"].is_string()
        && room["followup"]["status"] != "started";
    if !possible {
        return None;
    }
    let project = Path::new(room["workspace"].as_str().unwrap_or_default());
    Some(["allowTestShell", "fullAccess"].iter().any(|key| {
        if run["write"] == true {
            run["nativeAccess"][*key] == true
        } else {
            rooms::access(room, project, key)
        }
    }))
}
