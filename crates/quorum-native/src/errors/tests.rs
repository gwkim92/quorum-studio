use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// Signals between parts of the host, and answers that only a terminal prints.
const INTERNAL: &[&str] = &[
    "ACCEPT",
    "APPROVED_CONTINUATION",
    "BIND",
    "CANCELLED",
    "CHANGED",
    "ENOENT",
    "HANDOFF_INTERRUPTED",
    "NATIVE_ONLY",
    "NEW_DIRECTORY_REQUIRED",
    "NO_SCRIPT",
    "RESTORED",
    "RESUME_SILENT",
    "RETRY_UNSENT",
    "SIGNAL",
];
const TERMINAL_ONLY: &[&str] = &["main.rs", "installed", "review_cli.rs"];

fn sources(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if TERMINAL_ONLY.iter().any(|skip| name.starts_with(skip)) || name.ends_with("tests.rs") {
            continue;
        }
        if path.is_dir() {
            sources(&path, out);
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

fn is_code(word: &str) -> bool {
    word.len() > 1
        && word.starts_with(|c: char| c.is_ascii_uppercase())
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn literals(source: &str) -> impl Iterator<Item = &str> {
    source
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|word| is_code(word))
}

/// The text up to the parenthesis that closes the one before it.
fn argument(source: &str) -> &str {
    let (mut depth, mut quoted, mut escaped) = (1, false, false);
    for (at, c) in source.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            _ => (),
        }
        if depth == 0 {
            return &source[..at];
        }
    }
    source
}

fn constants(source: &str) -> impl Iterator<Item = (&str, &str)> {
    source.split("const ").skip(1).filter_map(|rest| {
        let (name, rest) = rest.split_once(": &str = \"")?;
        let (value, _) = rest.split_once('"')?;
        (is_code(name) && is_code(value)).then_some((name, value))
    })
}

/// The codes of each file. A module can name a code for the files below it, so
/// a name stands for every code that any file gives it.
fn raised<'a>(files: &[&'a str]) -> Vec<BTreeSet<&'a str>> {
    let names = files.iter().flat_map(|source| constants(source)).collect();
    files
        .iter()
        .map(|source| raised_with(source, &names))
        .collect()
}

fn raised_with<'a>(source: &'a str, names: &BTreeSet<(&str, &'a str)>) -> BTreeSet<&'a str> {
    [
        "Err(",
        "ok_or(",
        "ok_or_else(",
        "map_err(",
        "fail(",
        "[\"error\"] = json!(",
    ]
    .iter()
    .flat_map(|opener| source.split(opener).skip(1))
    .map(argument)
    .flat_map(|raised| {
        let named = raised
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .flat_map(|word| names.iter().filter(move |(name, _)| *name == word))
            .map(|(_, code)| *code);
        literals(raised).chain(named)
    })
    .collect()
}

/// A file without the tests written into it. Many files only name their test
/// modules at the top, and everything after such a line still counts.
fn shipped(source: &str) -> &str {
    let tests = source.match_indices("#[cfg(test)]\nmod ").find(|(at, _)| {
        let module = source[*at..].lines().nth(1);
        module.is_some_and(|line| line.ends_with('{'))
    });
    tests.map_or(source, |(at, _)| &source[..at])
}

#[test]
fn every_code_raised_by_the_host_has_a_sentence() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    let texts: Vec<_> = files
        .iter()
        .map(|p| fs::read_to_string(p).unwrap())
        .collect();
    let texts: Vec<_> = texts.iter().map(|text| shipped(text)).collect();
    let mut missing = BTreeMap::<&str, Vec<&Path>>::new();
    let mut count = 0;
    for (path, codes) in files.iter().zip(raised(&texts)) {
        count += codes.len();
        for code in codes {
            if known(code).is_none() && !INTERNAL.contains(&code) {
                let file = path.strip_prefix(&root).unwrap();
                missing.entry(code).or_default().push(file);
            }
        }
    }
    assert!(count > 500, "the scan found only {count} raised codes");
    assert!(missing.is_empty(), "codes without a sentence: {missing:#?}");
}

