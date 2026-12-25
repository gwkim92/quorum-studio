//! A check of the host runs in an empty home folder and without the settings of
//! the user's own terminal. What it printed shows if it missed one of them.
use std::path::Path;

const UNSET: [&str; 4] = ["not set", "unset", "must be set", "unbound variable"];
const ENVIRONMENT: [&str; 6] = [
    "environment variable",
    "env var",
    "process.env",
    "os.environ",
    "환경 변수",
    "환경변수",
];
const ABSENT: [&str; 7] = [
    "missing",
    "required",
    "undefined",
    "not found",
    "invalid",
    "없",
    "필요",
];
// A project installs none of these.
const TOOLS: &[&str] = &[
    "bun", "cargo", "cc", "clang", "cmake", "composer", "deno", "docker", "dotnet", "gcc", "git",
    "go", "gradle", "java", "just", "make", "mvn", "node", "npm", "npx", "php", "pip", "pip3",
    "pnpm", "python", "python3", "ruby", "rustc", "swift", "uv", "yarn",
];
const NOT_FOUND: &str = " 프로그램을 찾을 수 없습니다. ";
const UNNAMED: &str = "필요한";
const MORE: &str = " 외 ";
const INSTALLED: &str = "설치되어 있는지 확인해 주세요.";
const EITHER: &str = "컴퓨터나 프로젝트에";
const BOTH: &str = "컴퓨터와 프로젝트에";
const PROJECT: &str = "프로젝트에";
/// Why something can be missing in a private copy of the project.
pub(crate) const NOT_COPIED: &str = "Git에 올리지 않는 파일이 작업 사본에 없어서일 수 있습니다.";
const SHOWN: usize = 3;
const NAME_CHARS: usize = 60;

/// What everybody reads about programs that are not there. Without a name nobody
/// knows who should have brought them.
pub(crate) fn no_program(names: &[String]) -> String {
    let tool = |name: &String| TOOLS.contains(&name.as_str());
    let place = match names {
        [] => EITHER,
        names if names.iter().all(tool) => "컴퓨터에",
        names if names.iter().any(tool) => BOTH,
        _ => PROJECT,
    };
    let which = match names {
        [] => UNNAMED.to_owned(),
        names => listed(names.to_vec()),
    };
    format!("{which}{NOT_FOUND}{place} {INSTALLED}")
}

/// The same text about a private copy. Nobody finds out there whether the
/// project has the program.
pub(crate) fn in_copy(text: &str) -> String {
    let asks = |place| format!("{NOT_FOUND}{place} {INSTALLED}");
    let told = format!("{NOT_FOUND}{NOT_COPIED}");
    let places = [EITHER, BOTH, PROJECT].into_iter();
    places.fold(text.to_owned(), |text, place| {
        text.replace(&asks(place), &told)
    })
}

/// Whether this text names a program that is missing.
pub(crate) fn names_program(text: &str) -> bool {
    text.contains(NOT_FOUND) && !misses_unnamed(text)
}

/// Whether this text only says that some program is missing.
pub(crate) fn misses_unnamed(text: &str) -> bool {
    let named = text.split_once(NOT_FOUND);
    named.is_some_and(|(names, _)| names == UNNAMED)
}

/// The missing programs that this text names, and whether these are all of them.
pub(crate) fn programs(text: &str) -> (Vec<&str>, bool) {
    let named = text.split_once(NOT_FOUND).map_or("", |(names, _)| names);
    let (shown, all) = match named.split_once(MORE) {
        Some((shown, _)) => (shown, false),
        None => (named, true),
    };
    let names = shown.split(", ");
    let names = names.filter(|name| !["", UNNAMED].contains(name));
    (names.collect(), all)
}

