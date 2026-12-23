//! Read-only review hints. Never execute project code, replace a configured
//! verification command or generate evidence from a recommendation.
use super::super::changes::Edits;
use super::*;
use crate::studio::classic::{devtools, project_read};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

const UNKNOWN: &str = "scope_unknown";
const INCOMPLETE: &str = "incomplete_changes";
const LIMIT: &str = "limit";

#[derive(Default)]
pub(super) struct Changes {
    // None means we saw a path but could not authenticate its after-image.
    edits: BTreeMap<String, Option<[u8; 32]>>,
    earliest: BTreeMap<String, [u8; 32]>,
    pub(super) incomplete: bool,
}

impl Changes {
    pub(super) fn observe(&mut self, record: &Value, selected: usize) {
        let mut active = 0;
        for change in rows(&record["changes"])
            .iter()
            .filter(|c| c["undone"] != true)
        {
            active += 1;
            if let Some(path) = change["path"].as_str() {
                self.edits.entry(path.to_owned()).or_default();
            }
            self.incomplete |= change["kind"] == "delete";
        }
        self.incomplete |= active != selected;
    }

    /// Git says nothing about files of a repository inside of the project. The
    /// record of the run does.
    fn leave_out(&self, run: &Value) -> bool {
        let recorded = Edits::of(run).files;
        recorded.keys().any(|path| !self.edits.contains_key(path))
    }

    pub(super) fn include(&mut self, name: &str, before: &str, after: &str) {
        let after = Sha256::digest(after).into();
        if let Some(expected) = self
            .earliest
            .insert(name.to_owned(), Sha256::digest(before).into())
        {
            self.incomplete |= expected != after;
        } else {
            self.edits.insert(name.to_owned(), Some(after));
        }
    }

    pub(super) fn finish(&mut self) {
        self.edits
            .retain(|name, after| after.is_none() || self.earliest.get(name) != after.as_ref());
        self.earliest.clear();
    }
}

fn fallback(mode: &str, reason: &str, count: usize) -> Value {
    json!({"mode":mode,"reason":reason,"changedFiles":count,"matchedFiles":0,
        "requiresFull":true,"tests":[],"commands":[]})
}

// Isolated writers have no undo records. Only the host's detached checkout
// can use this path. Its base already contains approved pre-existing edits.
pub(super) async fn isolated(
    root: &Path,
    main: &Path,
    store: &Path,
    run: &Value,
    granted: bool,
) -> Value {
    if !granted {
        return fallback("restricted", "permission", 0);
    }
    let plan = async {
        let tree = &run["worktree"];
        if tree["id"] != run["batch"] || tree["path"].as_str() != root.to_str() || root == main {
            return Err(INCOMPLETE);
        }
        devtools::check_verification_repo(main).await?;
        let path = crate::isolation::resume(main, store.parent().ok_or(INCOMPLETE)?, tree).await?;
        if path != root {
            return Err(INCOMPLETE);
        }
        let stamp = crate::undo::verification_stamp(root).await?;
        let mut changes = isolated_changes(root, tree["base"].as_str().ok_or(INCOMPLETE)?).await?;
        changes.incomplete |= changes.leave_out(run);
        let plan = recommend(root, changes, true).await;
        if crate::undo::verification_stamp(root).await? != stamp {
            return Err(INCOMPLETE);
        }
        Ok(plan)
    }
    .await;
    plan.unwrap_or_else(|_| fallback("full", INCOMPLETE, 0))
}

async fn isolated_changes(root: &Path, base: &str) -> Result<Changes> {
    async fn list(root: &Path, args: &[&str]) -> Result<String> {
        let args = crate::undo::up_to_inner(args);
        let args = [devtools::VERIFY_GIT_OPTIONS, &args].concat();
        let (raw, truncated) = crate::tools::git_bytes(root, &args, 256 * 1024).await?;
        if truncated {
            return Err(LIMIT);
        }
        String::from_utf8(raw).map_err(|_| INCOMPLETE)
    }
    let tracked = list(
        root,
        &[
            "diff",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--name-status",
            "-z",
            base,
            "--",
            ".",
        ],
    )
    .await?;
    let added = list(
        root,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ],
    )
    .await?;
    let root = root.to_owned();
    project_read(move || {
        let mut paths = tracked.split_terminator('\0');
        let mut names: Vec<_> = added.split_terminator('\0').collect();
        while let Some(status) = paths.next() {
            if !matches!(status, "A" | "M") {
                return Err(INCOMPLETE);
            }
            names.push(paths.next().ok_or(INCOMPLETE)?);
        }
        if names.len() > 250 {
            return Err(LIMIT);
        }
        let mut changes = Changes::default();
        let mut remaining: u64 = 12 * 1024 * 1024;
        for path in names {
            if !safe_operand(path) {
                return Err(INCOMPLETE);
            }
            let text = crate::undo::read_text(&root, path, remaining.min(512 * 1024))?;
            remaining -= text.len() as u64;
            changes
                .edits
                .insert(path.to_owned(), Some(Sha256::digest(text).into()));
        }
        Ok(changes)
    })
    .await
}

