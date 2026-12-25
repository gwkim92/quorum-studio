//! What a TOML manifest says beside its dependencies and its version. It is
//! read by lines and not as TOML, so only plain lines can be left out.

const TABLES: &[&str] = &[
    "dependencies",
    "dev-dependencies",
    "build-dependencies",
    "workspace.dependencies",
    "dependency-groups",
    "project.optional-dependencies",
];

/// None if a line is of a kind that could hide a setting. The whole file counts
/// then.
pub(super) fn settings(manifest: &str) -> Option<String> {
    let mut kept = Vec::new();
    let (mut table, mut left_out, mut plain, mut depth) = ("", false, false, 0_usize);
    for line in manifest.lines() {
        if depth > 0 && left_out && has_extras(line) {
            continue;
        }
        let (code, line) = bare(line)?;
        if code.is_empty() {
            continue;
        }
        if depth == 0 && code.starts_with('[') {
            if !code.ends_with(']') {
                return None;
            }
            table = line;
            if !names_dependencies(table) {
                kept.push(line);
            }
            continue;
        }
        let mut entries = code.as_str();
        if depth == 0 {
            let (key, value) = code.split_once('=')?;
            plain = table == "[project]" && key.trim() == "dependencies";
            let version = key.trim() == "version" && value.trim() == "\"\"";
            left_out = plain || version || names_dependencies(table);
            entries = value.trim();
            if plain && !entries.starts_with('[') {
                return None;
            }
        }
        if plain && !entries.chars().all(|c| "\"[], \t".contains(c)) {
            return None;
        }
        let count = |marks: [char; 2]| code.matches(marks).count();
        depth = (depth + count(['[', '{'])).checked_sub(count([']', '}']))?;
        if !left_out {
            kept.push(line);
        }
    }
    (depth == 0).then(|| kept.join("\n"))
}

/// A line of a list that is one plain entry with extras, for example
/// `"name[one,two]>=1",`. Its brackets hold nothing but names.
fn has_extras(line: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    let named = |text: &str| !text.is_empty() && text.chars().all(word);
    let plain = || {
        let (entry, end) = line.trim().strip_prefix('"')?.split_once('"')?;
        let (name, rest) = entry.split_once('[')?;
        let (extras, version) = rest.split_once(']')?;
        let end = end.strip_prefix(',').unwrap_or(end).trim_start();
        let others = |c: char| word(c) || " <>=!~*+,;@:/()'".contains(c);
        Some(
            named(name)
                && extras.split(',').all(|extra| named(extra.trim()))
                && version.chars().all(others)
                && (end.is_empty() || end.starts_with('#')),
        )
    };
    plain() == Some(true)
}

/// The folders in the list `members` of a Cargo workspace.
pub(super) fn members(manifest: &str) -> Vec<String> {
    let (mut inside, mut open, mut list) = (false, false, String::new());
    for (code, line) in manifest.lines().filter_map(bare) {
        if !open && code.starts_with('[') {
            inside = code == "[workspace]";
            continue;
        }
        let key = code.split_once('=').map(|(key, _)| key.trim());
        if open || inside && key == Some("members") {
            list.push_str(line);
            open = !code.contains(']');
        }
    }
    let texts = list.split(['"', '\'']).skip(1).step_by(2);
    texts.map(str::to_owned).collect()
}

/// The line without its comment, once with empty quotes and once as it is.
/// None if the quotes hold a bracket or go on in the next line.
fn bare(line: &str) -> Option<(String, &str)> {
    let mut code = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(['"', '\'', '#']) {
        code.push_str(&rest[..at]);
        let (mark, text) = rest[at..].split_at(1);
        if mark == "#" {
            let end = line.len() - rest.len() + at;
            return Some((code.trim().into(), line[..end].trim()));
        }
        let (text, after) = text.split_once(mark)?;
        let several = text.is_empty() && after.starts_with(mark);
        if several || text.contains(['[', ']', '{', '}', '\\']) {
            return None;
        }
        code.push_str("\"\"");
        rest = after;
    }
    code.push_str(rest);
    Some((code.trim().into(), line.trim()))
}

fn names_dependencies(header: &str) -> bool {
    let name = header.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    let Some(name) = name else {
        return false;
    };
    let target = name.strip_prefix("target.").and_then(|rest| {
        let (target, last) = rest.rsplit_once('.')?;
        TABLES[..3].contains(&last).then_some(target)
    });
    TABLES.contains(&name) || target.is_some_and(one_key)
}