#[test]
fn the_scan_sees_literals_constants_answers_and_stored_errors() {
    let source = r#"
        const INVALID: &str = "NAMED_CODE";
        fn a() -> Result<()> { b().map_err(|_| "FIRST_CODE")?; c().ok_or(INVALID)?; "HEAD"; }
        fn d() -> Result<()> { Err(match e { ")" => "SECOND_CODE", _ => f("x(") }) }
        fn g() -> Reply { fail("ANSWERED_CODE") }
        run["error"] = json!("STORED_CODE");
    "#;
    let found = [
        "ANSWERED_CODE",
        "FIRST_CODE",
        "NAMED_CODE",
        "SECOND_CODE",
        "STORED_CODE",
    ];
    assert_eq!(raised(&[source]), [found.into()]);
}

#[test]
fn the_scan_sees_a_code_that_another_file_names() {
    let above = "const SHARED: &str = \"SHARED_CODE\";";
    let below = "fn a() -> Result<()> { Err(SHARED) }";
    assert_eq!(raised(&[above, below]), [[].into(), ["SHARED_CODE"].into()]);
}

#[test]
fn the_scan_reads_on_after_the_name_of_a_test_module() {
    let named = "#[cfg(test)]\nmod tests;\nfn a() { Err(\"LATER_CODE\") }\n";
    let written = "#[cfg(test)]\nmod more {\nfn b() { Err(\"TEST_CODE\") }\n}\n";
    let source = format!("{named}{written}");
    assert_eq!(raised(&[shipped(&source)]), [["LATER_CODE"].into()]);
}

#[test]
fn a_sentence_is_unique_polite_and_free_of_codes() {
    // `refusal.rs` speaks for its own codes and tests them itself.
    let own = |code: &&str| crate::refusal::text(code).is_none();
    for code in literals(include_str!("../errors.rs")).filter(own) {
        let rows = AREAS
            .iter()
            .filter_map(|area| area(code))
            .collect::<Vec<_>>();
        let [text] = rows[..] else {
            panic!("{code} needs exactly one sentence: {rows:?}");
        };
        assert!(
            text.ends_with("세요.") || text.ends_with("니다."),
            "{code}: {text}"
        );
        assert!(text.chars().count() <= 90, "{code}: {text}");
        assert!(!text.contains("참여자"), "{code}: {text}");
        assert!(
            !text
                .split(' ')
                .any(|word| word.contains('_') && is_code(word)),
            "{code}: {text}"
        );
    }
}

#[test]
fn causes_with_different_ways_out_do_not_share_a_sentence() {
    for (one, other) in [
        ("BUSY", "STALE_RUN"),
        ("BUSY", "PENDING_DEPENDENCIES"),
        ("TERMINAL_BLOCKED", "PERMISSION_REQUIRED"),
        ("TERMINAL_BLOCKED", "FORBIDDEN"),
        ("CUSTOM_NAME", "CUSTOM_PROGRAM"),
    ] {
        assert_ne!(text(one), text(other));
    }
}

#[test]
fn an_agent_is_told_to_go_another_way_and_not_to_allow_something() {
    for code in [
        "PERMISSION_REQUIRED",
        "TERMINAL_BLOCKED",
        "WORKSPACE_COMMAND_BLOCKED",
    ] {
        assert_ne!(for_agent(code), UNKNOWN, "{code}");
        assert!(!for_agent(code).contains("허용한 뒤"), "{code}");
    }
    assert_eq!(for_agent("BROWSER_URL"), text("BROWSER_URL"));
    // The user reads about the open card, the agent about the end of its step.
    assert!(for_agent("APPROVAL_EXPIRED").contains("답하지 않아"));
}

#[test]
fn an_unknown_code_is_answered_with_a_sentence() {
    assert_eq!(text("SOMETHING_NEW"), UNKNOWN);
    assert_eq!(status("SOMETHING_NEW"), 400);
    assert_eq!(of_run("SOMETHING_NEW"), ("unknown", UNFINISHED));
}

#[test]
fn a_run_that_may_not_edit_asks_for_a_permission() {
    for code in ["EDIT_DISABLED", "PERMISSION_REQUIRED", "RETRY_GRANT"] {
        assert_eq!(of_run(code).0, "permission", "{code}");
    }
    // The same code answers a retry whose permission was never switched on.
    assert!(text("RETRY_GRANT").contains("꺼져 있어"));
}
