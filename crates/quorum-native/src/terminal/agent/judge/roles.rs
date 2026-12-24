//! What the words of a command are for its program: a file, a text or another
//! command. Only what is listed here counts as text. An unknown option, and a
//! word behind it, is looked at like a file.
use super::places;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// It is neither opened nor run.
    Text,
    /// The program tells something about a file, but not what is in it.
    Name,
    /// The program shows, moves or sends what is in it.
    File,
    /// It chooses files, and only `!name` leaves them out.
    Choice,
    /// The ending of a backup, which some versions of `sed` expect here.
    Ending,
    /// Nobody knows what it is for.
    Other,
    /// The same in front of a command, so that its start is uncertain.
    Unclear,
    /// `name=value`, where the value can start a program.
    Setting,
    /// The same for a variable of the shell.
    Value,
    /// A text for a shell.
    Script,
    /// A program that is started for every file that a search finds.
    ForEach,
    /// This word and all behind it are a text for a shell.
    Joined,
    /// This word and all behind it are a command.
    Command,
    Code(Language),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Language {
    /// JavaScript and TypeScript
    Script,
    Python,
    /// Perl, Ruby, PHP and the like
    General,
    Sed,
    Awk,
    /// The filters of `jq` and `yq`
    Filter,
}

/// One word, or the value that is attached to an option.
#[derive(Clone, Copy, Debug)]
pub(super) struct Taken<'a> {
    pub(super) role: Role,
    pub(super) text: &'a str,
    /// It belongs to no option.
    pub(super) operand: bool,
}

/// Options with a value, and what each value is.
pub(super) type Options = &'static [(&'static str, &'static [Role])];

#[derive(Clone, Copy)]
pub(super) struct Program {
    pub(super) options: Options,
    pub(super) more: Options,
    /// Options without a value that are known to be harmless. A program in
    /// front of a command needs all of its options here.
    flags: &'static str,
    /// Letters of options without a value, as they stand in front of another
    /// option in `-rne`.
    letters: &'static str,
    /// Behind `--` follow more options, for a program that it starts.
    hands_on: bool,
    /// Its first word without an option is a script, to which all words behind
    /// it belong.
    runs_a_script: bool,
    /// The first word without an option, unless one of these options gives it.
    first: Option<(Role, &'static [&'static str])>,
    pub(super) rest: Role,
    pub(super) later: Later,
}

/// What the name of a guarded program means among the words of another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Later {
    Nothing,
    /// A command that the program certainly starts.
    Runs,
    /// A word for a script of the project, which could start it.
    ForScript,
    /// Nobody knows.
    Perhaps,
}

use Role::{
    Choice, Code, Command, Ending, File, ForEach, Joined, Name, Other, Script, Setting, Text, Value,
};
const SED: Role = Code(Language::Sed);
const AWK: Role = Code(Language::Awk);
const FILTER: Role = Code(Language::Filter);

