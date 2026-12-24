//! Programs that an agent left running when its turn was over. Their room
//! shows them until they end by themselves or somebody ends them there.
use super::*;
use crate::studio::classic::{integrations::Gate, rooms::contains_credential};
use quorum_process::child::family::{Family, Program};
use std::path::Path;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const SHOWN: usize = 300;

pub(super) struct Left {
    room: String,
    agent: String,
    id: Uuid,
    pid: i32,
    name: String,
    command: String,
    started: String,
    // Taken as soon as somebody ends it.
    program: Option<Program>,
}

/// Where the turns of one agent leave their programs.
#[derive(Clone)]
pub(crate) struct RoomPrograms {
    terminal: Terminal,
    room: String,
    agent: String,
}

/// What a finished turn in `folder` has started goes on. A turn that was
/// broken off only leaves what might not be its own.
pub(crate) async fn settle(
    family: Family,
    folder: &Path,
    finished: bool,
    programs: Option<&RoomPrograms>,
    gate: Option<&Gate>,
) {
    let left = match programs {
        Some(_) if finished => family.remaining(folder).await,
        _ => family.end(folder).await,
    };
    let names = programs.map_or_else(Vec::new, |programs| programs.list(left));
    if let Some(gate) = gate.filter(|_| !names.is_empty()) {
        let detail = format!(
            "{}. 작업 패널의 코드 탭에서 끌 수 있습니다.",
            names.join(", ")
        );
        gate.trace("daemon", "프로그램이 계속 실행 중", &detail);
    }
}

impl RoomPrograms {
    /// The names of those that the room did not list yet.
    fn list(&self, left: Vec<Program>) -> Vec<String> {
        let Ok(mut state) = self.terminal.0.lock() else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for program in left {
            let listed = state.left.iter().any(|old| {
                old.room == self.room && old.program.as_ref().is_some_and(|old| old.same(&program))
            });
            if !listed {
                let entry = self.entry(program);
                names.push(entry.name.clone());
                state.left.push(entry);
            }
        }
        names
    }

    fn entry(&self, program: Program) -> Left {
        let name = shown(&program.name).unwrap_or_else(|| "프로그램".into());
        Left {
            room: self.room.clone(),
            agent: self.agent.clone(),
            id: Uuid::new_v4(),
            pid: program.pid,
            command: shown(&program.command).unwrap_or_else(|| name.clone()),
            name,
            started: (OffsetDateTime::now_utc() - program.age)
                .format(&Rfc3339)
                .unwrap_or_default(),
            program: Some(program),
        }
    }
}

/// A command line can hold a password. Then only the name is shown.
fn shown(text: &str) -> Option<String> {
    (!contains_credential(text)).then(|| text.chars().take(SHOWN).collect())
}

impl Left {
    fn summary(&self) -> Value {
        let status = match self.program {
            Some(_) => "running",
            None => "stopping",
        };
        json!({"id":self.id.to_string(),"pid":self.pid,"name":self.name,"command":self.command,
            "status":status,"startedAt":self.started,"exitCode":null,"logsTail":[],"lineCount":0,
            "truncated":false,"agent":self.agent})
    }
}

impl Terminal {
    pub(crate) fn programs(&self, room: &str, agent: &str) -> RoomPrograms {
        RoomPrograms {
            terminal: self.clone(),
            room: room.to_owned(),
            agent: agent.to_owned(),
        }
    }

    pub(super) fn end_left(&self, state: &mut Session, room: &str, id: &str) -> Option<Value> {
        let left = state
            .left
            .iter_mut()
            .find(|left| left.room == room && left.id.to_string() == id)?;
        if let Some(program) = left.program.take() {
            let (terminal, id) = (self.clone(), left.id);
            tokio::spawn(async move {
                program.end().await;
                if let Ok(mut state) = terminal.0.lock() {
                    state.left.retain(|left| left.id != id);
                }
            });
        }
        Some(left.summary())
    }
}