pub(super) async fn recommend(root: &Path, changes: Changes, granted: bool) -> Value {
    let count = changes.edits.len();
    if count == 0 && !changes.incomplete {
        return Value::Null;
    }
    if !granted {
        return fallback("restricted", "permission", count);
    }
    if changes.incomplete {
        return fallback("full", INCOMPLETE, count);
    }
    // Match the undo snapshot, including new files but excluding ignored ones.
    // Keep Git and all file reads outside the Studio lock.
    let args = [
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
        "--",
        ".",
    ];
    let args = [devtools::VERIFY_GIT_OPTIONS, &args].concat();
    let Ok((bytes, false)) = crate::tools::git_bytes(root, &args, 2 * 1024 * 1024).await else {
        return fallback("full", "index_unavailable", count);
    };
    let root = root.to_owned();
    crate::studio::classic::project_read(move || {
        let list = std::str::from_utf8(&bytes).map_err(|_| UNKNOWN)?;
        let names: Vec<_> = list
            .split_terminator('\0')
            .take(20_001)
            .map(str::to_owned)
            .collect();
        Ok(select(&root, &names, &changes, |tool| {
            crate::tools::locate(tool)
                .ok()
                .and_then(|p| p.canonicalize().ok())
                .is_some_and(|p| !p.starts_with(&root))
        }))
    })
    .await
    .unwrap_or_else(|_| fallback("full", "index_unavailable", count))
}

pub(super) fn guide(diff: &mut String, plan: &Value) {
    let commands = &plan["commands"];
    match plan["mode"].as_str() {
        Some("focused") => diff.push_str(&format!(
            "\n이번 변경과 연결된 테스트 후보입니다. 실행 결과나 추가 권한이 아닙니다. 검증이 필요하면 프로젝트의 실행 조건을 확인하고 허용된 quorum_run_command로 해당 checkId에 맞는 미완료 검사부터 확인하세요. 이미 통과한 검사는 반복하지 마세요. 아래 후보로 사용자가 지정한 검사, 프로젝트의 필수 검사나 전체 검증을 대체하지 마세요. 의존 관계가 불분명하거나 영향이 더 넓으면 원래 검증 범위를 유지하세요.\n{commands}\n"
        )),
        Some("full") if !rows(commands).is_empty() => diff.push_str(&format!(
            "\n일부 테스트만 먼저 확인할 수 있습니다. 변경 파일 {}개 중 {}개에 연결된 테스트를 찾았고 아래에는 제한된 수의 명령만 제안합니다. 실행 결과나 추가 권한이 아닙니다. 허용된 quorum_run_command로 해당 checkId의 미완료 검사부터 확인하세요. 후보만 통과해도 전체 검증이 끝나지 않습니다. 요청과 프로젝트가 정한 전체 검증 범위를 반드시 유지하고 이미 통과한 검사는 반복하지 마세요.\n{commands}\n",
            plan["changedFiles"], plan["matchedFiles"]
        )),
        Some("full") => diff.push_str("\n변경 영향 전체를 확인할 수 없어 검사를 선별하지 않았습니다. 요청과 프로젝트가 정한 검증 범위를 유지하고 이미 통과한 검사는 반복하지 마세요.\n"),
        Some("restricted") => diff.push_str("\n이 검토에는 테스트 실행 권한이 없습니다. 허용된 자료로 검토하고 실행할 수 없는 필수 검사는 not_run으로 남기세요.\n"),
        _ => (),
    }
}

fn safe_operand(path: &str) -> bool {
    permitted(path)
        && !path.starts_with('-')
        && path
            .chars()
            .all(|c| c.is_alphanumeric() || "/_.-".contains(c))
}