/// What a failed check looked for in vain, or None. A file or a program is
/// only named if it is really not there.
pub(super) fn missed(home: &Path, printed: [&str; 2]) -> Option<String> {
    let printed = printed.join("\n");
    let mut missing = Vec::new();
    let mut programs = Vec::new();
    let add = |list: &mut Vec<String>, item: String| {
        if !list.contains(&item) {
            list.push(item);
        }
    };
    for path in files(home, &printed) {
        add(&mut missing, format!("홈 폴더의 {}", short(path)));
    }
    // It names a missing make file in the same way.
    let made = !printed.contains("No rule to make target");
    for line in printed.lines() {
        for name in variables(line) {
            add(&mut missing, format!("환경 변수 {}", short(name)));
        }
        if let Some(name) = program(line, made) {
            add(&mut programs, short(name));
        }
    }
    let mut told = Vec::new();
    if !programs.is_empty() {
        told.push(no_program(&programs));
    }
    if !missing.is_empty() {
        let items = listed(missing);
        told.push(format!(
            "빈 홈 폴더와 기본 환경 변수로 실행해 실패했을 수 있습니다. 없는 항목: {items}"
        ));
    }
    let text = told.join(" ");
    (!text.is_empty() && !crate::source::contains_credential(&text)).then_some(text)
}

fn listed(mut names: Vec<String>) -> String {
    let more = names.len().saturating_sub(SHOWN);
    names.truncate(SHOWN);
    let mut text = names.join(", ");
    if more > 0 {
        text.push_str(&format!("{MORE}{more}개"));
    }
    text
}

fn short(name: &str) -> String {
    match name.char_indices().nth(NAME_CHARS) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.to_owned(),
    }
}

/// Paths below the home folder of this run. Its random name stands for nothing
/// else.
fn files<'a>(home: &'a Path, printed: &'a str) -> impl Iterator<Item = &'a str> {
    let name = home.file_name().and_then(|name| name.to_str());
    let folder = format!("{}/", name.unwrap_or("/"));
    let places: Vec<_> = printed.match_indices(&folder).map(|(at, _)| at).collect();
    places.into_iter().filter_map(move |at| {
        let ends = |c: char| c.is_whitespace() || "'\"`".contains(c);
        let start = printed[..at].rfind(ends)?;
        let rest = &printed[at + folder.len()..];
        // Only quotes tell where a name with spaces ends.
        let end = match printed[start..].chars().next()? {
            space if space.is_whitespace() => rest.find(|c| ends(c) || ",;:()<>".contains(c)),
            quote => rest.find([quote, ':', '\n']),
        };
        let path = rest[..end.unwrap_or(rest.len())].trim_end_matches(['.', '/']);
        let missing = !path.is_empty() && !path.contains("..") && !home.join(path).exists();
        missing.then_some(path)
    })
}

/// The variables that this line calls missing.
fn variables(line: &str) -> impl Iterator<Item = &str> {
    let text = line.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| text.contains(word));
    let missing = says(&UNSET) || says(&ENVIRONMENT) && says(&ABSENT);
    let names = line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    names.filter(move |name| {
        missing
            && name.contains('_')
            && name.starts_with(|c: char| c.is_ascii_uppercase())
            && !name.contains(|c: char| c.is_ascii_lowercase())
    })
}

