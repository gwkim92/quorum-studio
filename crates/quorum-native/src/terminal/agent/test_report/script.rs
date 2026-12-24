//! What a test command starts. Node stops at its start when a script names a
//! reporter beside the one of the host, and a failure must never come from the
//! host. So the reporter joins only tests whose every step is known here. The
//! others run as they are, and no test runs a second time to find out.
use super::super::shell;
use super::Value;
use std::collections::HashMap;
use std::path::Path;

const MANIFEST: u64 = 512 * 1024;
// A script can name many others and pass on more to each of them. All of this
// is read before the test starts, so there is an end to it.
const STEPS: usize = 256;
const LINE: usize = 4 * 1024;
const TEXT: usize = 64 * 1024;
// Tools that build, check or clean up. None of them starts a test.
const BUILDERS: [&str; 13] = [
    "biome", "cp", "echo", "esbuild", "eslint", "mkdir", "prettier", "rimraf", "rm", "swc", "tsc",
    "tsup", "vite",
];
// Options of `node --test` that leave its reporter alone.
const FLAGS: [&str; 15] = [
    "--",
    "--enable-source-maps",
    "--experimental-strip-types",
    "--experimental-test-coverage",
    "--experimental-test-module-mocks",
    "--experimental-test-snapshots",
    "--experimental-transform-types",
    "--experimental-vm-modules",
    "--expose-gc",
    "--no-deprecation",
    "--no-warnings",
    "--test-force-exit",
    "--test-only",
    "--test-update-snapshots",
    "--trace-warnings",
];
const VALUES: [&str; 20] = [
    "--conditions",
    "--disable-warning",
    "--experimental-loader",
    "--experimental-test-isolation",
    "--import",
    "--loader",
    "--max-old-space-size",
    "--require",
    "--test-concurrency",
    "--test-coverage-branches",
    "--test-coverage-exclude",
    "--test-coverage-functions",
    "--test-coverage-include",
    "--test-coverage-lines",
    "--test-isolation",
    "--test-name-pattern",
    "--test-shard",
    "--test-skip-pattern",
    "--test-timeout",
    "-r",
];

/// Whether the host may add its reporter to the tests of this command.
pub(super) fn takes_reporter(root: &Path, command: &str) -> bool {
    // A package can bring a Node of its own, in any version.
    let own_node = root.ancestors().any(|dir| {
        dir.join("node_modules/.bin/node")
            .symlink_metadata()
            .is_ok()
    });
    !own_node && Scripts::of(root).tests(command) == Some(true)
}

struct Scripts {
    lines: Value,
    /// What was read before. A script that is still being read starts itself,
    /// and nobody knows how that ends.
    known: HashMap<String, Option<bool>>,
    steps: usize,
    text: usize,
}

impl Scripts {
    fn of(root: &Path) -> Self {
        let text = crate::undo::read_text(root, "package.json", MANIFEST).unwrap_or_default();
        let mut package: Value = serde_json::from_str(&text).unwrap_or_default();
        Self {
            lines: package["scripts"].take(),
            known: HashMap::new(),
            steps: STEPS,
            text: TEXT,
        }
    }

    /// Whether this line runs Node tests, or nothing if a step is unknown or
    /// there is too much to read.
    fn tests(&mut self, line: &str) -> Option<bool> {
        self.text = self.text.checked_sub(line.len())?;
        (line.len() <= LINE).then_some(())?;
        let mut found = false;
        for words in shell::commands(line)? {
            self.steps = self.steps.checked_sub(1)?;
            let words: Vec<_> = words.iter().map(String::as_str).collect();
            found |= self.step(&words)?;
        }
        Some(found)
    }

    fn step(&mut self, words: &[&str]) -> Option<bool> {
        let start = words
            .iter()
            .position(|word| *word != "cross-env" && !is_variable(word));
        match &words[start.unwrap_or(words.len())..] {
            ["node", "--check", ..] => Some(false),
            ["node", args @ ..] => runs_tests(args).then_some(true),
            ["npm" | "pnpm" | "yarn", "run", name, args @ ..] => self.script(name, args),
            ["npm" | "pnpm" | "yarn", "test", args @ ..] => self.script("test", args),
            ["npx", tool, ..] | [tool, ..] => BUILDERS.contains(tool).then_some(false),
            [] => Some(false),
        }
    }

    fn script(&mut self, name: &str, args: &[&str]) -> Option<bool> {
        let call = [&[name], args].concat().join(" ");
        if let Some(known) = self.known.get(&call) {
            return *known;
        }
        self.known.insert(call.clone(), None);
        let mut found = false;
        for (line, args) in [
            (self.line(name)?, args),
            (self.line(&format!("pre{name}")).unwrap_or_default(), &[]),
            (self.line(&format!("post{name}")).unwrap_or_default(), &[]),
        ] {
            found |= self.tests(&[&[line.as_str()], args].concat().join(" "))?;
        }
        self.known.insert(call, Some(found));
        Some(found)
    }

