use super::super::{AgentChild, spawn_command};
use super::*;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn table(rows: &[(i32, i32, i32)]) -> Table {
    let row = |&(pid, parent, group)| {
        let id = Identity {
            pid,
            started: "now".into(),
        };
        let age = Duration::ZERO;
        (
            pid,
            Row {
                id,
                parent,
                group,
                age,
            },
        )
    };
    Table(rows.iter().map(row).collect())
}

fn family(cli: i32, members: &[(i32, bool)]) -> Family {
    let mut family = Family::of(u32::try_from(cli).ok(), "test");
    family.members = members
        .iter()
        .map(|&(pid, application)| {
            let started = "now".into();
            (Identity { pid, started }, application)
        })
        .collect();
    family
}

fn pids(found: Vec<Identity>) -> Vec<i32> {
    let mut pids: Vec<_> = found.into_iter().map(|id| id.pid).collect();
    pids.sort_unstable();
    pids
}

#[test]
fn a_line_of_the_process_list_is_read_whole() {
    let line = "76937   321 76930 S+   02-03:04:05 Wed Dec  2 10:55:46 2026    ";
    let id = Identity {
        pid: 76937,
        started: "Wed Dec 2 10:55:46 2026".into(),
    };
    let age = Duration::from_secs(((2 * 24 + 3) * 60 + 4) * 60 + 5);
    let expected = Row {
        id,
        parent: 321,
        group: 76930,
        age,
    };
    assert_eq!(row(line), Some(expected));
    assert_eq!(row("1 0 1 Z 00:01 Wed Dec 2 10:55:46 2026"), None);
    assert_eq!(row("  PID  PPID  PGID STAT ELAPSED STARTED"), None);
    assert_eq!(seconds("01:02"), Some(Duration::from_secs(62)));
    assert_eq!(seconds("soon"), None);
}

#[test]
fn parents_and_groups_link_a_program_to_its_turn() {
    let rows = table(&[
        (10, 1, 10),
        (11, 10, 11), // a command in a group of its own
        (12, 1, 11),  // lost its parent, still in that group
        (13, 1, 13),  // somebody else
        (14, 13, 10), // joined the group of the CLI
    ]);
    let mut turn = family(10, &[(10, false), (11, false)]);
    assert_eq!(pids(turn.linked(&rows)), [12, 14]);
    // Nobody is left who was in that group at the last look.
    turn.groups.insert(13);
    assert_eq!(pids(turn.linked(&rows)), [12, 13, 14]);
    turn.groups.clear();
    // One listed program shares its group with others, so only what it has
    // started itself belongs to it.
    let mut program = family(10, &[(11, false)]);
    program.mark = None;
    assert!(program.linked(&rows).is_empty());
    // The same process ID with another start time is another process.
    let mut later = rows;
    later.0.get_mut(&11).unwrap().id.started = "later".into();
    later.0.get_mut(&10).unwrap().id.started = "later".into();
    assert!(turn.linked(&later).is_empty());
}

#[test]
fn a_program_is_traced_to_the_first_process_that_lost_its_parent() {
    let rows = table(&[
        (1, 0, 1),
        (20, 1, 20),
        (21, 20, 20),
        (22, 21, 22),
        (30, 29, 30),
    ]);
    let top = |pid| rows.top(&rows.0[&pid]).id.pid;
    assert_eq!([1, 20, 21, 22, 30].map(top), [1, 20, 20, 20, 30]);
}

#[test]
fn everything_below_an_application_belongs_to_it() {
    let rows = table(&[(10, 1, 10), (11, 10, 11), (12, 11, 12), (13, 10, 13)]);
    let turn = family(10, &[(10, false), (11, true), (12, false), (13, false)]);
    let inside = |pid| turn.in_application(&rows, &rows.0[&pid].id);
    assert_eq!([10, 11, 12, 13].map(inside), [false, true, true, false]);
    // Neither is its group ended when the host is killed.
    assert_eq!(turn.current_groups(&rows), HashSet::from([10, 13]));
}

#[test]
fn an_interpreter_in_a_bundle_is_no_application() {
    assert!(is_application(
        "/Applications/Sample Browser.app/Contents/MacOS/Sample Browser"
    ));
    for program in [
        "/usr/local/bin/node",
        "/opt/Python.framework/Versions/3.14/Resources/Python.app/Contents/MacOS/Python",
        "/Applications/Sample.app/Contents/Resources/bin/tool",
    ] {
        assert!(!is_application(program), "{program}");
    }
}

