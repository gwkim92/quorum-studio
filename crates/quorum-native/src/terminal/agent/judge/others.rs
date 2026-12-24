//! Steps that others see: packages, images, deployments and GitHub.
use super::super::refusal::Rule;
use super::roles::{self, Later, Options, Program, Role};
use super::{Care, Judged};

const PACKAGE_MANAGERS: &[&str] = &["bun", "cargo", "npm", "pnpm", "poetry", "uv", "yarn"];
/// What `npm` does for this computer only. It takes the beginning of a name
/// for the whole one, so everything else is a question. The others share most
/// of these names.
const NPM_USUAL: &[&str] = &[
    "add",
    "audit",
    "c",
    "cache",
    "ci",
    "clean-install",
    "config",
    "create",
    "dedupe",
    "diff",
    "doctor",
    "exec",
    "explain",
    "find-dupes",
    "fund",
    "get",
    "help",
    "i",
    "info",
    "init",
    "install",
    "install-ci-test",
    "install-test",
    "it",
    "link",
    "list",
    "ll",
    "ln",
    "ls",
    "outdated",
    "pack",
    "ping",
    "pkg",
    "prefix",
    "prune",
    "query",
    "r",
    "rebuild",
    "remove",
    "restart",
    "rm",
    "root",
    "run",
    "run-script",
    "sbom",
    "search",
    "show",
    "start",
    "stop",
    "t",
    "test",
    "un",
    "uninstall",
    "unlink",
    "up",
    "update",
    "upgrade",
    "version",
    "view",
    "whoami",
    "why",
    "x",
];
const PACKAGE_OPTIONS: Options = &[
    ("--cache", &[Role::Text]),
    ("--filter", &[Role::Text]),
    ("--include", &[Role::Text]),
    ("--loglevel", &[Role::Text]),
    ("--omit", &[Role::Text]),
    ("--prefix", &[Role::Text]),
    ("--registry", &[Role::Text]),
    ("--workspace", &[Role::Text]),
    ("-C", &[Role::Text]),
    ("-w", &[Role::Text]),
];
/// What the others do with the account of the user. They take an unknown word
/// for a script of the project.
const ACCOUNT: &[&str] = &[
    "access",
    "adduser",
    "deprecate",
    "dist-tag",
    "login",
    "logout",
    "owner",
    "team",
    "token",
    "unpublish",
    "yank",
];
/// Programs that show a login or hand something over, and the words with which
/// they do it. Those without a word always do.
const ASK: &[(&str, &[&str])] = &[
    ("age", &["--decrypt", "-d"]),
    ("ansible-playbook", &[]),
    ("ansible-vault", &["decrypt", "edit", "view"]),
    (
        "aws",
        &[
            "--with-decryption",
            "aws_secret_access_key",
            "aws_session_token",
        ],
    ),
    ("bw", &["export", "get", "list", "unlock"]),
    ("doppler", &["secrets"]),
    ("eas", &["submit", "update"]),
    (
        "fastlane",
        &["beta", "deliver", "deploy", "pilot", "release", "supply"],
    ),
    ("gem", &["owner", "yank"]),
    ("gh-pages", &[]),
    ("goreleaser", &["release"]),
    (
        "gpg",
        &[
            "--export-secret-key",
            "--export-secret-keys",
            "--export-secret-subkeys",
        ],
    ),
    ("helm", &["install", "rollback", "uninstall", "upgrade"]),
    ("infisical", &["export", "secrets"]),
    ("np", &[]),
    ("nx", &["release"]),
    ("op", &["document", "inject", "item", "read"]),
    ("pass", &["-c", "show"]),
    ("pulumi", &["--show-secrets"]),
    ("release-it", &[]),
    ("semantic-release", &[]),
    ("sops", &["--decrypt", "-d", "decrypt"]),
    ("stripe", &["config"]),
    ("surge", &[]),
    ("vault", &["kv", "login", "read", "token"]),
];
/// With these nothing leaves the computer.
const ONLY_TRY: &[&str] = &[
    "--check",
    "--dry-run",
    "--help",
    "--syntax-check",
    "--version",
];
/// The ends of an action that is about logins, as in `get-session-token`.
const LOGINS: &[&str] = &["credential", "password", "secret", "secret-value", "token"];
/// Programs that act on servers with the login of the user, and how many
/// words name an action, as in `aws s3 ls`.
const REMOTE: &[(&str, usize)] = &[
    ("aws", 2),
    ("az", 3),
    ("cdk", 1),
    ("doctl", 3),
    ("firebase", 1),
    ("fly", 1),
    ("flyctl", 1),
    ("gcloud", 3),
    ("glab", 2),
    ("heroku", 1),
    ("hub", 1),
    ("kubectl", 1),
    ("netlify", 1),
    ("pulumi", 1),
    ("railway", 1),
    ("serverless", 1),
    ("sls", 1),
    ("sst", 1),
    ("tea", 2),
    ("terraform", 1),
    ("tofu", 1),
    ("vercel", 1),
    ("wrangler", 1),
];
/// What they do without changing anything there.
const LOOKS: &[&str] = &[
    "build", "checkout", "clone", "describe", "dev", "diff", "explain", "filter", "fmt", "get",
    "head", "help", "init", "list", "logs", "ls", "plan", "read", "show", "status", "synth",
    "tail", "validate", "version", "view", "whoami",
];
/// Where such a word names a group of actions or does more, as in
/// `aws logs delete-log-group` and `az acr build`.
const NO_LOOKS: &[(&str, &[&str])] = &[
    ("aws", &["logs"]),
    ("az", &["build", "plan"]),
    ("gcloud", &["logs"]),
];
/// Actions of the GitHub tool that change nothing on GitHub.
const GITHUB_READS: &[&str] = &[
    "checkout", "checks", "clone", "diff", "download", "list", "status", "view", "watch",
];
/// Words with which other programs hand something over.
const HANDS_OVER: &[&str] = &["deploy", "publish", "push", "unpublish", "upload"];
/// Known programs that do so, and how many words name an action, as in
/// `docker image push`.
const SENDERS: &[(&str, usize)] = &[
    ("dart", 2),
    ("deno", 1),
    ("docker", 2),
    ("dotnet", 2),
    ("flutter", 2),
    ("gem", 1),
    ("pod", 2),
    ("podman", 2),
    ("prisma", 2),
    ("supabase", 2),
];