const PATTERN: &[&str] = &["-e", "--regexp", "-f", "--file"];
pub(super) const SEARCH_LETTERS: &str = "abcEFGhHiIlLnNoPqrRsSuUvVwxyzZ0";
const SHELL_LETTERS: &str = "abefhiklmnprstuvxBCDEHP";
const PYTHON_LETTERS: &str = "bBdEhiIOPqRsStuvVx";
const PERL_LETTERS: &str = "acgilnpsStTuUwWx0123456789";
const PACK_LETTERS: &str = "abcdhijJklmnopPqrRstuvwWxXyzZ";
pub(super) const SEARCH: Options = &[
    ("-e", &[Text]),
    ("--regexp", &[Text]),
    ("-f", &[File]),
    ("--file", &[File]),
    ("-A", &[Text]),
    ("-B", &[Text]),
    ("-C", &[Text]),
    ("-m", &[Text]),
    ("--exclude", &[Text]),
    ("--exclude-dir", &[Text]),
];
const RIPGREP: Options = &[
    ("-g", &[Choice]),
    ("--glob", &[Choice]),
    ("--iglob", &[Choice]),
    ("--ignore", &[Text]),
    ("-t", &[Text]),
    ("-T", &[Text]),
    ("--type", &[Text]),
    ("--type-not", &[Text]),
    ("-r", &[Text]),
    ("--replace", &[Text]),
    ("-d", &[Text]),
    ("-j", &[Text]),
    ("-M", &[Text]),
    ("--max-depth", &[Text]),
    ("--max-count", &[Text]),
    ("--sort", &[Text]),
    ("--pre", &[ForEach]),
    ("--hostname-bin", &[ForEach]),
    ("--pager", &[ForEach]),
];
const SED_OPTIONS: Options = &[
    ("-e", &[SED]),
    ("--expression", &[SED]),
    ("-f", &[File]),
    ("--file", &[File]),
    ("-l", &[Text]),
    ("-i", &[Ending]),
];
const AWK_OPTIONS: Options = &[
    ("-F", &[Text]),
    ("-v", &[File]),
    ("-f", &[File]),
    ("--file", &[File]),
    ("-i", &[File]),
    ("-E", &[File]),
    ("-e", &[AWK]),
    ("--source", &[AWK]),
];
const FILTER_OPTIONS: Options = &[
    ("-f", &[File]),
    ("--from-file", &[File]),
    ("--indent", &[Text]),
    ("--arg", &[Text, Text]),
    ("--argjson", &[Text, Text]),
    ("--slurpfile", &[Text, File]),
    ("--rawfile", &[Text, File]),
];
const SHELL: Options = &[
    ("-c", &[Script]),
    ("-o", &[Text]),
    ("-O", &[Text]),
    ("--rcfile", &[Other]),
    ("--init-file", &[Other]),
];
const JAVASCRIPT: Options = &[
    ("-e", &[Code(Language::Script)]),
    ("-p", &[Code(Language::Script)]),
    ("-pe", &[Code(Language::Script)]),
    ("--eval", &[Code(Language::Script)]),
    ("--print", &[Code(Language::Script)]),
    ("-r", &[Other]),
    ("--require", &[Other]),
    ("--import", &[Other]),
];
const PYTHON: Options = &[
    ("-c", &[Code(Language::Python)]),
    ("-m", &[Name]),
    ("-W", &[Text]),
    ("-X", &[Text]),
];
/// Perl, Ruby, Lua, R and AppleScript
const OTHER_CODE: Options = &[
    ("-e", &[Code(Language::General)]),
    ("-E", &[Code(Language::General)]),
    ("-I", &[Other]),
    ("-M", &[Text]),
];
const LIBRARY: Options = &[("-l", &[Text])];
const PHP: Options = &[
    ("-r", &[Code(Language::General)]),
    ("-B", &[Code(Language::General)]),
    ("-R", &[Code(Language::General)]),
    ("-E", &[Code(Language::General)]),
    ("-d", &[Text]),
];
const NODE_TESTS: Options = &[
    ("--test-name-pattern", &[Text]),
    ("--test-skip-pattern", &[Text]),
];
const TEST_NAMES: Options = &[
    ("-t", &[Text]),
    ("-g", &[Text]),
    ("-k", &[Text]),
    ("--grep", &[Text]),
    ("--testNamePattern", &[Text]),
    ("--test-name-pattern", &[Text]),
];
const SENDS: Options = &[
    ("-A", &[Text]),
    ("-X", &[Text]),
    ("-E", &[Other]),
    ("--cert", &[Other]),
    ("--key", &[Other]),
    ("--cacert", &[Other]),
    ("--certificate", &[Other]),
    ("--private-key", &[Other]),
    ("--ca-certificate", &[Other]),
];
const PACKS: Options = &[
    ("--exclude", &[Text]),
    ("-I", &[Script]),
    ("-e", &[Script]),
    ("--rsh", &[Script]),
    ("--rsync-path", &[Script]),
    ("--to-command", &[Script]),
    ("--use-compress-program", &[Script]),
    ("--checkpoint-action", &[Setting]),
    ("--rsh-command", &[Script]),
    ("--info-script", &[Script]),
    ("--new-volume-script", &[Script]),
];
const SORTS: Options = &[
    ("-k", &[Text]),
    ("-t", &[Text]),
    ("-S", &[Text]),
    ("--compress-program", &[Script]),
];
const GITHUB: Options = &[
    ("-t", &[Text]),
    ("--title", &[Text]),
    ("-b", &[Text]),
    ("--body", &[Text]),
    ("-S", &[Text]),
    ("--search", &[Text]),
    ("-q", &[Text]),
    ("--jq", &[Text]),
    ("--json", &[Text]),
    ("--notes", &[Text]),
];
const MAKE: Options = &[
    ("--eval", &[Script]),
    ("-E", &[Script]),
    ("-f", &[File]),
    ("--file", &[File]),
];
const COPIES_REMOTE: Options = &[
    ("-F", &[Other]),
    ("-i", &[Other]),
    ("-o", &[Setting]),
    ("-S", &[Script]),
];
const REMOTE: Options = &[
    ("-B", &[Text]),
    ("-b", &[Text]),
    ("-c", &[Text]),
    ("-D", &[Text]),
    ("-E", &[File]),
    ("-e", &[Text]),
    ("-F", &[Other]),
    ("-I", &[Other]),
    ("-i", &[Other]),
    ("-J", &[Text]),
    ("-L", &[Text]),
    ("-l", &[Text]),
    ("-m", &[Text]),
    ("-O", &[Text]),
    ("-o", &[Setting]),
    ("-p", &[Text]),
    ("-Q", &[Text]),
    ("-R", &[Text]),
    ("-S", &[Other]),
    ("-W", &[Text]),
    ("-w", &[Text]),
];
/// The packages that `npx` and its relatives load, and texts that they run.
const PACKAGES: Options = &[
    ("-p", &[Text]),
    ("--package", &[Text]),
    ("-c", &[Script]),
    ("--call", &[Script]),
    ("--python", &[Text]),
    ("--with", &[Text]),
    ("--extra", &[Text]),
    ("--group", &[Text]),
];

