//! Which files the agent's own tools changed in one step, taken from the
//! structured events of the three CLIs. Whatever else changed in the same
//! minutes may be the user's work, so an undo never takes it back unasked.
use super::{
    listing::{git, names},
    shell::{self, Written},
    *,
};
use std::sync::{Arc, Mutex};

const MAX_PATHS: usize = 4_000;
/// Names of which Git is asked how it writes them.
const MAX_ASKED: usize = 100;

#[derive(Clone, Default)]
pub(crate) struct Touched(Arc<Mutex<Seen>>);

#[derive(Default)]
struct Seen {
    /// Without a single reported tool call there is nothing to go by.
    acted: bool,
    paths: BTreeSet<String>,
    names: BTreeSet<&'static str>,
}

/// The same paths relative to the project. Compared without case, because
/// the usual macOS volume does not distinguish it either.
#[derive(Default)]
pub(super) struct Paths {
    known: bool,
    paths: BTreeMap<String, String>,
    names: BTreeSet<&'static str>,
}

impl Paths {
    pub(super) fn known(&self) -> bool {
        self.known
    }

    /// Every path in lower case, and as the tool wrote it.
    pub(super) fn named(&self) -> impl Iterator<Item = (&String, &String)> {
        self.paths.iter()
    }

    pub(super) fn contains(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        let name = path.rsplit('/').next().unwrap_or_default();
        self.names.contains(name)
            || Path::new(&path)
                .ancestors()
                .filter_map(Path::to_str)
                .any(|part| self.paths.contains_key(part))
    }

    /// A letter such as 가 or é can also be written as its parts. macOS takes
    /// both for one file: the tools name it as the folder does, Git as one
    /// letter. Names the snapshots do not `know` are written as Git does.
    pub(super) async fn spelled_by_git(
        mut self,
        project: &Path,
        known: impl Iterator<Item = &String>,
    ) -> Self {
        let mut foreign: BTreeMap<_, _> = self
            .paths
            .iter()
            .filter(|(path, _)| !path.is_ascii())
            .map(|(path, name)| (path.clone(), name.clone()))
            .collect();
        if foreign.is_empty() {
            return self;
        }
        for name in known.filter(|name| !name.is_ascii()) {
            foreign.remove(&name.to_lowercase());
        }
        for (path, name) in foreign.into_iter().take(MAX_ASKED) {
            let args = [
                "--literal-pathspecs",
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--",
                &name,
            ];
            let Ok(list) = git(project, &args).await else {
                continue;
            };
            let written: Vec<_> = names(&list).map(String::from).collect();
            if !written.is_empty() {
                self.paths.remove(&path);
                let rows = written.into_iter().map(|name| (name.to_lowercase(), name));
                self.paths.extend(rows);
            }
        }
        self
    }
}

impl Touched {
    pub(crate) fn observe(&self, agent: &str, session: Option<&str>, row: &Value) {
        let params = &row["params"];
        let mut found = Found::default();
        match agent {
            "claude" if row["type"] == "assistant" => {
                for block in list(&row["message"]["content"]) {
                    if block["type"] == "tool_use" {
                        found.claude(block["name"].as_str().unwrap_or_default(), &block["input"]);
                    }
                }
            }
            "codex"
                if params["threadId"].as_str() == session
                    && matches!(
                        row["method"].as_str(),
                        Some("item/started" | "item/completed")
                    ) =>
            {
                found.codex(&params["item"]);
            }
            "anti"
                if row["method"] == "session/update"
                    && params["sessionId"].as_str() == session
                    && matches!(
                        params["update"]["sessionUpdate"].as_str(),
                        Some("tool_call" | "tool_call_update")
                    ) =>
            {
                found.acp(&params["update"]);
            }
            _ => {}
        }
        let Ok(mut seen) = self.0.lock() else { return };
        seen.acted |= found.acted;
        seen.names.extend(found.written.names);
        for path in found.written.paths {
            if seen.paths.len() < MAX_PATHS {
                seen.paths.insert(path);
            }
        }
    }

    /// What the tools wrote, relative to the project.
    pub(crate) fn names(&self, project: &Path) -> Vec<String> {
        self.paths(project).paths.into_values().collect()
    }

    pub(super) fn paths(&self, project: &Path) -> Paths {
        let Ok(seen) = self.0.lock() else {
            return Paths::default();
        };
        Paths {
            known: seen.acted,
            paths: seen
                .paths
                .iter()
                .filter_map(|named| relative(project, named))
                .map(|name| (name.to_lowercase(), name))
                .collect(),
            names: seen.names.clone(),
        }
    }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

#[derive(Default)]
struct Found {
    acted: bool,
    written: Written,
}

impl Found {
    fn edit<'a>(&mut self, paths: impl IntoIterator<Item = &'a Value>) {
        let paths = paths.into_iter().filter_map(Value::as_str);
        self.written.paths.extend(paths.map(String::from));
    }

    fn run(&mut self, arguments: &Value) {
        for key in ["command", "Command", "CommandLine", "commandLine"] {
            if let Some(command) = arguments[key].as_str() {
                shell::written(command, &mut self.written);
            }
        }
    }