/// Runs only as a program of the tests below: its environment is readable on
/// macOS too, unlike that of the programs of the system.
#[test]
#[ignore = "started by other tests"]
fn helper_program() {
    if std::env::var(MARK).is_ok() {
        std::thread::sleep(Duration::from_secs(20));
    }
}

const HELPER: &str = r#""$PROGRAM" --ignored --exact child::family::tests::helper_program"#;
/// The programs of most tests do not run in the folder of their turn.
const ELSEWHERE: &str = "/nowhere";

/// A program whose shell has ended before the first look.
fn lost(command: &str) -> String {
    assert!(!command.contains('\''), "the quotes would end the script");
    format!("/bin/bash -c 'set -m\n{command} >/dev/null 2>&1 &\necho $!'")
}

fn shell(turn: &str, script: &str) -> (AgentChild, Family) {
    // Without its arguments the helper would run all of these tests again, and
    // each of them would start the next one.
    assert!(std::env::var(MARK).is_err(), "started by a test");
    let turn = format!("{turn}-{}", std::process::id());
    let mut command = Command::new("/bin/bash");
    command
        .env(MARK, &turn)
        .env("PROGRAM", std::env::current_exe().unwrap())
        .env("HELPER", HELPER);
    let script = format!("set -m\n{script}\necho ready\nread -r line");
    let child = spawn_command(command, &["-c".into(), script], Path::new("/")).unwrap();
    let family = Family::of(child.guard.pid(), &turn);
    (child, family)
}

/// A CLI that prints the IDs of its programs and waits for its end.
async fn cli(turn: &str, script: &str) -> (AgentChild, Family, Vec<i32>) {
    let (mut child, family) = shell(turn, script);
    let mut lines = BufReader::new(&mut child.stdout).lines();
    let mut programs = Vec::new();
    while let Some(line) = lines.next_line().await.unwrap() {
        match line.parse() {
            Ok(pid) => programs.push(pid),
            Err(_) => break,
        }
    }
    for pid in &programs {
        started(*pid).await;
    }
    (child, family, programs)
}

/// The first start of a program takes a while, and until then the process
/// still shows the shell that it comes from.
async fn started(pid: i32) {
    for _ in 0..100 {
        let table = Table::read().await.unwrap();
        let rows = table.0.values();
        let own = rows.filter(|row| row.id.pid == pid || row.parent == pid);
        let shown = about(&[], "comm=", own.map(|row| row.id.pid)).await;
        if shown.values().any(|path| !path.contains("bash")) {
            return;
        }
        sleep(POLL).await;
    }
    panic!("the program did not start");
}

fn alive(pid: i32) -> bool {
    kill(Pid::from_raw(pid), None).is_ok()
}

#[tokio::test]
async fn a_broken_off_turn_ends_programs_outside_the_group_of_its_cli() {
    let near = "/bin/sleep 20 >/dev/null 2>&1 &\necho $!";
    let script = format!("{near}\n{}", lost(HELPER));
    let (mut child, mut family, programs) = cli("broken", &script).await;
    assert_eq!(programs.len(), 2);
    family.note().await;
    child.guard.stop().await.unwrap();
    assert_eq!(programs.iter().filter(|pid| alive(**pid)).count(), 2);
    assert!(family.end(ELSEWHERE.as_ref()).await.is_empty());
    assert_eq!(programs.iter().filter(|pid| alive(**pid)).count(), 0);
}