/// Programs and words of a shell in front of a command: the options that take
/// a value, the other options, and whether one word of their own comes first.
type Starter = (&'static [&'static str], Options, &'static str, bool);
const STARTERS: &[Starter] = &[
    (
        &[
            "!",
            "{",
            "}",
            "builtin",
            "coproc",
            "do",
            "elif",
            "else",
            "if",
            "nocorrect",
            "noglob",
            "nohup",
            "then",
            "until",
            "while",
        ],
        &[],
        "",
        false,
    ),
    (&["command"], &[], "-p -v -V", false),
    (&["exec"], &[("-a", &[Text])], "-c -l", false),
    (
        &["arch"],
        &[("-arch", &[Text]), ("-d", &[Text]), ("-e", &[Setting])],
        "-arm64 -arm64e -x86_64 -32 -64 -c -h",
        false,
    ),
    (
        &["caffeinate"],
        &[("-t", &[Text]), ("-w", &[Text])],
        "-d -i -m -s -u",
        false,
    ),
    (&["chronic", "cross-env", "unbuffer"], &[], "", false),
    (&["chroot"], &[("-u", &[Text]), ("-g", &[Text])], "", true),
    (
        &["env"],
        &[
            ("-S", &[Script]),
            ("--split-string", &[Script]),
            ("-u", &[Text]),
            ("--unset", &[Text]),
            ("-C", &[Other]),
            ("--chdir", &[Other]),
            ("-P", &[Other]),
        ],
        "- -i -0 -v --ignore-environment --null",
        false,
    ),
    (
        &["flock"],
        &[("-c", &[Script]), ("-w", &[Text]), ("-E", &[Text])],
        "-n -x -s -u",
        true,
    ),
    (
        &["gtimeout", "timeout"],
        &[
            ("-k", &[Text]),
            ("--kill-after", &[Text]),
            ("-s", &[Text]),
            ("--signal", &[Text]),
        ],
        "-v --verbose --foreground --preserve-status",
        true,
    ),
    (
        &["ionice"],
        &[("-c", &[Text]), ("-n", &[Text]), ("-p", &[Text])],
        "-t",
        false,
    ),
    (&["nice"], &[("-n", &[Text])], "", false),
    (
        &["bunx", "npx", "pnpx", "uvx"],
        PACKAGES,
        "-y --yes --no --no-install -q --quiet --bun --offline --prefer-offline --prefer-online",
        false,
    ),
    (
        &["script"],
        &[("-c", &[Script]), ("-t", &[Text]), ("-T", &[Text])],
        "-a -e -f -k -p -q -r",
        true,
    ),
    (&["setsid"], &[], "-c -f -w --ctty --fork --wait", false),
    (
        &["stdbuf"],
        &[("-e", &[Text]), ("-i", &[Text]), ("-o", &[Text])],
        "",
        false,
    ),
    (
        &["taskpolicy"],
        &[
            ("-c", &[Text]),
            ("-d", &[Text]),
            ("-g", &[Text]),
            ("-l", &[Text]),
            ("-p", &[Text]),
            ("-t", &[Text]),
        ],
        "-a -b -B -s",
        false,
    ),
    (
        &["gtime", "time"],
        &[("-f", &[Text]), ("-o", &[File])],
        "-a -h -l -p -v",
        false,
    ),
    (
        &["xargs"],
        &[
            ("-a", &[File]),
            ("--arg-file", &[File]),
            ("-d", &[Text]),
            ("-E", &[Text]),
            ("-I", &[Text]),
            ("-J", &[Text]),
            ("-L", &[Text]),
            ("-n", &[Text]),
            ("-P", &[Text]),
            ("-R", &[Text]),
            ("-S", &[Text]),
            ("-s", &[Text]),
        ],
        "-0 -o -p -r -t -x --null --no-run-if-empty",
        false,
    ),
];
/// Programs with an action behind which a command follows.
const ACTIONS: &[(&str, &[&str])] = &[
    ("bun", &["x"]),
    ("bundle", &["exec"]),
    ("npm", &["exec", "x"]),
    ("pdm", &["run"]),
    ("pipenv", &["run"]),
    ("pipx", &["run"]),
    ("pnpm", &["dlx", "exec"]),
    ("poetry", &["run"]),
    ("uv", &["run"]),
    ("yarn", &["dlx", "exec"]),
];