/// Programs that take any number of actions at once, as in
/// `mvn clean deploy`, and their options with a value.
const SEVERAL: &[(&str, &[&str])] = &[
    ("cap", &[]),
    ("gradle", GRADLE),
    ("gradlew", GRADLE),
    ("mvn", MAVEN),
    ("mvnw", MAVEN),
    ("rake", &["-f", "-I", "-r"]),
    ("sbt", &[]),
];
const GRADLE: &[&str] = &[
    "--exclude-task",
    "--init-script",
    "--project-dir",
    "--tests",
    "-I",
    "-P",
    "-b",
    "-c",
    "-g",
    "-p",
    "-x",
];
const MAVEN: &[&str] = &[
    "--activate-profiles",
    "--file",
    "--projects",
    "--settings",
    "-P",
    "-T",
    "-f",
    "-pl",
    "-rf",
    "-s",
];

/// None if nothing here is about this program.
pub(super) fn of(name: &str, args: &[&str]) -> Option<Judged> {
    if name == "gh" {
        return Some(github(args));
    }
    if PACKAGE_MANAGERS.contains(&name) {
        return Some(package(name, args));
    }
    if name.starts_with("docker-credential-")
        || shows_or_hands_over(name, args)
        || releases(name, args)
        || drops_data(name, args)
    {
        return Some(Ok(Care::Ask));
    }
    let words = operands(args, &[]);
    let length = |all: &[(&str, usize)]| {
        let known = all.iter().find(|(program, _)| *program == name);
        known.map(|(_, length)| *length)
    };
    let asks = match length(REMOTE) {
        Some(length) => {
            let others = NO_LOOKS.iter().find(|(program, _)| *program == name);
            let others = others.map_or(&[][..], |(_, words)| words);
            // `aws ec2 describe-instances`
            let looks = |word: &&str| {
                LOOKS.contains(&word.split('-').next().unwrap_or(word)) && !others.contains(word)
            };
            let help = |arg: &&str| matches!(*arg, "-h" | "--help" | "--version");
            let changes = !words.iter().take(length).any(looks) && !args.iter().any(help);
            let names = name == "kubectl" && shows_only_names(args);
            changes || !names && is_about_logins(&words)
        }
        None => {
            let strange = roles::of(name, args).later == Later::Perhaps;
            let known = length(SENDERS);
            let length = known.unwrap_or(usize::from(strange));
            let mut action = words.iter().take(length);
            let only_tries = known.is_some() && args.contains(&"--dry-run");
            action.any(|word| HANDS_OVER.contains(word)) && !only_tries
                || length > 1 && (args.contains(&"--push") || is_about_logins(&words))
        }
    };
    asks.then_some(Ok(Care::Ask))
}