// macOS shows the environment of the program, but not that of its shell.
#[tokio::test]
async fn a_shell_is_recognised_by_the_program_that_it_runs() {
    let script = lost(r#"/bin/bash -c "$HELPER; true""#);
    let (mut child, mut family, shells) = cli("shell", &script).await;
    family.note().await;
    child.guard.stop().await.unwrap();
    let programs = family.remaining(ELSEWHERE.as_ref()).await;
    assert_eq!(programs.len(), 1);
    assert_eq!(
        (programs[0].pid, programs[0].name.as_str()),
        (shells[0], "bash")
    );
    for program in programs {
        program.end().await;
    }
}

// Nothing but its group links this program: its shell has just ended, and
// macOS hides the environment of a program of the system.
#[tokio::test]
async fn a_look_after_the_announcement_of_a_tool_catches_a_short_command() {
    let command = "/bin/bash -c 'sleep 0.5; /bin/sleep 20 >/dev/null 2>&1 & echo $!' &\nwait";
    let (mut child, mut family) = shell("short", &format!("read -r line\n{command}"));
    let tool = Notify::new();
    let mut lines = BufReader::new(&mut child.stdout).lines();
    let program: i32 = tokio::select! {
        never = family.watch(&tool) => match never {},
        program = async {
            sleep(Duration::from_millis(300)).await;
            tool.notify_one();
            child.stdin.write_all(b"\n").await.unwrap();
            let program = lines.next_line().await.unwrap().unwrap();
            assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("ready"));
            program.parse().unwrap()
        } => program,
    };
    family.note().await;
    child.guard.stop().await.unwrap();
    assert!(alive(program));
    assert!(family.end(ELSEWHERE.as_ref()).await.is_empty());
    assert!(!alive(program));
}

#[tokio::test]
async fn a_finished_turn_hands_its_programs_over_one_by_one() {
    let script = [lost(HELPER), lost(HELPER)].join("\n");
    let (mut child, mut family, pids) = cli("finished", &script).await;
    family.note().await;
    child.guard.stop().await.unwrap();
    let mut programs = family.remaining(ELSEWHERE.as_ref()).await;
    let mut listed: Vec<_> = programs.iter().map(|program| program.pid).collect();
    listed.sort_unstable();
    let mut expected = pids;
    expected.sort_unstable();
    assert_eq!(listed, expected);
    assert!(programs[0].command.contains("helper_program"));

    let last = programs.pop().unwrap();
    let first = programs.pop().unwrap();
    let pid = first.pid;
    first.end().await;
    assert!(!alive(pid));
    assert!(last.running());
    last.end().await;
}

#[tokio::test]
async fn an_application_goes_on_until_the_user_ends_it() {
    let (mut child, mut family, started) = cli("application", &lost(HELPER)).await;
    family.note().await;
    for (id, application) in &mut family.members {
        *application = id.pid == started[0];
    }
    child.guard.stop().await.unwrap();
    let mut kept = family.end(ELSEWHERE.as_ref()).await;
    let application = kept.pop().unwrap();
    assert_eq!((application.pid, kept.len()), (started[0], 0));
    assert!(application.running());
    application.end().await;
    assert!(!alive(started[0]));
}

/// A folder of its own, with a name that needs care.
#[cfg(target_os = "macos")]
struct Folder(PathBuf);

#[cfg(target_os = "macos")]
impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("새 폴더 ({name}) {}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn lost(&self, command: &str) -> String {
        lost(&format!(r#"(cd "{}"; exec {command})"#, self.0.display()))
    }
}

#[cfg(target_os = "macos")]
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

// Nothing links the first program to its turn: no look has seen its shell, and
// macOS hides its environment. It can also be the user's own.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_program_of_the_system_in_the_folder_is_handed_over_and_never_ended() {
    let (here, there) = (Folder::new("here"), Folder::new("there"));
    let other_turn = format!("/usr/bin/env {MARK}=other {HELPER}");
    let script = [
        here.lost("/bin/sleep 20"),
        there.lost("/bin/sleep 20"),
        here.lost(&other_turn),
    ];
    let (mut child, mut family, started) = cli("system", &script.join("\n")).await;
    family.note().await;
    child.guard.stop().await.unwrap();
    let mut left = family.end(&here.0).await;
    let program = left.pop().unwrap();
    assert_eq!((program.pid, program.name.as_str()), (started[0], "sleep"));
    assert_eq!(left.len(), 0);
    assert_eq!(started.iter().filter(|pid| alive(**pid)).count(), 3);
    program.end().await;
    assert!(!alive(started[0]));
    for pid in &started[1..] {
        assert!(alive(*pid));
        kill(Pid::from_raw(*pid), Signal::SIGKILL).unwrap();
    }
}

#[tokio::test]
async fn an_abandoned_turn_takes_its_programs_with_it() {
    let (child, mut family, started) = cli("abandoned", &lost(HELPER)).await;
    family.note().await;
    drop((child, family));
    tokio::time::timeout(Duration::from_secs(3), async {
        while alive(started[0]) {
            sleep(POLL).await;
        }
    })
    .await
    .unwrap();
}