type Files = BTreeMap<String, String>;

fn select(
    root: &Path,
    names: &[String],
    changes: &Changes,
    available: impl Fn(&str) -> bool,
) -> Value {
    let count = changes.edits.len();
    let result = candidates(root, names, changes).and_then(|selection| {
        let Selection {
            reason,
            tests,
            runner,
            matched,
        } = selection;
        if matched == 0 || !tests.iter().all(|p| safe_operand(p)) {
            return Err(UNKNOWN);
        }
        if !available(runner.split_ascii_whitespace().next().ok_or(UNKNOWN)?) {
            return Err("runner_unavailable");
        }
        let (commands, included) = batches(runner, &tests)?;
        let limited = included < tests.len();
        let full = limited || matched != count;
        let reason = if limited {
            LIMIT
        } else if full {
            "partial_scope"
        } else {
            reason
        };
        Ok(
            json!({"mode": if full {"full"} else {"focused"}, "reason":reason,
            "changedFiles":count, "matchedFiles":matched, "requiresFull":full,
            "tests": &tests[..included], "commands":commands}),
        )
    });
    result.unwrap_or_else(|reason| fallback("full", reason, count))
}

// One test operand is indivisible (a Cargo flag plus name, or a Go package).
// Return only the corresponding prefix of test paths when the prompt fills.
fn batches(runner: &str, tests: &[String]) -> Result<(Vec<String>, usize)> {
    let mut commands = Vec::new();
    let mut seen = BTreeSet::new();
    let mut included = 0;
    let mut command = runner.to_owned();
    let mut operands = 0;
    for path in tests.iter().take(128) {
        let arg = match runner {
            "go test" => match directory(path) {
                "" => ".".to_owned(),
                dir => format!("./{dir}"),
            },
            "cargo test" => {
                let name = path
                    .strip_prefix("tests/")
                    .and_then(|s| s.strip_suffix(".rs"))
                    .ok_or(UNKNOWN)?;
                if name.is_empty() || name.starts_with('-') || name.contains(['/', '.']) {
                    return Err(UNKNOWN);
                }
                format!("--test {name}")
            }
            _ => path.clone(),
        };
        if seen.insert(arg.clone()) {
            if runner.len() + 1 + arg.len() > 300 {
                return Err(LIMIT);
            }
            if operands >= 12 || command.len() + 1 + arg.len() > 300 {
                commands.push(command);
                command = runner.to_owned();
                operands = 0;
                if commands.len() == 12 {
                    break;
                }
            }
            command.push(' ');
            command.push_str(&arg);
            operands += 1;
        }
        included += 1;
    }
    if operands > 0 {
        commands.push(command);
    }
    if commands.is_empty()
        || commands
            .iter()
            .any(|cmd| !crate::terminal::review_test(cmd) || rooms::contains_credential(cmd))
    {
        return Err(UNKNOWN);
    }
    Ok((commands, included))
}

fn family(path: &str) -> Option<&'static str> {
    match path.rsplit_once('.')?.1 {
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "mts" | "cts" => Some("js"),
        "py" => Some("py"),
        "go" => Some("go"),
        "rs" => Some("rs"),
        _ => None,
    }
}

struct Selection {
    reason: &'static str,
    tests: Vec<String>,
    runner: &'static str,
    matched: usize,
}