/// `mvn clean deploy`, `gradle :lib:publish` and `python setup.py upload`
fn releases(name: &str, args: &[&str]) -> bool {
    if roles::is_python(name) {
        let mut args = args.iter().skip_while(|arg| !arg.ends_with("setup.py"));
        return args.any(|arg| matches!(*arg, "register" | "upload"));
    }
    let Some((_, values)) = SEVERAL.iter().find(|(program, _)| *program == name) else {
        return false;
    };
    let mut args = args.iter();
    let mut found = false;
    while let Some(arg) = args.next() {
        if values.contains(arg) {
            args.next();
        } else if !arg.starts_with('-') && !arg.contains('=') {
            found |= arg.split(':').any(|part| {
                // `publishToMavenLocal` and `publishLocal` stay here.
                let here = part.ends_with("Local") || part == "publishM2";
                let action = ["deploy", "publish", "upload"];
                let sends = action.iter().any(|action| part.starts_with(action));
                sends && !here || matches!(part, "release" | "site-deploy")
            });
        }
    }
    found
}

/// The data of a container is nowhere else.
fn drops_data(name: &str, args: &[&str]) -> bool {
    if !matches!(name, "docker" | "docker-compose" | "nerdctl" | "podman") {
        return false;
    }
    let has = |word: &str| args.contains(&word);
    let volumes = has("-v") || has("--volumes");
    has("volume") && (has("rm") || has("remove") || has("prune"))
        || volumes && (has("down") && (has("compose") || name == "docker-compose"))
        || has("--volumes") && has("system") && has("prune")
}

fn shows_or_hands_over(name: &str, args: &[&str]) -> bool {
    let Some((_, words)) = ASK.iter().find(|(program, _)| *program == name) else {
        return false;
    };
    let does = words.is_empty() || args.iter().any(|arg| words.contains(arg));
    does && !args.iter().any(|arg| ONLY_TRY.contains(arg))
}

/// `kubectl get secret/x` and `aws sts get-session-token`
fn is_about_logins(words: &[&str]) -> bool {
    words.iter().take(2).any(|word| {
        let word = word.split('/').next().unwrap_or(word).trim_end_matches('s');
        LOGINS.iter().any(|login| word.ends_with(login))
    })
}

/// `kubectl get` shows what is in a secret only in some formats.
fn shows_only_names(args: &[&str]) -> bool {
    let plain = |pair: &[&str]| matches!(pair, ["-o" | "--output", "name" | "wide"]);
    let formats = ["--output", "--template", "-o"];
    let mut args_with_format = args
        .iter()
        .filter(|arg| formats.iter().any(|format| arg.starts_with(format)));
    args.windows(2).any(plain) || args_with_format.next().is_none()
}

