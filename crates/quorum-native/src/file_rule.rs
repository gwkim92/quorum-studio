//! One rule for everything that lists, compares, restores, copies or publishes
//! project files: the change list, commits, undo, private copies and reviews.
//! It looks at the name only and never opens a file.
//!
//! Every path is listed by name. Only keys and passwords keep their content
//! out of rooms, undo records, copies and prompts. What a tool generates stays
//! out of a commit until the user picks it, unless Git already tracks it.
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reason {
    Secret,
    Automation,
    Data,
    Output,
    Packages,
    System,
    Large,
    Special,
    Repository,
    Limit,
    Foreign,
}

impl Reason {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Secret => "secret",
            Self::Automation => "automation",
            Self::Data => "data",
            Self::Output => "output",
            Self::Packages => "packages",
            Self::System => "system",
            Self::Large => "large",
            Self::Special => "special",
            Self::Repository => "repository",
            Self::Limit => "limit",
            Self::Foreign => "foreign",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Secret => "비밀 파일",
            Self::Automation => "자동 실행 설정",
            Self::Data => "데이터베이스 파일",
            Self::Output => "빌드 결과",
            Self::Packages => "설치된 패키지·캐시",
            Self::System => "시스템 파일",
            Self::Large => "큰 파일",
            Self::Special => "링크·특수 파일",
            Self::Repository => "안에 있는 다른 Git 저장소",
            Self::Limit => "한도를 넘은 파일",
            Self::Foreign => "다룰 수 없는 경로",
        }
    }

    pub(crate) fn mark(self, row: &mut Value) {
        row["reason"] = json!(self.key());
        row["label"] = json!(self.label());
        match self {
            Self::Secret => row["hidden"] = json!(true),
            Self::Automation => row["sensitive"] = json!(true),
            _ => {}
        }
    }

    pub(crate) fn row(self, path: &str) -> Value {
        let mut row = json!({"path":path});
        self.mark(&mut row);
        row
    }
}

/// Counts per reason for one line such as "비밀 파일 1건 · 빌드 결과 2건".
pub(crate) fn groups(rows: &[Value]) -> Value {
    let mut counts = BTreeMap::new();
    for row in rows {
        if let (Some(key), Some(label)) = (row["reason"].as_str(), row["label"].as_str()) {
            counts.entry(key).or_insert((label, 0)).1 += 1;
        }
    }
    counts
        .into_iter()
        .map(|(key, (label, count))| json!({"reason":key,"label":label,"count":count}))
        .collect()
}

/// A path that names something inside the project and outside Git's own data.
pub(crate) fn inside(path: &str) -> bool {
    path.len() <= 4096
        && !path.contains('\\')
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.eq_ignore_ascii_case(".git")
                && !part.chars().any(char::is_control)
        })
}

/// None is an ordinary project file. A file that Git tracks belongs to the
/// project even when its folder is usually generated. Among files, Git lists a
/// folder with a slash at its end only when it is a repository of its own.
pub(crate) fn reason(path: &str, tracked: bool) -> Option<Reason> {
    let nested = path.ends_with('/');
    let path = path.strip_suffix('/').unwrap_or(path);
    if !inside(path) {
        return Some(Reason::Foreign);
    }
    let path = path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('/').collect();
    let (name, folders) = parts.split_last()?;
    if secret(folders, name, tracked) {
        return Some(Reason::Secret);
    }
    if !tracked {
        if let Some(kind) = generated(folders, name) {
            return Some(kind);
        }
    }
    if nested {
        return Some(Reason::Repository);
    }
    automation(folders, name).then_some(Reason::Automation)
}

/// The content may be stored, compared, copied and shown.
pub(crate) fn readable(path: &str, tracked: bool) -> bool {
    !matches!(
        reason(path, tracked),
        Some(Reason::Secret | Reason::Foreign)
    )
}

const CODE: &[&str] = &[
    "rs", "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "py", "go", "swift", "kt", "kts",
    "java", "scala", "c", "cc", "cpp", "h", "hpp", "m", "mm", "cs", "php", "rb", "ex", "exs",
    "dart", "lua", "sh", "sql", "vue", "svelte", "astro", "css", "scss", "html", "md", "mdx",
    "rst", "adoc",
];
const SETTINGS: &[&str] = &[
    "",
    "json",
    "yaml",
    "yml",
    "toml",
    "ini",
    "txt",
    "xml",
    "properties",
    "conf",
    "cfg",
    "plist",
    "csv",
];