fn candidates(root: &Path, names: &[String], changes: &Changes) -> Result<Selection> {
    let edits = &changes.edits;
    if changes.incomplete || edits.len() > 250 {
        return Err(INCOMPLETE);
    }
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for name in edits.keys() {
        let file = basename(name);
        if !safe_operand(name) {
            return Err(UNKNOWN);
        }
        let Some(lang) = family(name) else {
            continue;
        };
        if file.contains(".config.")
            || matches!(file, "conftest.py" | "__init__.py" | "build.rs")
            || lang == "rs" && directory(name) != "tests"
        {
            continue;
        }
        groups.entry(lang).or_default().push(name.clone());
    }
    // For mixed edits, suggest an initial check for the largest recognized
    // group. Every omitted path still counts against narrowing the full scope.
    let (lang, changed) = groups
        .into_iter()
        .max_by_key(|(_, group)| group.len())
        .ok_or(UNKNOWN)?;
    if names.len() > 20_000 {
        return Err(LIMIT);
    }
    let mut files = Files::new();
    let mut remaining: u64 = 12 * 1024 * 1024;
    for name in names {
        let file = basename(name);
        let manifest = match lang {
            "js" => file == "package.json",
            "py" => matches!(file, "pyproject.toml" | "pytest.ini"),
            "go" => file == "go.mod",
            _ => file == "Cargo.toml",
        };
        if !manifest && (family(name) != Some(lang) || lang == "rs" && !edits.contains_key(name)) {
            continue;
        }
        if manifest && file != name {
            return Err(UNKNOWN); // Multiple roots require their own runner selection.
        }
        if !permitted(name) {
            continue;
        }
        if files.len() >= 1_500 || remaining == 0 {
            return Err(LIMIT);
        }
        let text = crate::undo::read_text(root, name, remaining.min(512 * 1024))
            .map_err(|_| INCOMPLETE)?;
        remaining -= text.len() as u64;
        files.insert(name.clone(), text);
    }
    for path in &changed {
        let text = files.get(path).ok_or(INCOMPLETE)?;
        if edits[path] != Some(Sha256::digest(text).into()) {
            return Err(INCOMPLETE);
        }
    }
    match lang {
        "rs" => rust(&files, &changed),
        "go" => go(&files, &changed),
        _ => modules(&files, &changed, lang),
    }
}

fn basename(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or_default()
}

fn directory(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(dir, _)| dir)
}

// Edges run from a dependency to its consumers.
#[derive(Default)]
struct Graph {
    consumers: BTreeMap<String, BTreeSet<String>>,
    tests: BTreeMap<String, Vec<String>>,
}

impl Graph {
    fn edge(&mut self, dependency: &str, consumer: &str) {
        self.consumers
            .entry(dependency.to_owned())
            .or_default()
            .insert(consumer.to_owned());
    }

    fn test(&mut self, key: &str, path: &str) {
        self.tests
            .entry(key.to_owned())
            .or_default()
            .push(path.to_owned());
    }

    fn affected(&self, edits: &[String]) -> Result<(Vec<String>, usize)> {
        let mut matched = 0;
        let mut visits = edits.len();
        let mut ranked = BTreeMap::<&str, usize>::new();
        // One bit per edit, including files in the same Go package. Merge
        // overlapping walks at each distance without crediting unrelated edits.
        for group in edits.chunks(u64::BITS as usize) {
            let mut frontier = BTreeMap::<&str, u64>::new();
            for (bit, name) in group.iter().enumerate() {
                *frontier.entry(name).or_default() |= 1 << bit;
            }
            let mut seen = BTreeMap::<&str, u64>::new();
            let mut found = 0u64;
            let mut distance = 0;
            while !frontier.is_empty() {
                let mut next = BTreeMap::<&str, u64>::new();
                for (name, origins) in frontier {
                    let visited = seen.entry(name).or_default();
                    let fresh = origins & !*visited;
                    if fresh == 0 {
                        continue;
                    }
                    *visited |= fresh;
                    for test in self.tests.get(name).into_iter().flatten() {
                        found |= fresh;
                        let best = ranked.entry(test).or_insert(distance);
                        *best = (*best).min(distance);
                    }
                    if let Some(consumers) = self.consumers.get(name) {
                        // Charge each original edge traversal, even cycle
                        // edges and duplicates that the next layer coalesces.
                        visits += consumers.len() * fresh.count_ones() as usize;
                        if visits > 500_000 {
                            return Err(LIMIT);
                        }
                        for consumer in consumers {
                            *next.entry(consumer).or_default() |= fresh;
                        }
                    }
                }
                frontier = next;
                distance += 1;
            }
            matched += found.count_ones() as usize;
        }
        let mut tests: Vec<_> = ranked.into_iter().collect();
        tests.sort_by_key(|&(_, distance)| distance);
        Ok((
            tests.into_iter().map(|(p, _)| p.to_owned()).collect(),
            matched,
        ))
    }
}