/// The program that this line calls missing.
fn program(line: &str, made: bool) -> Option<&str> {
    let after = |sign: &str| line.split_once(sign).map(|(_, rest)| rest);
    let make = line.strip_prefix("make: ").filter(|_| made);
    let make = make.and_then(|rest| rest.strip_suffix(": No such file or directory"));
    let name = if let Some(name) = make {
        name
    } else if let Some(rest) = after("spawn ").or_else(|| after("spawnSync ")) {
        rest.split_once(" ENOENT")?.0
    } else if let Some(rest) = after("exec: \"") {
        rest.split_once("\": executable file not found")?.0
    } else if let Some(rest) = after("command not found: ") {
        rest.split_whitespace().next()?
    } else {
        // sh: 1: docker: not found
        let ends = [": command not found", ": not found"];
        let said = ends.iter().find_map(|end| line.split_once(end))?.0;
        said.contains("sh: ").then(|| said.rsplit(' ').next())??
    };
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
    (plain && crate::tools::locate(name).is_err()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(printed: &str) -> Option<String> {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".npm/_logs")).unwrap();
        std::fs::write(home.path().join(".npm/_logs/debug.log"), "").unwrap();
        let path = home.path().to_str().unwrap();
        missed(home.path(), [&printed.replace("~", path), ""])
    }

    fn told(printed: &str) -> Option<String> {
        let text = whole(printed)?;
        let (before, items) = text.split_once("없는 항목: ").unwrap();
        assert!(before.starts_with("빈 홈 폴더"), "{text}");
        Some(items.to_owned())
    }

    #[test]
    fn a_failed_check_names_what_it_missed() {
        for (printed, items) in [
            (
                "error: \"ENOENT: no such file or directory, open '~/.cache/tool/data.txt'\"",
                "홈 폴더의 .cache/tool/data.txt",
            ),
            (
                "We expected it to be installed here: ~/Library/Caches/Cypress/13/Cypress.app.\n",
                "홈 폴더의 Library/Caches/Cypress/13/Cypress.app",
            ),
            (
                "open \"~/Library/Application Support/shop/key\": no such file",
                "홈 폴더의 Library/Application Support/shop/key",
            ),
            (
                "at load (file://~/.config/shop.mjs:12:3)\nat load (file://~/.config/shop.mjs:14:1)",
                "홈 폴더의 .config/shop.mjs",
            ),
            ("Error: DATABASE_URL is not set", "환경 변수 DATABASE_URL"),
            (
                "Missing required environment variables: SHOP_API_URL, SHOP_REGION_1",
                "환경 변수 SHOP_API_URL, 환경 변수 SHOP_REGION_1",
            ),
            (
                "error: Environment variable not found: DATABASE_URL.",
                "환경 변수 DATABASE_URL",
            ),
            (
                "./run.sh: line 3: SHOP_API_URL: unbound variable",
                "환경 변수 SHOP_API_URL",
            ),
            (
                "SHOP_API_URL 환경 변수가 필요합니다",
                "환경 변수 SHOP_API_URL",
            ),
            (
                "A_1 is not set\nA_2 is not set\nA_3 is not set\nA_4 is not set\nA_4 is not set",
                "환경 변수 A_1, 환경 변수 A_2, 환경 변수 A_3 외 1개",
            ),
        ] {
            assert_eq!(told(printed).as_deref(), Some(items), "{printed}");
        }
    }

    // Nobody can do anything about the home folder if a package is missing.
    #[test]
    fn a_missing_program_says_what_to_look_at() {
        let text =
            "shop-tool-x 프로그램을 찾을 수 없습니다. 프로젝트에 설치되어 있는지 확인해 주세요.";
        for printed in [
            "sh: shop-tool-x: command not found",
            "zsh:1: command not found: shop-tool-x",
            "/bin/sh: 1: shop-tool-x: not found",
            "error: 'spawn shop-tool-x ENOENT'",
            "Error: spawnSync shop-tool-x ENOENT",
            "exec: \"shop-tool-x\": executable file not found in $PATH",
            // make starts a plain command itself.
            "make: shop-tool-x: No such file or directory\nmake: *** [test] Error 1",
        ] {
            assert_eq!(whole(printed).as_deref(), Some(text), "{printed}");
        }
        let names = |names: &[&str]| {
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>()
        };
        for (missing, told) in [
            (
                &["cargo"][..],
                "cargo 프로그램을 찾을 수 없습니다. 컴퓨터에 설치",
            ),
            (
                &["python3", "make"],
                "python3, make 프로그램을 찾을 수 없습니다. 컴퓨터에 설치",
            ),
            (
                &["jest"],
                "jest 프로그램을 찾을 수 없습니다. 프로젝트에 설치",
            ),
            (
                &["go", "jest"],
                "go, jest 프로그램을 찾을 수 없습니다. 컴퓨터와 프로젝트에 설치",
            ),
            (
                &[],
                "필요한 프로그램을 찾을 수 없습니다. 컴퓨터나 프로젝트에 설치",
            ),
        ] {
            let text = no_program(&names(missing));
            assert!(text.starts_with(told), "{text}");
            assert!(text.ends_with("설치되어 있는지 확인해 주세요."), "{text}");
        }
        let both = whole("sh: shop-tool-x: command not found\nDATABASE_URL is not set");
        let both = both.unwrap();
        assert!(both.starts_with(text), "{both}");
        assert!(
            both.ends_with("없는 항목: 환경 변수 DATABASE_URL"),
            "{both}"
        );
    }

    // Only a tool of the computer has nothing to do with the files of a copy.
    #[test]
    fn a_private_copy_is_a_reason_for_a_missing_program_of_the_project() {
        let text =
            |names: &[&str]| no_program(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        for (names, which) in [
            (&["jest"][..], "jest"),
            (&["go", "jest"], "go, jest"),
            (&[], "필요한"),
        ] {
            let told = format!(
                "{which} 프로그램을 찾을 수 없습니다. Git에 올리지 않는 파일이 작업 사본에 없어서일 수 있습니다."
            );
            assert_eq!(in_copy(&text(names)), told);
            assert_eq!(in_copy(&told), told);
            assert_eq!(names_program(&told), !names.is_empty());
            assert_eq!(misses_unnamed(&told), names.is_empty());
        }
        assert_eq!(in_copy(&text(&["cargo"])), text(&["cargo"]));
        let both = whole("sh: shop-tool-x: command not found\nDATABASE_URL is not set").unwrap();
        let told = in_copy(&both);
        assert!(
            told.starts_with("shop-tool-x 프로그램을") && told.contains(NOT_COPIED),
            "{told}"
        );
        assert!(
            told.ends_with("환경 변수 DATABASE_URL") && !told.contains(INSTALLED),
            "{told}"
        );
        let variable = whole("DATABASE_URL is not set").unwrap();
        assert_eq!(in_copy(&variable), variable);
        assert!(!names_program(&variable) && !misses_unnamed(&variable));
    }

    #[test]
    fn the_names_of_the_programs_are_read_as_the_text_shows_them() {
        let text =
            |names: &[&str]| no_program(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        for (names, shown, all) in [
            (&[][..], &[][..], true),
            (&["jest"], &["jest"], true),
            (&["go", "jest", "c8"], &["go", "jest", "c8"], true),
            (&["go", "jest", "c8", "nyc"], &["go", "jest", "c8"], false),
        ] {
            let more = format!("{} 없는 항목: 환경 변수 A_1, 환경 변수 A_2", text(names));
            for text in [text(names), in_copy(&text(names)), more] {
                assert_eq!(programs(&text), (shown.to_vec(), all), "{text}");
            }
        }
        assert_eq!(programs(&whole("A_1 is not set").unwrap()), (vec![], true));
    }

    #[test]
    fn an_ordinary_failure_has_nothing_to_do_with_the_environment() {
        for printed in [
            "",
            "AssertionError: expected 1 to equal 2",
            "error: 'ERR_ASSERTION: USER_ID is required'",
            "ReferenceError: SHOP_LIMIT is not defined",
            "A complete log of this run can be found in: ~/.npm/_logs/debug.log",
            "ENOENT: no such file or directory, open '/work/shop/data.txt'",
            "error: 'spawn sh ENOENT'",
            "GET /cart: not found",
            "make: shop.mk: No such file or directory\nmake: *** No rule to make target `shop.mk'.  Stop.",
            "make: ./shop-tool-x: No such file or directory",
            "~/",
        ] {
            assert_eq!(whole(printed), None, "{printed}");
        }
    }
}