fn secret(folders: &[&str], name: &str, tracked: bool) -> bool {
    const KEY_FILES: &[&str] = &[
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".p8",
        ".ppk",
        ".jks",
        ".keystore",
        ".mobileprovision",
        ".kdbx",
        ".secret",
        ".tfstate",
        ".tfstate.backup",
    ];
    const LOGINS: &[&str] = &[
        "auth.json",
        "token.json",
        ".netrc",
        "_netrc",
        "netrc",
        ".pypirc",
        ".git-credentials",
        ".pgpass",
        ".htpasswd",
        ".dockercfg",
        ".my.cnf",
        ".boto",
        ".s3cfg",
        ".vault-token",
        "kubeconfig",
    ];
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let code = CODE.contains(&ext);
    environment(name)
        || KEY_FILES.iter().any(|suffix| name.ends_with(suffix))
        || LOGINS.contains(&name)
        || !code && private_key(name, stem)
        || SETTINGS.contains(&ext)
            && (matches!(
                stem,
                "secret" | "secrets" | "credential" | "credentials" | "client_secret"
            ) || service_account(stem))
        || folders.iter().any(|folder| {
            matches!(*folder, ".ssh" | ".gnupg" | ".aws" | ".kube" | ".azure")
                || !code && matches!(*folder, "secrets" | "credentials")
        })
        || folders.last() == Some(&".docker") && name == "config.json"
        // These often hold plain settings. Once they are in the history,
        // hiding them protects nothing.
        || !tracked && (name == ".npmrc" || name.ends_with(".tfvars"))
}

fn environment(name: &str) -> bool {
    let tail = match (name.strip_prefix(".env"), name.strip_suffix(".env")) {
        (Some("" | "rc"), _) => return true,
        (Some(tail), _) if tail.starts_with(['.', '-', '_']) => tail,
        (_, Some(stem)) => stem,
        _ => return false,
    };
    let last = tail.rsplit(['.', '-', '_']).next().unwrap_or_default();
    !CODE.contains(&last)
        && !matches!(
            last,
            "example" | "sample" | "template" | "dist" | "defaults" | "schema"
        )
}

fn private_key(name: &str, stem: &str) -> bool {
    matches!(stem, "private_key" | "private-key" | "privatekey")
        || !name.ends_with(".pub")
            && ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519", "id_xmss"]
                .iter()
                .any(|key| name.starts_with(key))
}

fn service_account(stem: &str) -> bool {
    [
        "service-account",
        "service_account",
        "serviceaccount",
        "firebase-adminsdk",
        "client_secret_",
    ]
    .iter()
    .any(|part| stem.contains(part))
}

fn generated(folders: &[&str], name: &str) -> Option<Reason> {
    let packages = |part: &&str| {
        matches!(
            *part,
            "node_modules"
                | "bower_components"
                | ".pnpm-store"
                | "venv"
                | ".venv"
                | "virtualenv"
                | "site-packages"
                | "__pycache__"
                | ".next"
                | ".nuxt"
                | ".svelte-kit"
                | ".turbo"
                | ".parcel-cache"
                | ".cache"
                | ".gradle"
                | ".pytest_cache"
                | ".mypy_cache"
                | ".ruff_cache"
                | ".tox"
                | ".nox"
                | ".terraform"
                | ".dart_tool"
        )
    };
    let output = |part: &&str| {
        matches!(
            *part,
            "dist"
                | "target"
                | "build"
                | "coverage"
                | ".build"
                | ".output"
                | ".nyc_output"
                | "deriveddata"
        )
    };
    let database = name
        .trim_end_matches("-wal")
        .trim_end_matches("-shm")
        .trim_end_matches("-journal");
    if folders.iter().any(packages) || packages(&name) {
        Some(Reason::Packages)
    } else if folders.iter().any(output) {
        Some(Reason::Output)
    } else if matches!(name, ".ds_store" | "thumbs.db" | "desktop.ini") {
        Some(Reason::System)
    } else if [".sqlite", ".sqlite3", ".db"]
        .iter()
        .any(|suffix| database.ends_with(suffix))
    {
        Some(Reason::Data)
    } else {
        None
    }
}

// These run or steer something by themselves: CI, hooks, editor tasks and the
// agents' own settings. They are ordinary files, but deserve a look.
fn automation(folders: &[&str], name: &str) -> bool {
    folders.iter().any(|folder| {
        matches!(
            *folder,
            ".github"
                | ".gitlab"
                | ".circleci"
                | ".buildkite"
                | ".husky"
                | ".githooks"
                | ".claude"
                | ".codex"
                | ".gemini"
                | ".cursor"
                | ".vscode"
                | ".devcontainer"
        )
    }) || matches!(
        name,
        ".gitlab-ci.yml"
            | ".travis.yml"
            | "azure-pipelines.yml"
            | "bitbucket-pipelines.yml"
            | "jenkinsfile"
            | ".pre-commit-config.yaml"
            | "lefthook.yml"
            | ".mcp.json"
            | ".gitmodules"
            | ".gitattributes"
    ) || folders
        .last()
        .is_some_and(|folder| folder.contains("hooks"))
        && git_hook(name)
}