fn modules(files: &Files, changed: &[String], lang: &str) -> Result<Selection> {
    let mut graph = Graph::default();
    let mut node_builtin = false;
    let mut pytest = files.contains_key("pytest.ini")
        || files
            .get("pyproject.toml")
            .is_some_and(|text| text.lines().any(|s| s.trim().starts_with("[tool.pytest")));
    for (path, text) in files {
        if family(path) != Some(lang) {
            continue;
        }
        let file = basename(path);
        if lang == "py" {
            if file.starts_with("test_") || file.ends_with("_test.py") {
                graph.test(path, path);
            }
            pytest |= python_edges(&mut graph, files, path, text)?;
        } else {
            let stem = file.rsplit_once('.').ok_or(UNKNOWN)?.0;
            let named_test = stem.ends_with(".test") || stem.ends_with(".spec") || stem == "test";
            let mut builtin = false;
            for spec in js_imports(text)? {
                if spec == "node:test" {
                    builtin = true;
                } else if spec.starts_with('.') {
                    let target = js_path(files, path, spec)?;
                    graph.edge(&target, path);
                } else if spec.starts_with(['#', '/', '~']) || spec.starts_with("@/") {
                    return Err(UNKNOWN);
                }
            }
            if named_test || builtin {
                graph.test(path, path);
            }
            node_builtin |= builtin;
        }
    }
    let (tests, matched) = graph.affected(changed)?;
    let runner = if lang == "py" {
        if !pytest {
            return Err(UNKNOWN);
        }
        "pytest"
    } else {
        let package = files
            .get("package.json")
            .map(|text| serde_json::from_str::<Value>(text).map_err(|_| UNKNOWN))
            .transpose()?
            .unwrap_or_default();
        // Never copy a script, execute a package manager or download a tool.
        // Custom wrappers may supply mandatory loaders or environment flags.
        match package["scripts"]["test"].as_str().map(str::trim) {
            Some("vitest" | "vitest run") => "vitest run",
            Some("jest") => "jest --runTestsByPath",
            Some("node --test") => "node --test",
            None if node_builtin => "node --test",
            _ => return Err(UNKNOWN),
        }
    };
    if runner == "node --test"
        && tests
            .iter()
            .any(|s| !s.ends_with(".js") && !s.ends_with(".mjs") && !s.ends_with(".cjs"))
    {
        return Err(UNKNOWN);
    }
    let reason = if tests.iter().all(|t| changed.contains(t)) {
        "changed_test"
    } else {
        "imports"
    };
    Ok(Selection {
        reason,
        tests,
        runner,
        matched,
    })
}

fn literal(input: &str) -> Option<&str> {
    let quote = input.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    input[1..].split_once(quote).map(|(s, _)| s)
}

// Only literal dependency specifiers carry evidence. Tokenize comments and
// quoted examples as units so their contents cannot invent dependency edges.
fn js_token<'a>(input: &mut &'a str) -> Result<Option<&'a str>> {
    loop {
        let source = (*input).trim_start();
        let Some(first) = source.chars().next() else {
            return Ok(None);
        };
        if source.starts_with("//") {
            *input = source.split_once('\n').map_or("", |(_, rest)| rest);
            continue;
        }
        if let Some(comment) = source.strip_prefix("/*") {
            *input = comment.split_once("*/").ok_or(UNKNOWN)?.1;
            continue;
        }
        let identifier = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
        let len = if matches!(first, '\'' | '"' | '`') {
            let mut escaped = false;
            let end = source[1..].find(|ch| {
                let end = !escaped && ch == first;
                escaped = !escaped && ch == '\\';
                end
            });
            end.ok_or(UNKNOWN)? + 2
        } else if identifier(first) {
            source.find(|ch| !identifier(ch)).unwrap_or(source.len())
        } else {
            first.len_utf8()
        };
        *input = &source[len..];
        return Ok(Some(&source[..len]));
    }
}

fn js_imports(mut text: &str) -> Result<Vec<&str>> {
    let mut specs = Vec::new();
    let mut previous = "";
    while let Some(token) = js_token(&mut text)? {
        let call = token == "(" && matches!(previous, "require" | "import");
        let arg = if call {
            let arg = js_token(&mut text)?.ok_or(UNKNOWN)?;
            if js_token(&mut text)? != Some(")") {
                return Err(UNKNOWN);
            }
            Some(arg)
        } else if matches!(previous, "import" | "from") && token.starts_with(['\'', '"']) {
            Some(token)
        } else {
            None
        };
        if let Some(arg) = arg {
            if arg.contains('\\') || specs.len() >= 1_024 {
                return Err(UNKNOWN);
            }
            specs.push(literal(arg).ok_or(UNKNOWN)?);
        }
        previous = token;
    }
    Ok(specs)
}