pub(super) const SHELLS: &[&str] = &["bash", "dash", "fish", "ksh", "sh", "zsh"];
/// Programs that show, copy or change the files that they name.
pub(super) const COPIES: &[&str] = &[
    "base64", "bat", "bzip2", "cat", "column", "cp", "cut", "dd", "diff", "fold", "gzip", "head",
    "hexdump", "install", "less", "ln", "more", "mv", "nl", "od", "paste", "pbcopy", "rev", "rm",
    "shasum", "split", "strings", "tac", "tail", "tee", "tr", "uniq", "wc", "xxd", "xz", "zip",
    "zstd",
];
/// Programs that only tell something about a file.
const TELLS: &[&str] = &["[", "[[", "case", "ls", "mkdir", "stat", "test", "touch"];
/// Programs for which the name of another program is only a name.
const NAMES: &[&str] = &[
    ".",
    "apk",
    "apt",
    "apt-get",
    "brew",
    "cd",
    "dnf",
    "done",
    "esac",
    "exit",
    "fi",
    "for",
    "gem",
    "hash",
    "help",
    "kill",
    "killall",
    "lsof",
    "man",
    "mapfile",
    "pgrep",
    "pip",
    "pip3",
    "pkill",
    "ps",
    "read",
    "readarray",
    "return",
    "select",
    "set",
    "shift",
    "source",
    "type",
    "unset",
    "wait",
    "whereis",
    "which",
];
/// Programs that give a variable its value.
pub(super) const DECLARE: &[&str] = &["declare", "export", "local", "readonly", "typeset"];
/// Actions of a package manager that hand no words to a program of the user.
const PACKAGE_ACTIONS: &[&str] = &[
    "add",
    "bench",
    "build",
    "check",
    "ci",
    "clippy",
    "doc",
    "fmt",
    "i",
    "info",
    "install",
    "list",
    "ls",
    "metadata",
    "outdated",
    "remove",
    "t",
    "test",
    "tree",
    "uninstall",
    "update",
    "view",
    "why",
];