/// One bare word or one text in quotes, and no second key behind it.
fn one_key(key: &str) -> bool {
    let quoted = ['\'', '"'].into_iter().any(|mark| {
        let text = key.strip_prefix(mark).and_then(|k| k.strip_suffix(mark));
        text.is_some_and(|text| !text.contains(mark))
    });
    let word = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
    quoted || !key.is_empty() && key.chars().all(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "[package]\nname = \"cart\"\nversion = \"1\" # now\n\n[lib]\ntest = true\n\n[dependencies]\na = \"1\"\n\n[profile.test]\nopt-level = 1\n";

    #[test]
    fn only_a_plain_list_of_dependencies_and_a_plain_version_are_left_out() {
        let cargo = settings(BASE);
        assert!(cargo.is_some());
        let table = |header: &str, line: &str| format!("{BASE}\n{header}\n{line}\n");
        for same in [
            BASE.replace("\"1\" # now", "\"2.0.0\""),
            BASE.replace(
                "a = \"1\"",
                "a = { version = \"2\", features = [\n  \"x\",\n] }",
            ),
            table("[dev-dependencies]", "test = \"1\""),
            table("[build-dependencies]", "cc = \"1\""),
            table("[workspace.dependencies]", "a = \"1\""),
            table(
                "[target.'cfg(target_os = \"macos\")'.dependencies]",
                "a = \"1\"",
            ),
            table("[target.x86_64-apple-darwin.dev-dependencies]", "a = \"1\""),
        ] {
            assert_eq!(settings(&same), cargo, "{same}");
        }
        for other in [
            BASE.replace("test = true", "test = false"),
            BASE.replace("version = \"1\"", "version.workspace = true"),
            BASE.replace("\"1\" # now", "[\"1\"]"),
            // These only look like a table with dependencies.
            table("[dependencies.a]", "path = \"a\""),
            table("[[dependencies]]", "test = false"),
            table("[package.metadata.dependencies]", "test = false"),
            table("[target.a.runner.dependencies]", "test = false"),
            table("[target.'a'.'b'.dependencies]", "test = false"),
            table("[ dependencies ]", "a = \"1\""),
        ] {
            assert_ne!(settings(&other), cargo, "{other}");
        }
    }

    #[test]
    fn the_list_of_a_python_project_is_left_out_if_its_entries_are_plain() {
        let base = "[project]\nname = \"cart\"\ndependencies = [\n  \"a\",\n]\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n";
        let python = settings(base);
        assert!(python.is_some());
        for (from, to, same) in [
            ("  \"a\",\n", "  \"a>=2\", # new\n  \"b\"\n", true),
            ("[\n  \"a\",\n]", "[\"a\", \"b\"]", true),
            (
                "[tool.",
                "[dependency-groups]\ndev = [\n  \"b\",\n]\n\n[tool.",
                true,
            ),
            // An entry with extras has a line of its own.
            (
                "  \"a\",\n",
                "  \"a[x]>=2\",\n  \"b[x, y-z]\" # new\n",
                true,
            ),
            (
                "  \"a\",\n",
                "  \"a[x] ; python_version < '3.9'\",\n  \"b\",\n",
                true,
            ),
            (
                "[tool.",
                "[dependency-groups]\ndev = [\n  \"b[x]\",\n]\n\n[tool.",
                true,
            ),
            ("[\n  \"a\",\n]", "[\"a[x]\"]", false),
            ("  \"a\",\n", "  \"a[x]\", \"b[y]\",\n", false),
            (
                "[tool.",
                "[project.optional-dependencies]\nx = [\"b\"]\n\n[tool.",
                true,
            ),
            (
                "[tool.",
                "[tool.poetry.dependencies]\nb = \"1\"\n\n[tool.",
                false,
            ),
            (
                "[tool.",
                "[tool.x]\ndependencies = [\"b\"]\n\n[tool.",
                false,
            ),
            ("-q", "--co", false),
            ("name = \"cart\"", "name = \"shop\"", false),
        ] {
            let now = base.replace(from, to);
            assert_ne!(now, base, "{to}");
            assert_eq!(settings(&now) == python, same, "{now}");
        }
    }

    #[test]
    fn the_members_of_a_workspace_are_a_plain_list() {
        let text = "[package]\nmembers = [\"no\"]\n[workspace] # all\nresolver = \"2\"\nmembers = [\n  \"a\", # one\n  'crates/*',\n]\nexclude = [\"b\"]\n[lib]\n";
        assert_eq!(members(text), ["a", "crates/*"]);
        let line = "[workspace]\nmembers = [\"a\", \"b\"]\ndefault-members = [\"c\"]\n";
        assert_eq!(members(line), ["a", "b"]);
        assert!(members("[workspace.package]\nmembers = [\"a\"]\n").is_empty());
    }

    // A reader that counts brackets inside of quotes would take the settings
    // behind them for more dependencies.
    #[test]
    fn a_line_that_could_hide_a_setting_makes_the_whole_file_count() {
        for text in [
            "[project]\ndependencies = [\n  \"a[\",\n]\n[tool.pytest.ini_options]\naddopts = \"--co\"\n",
            "[project]\ndependencies = [\n  \"a[\"]\",\n]\n",
            "[project]\ndependencies = [\n  \"a[x][\",\n]\n",
            "[project]\ndependencies = [\n  \"a[]\",\n]\n",
            "[project]\ndependencies = [\n  \"a[x]\\\"\",\n]\n",
            "[project]\ndependencies = [\n  \"a[x]\"], \"b\"\n]\n",
            "[tool.x]\nrun = [\n  \"a[x]\",\n]\n",
            "[dependencies]\na = \"\"\"\n[lib]\ntest = false\n\"\"\"\n",
            "[dependencies]\na = '''\n[lib]\n'''\n",
            "[dependencies]\na = \"[\"\n[lib]\ntest = false\n",
            "[dependencies]\na = \"\\\"\"\n",
            "[dependencies]\na = [\n[lib]\ntest = false\n",
            "[project]\ndependencies = [a]\n",
            "[project]\ndependencies = \"a\"\n",
            "[dependencies\na = \"1\"\n",
            "version = \"1\n",
            "a = 1 ]\n",
            "a\n",
        ] {
            assert_eq!(settings(text), None, "{text}");
        }
    }
}