fn operands<'a>(args: &[&'a str], options: Options) -> Vec<&'a str> {
    let taken = Program::new(options, Role::Other).roles(args);
    let operands = taken.iter().filter(|taken| taken.operand);
    operands.map(|taken| taken.text).collect()
}

fn package(name: &str, args: &[&str]) -> Judged {
    let has = |word: &str| args.contains(&word);
    let words = operands(args, PACKAGE_OPTIONS);
    let words = match words[..] {
        // `yarn npm login`
        ["npm", ..] if name == "yarn" => &words[1..],
        _ => &words[..],
    };
    let action = words.first().copied().unwrap_or("help");
    let known = NPM_USUAL.contains(&action);
    let short = name == "npm" && action.len() > 1 && "publish".starts_with(action);
    // `pnpm --option x publish`
    if short || has("publish") && !known {
        return match has("--dry-run") {
            true => Ok(Care::Usual),
            false => Err(Rule::Publish.on(&format!("{name} publish"))),
        };
    }
    let settings = matches!(action, "c" | "config" | "get");
    let auth = |arg: &&&str| arg.to_ascii_lowercase().contains("auth");
    if let Some(login) = args.iter().find(auth).filter(|_| settings) {
        return Err(Rule::Login.on(login));
    }
    let changes = settings && matches!(words.get(1), Some(&("delete" | "edit" | "set")));
    let unknown = name == "npm" && !known;
    Ok(match changes || unknown || ACCOUNT.contains(&action) {
        true => Care::Ask,
        false => Care::Usual,
    })
}

/// `gh auth status` with nothing but the options that are known to show no
/// login. The tool joins short ones and also takes a value behind `=`.
fn only_tells_who(args: &[&str]) -> bool {
    let is_host = |text: &str| {
        text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
    };
    let mut words = Vec::new();
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        let host = match arg {
            "--active" | "--help" | "-a" => continue,
            "--hostname" | "-ah" | "-h" => args.next(),
            _ if !arg.starts_with('-') => {
                words.push(arg);
                continue;
            }
            _ => ["--hostname=", "-ah", "-h"]
                .iter()
                .find_map(|option| arg.strip_prefix(option)),
        };
        if !host.is_some_and(is_host) {
            return false;
        }
    }
    words == ["auth", "status"]
}

fn github(args: &[&str]) -> Judged {
    let words: Vec<&str> = args
        .iter()
        .copied()
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    let has = |first: &str, second: &str| words.windows(2).any(|pair| pair == [first, second]);
    let forced = args.contains(&"--force") || args.contains(&"-f");
    let refused = match words[..] {
        _ if only_tells_who(args) => return Ok(Care::Usual),
        ["auth", ..] => Rule::GitHubLogin.on("gh auth"),
        ["workflow", "list" | "view", ..] => return Ok(Care::Usual),
        ["workflow", ..] => Rule::GitHubWrite.on("gh workflow"),
        _ if has("pr", "create") => Rule::GitHubWrite.on("gh pr create"),
        _ if has("run", "rerun") => Rule::GitHubWrite.on("gh run rerun"),
        ["api", ..] if !sends(args) => return Ok(Care::Usual),
        [] | ["help" | "search" | "status" | "version", ..] => return Ok(Care::Usual),
        [_, action, ..] if GITHUB_READS.contains(&action) && !forced => return Ok(Care::Usual),
        _ => return Ok(Care::Ask),
    };
    Err(refused)
}

/// Whether a call of the GitHub interface does more than fetch something.
fn sends(args: &[&str]) -> bool {
    let sending = [
        "--field",
        "--input",
        "--method",
        "--raw-field",
        "-F",
        "-X",
        "-f",
    ];
    args.iter()
        .any(|arg| sending.iter().any(|option| arg.starts_with(option)))
}