pub(super) fn is_python(name: &str) -> bool {
    let version = name.strip_prefix("python");
    version.is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

fn is_javascript(name: &str) -> bool {
    matches!(name, "deno" | "node" | "nodejs" | "ts-node" | "tsx")
}

/// The language of a program that runs code from its words or its input.
pub(super) fn language(name: &str) -> Option<Language> {
    match name {
        _ if is_javascript(name) || name == "bun" => Some(Language::Script),
        "lua" | "osascript" | "perl" | "php" | "rscript" | "ruby" => Some(Language::General),
        _ => is_python(name).then_some(Language::Python),
    }
}

/// Programs that treat what they read as text and never as names.
pub(super) fn is_text_tool(name: &str) -> bool {
    COPIES.contains(&name)
        || TELLS.contains(&name)
        || matches!(
            name,
            "ag" | "awk"
                | "echo"
                | "egrep"
                | "fgrep"
                | "find"
                | "gawk"
                | "git"
                | "grep"
                | "gsed"
                | "jq"
                | "printf"
                | "rg"
                | "sed"
                | "sort"
                | "yq"
        )
}

/// Programs that take what they read for names or for commands.
pub(super) fn takes_names(name: &str) -> bool {
    SHELLS.contains(&name)
        || matches!(name, "parallel" | "read" | "mapfile" | "readarray")
        || STARTERS.iter().any(|(names, ..)| names.contains(&name))
}

/// Programs with rules of their own, whoever starts them.
pub(super) fn is_guarded(name: &str) -> bool {
    SHELLS.contains(&name)
        || language(name).is_some()
        || matches!(
            name,
            "chmod"
                | "dd"
                | "diskutil"
                | "doas"
                | "eval"
                | "fdisk"
                | "gh"
                | "git"
                | "halt"
                | "poweroff"
                | "reboot"
                | "rm"
                | "security"
                | "shutdown"
                | "ssh"
                | "su"
                | "sudo"
        )
        || name.starts_with("mkfs")
}

/// Whether a text that begins with this word is likely a command.
pub(super) fn starts_a_command(name: &str) -> bool {
    let known = matches!(
        name,
        "cargo" | "cd" | "curl" | "docker" | "make" | "npm" | "pnpm" | "source" | "wget" | "yarn"
    );
    known || is_guarded(name) || is_text_tool(name) || takes_names(name)
}

const EVERY_WORD: Program = Program::new(&[], Other);
/// For programs that build or load everything once more with this option. With
/// others it can mean that nothing is asked before data is lost.
const FORCE: &str = "--force";

pub(super) fn of(name: &str, args: &[&str]) -> Program {
    let starter = STARTERS.iter().find(|(names, ..)| names.contains(&name));
    if let Some((_, options, flags, own)) = starter {
        return Program::before_a_command(options, flags, *own);
    }
    let operand = args.iter().find(|arg| !arg.starts_with('-'));
    let mut actions = ACTIONS.iter();
    if actions.any(|(other, all)| *other == name && operand.is_some_and(|a| all.contains(a))) {
        return Program::before_a_command(PACKAGES, "-y --yes --no -s --silent -q -r", true);
    }
    let new = Program::new;
    match name {
        "echo" | "printf" => new(&[], Text),
        "ls" | "stat" | "test" | "touch" | "mkdir" | "[" | "[[" | "case" => new(&[], Name),
        "egrep" | "fgrep" | "grep" | "zgrep" => {
            new(SEARCH, File).with_pattern().letters(SEARCH_LETTERS)
        }
        "ag" | "rg" => {
            let search = new(SEARCH, File).more(RIPGREP);
            search.with_pattern().letters(SEARCH_LETTERS)
        }
        "gsed" | "sed" => new(SED_OPTIONS, File)
            .first(SED, &["-e", "--expression", "-f", "--file"])
            .letters("aEnrsuz"),
        "awk" | "gawk" | "mawk" | "nawk" => {
            new(AWK_OPTIONS, File).first(AWK, &["-f", "--file", "-E", "-e", "--source"])
        }
        "jq" | "yq" => new(FILTER_OPTIONS, File)
            .first(FILTER, &["-f", "--from-file"])
            .letters("acCejMnrRsS"),
        _ if SHELLS.contains(&name) => new(SHELL, Other).letters(SHELL_LETTERS).script(),
        _ if is_python(name) => {
            let tests = args.contains(&"pytest");
            let program = new(PYTHON, Other).more(if tests { TEST_NAMES } else { &[] });
            program.letters(PYTHON_LETTERS).script()
        }
        // `deno eval` takes its code as a word.
        "deno" if operand == Some(&"eval") => {
            new(JAVASCRIPT, Code(Language::Script)).first(Other, &[])
        }
        _ if is_javascript(name) => new(JAVASCRIPT, Other).more(NODE_TESTS).script(),
        "php" => new(PHP, Other).script(),
        "lua" | "osascript" => new(OTHER_CODE, Other).more(LIBRARY).script(),
        _ if language(name).is_some_and(|l| l == Language::General) => {
            new(OTHER_CODE, Other).letters(PERL_LETTERS).script()
        }
        "bun" | "cargo" | "npm" | "pnpm" | "yarn" => {
            let options = if name == "bun" { JAVASCRIPT } else { &[] };
            let known = operand.is_some_and(|action| PACKAGE_ACTIONS.contains(action));
            // `npm` keeps every option in front of `--` for itself.
            let flags = if known || name == "npm" { FORCE } else { "" };
            // `npm test` and `npm run test:unit`
            let mut actions = args.iter().filter(|arg| !arg.starts_with('-')).take(2);
            let tests = actions.any(|action| *action == "t" || action.starts_with("test"));
            let program = new(options, Other).more(if tests { TEST_NAMES } else { &[] });
            let program = Program {
                hands_on: true,
                flags,
                ..program
            };
            if known {
                program
            } else {
                program.later(Later::ForScript)
            }
        }
        "docker" | "kubectl" | "podman" => {
            let removes = matches!(operand, Some(&("container" | "image" | "rm" | "rmi")));
            let runs = args.iter().any(|a| matches!(*a, "exec" | "run"));
            Program {
                flags: if removes { FORCE } else { "" },
                later: if runs { Later::Runs } else { Later::Nothing },
                ..EVERY_WORD
            }
        }
        "jest" | "mocha" | "playwright" | "pytest" | "vitest" => {
            let program = new(TEST_NAMES, Other).letters("lqsvx");
            Program {
                flags: FORCE,
                ..program
            }
        }
        "tsc" | "turbo" | "vite" => Program {
            flags: FORCE,
            ..EVERY_WORD.strange()
        },
        "curl" | "http" | "wget" => new(SENDS, File).letters("afgGiIkLNOqsSv#0123456"),
        "rsync" | "tar" => new(PACKS, File).letters(PACK_LETTERS),
        "sort" => new(SORTS, File).letters("bcCdfghiMmnrRsuVz"),
        "gh" => new(GITHUB, File),
        "gmake" | "make" => {
            let program = new(MAKE, Setting).letters("BdeikLnpqrsStvw");
            program.later(Later::ForScript)
        }
        "alias" => new(&[], Setting),
        _ if DECLARE.contains(&name) => new(&[], Value),
        "ssh" => new(REMOTE, Joined)
            .first(Other, &[])
            .letters("46AaCfGgKkMNnqsTtVvXxYy"),
        "eval" => new(&[], Joined),
        "watch" => new(&[("-n", &[Text]), ("--interval", &[Text])], Joined).letters("bcdegtx"),
        "trap" => new(&[], Text).first(Script, &[]),
        "scp" | "sftp" => new(COPIES_REMOTE, File),
        "open" => new(&[], File),
        _ if COPIES.contains(&name) => new(&[], File),
        _ if NAMES.contains(&name) => EVERY_WORD,
        _ => EVERY_WORD.strange(),
    }
}

impl Program {
    pub(super) const fn new(options: Options, rest: Role) -> Self {
        Self {
            options,
            more: &[],
            flags: "",
            letters: "",
            hands_on: false,
            runs_a_script: false,
            first: None,
            rest,
            later: Later::Nothing,
        }
    }

    pub(super) const fn before_a_command(options: Options, flags: &'static str, own: bool) -> Self {
        Self {
            flags,
            first: if own { Some((Other, &[])) } else { None },
            ..Self::new(options, Command)
        }
    }

    pub(super) const fn more(self, more: Options) -> Self {
        Self { more, ..self }
    }

    pub(super) const fn first(self, role: Role, given_by: &'static [&'static str]) -> Self {
        Self {
            first: Some((role, given_by)),
            ..self
        }
    }

    pub(super) const fn letters(self, letters: &'static str) -> Self {
        Self { letters, ..self }
    }

    pub(super) const fn with_pattern(self) -> Self {
        self.first(Text, PATTERN)
    }

    const fn later(self, later: Later) -> Self {
        Self { later, ..self }
    }

    const fn strange(self) -> Self {
        self.later(Later::Perhaps)
    }

    const fn script(self) -> Self {
        let runs_a_script = true;
        Self {
            runs_a_script,
            ..self.later(Later::ForScript)
        }
    }

    fn values(&self, option: &str) -> Option<&'static [Role]> {
        let mut all = self.options.iter().chain(self.more);
        all.find(|(name, _)| *name == option)
            .map(|(_, roles)| *roles)
    }

    /// One role for each word, in the same order.
    pub(super) fn roles<'a>(&self, args: &[&'a str]) -> Vec<Taken<'a>> {
        let mut taken: Vec<Taken> = Vec::with_capacity(args.len());
        // Whether an option has given what the first word is for otherwise.
        let mut first = self.first;
        let mut options = true;
        let mut own = true;
        let word = |role, text| Taken {
            role,
            text,
            operand: false,
        };
        while let Some(text) = args.get(taken.len()).copied() {
            let role = first.map_or(self.rest, |(role, _)| role);
            if !options || !text.starts_with('-') || text == "-" && self.rest != Command {
                if matches!(role, Command | Joined) {
                    taken.extend(args[taken.len()..].iter().map(|text| word(role, text)));
                    break;
                }
                let operand = true;
                taken.push(Taken {
                    operand,
                    ..word(role, text)
                });
                first = None;
                options &= !self.runs_a_script;
                continue;
            }
            if text == "--" {
                options = self.hands_on;
                own = false;
                taken.push(word(Text, text));
                continue;
            }
            let option = self.option(text).filter(|_| !self.is_flag(text));
            let Some((option, roles, attached)) = option else {
                let role = match self.without_value(text) {
                    Text if !own => self.rest,
                    role => role,
                };
                taken.push(word(role, text));
                continue;
            };
            first = first.filter(|(_, given_by)| !given_by.contains(&option.as_str()));
            let mut roles = roles.iter().copied();
            match attached {
                Some(value) => taken.push(word(roles.next().unwrap_or(Text), value)),
                None => taken.push(word(Text, text)),
            }
            for role in roles {
                let next = args.get(taken.len()).copied();
                let Some(text) = next.filter(|text| role != Ending || is_ending(text)) else {
                    break;
                };
                taken.push(word(role, text));
            }
        }
        // `grep x -e y` has its pattern only behind the first word.
        if let Some((role, given_by)) = self.first {
            let given = args.iter().any(|arg| {
                let option = self.option(arg).map(|(option, ..)| option);
                option.is_some_and(|option| given_by.contains(&option.as_str()))
            });
            for taken in taken
                .iter_mut()
                .filter(|t| given && t.operand && t.role == role)
            {
                taken.role = self.rest;
            }
        }
        taken
    }

    fn is_flag(&self, text: &str) -> bool {
        self.flags.split(' ').any(|flag| flag == text)
    }

    /// The role of an option that takes no value.
    fn without_value(&self, text: &str) -> Role {
        let number = text[1..].parse::<u32>().is_ok();
        let mut letters = text[1..].chars();
        match self.rest {
            _ if self.is_flag(text) => Text,
            Command if number => Text,
            Command if letters.all(|letter| self.is_flag(&format!("-{letter}"))) => Text,
            Command => Role::Unclear,
            Joined => Other,
            rest => rest,
        }
    }

    /// The option of this word that takes a value, and the value if it is a
    /// part of the word: `--name=value`, `-Xvalue`, or the `X` of `-abX`.
    fn option<'a>(&self, text: &'a str) -> Option<(String, &'static [Role], Option<&'a str>)> {
        let (name, value) = match text.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (text, None),
        };
        if let Some(roles) = self.values(name) {
            return Some((name.to_owned(), roles, value));
        }
        if text.starts_with("--") || !text.starts_with('-') {
            return None;
        }
        for (at, letter) in text.char_indices().skip(1) {
            let option = format!("-{letter}");
            if let Some(roles) = self.values(&option) {
                let rest = &text[at + letter.len_utf8()..];
                return Some((option, roles, (!rest.is_empty()).then_some(rest)));
            }
            // Behind an unknown letter everything can be its value.
            if !self.letters.contains(letter) && !self.is_flag(&option) {
                return None;
            }
        }
        None
    }
}

