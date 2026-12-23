//! Which commands of an agent wait for an answer of the user.
use super::*;
use crate::studio::classic::integrations::Gate;
use std::{os::unix::fs::symlink, time::Duration};
use tokio::time::sleep;

/// A room whose agent works in the project with these permissions.
struct Desk {
    _dir: tempfile::TempDir,
    app: Shared,
    project: PathBuf,
    local: Local,
}

fn desk(full: bool) -> Desk {
    let (dir, app, project, run) = fixture();
    let access = json!({"workspace":project,"fullAccess":full,"allowTestShell":true});
    change_room(&app, |room| {
        room["nativeClassicAccess"] = access.clone();
        room["nativeRun"]["nativeAccess"] = access;
    });
    let local = Local::open(&app, "one", 0, &project, &run, true)
        .unwrap()
        .unwrap();
    Desk {
        _dir: dir,
        app,
        project,
        local,
    }
}

impl Desk {
    /// The command on the card that this one opens. None: it ran or ended
    /// without a card.
    async fn card(&self, command: &str) -> Option<String> {
        let args = json!({"command":command});
        let gate = Gate::open(&self.app, "one", 0, &self.project, true);
        let gate = gate.unwrap().unwrap();
        let tool = async {
            let _ = self.local.call("one", "quorum_run_command", &args).await;
        };
        let shell = async {
            let _ = gate.ask("명령 실행", command, true).await;
        };
        let (tool, shell) = (self.asked(tool).await, self.asked(shell).await);
        assert_eq!(
            tool, shell,
            "the shell of an agent has the same rules: {command}"
        );
        tool
    }

    async fn asked(&self, call: impl Future<Output = ()>) -> Option<String> {
        let mut call = std::pin::pin!(call);
        for _ in 0..500 {
            tokio::select! {
                () = &mut call => return None,
                () = sleep(Duration::from_millis(10)) => {}
            }
            let state = self.app.lock().unwrap();
            let room = &state.data["rooms"][0];
            let mut run = room["nativeRun"].clone();
            state.tool_access.project(room, &mut run);
            if let Some(command) = run["mcpPermissions"][0]["tool"].as_str() {
                return Some(command.to_owned());
            }
        }
        panic!("neither a card nor an answer");
    }
}

#[tokio::test]
async fn a_push_and_a_setting_of_git_wait_for_the_user_even_with_full_access() {
    let desk = desk(true);
    for command in [
        "git push origin HEAD",
        "git config user.name x",
        "true && git push",
    ] {
        assert_eq!(desk.card(command).await.as_deref(), Some(command));
    }
    for command in ["git status --short", "echo git push", "test -f .env"] {
        assert_eq!(desk.card(command).await, None, "{command}");
    }
}

#[tokio::test]
async fn a_check_outside_the_project_waits_for_the_user() {
    let desk = desk(false);
    let outside = desk.project.parent().unwrap().join("outside");
    std::fs::create_dir(&outside).unwrap();
    symlink(&outside, desk.project.join("shared")).unwrap();
    for command in [
        "git diff --check shared",
        "node --test shared/a.test.mjs",
        "node --test --test-reporter-destination=src/a.js",
    ] {
        assert_eq!(desk.card(command).await.as_deref(), Some(command));
    }
    assert_eq!(desk.card("git diff --check").await, None);
}