impl Session {
    pub(super) fn left_in(&mut self, room: &str) -> impl Iterator<Item = Value> {
        self.left
            .retain(|left| left.program.as_ref().is_none_or(Program::running));
        self.left
            .iter()
            .filter(move |left| left.room == room)
            .map(Left::summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quorum_process::child::{self, family::MARK};

    // The programs of these tests run elsewhere.
    const FOLDER: &str = "/nowhere";

    async fn finished_turn(terminal: &Terminal, room: &str, script: &str) -> Family {
        let turn = Uuid::new_v4().to_string();
        let mut command = Command::new("/bin/bash");
        command.env(MARK, &turn);
        let script = format!("set -m\n{script} >/dev/null 2>&1 &\necho ready\nread -r line");
        let mut cli = child::spawn_command(command, &["-c".into(), script], "/".as_ref()).unwrap();
        let mut family = Family::of(cli.guard.pid(), &turn);
        cli.stdout.read_exact(&mut [0; 6]).await.unwrap();
        family.note().await;
        cli.guard.stop().await.unwrap();
        assert_eq!(terminal.room_jobs(room).unwrap(), json!({"daemons":[]}));
        family
    }

    fn end(terminal: &Terminal, room: &str, id: &Value) -> Option<Value> {
        let mut state = terminal.0.lock().unwrap();
        terminal.end_left(&mut state, room, id.as_str().unwrap())
    }

    async fn gone(terminal: &Terminal, room: &str) {
        tokio::time::timeout(Duration::from_secs(4), async {
            while terminal.room_jobs(room).unwrap() != json!({"daemons":[]}) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_program_of_a_finished_turn_is_listed_and_ended_in_its_room() {
        let terminal = Terminal::default();
        let programs = terminal.programs("room", "claude");
        let family = finished_turn(&terminal, "room", "/bin/sleep 20").await;
        settle(family, FOLDER.as_ref(), true, Some(&programs), None).await;

        let listed = terminal.room_jobs("room").unwrap()["daemons"].take();
        let program = &listed[0];
        assert_eq!(listed.as_array().map(Vec::len), Some(1));
        assert_eq!(
            [
                &program["name"],
                &program["command"],
                &program["status"],
                &program["agent"]
            ],
            ["sleep", "/bin/sleep 20", "running", "claude"]
        );
        // It neither belongs to another room nor keeps the project busy.
        assert_eq!(terminal.room_jobs("other").unwrap(), json!({"daemons":[]}));
        assert!(!terminal.running());

        assert_eq!(end(&terminal, "other", &program["id"]), None);
        let ending = end(&terminal, "room", &program["id"]).unwrap();
        assert_eq!(ending["status"], "stopping");
        gone(&terminal, "room").await;
    }

    #[tokio::test]
    async fn a_program_that_ends_by_itself_leaves_the_list() {
        let terminal = Terminal::default();
        let programs = terminal.programs("room", "codex");
        let family = finished_turn(&terminal, "room", "/bin/sleep 2.5").await;
        settle(family, FOLDER.as_ref(), true, Some(&programs), None).await;
        assert_ne!(terminal.room_jobs("room").unwrap(), json!({"daemons":[]}));
        gone(&terminal, "room").await;
    }

    #[tokio::test]
    async fn a_turn_that_was_broken_off_leaves_nothing_to_list() {
        let terminal = Terminal::default();
        let programs = terminal.programs("room", "claude");
        let family = finished_turn(&terminal, "room", "/bin/sleep 20").await;
        settle(family, FOLDER.as_ref(), false, Some(&programs), None).await;
        assert_eq!(terminal.room_jobs("room").unwrap(), json!({"daemons":[]}));
    }

    // macOS does not tell which turn has started a program of its own, and
    // several turns can work in one folder at the same time.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_program_that_several_turns_find_is_listed_once_in_a_room() {
        let terminal = Terminal::default();
        let folder = tempfile::tempdir().unwrap();
        let turns = [("room", false), ("room", true), ("other", true)]
            .map(|(room, finished)| (room, finished, Family::of(None, "turn")));
        let shell = Command::new("/bin/bash")
            .args(["-c", "/bin/sleep 20 >/dev/null 2>&1 &"])
            .current_dir(folder.path())
            .status();
        assert!(shell.await.unwrap().success());
        for (room, finished, family) in turns {
            let programs = terminal.programs(room, "claude");
            settle(family, folder.path(), finished, Some(&programs), None).await;
            let listed = terminal.room_jobs(room).unwrap()["daemons"].take();
            assert_eq!(listed.as_array().map(Vec::len), Some(1));
            assert_eq!(listed[0]["command"], "/bin/sleep 20");
        }
        let listed = terminal.room_jobs("room").unwrap()["daemons"].take();
        end(&terminal, "room", &listed[0]["id"]).unwrap();
        gone(&terminal, "room").await;
        gone(&terminal, "other").await;
    }

    #[tokio::test]
    async fn a_password_in_the_command_line_is_not_shown() {
        let terminal = Terminal::default();
        let programs = terminal.programs("room", "claude");
        let secret = "/bin/bash -c 'sleep 20; true' --password=abcdef123456";
        let family = finished_turn(&terminal, "room", secret).await;
        settle(family, FOLDER.as_ref(), true, Some(&programs), None).await;
        let listed = terminal.room_jobs("room").unwrap()["daemons"].take();
        assert_eq!(listed[0]["command"], "bash");
        end(&terminal, "room", &listed[0]["id"]).unwrap();
        gone(&terminal, "room").await;
    }
}
