//! What a test command starts. Node stops at its start when a script names a
//! reporter beside the one of the host, and a failure must never come from the
//! host. So the reporter joins only tests whose every step is known here. The
//! others run as they are, and no test runs a second time to find out.
use super::super::shell;
use super::Value;
use std::path::Path;

const MANIFEST: u64 = 512 * 1024;
// Scripts that start each other in a circle end here.
const DEPTH: usize = 6;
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
    !own_node && Scripts::of(root).tests(command, DEPTH) == Some(true)
}

struct Scripts(Value);

impl Scripts {
    fn of(root: &Path) -> Self {
        let text = crate::undo::read_text(root, "package.json", MANIFEST).unwrap_or_default();
        let mut package: Value = serde_json::from_str(&text).unwrap_or_default();
        Self(package["scripts"].take())
    }

    /// Whether this line runs Node tests, or nothing if a step is unknown.
    fn tests(&self, line: &str, depth: usize) -> Option<bool> {
        let mut found = false;
        for words in shell::commands(line)? {
            let words: Vec<_> = words.iter().map(String::as_str).collect();
            found |= self.step(&words, depth)?;
        }
        Some(found)
    }

    fn step(&self, words: &[&str], depth: usize) -> Option<bool> {
        match words {
            ["cross-env", rest @ ..] => self.step(rest, depth),
            [first, rest @ ..] if is_variable(first) => self.step(rest, depth),
            ["node", "--check", ..] => Some(false),
            ["node", args @ ..] => runs_tests(args).then_some(true),
            ["npm" | "pnpm" | "yarn", "run", name, args @ ..] => self.script(name, args, depth),
            ["npm" | "pnpm" | "yarn", "test", args @ ..] => self.script("test", args, depth),
            ["npx", tool, ..] | [tool, ..] => BUILDERS.contains(tool).then_some(false),
            [] => Some(false),
        }
    }

    fn script(&self, name: &str, args: &[&str], depth: usize) -> Option<bool> {
        let depth = depth.checked_sub(1)?;
        let line = [&[self.0[name].as_str()?], args].concat().join(" ");
        let mut found = self.tests(&line, depth)?;
        for hook in [format!("pre{name}"), format!("post{name}")] {
            if let Some(line) = self.0[hook].as_str() {
                found |= self.tests(line, depth)?;
            }
        }
        Some(found)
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
}