    fn claude(&mut self, tool: &str, input: &Value) {
        self.acted = true;
        if matches!(tool, "Write" | "Edit" | "MultiEdit" | "NotebookEdit") {
            self.edit([&input["file_path"], &input["notebook_path"]]);
        } else {
            self.run(input);
        }
    }

    fn codex(&mut self, item: &Value) {
        let kind = item["type"].as_str().unwrap_or_default();
        self.acted = matches!(kind, "fileChange" | "commandExecution" | "webSearch")
            || kind.ends_with("ToolCall");
        for change in list(&item["changes"]) {
            self.edit([&change["path"], &change["kind"]["move_path"]]);
        }
        self.run(item);
        self.run(&item["arguments"]);
    }

    fn acp(&mut self, update: &Value) {
        self.acted = true;
        for part in list(&update["content"]) {
            if part["type"] == "diff" {
                self.edit([&part["path"]]);
            }
        }
        let raw = &update["rawInput"];
        if matches!(update["kind"].as_str(), Some("edit" | "delete" | "move")) {
            self.edit(
                list(&update["locations"])
                    .iter()
                    .map(|place| &place["path"]),
            );
            self.edit(
                ["path", "TargetFile", "file_path", "filePath", "destination"].map(|key| &raw[key]),
            );
        }
        self.run(raw);
    }
}

fn relative(project: &Path, named: &str) -> Option<String> {
    let path = Path::new(named);
    let inner = if !path.is_absolute() {
        path.to_owned()
    } else if let Ok(inner) = path.strip_prefix(project) {
        inner.to_owned()
    } else {
        // The same folder through another name, such as /tmp on macOS.
        let folder = path.parent()?.canonicalize().ok()?;
        let whole = folder.join(path.file_name()?);
        whole.strip_prefix(project).ok()?.to_owned()
    };
    let mut parts = Vec::new();
    for part in inner.components() {
        match part {
            Component::Normal(name) => parts.push(name.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(agent: &str, session: Option<&str>, rows: &[Value]) -> Paths {
        let touched = Touched::default();
        for row in rows {
            touched.observe(agent, session, row);
        }
        touched.paths(Path::new("/work/shop"))
    }

    #[test]
    fn edits_of_all_three_agents_are_named() {
        let tool = |name: &str, input: Value| {
            json!({"type":"assistant","message":{"content":[
            {"type":"text","text":"편집합니다"},{"type":"tool_use","name":name,"input":input}]}})
        };
        let claude = paths(
            "claude",
            Some("s"),
            &[
                tool("Edit", json!({"file_path":"/work/shop/src/Cart.ts"})),
                tool("Read", json!({"file_path":"/work/shop/src/total.ts"})),
                tool("Write", json!({"file_path":"/elsewhere/notes.md"})),
            ],
        );
        assert!(claude.known() && claude.contains("src/cart.ts"));
        assert!(!claude.contains("src/total.ts") && !claude.contains("notes.md"));

        let codex = |thread: &str, item: Value| json!({"method":"item/completed","params":{"threadId":thread,"item":item}});
        let change = json!({"type":"fileChange","changes":[
            {"path":"src/a.rs","kind":{"type":"update","move_path":"src/b.rs"}}]});
        let found = paths("codex", Some("t"), &[codex("t", change.clone())]);
        assert!(found.contains("src/a.rs") && found.contains("src/b.rs"));
        assert!(!paths("codex", Some("t"), &[codex("other", change)]).known());

        let anti = |update: Value| json!({"method":"session/update","params":{"sessionId":"a","update":update}});
        let found = paths(
            "anti",
            Some("a"),
            &[
                anti(json!({"sessionUpdate":"tool_call","kind":"edit",
                    "locations":[{"path":"/work/shop/a.js"}]})),
                anti(json!({"sessionUpdate":"tool_call","kind":"read",
                    "locations":[{"path":"/work/shop/b.js"}]})),
                anti(json!({"sessionUpdate":"tool_call_update","kind":"execute",
                    "rawInput":{"CommandLine":"echo x > lib/c.js"}})),
            ],
        );
        assert!(found.contains("a.js") && found.contains("lib/c.js"));
        assert!(!found.contains("b.js"));
    }

    #[test]
    fn an_agent_without_tool_calls_tells_nothing() {
        let row = json!({"type":"assistant","message":{"content":[{"type":"text","text":"끝"}]}});
        assert!(!paths("claude", None, &[row]).known());
    }

    #[test]
    fn a_folder_covers_its_files_but_the_project_itself_never_counts() {
        let run = |command: &str| {
            json!({"type":"assistant","message":{"content":[
                {"type":"tool_use","name":"Bash","input":{"command":command}}]}})
        };
        let found = paths(
            "claude",
            None,
            &[run("rm -rf old/api && touch . ./b/../c.txt")],
        );
        assert!(found.contains("old/api/v1/index.js") && found.contains("c.txt"));
        assert!(!found.contains("old/readme.md") && !found.contains("index.js"));
    }
}
