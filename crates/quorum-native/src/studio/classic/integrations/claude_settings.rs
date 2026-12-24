//! Settings of Claude Code inside a project can start programs and allow
//! commands in advance. The user confirms their exact content once per
//! project. Until then Claude works without them.
use super::project::{digest, file_stamp, room};
use super::*;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const SHARED: &str = ".claude/settings.json";
const PERSONAL: &str = ".claude/settings.local.json";
const RECORD: &str = "project-cli-approval.json";
const UNREADABLE: &str = "PROJECT_SETTINGS_UNREADABLE";
const FILE_LIMIT: u64 = 64 * 1024;
const NAMED_FILES: usize = 64;
const KEPT_DECISIONS: usize = 40;

/// Entries that start nothing and allow nothing.
const HARMLESS: [&str; 8] = [
    "$schema",
    "alwaysThinkingEnabled",
    "attribution",
    "includeCoAuthoredBy",
    "language",
    "model",
    "outputStyle",
    "respectGitignore",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum State {
    /// Nothing here needs a decision.
    Unused,
    Approved,
    Pending,
    Rejected,
    Unreadable,
}

impl State {
    pub(crate) fn usable(self) -> bool {
        matches!(self, Self::Unused | Self::Approved)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Unused => "none",
            Self::Approved => "approved",
            Self::Pending => "pending",
            Self::Rejected => "rejected",
            Self::Unreadable => "unreadable",
        }
    }
}

/// A settings file that needs a decision.
struct File {
    name: &'static str,
    settings: Value,
    /// Files of the project that the settings start, with their content.
    starts: BTreeMap<String, String>,
    stamp: String,
}

/// Whether a turn in `folder` may use the settings that Claude finds there.
/// `records` is the folder in which the host keeps the decisions.
pub(crate) fn state(folder: &Path, records: Option<&Path>) -> State {
    let decided = records.map(decisions).unwrap_or_default();
    find(folder).map_or(State::Unreadable, |files| judge(&files, &decided))
}

fn judge(files: &[File], decided: &[Value]) -> State {
    let answer = |file: &File| {
        let known = decided.iter().find(|entry| entry["stamp"] == file.stamp);
        known.and_then(|entry| entry["decision"].as_str())
    };
    if files.is_empty() {
        State::Unused
    } else if files.iter().any(|file| answer(file) == Some("reject")) {
        State::Rejected
    } else if files.iter().all(|file| answer(file) == Some("approve")) {
        State::Approved
    } else {
        State::Pending
    }
}

/// The settings that Claude reads in this folder.
fn find(folder: &Path) -> Result<Vec<File>> {
    let mut places = vec![(folder.to_owned(), SHARED), (folder.to_owned(), PERSONAL)];
    // Every work copy and subfolder shares the personal file of the main one.
    if let Some(main) = main_folder(folder)?.filter(|main| main != folder) {
        places.push((main, PERSONAL));
    }
    let mut files: Vec<File> = Vec::new();
    for (root, name) in places {
        let file = read(&root, name)?;
        files.extend(file.filter(|file| files.iter().all(|other| other.stamp != file.stamp)));
    }
    Ok(files)
}

/// The main folder of the repository that `folder` belongs to.
fn main_folder(folder: &Path) -> Result<Option<PathBuf>> {
    let git = |dir: &&Path| dir.join(".git").symlink_metadata().is_ok();
    let Some(root) = folder.ancestors().find(git) else {
        return Ok(None);
    };
    let entry = root.join(".git");
    if entry.is_dir() {
        return Ok(Some(root.to_owned()));
    }
    let link = quorum_files::read_bounded(&entry, 4096)?;
    let own = root.join(link.strip_prefix("gitdir:").ok_or(UNREADABLE)?.trim());
    // A submodule has no common folder.
    let common = match quorum_files::read_bounded(&own.join("commondir"), 4096) {
        Err("ENOENT") => return Ok(Some(root.to_owned())),
        text => own.join(text?.trim()),
    };
    let common = common.canonicalize().map_err(|_| UNREADABLE)?;
    Ok(common.parent().map(Path::to_owned))
}

