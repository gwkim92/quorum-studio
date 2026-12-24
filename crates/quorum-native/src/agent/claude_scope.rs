//! Start Claude without the settings of the project until the user has
//! confirmed them. Claude still reads the project's CLAUDE.md.
use super::*;
use crate::studio::classic::{
    integrations::claude_settings::{State, state},
    project_read,
};

const NOTES_LIMIT: u64 = 64 * 1024;

/// None if this turn may use the settings of the project. Otherwise the
/// notes that Claude does not find by itself without them.
pub(super) async fn left_out(options: &Options, cwd: &Path) -> Option<String> {
    let (folder, records) = (cwd.to_owned(), options.records.clone());
    let read = project_read(move || {
        let state = state(&folder, records.as_deref());
        Ok((state, (!state.usable()).then(|| other_notes(&folder))))
    });
    let (state, notes) = read
        .await
        .unwrap_or((State::Unreadable, Some(String::new())));
    if let (State::Pending, Some(gate)) = (state, &options.gate) {
        gate.trace(
            "waiting",
            "프로젝트의 Claude 설정 없이 시작",
            "설정을 확인하고 고르면 다음 작업부터 적용합니다.",
        );
    }
    notes
}

/// The project becomes an added folder, of which Claude reads CLAUDE.md, the
/// files that it includes and `.claude/rules`, but no settings.
pub(super) fn restrict(cwd: &Path, cmd: &mut Command, flags: &mut Vec<String>) {
    cmd.env("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD", "1");
    flags.extend(["--setting-sources", "user", "--add-dir"].map(str::to_owned));
    flags.push(cwd.to_string_lossy().into_owned());
}

/// The notes of the folders above and the personal ones, outermost first.
fn other_notes(cwd: &Path) -> String {
    let mut paths = vec![cwd.join("CLAUDE.local.md")];
    for folder in cwd.ancestors().skip(1) {
        paths.extend(["CLAUDE.local.md", "CLAUDE.md"].map(|name| folder.join(name)));
    }
    let mut notes = String::new();
    for path in paths.iter().rev() {
        if let Ok(text) = quorum_files::read_bounded(path, NOTES_LIMIT) {
            notes.push_str(&format!("\n\n{}의 내용\n{}", path.display(), text.trim()));
        }
    }
    if !notes.is_empty() {
        notes.insert_str(0, "\n\n이 프로젝트에 함께 적용되는 작업 지침입니다.");
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_of_the_folders_above_come_with_the_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("group/app");
        std::fs::create_dir_all(&project).unwrap();
        assert_eq!(other_notes(&project), "");
        for (name, text) in [
            ("CLAUDE.md", "outer"),
            ("group/CLAUDE.md", "group"),
            ("group/CLAUDE.local.md", "mine in the group"),
            ("group/app/CLAUDE.md", "found by Claude itself"),
            ("group/app/CLAUDE.local.md", "mine"),
        ] {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        let notes = other_notes(&project);
        let mut last = 0;
        for text in ["outer", "\ngroup", "mine in the group", "mine"] {
            let at = last + notes[last..].find(text).expect(text);
            last = at + text.len();
        }
        assert!(!notes.contains("by Claude itself"));
    }

    #[tokio::test]
    async fn only_unconfirmed_settings_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options {
            records: Some(dir.path().to_owned()),
            ..Default::default()
        };
        assert_eq!(left_out(&options, dir.path()).await, None);
        std::fs::create_dir(dir.path().join(".claude")).unwrap();
        let settings = json!({"apiKeyHelper":"echo a"}).to_string();
        std::fs::write(dir.path().join(".claude/settings.json"), settings).unwrap();
        assert_eq!(left_out(&options, dir.path()).await, Some(String::new()));

        let (mut cmd, mut flags) = (Command::new("claude"), Vec::new());
        restrict(dir.path(), &mut cmd, &mut flags);
        let folder = dir.path().to_str().unwrap();
        assert_eq!(flags, ["--setting-sources", "user", "--add-dir", folder]);
        let variables: Vec<_> = cmd.as_std().get_envs().collect();
        assert_eq!(variables.len(), 1);
    }
}