fn js_path(files: &Files, importing: &str, spec: &str) -> Result<String> {
    let mut parts: Vec<_> = importing.split('/').collect();
    parts.pop();
    for part in spec.split('/') {
        match part {
            "." => (),
            ".." => {
                parts.pop().ok_or(UNKNOWN)?;
            }
            "" => return Err(UNKNOWN),
            _ => parts.push(part),
        }
    }
    let base = parts.join("/");
    if files.contains_key(&base) {
        return Ok(base);
    }
    let mut choices = Vec::new();
    for ext in ["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts"] {
        for candidate in [format!("{base}.{ext}"), format!("{base}/index.{ext}")] {
            if files.contains_key(&candidate) {
                choices.push(candidate);
            }
        }
    }
    if let [path] = choices.as_slice() {
        Ok(path.clone())
    } else {
        Err(UNKNOWN)
    }
}

fn python_edges(graph: &mut Graph, files: &Files, path: &str, text: &str) -> Result<bool> {
    let mut pytest = false;
    for line in text.lines().map(str::trim) {
        if line.contains("__import__(") || line.contains("import_module(") {
            return Err(UNKNOWN);
        }
        let (prefix, imports) = if let Some(rest) = line.strip_prefix("from ") {
            let (module, imports) = rest.split_once(" import ").ok_or(UNKNOWN)?;
            (module, imports)
        } else if let Some(names) = line.strip_prefix("import ") {
            ("", names)
        } else {
            continue;
        };
        if prefix.len() > 320 || imports.len() > 4096 {
            return Err(LIMIT);
        }
        let levels = prefix.bytes().take_while(|&b| b == b'.').count();
        let mut base = String::new();
        if levels > 0 {
            let mut parts: Vec<_> = path.split('/').collect();
            if levels > parts.len() {
                return Err(UNKNOWN);
            }
            parts.truncate(parts.len() - levels);
            base = parts.join("/");
        }
        let module = prefix[levels..].replace('.', "/");
        let base = [base.as_str(), module.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        for name in std::iter::once("").chain(imports.split(',')) {
            let item = name
                .split_whitespace()
                .next()
                .unwrap_or("")
                .replace('.', "/");
            let target = if base.is_empty() || item.is_empty() {
                format!("{base}{item}")
            } else {
                format!("{base}/{item}")
            };
            pytest |= target == "pytest";
            for root in ["", "src/"] {
                let key = format!("{root}{target}.py");
                if files.contains_key(&key) {
                    graph.edge(&key, path);
                }
            }
        }
    }
    Ok(pytest)
}

fn go(files: &Files, changed: &[String]) -> Result<Selection> {
    let module = files
        .get("go.mod")
        .and_then(|text| text.lines().find_map(|s| s.trim().strip_prefix("module ")))
        .ok_or(UNKNOWN)?
        .trim();
    let mut graph = Graph::default();
    for (path, text) in files.iter().filter(|(path, _)| path.ends_with(".go")) {
        let dir = directory(path);
        if path.ends_with("_test.go") {
            graph.test(dir, path);
        }
        let mut group = false;
        for line in text.lines().map(str::trim) {
            let spec = if let Some(rest) = line.strip_prefix("import ") {
                if rest.trim() == "(" {
                    group = true;
                    continue;
                }
                rest
            } else if group && line.starts_with(')') {
                group = false;
                continue;
            } else if group {
                line
            } else {
                continue;
            };
            let Some(import) = spec.split_whitespace().find_map(literal) else {
                continue;
            };
            if import == module {
                graph.edge("", dir);
            } else if let Some(dep) = import
                .strip_prefix(module)
                .and_then(|s| s.strip_prefix('/'))
            {
                graph.edge(dep, dir);
            }
        }
    }
    let dirs: Vec<_> = changed.iter().map(|p| directory(p).to_owned()).collect();
    let (tests, matched) = graph.affected(&dirs)?;
    Ok(Selection {
        reason: "package",
        tests,
        runner: "go test",
        matched,
    })
}

fn rust(files: &Files, changed: &[String]) -> Result<Selection> {
    let manifest = files.get("Cargo.toml").ok_or(UNKNOWN)?;
    if !manifest.lines().any(|line| line.trim() == "[package]")
        || ["autotests", "[[test]]", "[workspace]"]
            .iter()
            .any(|s| manifest.contains(s))
    {
        return Err(UNKNOWN);
    }
    Ok(Selection {
        reason: "changed_test",
        tests: changed.to_vec(),
        runner: "cargo test",
        matched: changed.len(),
    })
}