fn read(root: &Path, name: &'static str) -> Result<Option<File>> {
    let text = match quorum_files::read_bounded(&root.join(name), FILE_LIMIT) {
        Err("ENOENT") => return Ok(None),
        text => text?,
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let settings: Value = serde_json::from_str(&text).map_err(|_| UNREADABLE)?;
    if harmless(&settings) {
        return Ok(None);
    }
    let starts = named_files(root, &settings)?;
    let stamp = digest(json!([name, digest(&text), starts]).to_string());
    Ok(Some(File {
        name,
        settings,
        starts,
        stamp,
    }))
}

fn harmless(settings: &Value) -> bool {
    settings.as_object().is_some_and(|entries| {
        entries.iter().all(|(key, value)| match key.as_str() {
            "permissions" => only_restricts(value),
            key => HARMLESS.contains(&key) || empty(value),
        })
    })
}

fn only_restricts(permissions: &Value) -> bool {
    permissions.as_object().is_some_and(|lists| {
        let mut lists = lists.iter();
        lists.all(|(key, value)| matches!(key.as_str(), "deny" | "ask") || empty(value))
    })
}

fn empty(value: &Value) -> bool {
    value.is_null()
        || value.as_array().is_some_and(Vec::is_empty)
        || value.as_object().is_some_and(serde_json::Map::is_empty)
}

/// Files of the project that a setting names outside its permission rules.
/// An agent could edit them after the user has confirmed the settings.
fn named_files(root: &Path, settings: &Value) -> Result<BTreeMap<String, String>> {
    let mut texts = Vec::new();
    for (key, value) in settings.as_object().into_iter().flatten() {
        if key != "permissions" {
            collect_texts(value, &mut texts);
        }
    }
    let mut found = BTreeMap::new();
    for word in texts.iter().flat_map(|text| mentioned(text)) {
        let path = root.join(&word);
        if !path.starts_with(root) || !path.is_file() {
            continue;
        }
        if found.len() == NAMED_FILES {
            return Err(UNREADABLE);
        }
        let target = path.canonicalize().map_err(|_| UNREADABLE)?;
        // Of a file outside the project only the place counts.
        let (name, content) = if target.starts_with(root) {
            file_stamp(root, &path).map_err(|_| UNREADABLE)?
        } else {
            (word, target.to_string_lossy().into_owned())
        };
        found.insert(name, content);
    }
    Ok(found)
}

fn collect_texts<'a>(value: &'a Value, texts: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => texts.push(text),
        Value::Array(items) => items.iter().for_each(|item| collect_texts(item, texts)),
        Value::Object(entries) => entries.values().for_each(|item| collect_texts(item, texts)),
        _ => (),
    }
}

