//! One rule for everything that lists, compares, restores, copies or publishes
//! project files: the change list, commits, undo, private copies and reviews.
//! It looks at the name only and never opens a file.
//!
//! Every path is listed by name. Only keys and passwords keep their content
//! out of rooms, undo records, copies and prompts. What a tool generates, and a
//! new hidden file nobody can place, stays out of a commit until the user picks
//! it. Files that the history already has are judged less strictly.
mod known;
pub(crate) use known::{Known, depends, present, withheld};

use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reason {
    Secret,
    Automation,
    Unfamiliar,
    Data,
    Output,
    Packages,
    System,
    Large,
    Special,
    Staged,
    Repository,
    Ignored,
    Limit,
    Foreign,
}

impl Reason {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Secret => "secret",
            Self::Automation => "automation",
            Self::Unfamiliar => "unfamiliar",
            Self::Data => "data",
            Self::Output => "output",
            Self::Packages => "packages",
            Self::System => "system",
            Self::Large => "large",
            Self::Special => "special",
            Self::Staged => "staged",
            Self::Repository => "repository",
            Self::Ignored => "ignored",
            Self::Limit => "limit",
            Self::Foreign => "foreign",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Secret => "비밀 파일",
            Self::Automation => "자동 실행 설정",
            Self::Unfamiliar => "새 숨김 파일",
            Self::Data => "데이터베이스 파일",
            Self::Output => "빌드 결과",
            Self::Packages => "설치된 패키지·캐시",
            Self::System => "시스템 파일",
            Self::Large => "큰 파일",
            Self::Special => "링크·특수 파일",
            Self::Staged => "스테이징에만 있는 변경",
            Self::Repository => "안에 있는 다른 Git 저장소",
            Self::Ignored => "Git이 무시하는 파일",
            Self::Limit => "한도를 넘은 파일",
            Self::Foreign => "다룰 수 없는 경로",
        }
    }

    /// A program makes such a file again, so nobody misses an earlier version.
    pub(crate) fn made_again(self) -> bool {
        matches!(self, Self::Output | Self::Packages | Self::System)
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

/// What a list says about a changed file. `known`: the history has it.
pub(crate) fn describe(row: &mut Value, path: &str, known: bool) {
    let new = unfamiliar(path, known).then_some(Reason::Unfamiliar);
    if let Some(reason) = reason(path, known).or(new) {
        reason.mark(row);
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

/// What a diff does not tell a reviewer. The names come from the project, so
/// they are quoted as data.
pub(crate) fn caution(rows: &[Value]) -> String {
    const SHOWN: usize = 20;
    let (settings, rest): (Vec<_>, Vec<_>) = rows.iter().partition(|row| row["sensitive"] == true);
    let (secrets, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|row| row["hidden"] == true);
    let new = Reason::Unfamiliar.key();
    let (new, unseen): (Vec<_>, Vec<_>) = rest.into_iter().partition(|row| row["reason"] == new);
    let mut text = String::new();
    for (rows, note) in [
        (
            settings,
            "저절로 실행되는 설정이 바뀌었습니다. 요청에 필요한 변경인지 따로 확인하고, 아니면 결함으로 보고하세요.",
        ),
        (
            secrets,
            "비밀 정보가 들어 있을 수 있는 파일이 바뀌었습니다. 내용을 열거나 옮겨 적지 말고 파일 이름만 보고하세요.",
        ),
        (
            new,
            "새 숨김 파일이 생겼습니다. 로그인 정보나 개인 설정이 들어 있을 수 있습니다. 내용을 옮겨 적지 말고, 요청에 필요한 파일인지 확인해 아니면 결함으로 보고하세요.",
        ),
        (
            unseen,
            "앱이 이전 내용을 기록하지 못한 변경입니다. 필요하면 파일을 직접 확인하세요.",
        ),
    ] {
        if rows.is_empty() {
            continue;
        }
        let names: Vec<_> = rows.iter().take(SHOWN).map(|row| &row["path"]).collect();
        text.push_str(&format!("\n{note} {}", json!(names)));
        if rows.len() > SHOWN {
            text.push_str(&format!(" 외 {}개", rows.len() - SHOWN));
        }
    }
    text
}

/// How the names of the app's own files in a project begin. They are there only
/// while it exchanges files.
pub(crate) const OWN: &str = ".quorum-";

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

/// None is an ordinary project file. `known` says that the history has it, see
/// `Known`: such a file belongs to the project even when its folder is usually
/// generated. Among files, Git lists a folder with a slash at its end only when
/// it is a repository of its own.
pub(crate) fn reason(path: &str, known: bool) -> Option<Reason> {
    let nested = path.ends_with('/');
    let path = path.strip_suffix('/').unwrap_or(path);
    if !inside(path) {
        return Some(Reason::Foreign);
    }
    let path = path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('/').collect();
    let (name, folders) = parts.split_last()?;
    if !known && parts.iter().any(|part| part.starts_with(OWN)) {
        return Some(Reason::System);
    }
    if secret(folders, name, known) {
        return Some(Reason::Secret);
    }
    if !known {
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
pub(crate) fn readable(path: &str, known: bool) -> bool {
    !matches!(reason(path, known), Some(Reason::Secret | Reason::Foreign))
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

fn secret(folders: &[&str], name: &str, known: bool) -> bool {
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
        ".ovpn",
        ".kubeconfig",
        ".secret",
        ".tfstate",
        ".tfstate.backup",
        ".tfplan",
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
        ".dockerconfigjson",
        ".my.cnf",
        ".boto",
        ".s3cfg",
        ".clasprc.json",
        ".vault-token",
        "kubeconfig",
        "rclone.conf",
        "rootkey.csv",
    ];
    // These often hold plain settings. Once they are in the history, hiding
    // them protects nothing.
    const MIXED: &[&str] = &[
        ".npmrc",
        ".yarnrc.yml",
        ".sentryclirc",
        ".terraformrc",
        "local.settings.json",
        "wp-config.php",
    ];
    let bare = name.strip_prefix('.').unwrap_or(name);
    let (stem, ext) = bare.rsplit_once('.').unwrap_or((bare, ""));
    let code = CODE.contains(&ext);
    environment(name)
        || KEY_FILES.iter().any(|suffix| name.ends_with(suffix))
        || LOGINS.contains(&name)
        || !code && private_key(name, stem)
        || SETTINGS.contains(&ext) && (values(stem, ext) || service_account(stem, ext))
        || folders.iter().any(|folder| {
            matches!(
                *folder,
                ".ssh" | ".gnupg" | ".aws" | ".kube" | ".azure" | ".terraform.d"
            ) || !code && matches!(*folder, "secrets" | "credentials")
        })
        || folders.last() == Some(&".docker") && name == "config.json"
        || folders.ends_with(&[".config", "gh"]) && name == "hosts.yml"
        || folders.windows(2).any(|pair| pair == [".config", "gcloud"])
        || !known && (MIXED.contains(&name) || terraform_values(name))
}

/// The name says that the values themselves are inside: "app-secrets.yml",
/// "secrets.production.json", "vault-password.txt".
fn values(stem: &str, ext: &str) -> bool {
    const ALWAYS: &[&str] = &[
        "secret",
        "secrets",
        "credential",
        "credentials",
        "creds",
        "apikey",
        "apikeys",
        "accesskey",
        "accesskeys",
        "accesstoken",
        "refreshtoken",
        "authtoken",
        "apitoken",
        "bottoken",
    ];
    // In settings and translations these are ordinary words.
    const ALONE: &[&str] = &["password", "passwords", "passwd", "passphrase", "token"];
    let mut words = stem.split(['.', '-', '_', ' ']);
    if words.any(|word| template(word) || elsewhere(word)) {
        return false;
    }
    let alone = matches!(ext, "" | "txt");
    stem.split('.').any(|part| {
        let part = part.replace(['-', '_', ' '], "");
        let ends = |words: &[&str]| words.iter().any(|word| part.ends_with(word));
        ends(ALWAYS) || alone && ends(ALONE) || part.starts_with("vaultpass")
    })
}

fn environment(name: &str) -> bool {
    let start = name.strip_prefix(".env").or(name.strip_prefix(".dev.vars"));
    let tail = match (start, name.strip_suffix(".env")) {
        (Some("" | "rc"), _) => return true,
        (Some(tail), _) if tail.starts_with(['.', '-', '_']) => tail,
        (_, Some(stem)) => stem,
        _ => return false,
    };
    let last = last_word(tail);
    !CODE.contains(&last) && !template(last)
}

fn terraform_values(name: &str) -> bool {
    name.strip_suffix(".json")
        .unwrap_or(name)
        .strip_suffix(".tfvars")
        .is_some_and(|stem| !template(last_word(stem)))
}

fn last_word(name: &str) -> &str {
    name.rsplit(['.', '-', '_']).next().unwrap_or_default()
}

/// It names the settings of a file and holds none of their values.
fn template(word: &str) -> bool {
    matches!(
        word,
        "example" | "sample" | "template" | "dist" | "defaults" | "schema"
    )
}

/// Its values are encrypted, or another place has them.
fn elsewhere(word: &str) -> bool {
    matches!(word, "enc" | "encrypted" | "sops" | "sealed" | "external")
}

fn private_key(name: &str, stem: &str) -> bool {
    let joined = stem.replace(['-', '_'], "");
    !name.ends_with(".pub")
        && (matches!(joined.as_str(), "privatekey" | "deploykey")
            || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519", "id_xmss"]
                .iter()
                .any(|key| name.starts_with(key)))
}

/// The key files of a cloud are JSON. A manifest only gives the account a name.
fn service_account(stem: &str, ext: &str) -> bool {
    matches!(ext, "" | "json")
        && [
            "service-account",
            "service_account",
            "serviceaccount",
            "firebase-adminsdk",
            "client_secret_",
        ]
        .iter()
        .any(|part| stem.contains(part))
}

/// A new hidden file that is not one of the usual settings of a project. Many
/// tools keep a login in such a file, so the user decides about it.
pub(crate) fn unfamiliar(path: &str, known: bool) -> bool {
    if known {
        return false;
    }
    const FOLDERS: &[&str] = &[
        ".agents",
        ".cargo",
        ".changeset",
        ".mvn",
        ".storybook",
        ".streamlit",
        ".vitepress",
        ".vuepress",
        ".well-known",
        ".windsurf",
        ".yarn",
    ];
    const FILES: &[&str] = &[
        "all-contributorsrc",
        "babelrc",
        "browserslistrc",
        "c8rc",
        "clang-format",
        "clang-tidy",
        "clangd",
        "clinerules",
        "commitlintrc",
        "coveragerc",
        "cursorrules",
        "editorconfig",
        "env",
        "eslintrc",
        "flake8",
        "git-blame-ignore-revs",
        "gitattributes",
        "gitkeep",
        "gitlab-ci",
        "gitmessage",
        "gitmodules",
        "golangci",
        "goreleaser",
        "hadolint",
        "htaccess",
        "htmlhintrc",
        "huskyrc",
        "isort",
        "jshintrc",
        "keep",
        "lintstagedrc",
        "luacheckrc",
        "mailmap",
        "markdownlint",
        "markdownlint-cli2",
        "mocharc",
        "nojekyll",
        "nvmrc",
        "nycrc",
        "oxlintrc",
        "parcelrc",
        "php-cs-fixer",
        "postcssrc",
        "pre-commit-config",
        "prettierrc",
        "pylintrc",
        "readthedocs",
        "releaserc",
        "remarkrc",
        "rspec",
        "rubocop",
        "rubocop_todo",
        "rustfmt",
        "shellcheckrc",
        "sqlfluff",
        "stylelintrc",
        "stylua",
        "swcrc",
        "swiftformat",
        "swiftlint",
        "tflint",
        "travis",
        "watchmanconfig",
        "windsurfrules",
        "yamllint",
    ];
    let path = path.trim_end_matches('/').to_ascii_lowercase();
    let parts: Vec<_> = path.split('/').collect();
    let Some((name, folders)) = parts.split_last() else {
        return true;
    };
    let hidden = |part: &&str| part.starts_with('.');
    let known = |bare: &str| {
        let (first, ext) = (bare.split('.').next(), bare.rsplit('.').next());
        ["ignore", "version", "versions"]
            .iter()
            .any(|end| bare.ends_with(end))
            || first.is_some_and(|first| FILES.contains(&first))
            || ext.is_some_and(|ext| ext != bare && CODE.contains(&ext))
    };
    // Servers with their keys, and what is meant for one computer only.
    let personal = matches!(*name, "mcp.json" | ".mcp.json") || name.contains(".local.");
    folders
        .iter()
        .filter(|folder| hidden(folder))
        .any(|folder| !FOLDERS.contains(folder) && !runs(folder))
        || name.strip_prefix('.').is_some_and(|bare| !known(bare))
        || personal && parts.iter().any(hidden)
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

/// A program writes it again: packages, build results, caches and logs. These
/// names only say so much about what Git ignores. A folder ends with a slash.
pub(crate) fn remade(path: &str) -> bool {
    const FOLDERS: &[&str] = &[
        ".angular",
        ".astro",
        ".bundle",
        ".docusaurus",
        ".eggs",
        ".expo",
        ".godot",
        ".hypothesis",
        ".idea",
        ".ipynb_checkpoints",
        ".serverless",
        ".stack-work",
        ".vite",
        ".vs",
        "_build",
        "_site",
        "bin",
        "carthage",
        "cmakefiles",
        "deps",
        "elm-stuff",
        "htmlcov",
        "log",
        "logs",
        "obj",
        "out",
        "playwright-report",
        "pods",
        "storybook-static",
        "temp",
        "test-results",
        "tmp",
        "vendor",
    ];
    const ENDINGS: &[&str] = &[
        "cache",
        ".class",
        ".log",
        ".o",
        ".obj",
        ".pid",
        ".pyc",
        ".swp",
        ".tmp",
        ".tsbuildinfo",
    ];
    // Unity keeps what it imports in a folder with exactly this name.
    let imported = path.split('/').rev().skip(1).any(|part| part == "Library");
    let path = path.to_ascii_lowercase();
    let mut folders: Vec<_> = path.split('/').collect();
    let name = folders.pop().unwrap_or_default();
    let own = |folder: &&str| {
        FOLDERS.contains(folder) || folder.ends_with("cache") || folder.starts_with(OWN)
    };
    imported
        || folders.iter().any(own)
        || ENDINGS.iter().any(|end| name.ends_with(end))
        || generated(&folders, name).is_some_and(Reason::made_again)
}

// These run or steer something by themselves: CI, hooks, editor tasks and the
// agents' own settings. They are ordinary files, but deserve a look.
fn automation(folders: &[&str], name: &str) -> bool {
    folders.iter().any(|folder| runs(folder))
        || matches!(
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
        )
        || folders
            .last()
            .is_some_and(|folder| folder.contains("hooks"))
            && git_hook(name)
}

fn runs(folder: &str) -> bool {
    matches!(
        folder,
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
            "infra/release.tfplan",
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
            "infra/example.tfvars",
            "infra/terraform.tfvars.example",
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

    /// Where people and tools really keep a key or a password.
    const VALUES: &[&str] = &[
        ".env",
        ".env.production",
        ".envrc",
        ".dev.vars",
        ".dev.vars.production",
        ".secret",
        ".secrets",
        ".streamlit/secrets.toml",
        ".cargo/credentials.toml",
        ".aws/credentials",
        ".docker/config.json",
        ".dockerconfigjson",
        ".terraform.d/credentials.tfrc.json",
        ".config/gh/hosts.yml",
        ".config/gcloud/credentials.db",
        ".clasprc.json",
        ".netrc",
        ".pgpass",
        ".vault_pass",
        ".vault_pass_prod",
        "ansible/vault-password.txt",
        ".ssh/config",
        ".gnupg/x",
        ".github_token",
        "config/master.key",
        "config/secrets.yml",
        "secrets.production.json",
        "application-secrets.yml",
        "appSecrets.json",
        "service-account.json",
        "client_secret_1.json",
        "AuthKey_ABC.p8",
        "deploy_key",
        "id_ed25519",
        "private.key",
        "server.pem",
        "passwords.txt",
        "db-password",
        "token.txt",
        "refresh-token.json",
        "api_key.txt",
        "accessKeys.csv",
        "prod.kubeconfig",
    ];
    /// The same until they are in the history.
    const MIXED: &[&str] = &[
        ".npmrc",
        ".yarnrc.yml",
        ".sentryclirc",
        "prod.tfvars",
        "local.settings.json",
        "wp-config.php",
    ];

    #[test]
    fn every_usual_place_of_a_key_or_a_password_is_known() {
        for path in VALUES {
            for known in [true, false] {
                assert_eq!(reason(path, known), Some(Reason::Secret), "{path}");
            }
        }
        for path in MIXED {
            assert_eq!(reason(path, false), Some(Reason::Secret), "{path}");
            assert_eq!(reason(path, true), None, "{path}");
        }
        // The same words, but no value of the user in the file.
        for path in [
            ".dev.vars.example",
            "credentials.example.json",
            "secrets.schema.json",
            "secrets.enc.yaml",
            "sealed-secret.yaml",
            "config/credentials.yml.enc",
            "charts/app/templates/serviceaccount.yaml",
            "secrets-manager.yaml",
            "deploy_key.pub",
            "locales/en/forgot-password.json",
            "theme/button.token.json",
            "docs/api-key.md",
            "vault-password.sh",
        ] {
            assert_eq!(reason(path, false), None, "{path}");
        }
    }

    #[test]
    fn a_new_hidden_file_that_nobody_can_place_waits_for_the_user() {
        for path in [
            ".mcp.json",
            ".claude/settings.local.json",
            ".cursor/mcp.json",
            ".wakatime.cfg",
            ".aider.conf.yml",
            ".idea/dataSources.xml",
            ".tool/state.json",
            "apps/web/.unknownrc",
        ] {
            assert!(unfamiliar(path, false), "{path}");
            assert!(!unfamiliar(path, true), "{path}");
        }
        for path in [
            "README.md",
            "docker-compose.local.yml",
            ".gitignore",
            "web/.dockerignore",
            ".editorconfig",
            ".prettierrc",
            ".eslintrc.cjs",
            ".lintstagedrc.mjs",
            ".nvmrc",
            ".tool-versions",
            ".python-version",
            ".env.example",
            ".env.d.ts",
            ".pre-commit-config.yaml",
            ".gitlab-ci.yml",
            ".github/workflows/ci.yml",
            ".github/.linkcheck.sh",
            ".claude/settings.json",
            ".claude/skills/a/SKILL.md",
            ".vscode/launch.json",
            ".storybook/main.ts",
            ".mvn/wrapper/maven-wrapper.properties",
        ] {
            assert!(!unfamiliar(path, false), "{path}");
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
        for path in ["infra/dev.tfvars", "infra/dev.auto.tfvars.json"] {
            assert_eq!(reason(path, false), Some(Reason::Secret), "{path}");
            assert_eq!(reason(path, true), None, "{path}");
        }
    }

    #[test]
    fn programs_write_these_again_and_nobody_misses_them() {
        for path in [
            "node_modules/",
            "web/dist/",
            "tmp/",
            "Library/",
            "Library/Artifacts/a.info",
            ".idea/workspace.xml",
            "web/.eslintcache",
            ".webpack-cache/",
            "logs/2026.txt",
            "server.LOG",
            ".DS_Store",
            ".quorum-1/a",
        ] {
            assert!(remade(path), "{path}");
        }
        for path in [
            "local/",
            "library/book.txt",
            "Library",
            "notes.txt",
            "tmp",
            "config.local.json",
            "dev.sqlite",
            "data/",
            ".env",
            "docs/logs.md",
        ] {
            assert!(!remade(path), "{path}");
        }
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
    fn a_reviewer_hears_what_a_diff_does_not_show() {
        assert_eq!(caution(&[]), "");
        let new = json!({"path":".tool/state.json","reason":"unfamiliar","label":"새 숨김 파일"});
        let told = caution(&[new, json!({"path":"big.bin","reason":"large"})]);
        assert!(told.contains("새 숨김 파일이 생겼습니다."), "{told}");
        assert!(told.contains("기록하지 못한 변경입니다."), "{told}");
        let text = caution(&[
            Reason::Secret.row(".env"),
            Reason::Automation.row(".github/workflows/ci.yml"),
            Reason::Large.row("a \"quoted\" name.bin"),
        ]);
        let lines: Vec<_> = text.lines().skip(1).collect();
        assert!(lines[0].ends_with(r#"[".github/workflows/ci.yml"]"#));
        assert!(lines[1].contains("열거나") && lines[1].ends_with(r#"[".env"]"#));
        assert!(lines[2].ends_with(r#"["a \"quoted\" name.bin"]"#));
        let many: Vec<_> = (0..25)
            .map(|n| Reason::Secret.row(&format!("{n}.key")))
            .collect();
        assert!(caution(&many).ends_with("외 5개"));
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