    fn line(&self, name: &str) -> Option<String> {
        self.lines[name].as_str().map(str::to_owned)
    }
}

fn is_variable(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

fn runs_tests(args: &[&str]) -> bool {
    let mut tests = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (name, value) = arg
            .split_once('=')
            .map_or((*arg, None), |(k, v)| (k, Some(v)));
        if name == "--test" {
            tests = true;
        } else if VALUES.contains(&name) {
            if value.is_none() {
                args.next();
            }
        } else if name.starts_with('-') && !FLAGS.contains(&name) {
            return false;
        } else if !name.starts_with('-') && !tests {
            // A program of the project can start tests in its own way.
            return false;
        }
    }
    tests
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn the_reporter_joins_only_tests_whose_every_step_is_known() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let takes = |scripts: Value, command: &str| {
            let package = json!({"scripts":scripts}).to_string();
            fs::write(root.join("package.json"), package).unwrap();
            takes_reporter(&root, command)
        };
        for script in [
            "node --test",
            "node --import ./env.mjs --test --test-timeout=5000 'test/**/*.mjs'",
            "NODE_ENV=test node --test test/",
            "cross-env NODE_ENV=test node --test",
            "tsc -p . && node --test dist",
            "rimraf dist && npx tsc && npm run unit",
        ] {
            let scripts = json!({"test":script,"unit":"node --test unit","pretest":"eslint ."});
            for command in [
                "npm test",
                "npm run test",
                "npm test -- --test-name-pattern=a",
            ] {
                assert!(takes(scripts.clone(), command), "{script}: {command}");
            }
        }
        assert!(takes(json!({}), "node --test a.test.mjs"));
        for script in [
            "node --test --test-reporter=spec",
            "node --test --test-reporter spec --test-reporter-destination stdout",
            "node build.mjs && node --test --test-reporter=dot",
            "npm run unit",
            "node scripts/test.mjs",
            "node build.mjs && node --test",
            "make test",
            "tsx --test",
            "node --experimental-default-config-file --test",
            "NODE_OPTIONS=\"$NODE_OPTIONS --test-reporter=spec\" node --test",
            "npm test",
            "tsc",
            "",
        ] {
            let scripts = json!({"test":script,"unit":"tsc && node --test --test-reporter=tap"});
            assert!(!takes(scripts, "npm test"), "{script}");
        }
        // Two scripts share a third one, and that is no circle.
        let shared = json!({"test":"npm run a && npm run b","a":"npm run build && node --test a",
            "b":"npm run build && node --test b","build":"tsc"});
        assert!(takes(shared, "npm test"));
        let hooked =
            json!({"test":"node --test","posttest":"node --test --test-reporter=spec e2e"});
        assert!(!takes(hooked, "npm test"));
        let plain = json!({"test":"node --test"});
        assert!(!takes(plain.clone(), "npm test -- --test-reporter=tap"));
        assert!(!takes(
            plain.clone(),
            "npm test --node-options=--test-reporter=spec"
        ));
        assert!(!takes(plain.clone(), "npm run other"));
        assert!(takes(plain.clone(), "npm test"));
        fs::create_dir_all(root.join("node_modules/.bin")).unwrap();
        fs::write(root.join("node_modules/.bin/node"), "").unwrap();
        assert!(!takes(plain, "npm test"));
    }
    #[test]
    fn there_is_an_end_to_reading_scripts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        // Every script starts all of the next ones, each with other arguments.
        let mut wide = json!({"test":"npm run s0"});
        for level in 0..20 {
            let calls = (0..9).map(|n| format!("npm run s{} -- x{level}{n}", level + 1));
            wide[format!("s{level}")] = json!(calls.collect::<Vec<_>>().join(" && "));
        }
        wide["s20"] = json!("node --test");
        let long = "a".repeat(1500);
        let many = vec!["node --test"; 300].join(" && ");
        for scripts in [
            wide,
            json!({"test":"npm run test"}),
            json!({"test":"npm run a","a":"npm run b","b":"npm run a"}),
            json!({"test":format!("npm run test -- {long}")}),
            json!({"test":"npm run grow -- a","grow":"npm run grow -- a"}),
            json!({"test":format!("node --test {}", long.repeat(4))}),
            json!({"test":many}),
        ] {
            let package = json!({"scripts":scripts}).to_string();
            fs::write(root.join("package.json"), package).unwrap();
            // The shortest reading shows the work, not the load of the machine.
            let readings = (0..5).map(|_| {
                let started = std::time::Instant::now();
                assert!(!takes_reporter(&root, "npm test"), "{scripts}");
                started.elapsed()
            });
            let spent = readings.min().unwrap();
            assert!(spent < std::time::Duration::from_millis(50), "{spent:?}");
        }
    }
}