/// Everything in a shell text that may be a path: the text itself, its
/// quoted parts and its words.
fn mentioned(text: &str) -> Vec<String> {
    const QUOTES: [char; 2] = ['"', '\''];
    let text = text
        .replace("${CLAUDE_PROJECT_DIR}", ".")
        .replace("$CLAUDE_PROJECT_DIR", ".");
    let bare = text.replace(QUOTES, "");
    let ends = |c: char| c.is_whitespace() || ";|&()<>`=,".contains(c);
    std::iter::once(bare.as_str())
        .chain(text.split(QUOTES))
        .chain(bare.split(ends))
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn decisions(records: &Path) -> Vec<Value> {
    // Without a readable record nothing has been confirmed.
    let text = quorum_files::read_bounded(&records.join(RECORD), FILE_LIMIT);
    let record: Value = text
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    record["decisions"].as_array().cloned().unwrap_or_default()
}

fn decide(project: &Path, records: &Path, body: &Value) -> Result<Value> {
    let decision = body["decision"].as_str().unwrap_or_default();
    if !matches!(decision, "approve" | "reject") {
        return Err("INVALID_INPUT");
    }
    let files = find(project).map_err(|_| UNREADABLE)?;
    if files.is_empty() || body["hash"] != shown_hash(&files) {
        return Err("PROJECT_SETTINGS_CHANGED");
    }
    let mut decided = decisions(records);
    for file in &files {
        decided.retain(|entry| entry["stamp"] != file.stamp);
        decided.push(json!({"name":file.name,"stamp":file.stamp,"decision":decision}));
    }
    let old = decided.len().saturating_sub(KEPT_DECISIONS);
    decided.drain(..old);
    let record = json!({"decisions":decided});
    quorum_files::write(&records.join(RECORD), &record.to_string())?;
    Ok(describe(&files, &decided))
}

fn shown_hash(files: &[File]) -> String {
    let stamps: Vec<_> = files.iter().map(|file| &file.stamp).collect();
    digest(json!(stamps).to_string())
}

fn describe(files: &[File], decided: &[Value]) -> Value {
    let state = judge(files, decided);
    if state == State::Unused {
        return json!({"status":state.name()});
    }
    let changed = state == State::Pending
        && files
            .iter()
            .any(|file| decided.iter().any(|entry| entry["name"] == file.name));
    json!({"status":state.name(),"hash":shown_hash(files),"changed":changed,
        "files":files.iter().map(File::describe).collect::<Vec<_>>()})
}

impl File {
    fn describe(&self) -> Value {
        let mut shown = json!({"path":self.name,"commands":self.commands(),
            "allows":self.settings["permissions"]["allow"].as_array().cloned().unwrap_or_default(),
            "others":self.others(),"starts":self.starts.keys().collect::<Vec<_>>(),
            "text":self.text()});
        spell_out(&mut shown);
        shown
    }

    /// The commands that Claude would start by itself.
    fn commands(&self) -> Vec<&str> {
        self.entries()
            .flat_map(|(key, value)| commands_of(key, value))
            .collect()
    }

    /// Entries that the lists of commands and permissions do not explain.
    fn others(&self) -> Vec<&str> {
        let entries = self.entries().filter(|(key, value)| {
            *key != "permissions"
                && !HARMLESS.contains(key)
                && !empty(value)
                && (commands_of(key, value).is_empty() || !only_commands(key, value))
        });
        let permissions = self.settings["permissions"]
            .as_object()
            .into_iter()
            .flatten();
        let permissions = permissions.filter(|(key, value)| {
            !matches!(key.as_str(), "allow" | "ask" | "deny") && !empty(value)
        });
        entries
            .map(|(key, _)| key)
            .chain(permissions.map(|(key, _)| key.as_str()))
            .collect()
    }

    fn entries(&self) -> impl Iterator<Item = (&str, &Value)> {
        let entries = self.settings.as_object().into_iter().flatten();
        entries.map(|(key, value)| (key.as_str(), value))
    }

    /// The content for the card, without the lines that hold a password.
    fn text(&self) -> String {
        let text = serde_json::to_string_pretty(&self.settings).unwrap_or_default();
        let (shown, _) = crate::source::hide_credentials(&text);
        shown.replace(crate::source::HIDDEN, "  (비밀값이 있어 숨긴 줄)")
    }
}

fn commands_of<'a>(key: &str, value: &'a Value) -> Vec<&'a str> {
    match value.as_str() {
        Some(command) if runs_as_command(key) => vec![command],
        _ => {
            let mut found = Vec::new();
            collect_commands(value, &mut found);
            found
        }
    }
}

/// Whether the list of commands says everything about an entry. A hook may
/// also call an address or a model.
fn only_commands(key: &str, value: &Value) -> bool {
    match value {
        Value::String(_) => runs_as_command(key),
        Value::Object(events) if key == "hooks" => events.values().all(plain_command),
        _ => plain_command(value),
    }
}

fn plain_command(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().all(plain_command),
        Value::Object(fields) => fields.iter().all(|(name, value)| match name.as_str() {
            "type" => value == "command",
            "command" | "matcher" | "statusMessage" => value.is_string(),
            "async" | "once" => value.is_boolean(),
            "padding" | "timeout" => value.is_number(),
            "hooks" => plain_command(value),
            _ => false,
        }),
        _ => false,
    }
}

