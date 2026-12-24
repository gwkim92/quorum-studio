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
const SHOWN: usize = 3;
const NAME_CHARS: usize = 60;

/// What a failed check looked for in vain, or None. A file or a program is
/// only named if it is really not there.
pub(super) fn missed(home: &Path, printed: [&[u8]; 2]) -> Option<String> {
    let printed = printed.map(String::from_utf8_lossy).join("\n");
    let mut missing = Vec::new();
    let mut add = |kind: &str, name: &str| {
        let item = format!("{kind} {}", short(name));
        if !missing.contains(&item) {
            missing.push(item);
        }
    };
    for path in files(home, &printed) {
        add("홈 폴더의", path);
    }
    for line in printed.lines() {
        for name in variables(line) {
            add("환경 변수", name);
        }
        if let Some(name) = program(line) {
            add("프로그램", name);
        }
    }
    if missing.is_empty() {
        return None;
    }
    let more = missing.len().saturating_sub(SHOWN);
    missing.truncate(SHOWN);
    let mut text = missing.join(", ");
    if more > 0 {
        text.push_str(&format!(" 외 {more}개"));
    }
    let text =
        format!("빈 홈 폴더와 기본 환경 변수로 실행해 실패했을 수 있습니다. 없는 항목: {text}");
    (!crate::source::contains_credential(&text)).then_some(text)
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
fn program(line: &str) -> Option<&str> {
    let after = |sign: &str| line.split_once(sign).map(|(_, rest)| rest);
    let name = if let Some(rest) = after("spawn ").or_else(|| after("spawnSync ")) {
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

    fn told(printed: &str) -> Option<String> {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".npm/_logs")).unwrap();
        std::fs::write(home.path().join(".npm/_logs/debug.log"), "").unwrap();
        let path = home.path().to_str().unwrap();
        let text = missed(home.path(), [printed.replace("~", path).as_bytes(), b""])?;
        text.split_once("없는 항목: ")
            .map(|(_, items)| items.to_owned())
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
            ("sh: shop-tool-x: command not found", "프로그램 shop-tool-x"),
            (
                "zsh:1: command not found: shop-tool-x",
                "프로그램 shop-tool-x",
            ),
            ("/bin/sh: 1: shop-tool-x: not found", "프로그램 shop-tool-x"),
            ("error: 'spawn shop-tool-x ENOENT'", "프로그램 shop-tool-x"),
            (
                "Error: spawnSync shop-tool-x ENOENT",
                "프로그램 shop-tool-x",
            ),
            (
                "exec: \"shop-tool-x\": executable file not found in $PATH",
                "프로그램 shop-tool-x",
            ),
            (
                "A_1 is not set\nA_2 is not set\nA_3 is not set\nA_4 is not set\nA_4 is not set",
                "환경 변수 A_1, 환경 변수 A_2, 환경 변수 A_3 외 1개",
            ),
        ] {
            assert_eq!(told(printed).as_deref(), Some(items), "{printed}");
        }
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
            "~/",
        ] {
            assert_eq!(told(printed), None, "{printed}");
        }
    }
}