fn git_hook(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    matches!(
        stem,
        "pre-commit"
            | "pre-push"
            | "pre-merge-commit"
            | "pre-rebase"
            | "pre-receive"
            | "prepare-commit-msg"
            | "commit-msg"
            | "post-checkout"
            | "post-commit"
            | "post-merge"
            | "post-receive"
            | "post-rewrite"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keys_and_passwords_hide_their_content() {
        for path in [
            ".env",
            "apps/web/.env.local",
            ".env.example.local",
            ".envrc",
            "config/prod.env",
            "a.PEM",
            "deploy/server.key",
            "id_rsa",
            "keys/id_ed25519_sk",
            "credentials",
            "config/credentials.json",
            "secrets.yaml",
            "secrets/db-password",
            "service-account.prod.json",
            "auth.json",
            ".netrc",
            ".aws/config",
            ".docker/config.json",
            "infra/terraform.tfstate",
        ] {
            assert_eq!(reason(path, true), Some(Reason::Secret), "{path}");
            assert!(!readable(path, false), "{path}");
        }
        for path in [
            ".gitignore",
            ".editorconfig",
            ".prettierrc",
            ".env.example",
            "example.env",
            ".env.d.ts",
            "id_rsa.pub",
            "src/id_rsa_test.rs",
            "src/secrets.ts",
            "src/credentials/form.tsx",
            "secrets/README.md",
            "tokens.json",
            "keyboard.js",
            "AGENTS.md",
            "CLAUDE.md",
            "src/hooks/useCart.ts",
            "한글 파일.md",
        ] {
            assert_eq!(reason(path, false), None, "{path}");
        }
    }

    #[test]
    fn generated_files_are_grouped_only_until_git_tracks_them() {
        for (path, kind) in [
            ("web/node_modules/a/index.js", Reason::Packages),
            (".venv/bin/python", Reason::Packages),
            ("dist/app.js", Reason::Output),
            ("crates/a/target/debug/a", Reason::Output),
            ("data/app.sqlite-wal", Reason::Data),
            ("src/.DS_Store", Reason::System),
        ] {
            assert_eq!(reason(path, false), Some(kind), "{path}");
            assert_eq!(reason(path, true), None, "{path}");
        }
        assert_eq!(reason("scripts/build", false), None);
        assert_eq!(reason("vendor/lib/", false), Some(Reason::Repository));
        assert_eq!(reason("node_modules/lib/", false), Some(Reason::Packages));
        assert_eq!(reason("../lib/", false), Some(Reason::Foreign));
        assert_eq!(reason(".npmrc", false), Some(Reason::Secret));
        assert_eq!(reason(".npmrc", true), None);
    }

    #[test]
    fn settings_that_run_by_themselves_are_flagged() {
        for path in [
            ".github/workflows/ci.yml",
            "packages/app/.claude/settings.json",
            ".codex/config.toml",
            ".husky/pre-commit",
            "tools/git-hooks/pre-push.sh",
            ".pre-commit-config.yaml",
            "Jenkinsfile",
        ] {
            assert_eq!(reason(path, true), Some(Reason::Automation), "{path}");
        }
        let row = Reason::Automation.row(".github/workflows/ci.yml");
        assert_eq!(row["sensitive"], true);
        assert_eq!(row["label"], "자동 실행 설정");
        assert!(row["hidden"].is_null());
    }

    #[test]
    fn paths_never_leave_the_project_or_enter_git_data() {
        for path in [
            "",
            "/etc/passwd",
            "../outside",
            "a/../../b",
            "a//b",
            "a/./b",
            "src/.GIT/config",
            "a\\b",
            "a\nb",
            &"a".repeat(5000),
        ] {
            assert!(!inside(path), "{path:?}");
            assert_eq!(reason(path, true), Some(Reason::Foreign));
        }
    }

    #[test]
    fn groups_count_each_reason_once() {
        let rows = [
            Reason::Secret.row(".env"),
            Reason::Output.row("dist/a.js"),
            Reason::Output.row("dist/b.js"),
            json!({"path":"src/a.js"}),
        ];
        assert_eq!(
            groups(&rows),
            json!([{"reason":"output","label":"빌드 결과","count":2},
                {"reason":"secret","label":"비밀 파일","count":1}])
        );
    }
}