fn is_ending(text: &str) -> bool {
    text.is_empty() || text.starts_with('.') && places::named_in(text).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(name: &str, args: &str) -> String {
        let args: Vec<_> = args.split(' ').collect();
        let taken = of(name, &args).roles(&args);
        assert_eq!(taken.len(), args.len(), "{name} {args:?}");
        let sign = |role| match role {
            Text => "t",
            Name => "N",
            File => "F",
            Choice => "C",
            Ending => "E",
            Other => "o",
            Role::Unclear => "?",
            Setting => "=",
            Value => "v",
            Script => "S",
            ForEach => "P",
            Joined => "J",
            Command => "X",
            Code(_) => "c",
        };
        taken.iter().map(|taken| sign(taken.role)).collect()
    }

    #[test]
    fn every_word_has_its_role() {
        for (name, args, roles) in [
            ("grep", "-rn x src", "FtF"),
            ("grep", "-e x src", "ttF"),
            ("grep", "x src -e y", "FFtt"),
            ("grep", "-A 3 x src", "tttF"),
            ("grep", "-rnf x src", "tFF"),
            ("grep", "-fx src", "FF"),
            ("grep", "-- -x src", "ttF"),
            ("rg", "x -g !y --pre z", "ttCtP"),
            ("rg", "--glob=y x src", "CtF"),
            ("sed", "-i x y", "tcF"),
            ("sed", "-i .b x y", "tEcF"),
            ("sed", "-i .env", "tc"),
            ("sed", "-ne x y", "tcF"),
            ("awk", "-F: x y", "tcF"),
            ("jq", "--arg a b . y", "tttcF"),
            ("node", "-pe x y", "tco"),
            ("node", "--eval=x", "c"),
            ("python3.12", "-Ic x y", "tco"),
            ("perl", "-ne x y", "tco"),
            ("bash", "-lc x y", "tSo"),
            ("curl", "--key x -d @y", "toFF"),
            ("tar", "--to-command=x", "S"),
            ("echo", "-n x", "tt"),
            ("ls", "-la x", "NN"),
            ("anything", "-x y", "oo"),
            ("timeout", "-k 5 10 x -y", "ttoXX"),
            ("env", "-i A=1 x -y", "tXXX"),
            ("env", "-vS x", "tS"),
            ("env", "--split-string=x", "S"),
            ("env", "--strange x", "?X"),
            ("nice", "-5 x", "tX"),
            ("xargs", "-0 -n1 -I {} x {}", "ttttXX"),
            ("npx", "--yes -c x", "ttS"),
            ("npm", "exec -- x -y", "otXX"),
            ("npm", "run x", "oo"),
            ("ssh", "-i x host a b", "tooJJ"),
            ("script", "-q x y z", "toXX"),
        ] {
            assert_eq!(seen(name, args), roles, "{name} {args}");
        }
    }
}
