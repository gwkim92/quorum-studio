//! Programs that an agent left running when its turn was over. Their room
//! shows them until they end by themselves or somebody ends them there.
use super::*;
use crate::studio::classic::{integrations::Gate, rooms::contains_credential};
use quorum_process::child::family::{Family, Program};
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

/// A turn that was broken off leaves nothing behind. What a finished one has
/// started goes on.
pub(crate) async fn settle(
    family: Family,
    finished: bool,
    programs: Option<&RoomPrograms>,
    gate: Option<&Gate>,
) {
    let left = match programs {
        Some(_) if finished => family.remaining().await,
        _ => family.end().await,
    };
    let Some(programs) = programs.filter(|_| !left.is_empty()) else {
        return;
    };
    let left: Vec<_> = left.into_iter().map(|one| programs.entry(one)).collect();
    if let Some(gate) = gate {
        let names: Vec<_> = left.iter().map(|one| one.name.as_str()).collect();
        let detail = format!(
            "{}. 작업 패널의 코드 탭에서 끌 수 있습니다.",
            names.join(", ")
        );
        gate.trace("daemon", "프로그램이 계속 실행 중", &detail);
    }
    if let Ok(mut state) = programs.terminal.0.lock() {
        state.left.extend(left);
    }
}

impl RoomPrograms {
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
        settle(family, true, Some(&programs), None).await;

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
        settle(family, true, Some(&programs), None).await;
        assert_ne!(terminal.room_jobs("room").unwrap(), json!({"daemons":[]}));
        gone(&terminal, "room").await;
    }

    #[tokio::test]
    async fn a_turn_that_was_broken_off_leaves_nothing_to_list() {
        let terminal = Terminal::default();
        let programs = terminal.programs("room", "claude");
        let family = finished_turn(&terminal, "room", "/bin/sleep 20").await;
        settle(family, false, Some(&programs), None).await;
        assert_eq!(terminal.room_jobs("room").unwrap(), json!({"daemons":[]}));
    }

    #[tokio::test]
    async fn a_password_in_the_command_line_is_not_shown() {
        let terminal = Terminal::default();
        let programs = terminal.programs("room", "claude");
        let secret = "/bin/bash -c 'sleep 20; true' --password=abcdef123456";
        let family = finished_turn(&terminal, "room", secret).await;
        settle(family, true, Some(&programs), None).await;
        let listed = terminal.room_jobs("room").unwrap()["daemons"].take();
        assert_eq!(listed[0]["command"], "bash");
        end(&terminal, "room", &listed[0]["id"]).unwrap();
        gone(&terminal, "room").await;
    }
}