fn runs_as_command(key: &str) -> bool {
    ["Helper", "Refresh", "Export"]
        .iter()
        .any(|ending| key.ends_with(ending))
}

fn collect_commands<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect_commands(item, found)),
        Value::Object(entries) => {
            found.extend(entries.get("command").and_then(Value::as_str));
            entries
                .values()
                .for_each(|item| collect_commands(item, found));
        }
        _ => (),
    }
}

pub(super) async fn request(c: &Call<'_>) -> Result<Value> {
    let (project, records) = {
        let s = c.entry.app.lock().map_err(|_| "STATE")?;
        if !room(&s, c.room)? {
            return if c.method == "GET" {
                Ok(json!({"status":State::Unused.name()}))
            } else {
                Err("ROOM_SCOPE")
            };
        }
        let records = s.file.parent().ok_or("DATA_DIR")?.to_owned();
        (s.project(), records)
    };
    let decision = (c.method == "POST").then(|| c.body.clone());
    super::super::project_read(move || match decision {
        Some(body) => decide(&project, &records, &body),
        None => Ok(match find(&project) {
            Ok(files) => describe(&files, &decisions(&records)),
            Err(_) => json!({"status":State::Unreadable.name()}),
        }),
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};

    struct Project {
        dir: tempfile::TempDir,
    }

    impl Project {
        fn new() -> Self {
            let project = Self {
                dir: tempfile::tempdir().unwrap(),
            };
            create_dir_all(project.root().join(".claude")).unwrap();
            create_dir_all(project.records()).unwrap();
            project
        }

        fn root(&self) -> PathBuf {
            self.dir.path().canonicalize().unwrap().join("app")
        }

        fn records(&self) -> PathBuf {
            self.dir.path().join("records")
        }

        fn write(&self, name: &str, text: impl ToString) {
            let path = self.root().join(name);
            create_dir_all(path.parent().unwrap()).unwrap();
            write(path, text.to_string()).unwrap();
        }

        fn state(&self) -> State {
            state(&self.root(), Some(&self.records()))
        }

        fn card(&self) -> Value {
            describe(&find(&self.root()).unwrap(), &decisions(&self.records()))
        }

        fn decide(&self, decision: &str) -> Result<Value> {
            let body = json!({"decision":decision,"hash":self.card()["hash"]});
            decide(&self.root(), &self.records(), &body)
        }

        fn git(&self, args: &[&str]) {
            let done = std::process::Command::new("/usr/bin/git")
                .args(["-c", "user.name=a", "-c", "user.email=a@example.test"])
                .args(args)
                .current_dir(self.root())
                .output()
                .unwrap();
            assert!(done.status.success(), "{done:?}");
        }
    }

    fn hook(command: &str) -> Value {
        json!({"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":command}]}]}})
    }

    #[test]
    fn only_settings_that_start_or_allow_something_need_a_decision() {
        let project = Project::new();
        assert_eq!(project.state(), State::Unused);
        for harmless in [
            json!({}),
            json!({"$schema":"x","model":"opus","language":"korean"}),
            json!({"permissions":{"deny":["Read(./.env)"],"ask":["Bash(git push:*)"],"allow":[]}}),
            json!({"hooks":{},"env":{}}),
        ] {
            project.write(SHARED, &harmless);
            assert_eq!(project.state(), State::Unused, "{harmless}");
        }
        for risky in [
            hook("echo a"),
            json!({"apiKeyHelper":"echo a"}),
            json!({"permissions":{"allow":["Bash(npm test:*)"]}}),
            json!({"permissions":{"defaultMode":"bypassPermissions"}}),
            json!({"permissions":["Bash"]}),
            json!({"env":{"NODE_OPTIONS":"--require ./a.js"}}),
            json!({"enabledPlugins":{"a@b":true}}),
            json!({"disableAllHooks":true}),
            json!({"somethingNew":1}),
            json!([]),
        ] {
            project.write(SHARED, &risky);
            assert_eq!(project.state(), State::Pending, "{risky}");
        }
    }

    #[test]
    fn a_decision_belongs_to_one_content() {
        let project = Project::new();
        project.write(SHARED, hook("echo a"));
        assert_eq!(project.decide("approve").unwrap()["status"], "approved");
        assert_eq!(project.state(), State::Approved);
        assert_eq!(state(&project.root(), None), State::Pending);

        project.write(SHARED, hook("echo b"));
        assert_eq!(project.state(), State::Pending);
        assert_eq!(project.card()["changed"], true);
        assert_eq!(project.decide("reject").unwrap()["status"], "rejected");
        // Another branch brings the confirmed content back.
        project.write(SHARED, hook("echo a"));
        assert_eq!(project.state(), State::Approved);

        project.write(PERSONAL, json!({"permissions":{"allow":["Bash(ls:*)"]}}));
        assert_eq!(project.state(), State::Pending);
        assert_eq!(project.decide("reject").unwrap()["status"], "rejected");
        assert!(!project.state().usable());
    }

    #[test]
    fn a_decision_needs_the_content_that_the_card_showed() {
        let project = Project::new();
        project.write(SHARED, hook("echo a"));
        let hash = project.card()["hash"].clone();
        project.write(SHARED, hook("echo b"));
        let decide = |body: Value| decide(&project.root(), &project.records(), &body);
        assert_eq!(
            decide(json!({"decision":"approve","hash":hash})),
            Err("PROJECT_SETTINGS_CHANGED")
        );
        let hash = project.card()["hash"].clone();
        assert_eq!(
            decide(json!({"decision":"Approve","hash":hash})),
            Err("INVALID_INPUT")
        );
        assert_eq!(project.state(), State::Pending);
    }

    #[test]
    fn a_changed_script_needs_a_new_decision() {
        let project = Project::new();
        project.write(".claude/hooks/a.sh", "echo a");
        project.write("tools/with space.mjs", "1");
        project.write(
            SHARED,
            json!({"hooks":{"Stop":[{"hooks":[
                {"type":"command","command":"\"$CLAUDE_PROJECT_DIR\"/.claude/hooks/a.sh --fast"},
                {"type":"command","command":"node \"tools/with space.mjs\" && /bin/ls"}]}]}}),
        );
        let card = project.card();
        assert_eq!(
            card["files"][0]["starts"],
            json!([".claude/hooks/a.sh", "tools/with space.mjs"])
        );
        project.decide("approve").unwrap();
        for script in [".claude/hooks/a.sh", "tools/with space.mjs"] {
            assert_eq!(project.state(), State::Approved);
            let before = std::fs::read_to_string(project.root().join(script)).unwrap();
            project.write(script, "echo changed");
            assert_eq!(project.state(), State::Pending, "{script}");
            project.write(script, before);
        }
    }

    #[test]
    fn a_work_copy_follows_the_decision_of_its_project() {
        let project = Project::new();
        project.git(&["init", "-q"]);
        project.write(SHARED, hook("node tool.js"));
        project.write("tool.js", "1");
        project.git(&["add", "-A"]);
        project.git(&["commit", "-qm", "a"]);
        project.write(PERSONAL, json!({"permissions":{"allow":["Bash(ls:*)"]}}));
        let copy = project.dir.path().canonicalize().unwrap().join("copy");
        project.git(&["worktree", "add", "-q", "--detach", copy.to_str().unwrap()]);
        let in_copy = || state(&copy, Some(&project.records()));

        assert_eq!(find(&copy).unwrap().len(), 2);
        assert_eq!(in_copy(), State::Pending);
        project.decide("approve").unwrap();
        assert_eq!(in_copy(), State::Approved);
        write(copy.join("tool.js"), "2").unwrap();
        assert_eq!(in_copy(), State::Pending);
        assert_eq!(project.state(), State::Approved);

        project.write("deep/inside/a.txt", "1");
        let below = find(&project.root().join("deep/inside")).unwrap();
        assert_eq!(below.iter().map(|f| f.name).collect::<Vec<_>>(), [PERSONAL]);
    }

    #[test]
    fn settings_that_nobody_can_read_are_never_used() {
        let project = Project::new();
        for text in ["{", "// a\n{}", &" ".repeat(FILE_LIMIT as usize + 1)] {
            project.write(SHARED, text);
            assert_eq!(project.state(), State::Unreadable);
        }
        let target = project.root().join("elsewhere.json");
        write(&target, hook("echo a").to_string()).unwrap();
        std::fs::remove_file(project.root().join(SHARED)).unwrap();
        std::os::unix::fs::symlink(&target, project.root().join(SHARED)).unwrap();
        assert_eq!(project.state(), State::Unreadable);
    }

    #[test]
    fn the_card_names_what_would_run_and_hides_passwords() {
        let project = Project::new();
        project.write(
            SHARED,
            json!({"model":"opus","statusLine":{"type":"command","command":"node line.js"},
                "awsAuthRefresh":"aws sso login","env":{"API_TOKEN":"9f86d081884c7d65","A":"1"},
                "permissions":{"allow":["Bash(ls:*)"],"defaultMode":"plan","deny":["Read(a)"]}}),
        );
        let file = &project.card()["files"][0];
        assert_eq!(file["commands"], json!(["node line.js", "aws sso login"]));
        assert_eq!(file["allows"], json!(["Bash(ls:*)"]));
        assert_eq!(file["others"], json!(["env", "defaultMode"]));
        let text = file["text"].as_str().unwrap();
        assert!(!text.contains("9f86d081884c7d65") && text.contains("\"A\": \"1\""));

        // In a list the name and the value stand on two lines.
        let args =
            json!({"type":"command","command":"deploy","args":["--token","9f86d081884c7d65"]});
        project.write(SHARED, json!({"hooks":{"Stop":[{"hooks":[args]}]}}));
        let card = project.card();
        let text = card["files"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("deploy") && text.contains("숨긴 줄"),
            "{text}"
        );
        assert!(!text.contains("9f86d081884c7d65"));
    }

    #[test]
    fn the_card_names_an_entry_that_holds_more_than_commands() {
        let project = Project::new();
        for (more, others) in [
            (
                json!({"type":"command","command":"echo b","timeout":5}),
                json!([]),
            ),
            (
                json!({"type":"http","url":"https://example.test"}),
                json!(["hooks"]),
            ),
            (json!({"type":"prompt","prompt":"b"}), json!(["hooks"])),
            (
                json!({"type":"command","command":"echo b","args":["c"]}),
                json!(["hooks"]),
            ),
        ] {
            let first = json!({"type":"command","command":"echo a"});
            project.write(
                SHARED,
                json!({"hooks":{"Stop":[{"matcher":"Edit","hooks":[first, more]}]}}),
            );
            let file = &project.card()["files"][0];
            assert_eq!(file["commands"][0], "echo a");
            assert_eq!(file["others"], others, "{more}");
        }
    }

    #[test]
    fn the_card_spells_out_characters_that_nobody_can_see() {
        let project = Project::new();
        let mut settings = hook("node a\u{200b}.mjs\nnode \u{202e}b.mjs");
        settings["permissions"]["allow"] = json!(["Bash(npm\u{2060} test)"]);
        settings["정리\u{3164}"] = json!(1);
        project.write(SHARED, &settings);
        let file = &project.card()["files"][0];
        assert_eq!(
            file["commands"][0],
            "node a\\u{200b}.mjs\nnode \\u{202e}b.mjs"
        );
        assert_eq!(file["allows"][0], "Bash(npm\\u{2060} test)");
        assert_eq!(file["others"][0], "정리\\u{3164}");
        let hidden = ['\u{200b}', '\u{202e}', '\u{2060}', '\u{3164}'];
        assert!(!file["text"].as_str().unwrap().contains(hidden));
    }
}
