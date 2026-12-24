//! What the user said about the tests. A failure that somebody wants to see
//! fixed is part of the work. A wrong guess only makes the run stricter.
use super::*;

const CHECKS: &[&str] = &[
    "테스트",
    "검사",
    "빌드",
    "test",
    "tests",
    "testing",
    "spec",
    "specs",
    "suite",
    "ci",
    "build",
    "lint",
];
const RESULTS: &[&str] = &[
    "실패", "통과", "깨진", "깨지", "깨져", "깨졌", "fail", "fails", "failed", "failing",
    "failure", "failures", "broken", "pass", "passes", "passed", "passing", "green", "red",
];
const REPAIRS: &[&str] = &["고쳐", "고치", "수정", "해결", "fix", "repair"];
const OMISSIONS: &[&str] = &["건너뛰", "건너뛴", "스킵", "skip", "skipped", "skips"];
const REMOVALS: &[&str] = &[
    "삭제", "제거", "지우", "지워", "없애", "delete", "deletes", "remove", "removes", "drop",
];
// The words for the tests of a project and for what starts them.
const TESTS: &[&str] = &[
    "테스트",
    "스크립트",
    "test",
    "tests",
    "script",
    "scripts",
    "lint",
];
// Behind a Korean verb and in front of an English one: this must not happen.
const FORBID_BEHIND: &[&str] = &["마세", "마요", "말고", "말아", "말라", "않", "금지"];
const FORBID_BEFORE: &[&str] = &["not", "don", "never", "without"];
// The user knows about it and wants it to stay as it is.
const IGNORED: &[&str] = &[
    "무시",
    "그대로",
    "제외",
    "상관없",
    "무관",
    "말고",
    "ignore",
    "except",
    "unrelated",
    "leave",
];

const CONTINUED: &[&str] = &[
    "이어서",
    "계속",
    "마저",
    "다시",
    "continue",
    "resume",
    "again",
    "retry",
];

#[derive(Default)]
pub(in super::super) struct Wish {
    text: String,
    /// The user only wants the rest of the last request.
    pub(super) continues: bool,
    /// The tests have to pass.
    pub(super) passing: bool,
    /// The skipped tests have to run.
    pub(super) running: bool,
    /// Something has to go, and its tests go with it.
    pub(super) removing: bool,
    /// The tests themselves have to go, or the script that starts them.
    pub(in super::super) dropping: bool,
}

// Korean joins nouns and attaches its particles to a word, also to an English
// one.
fn is_one_of(word: &str, list: &[&str]) -> bool {
    let latin = word.trim_end_matches(|c: char| !c.is_ascii());
    list.iter().any(|entry| match entry.is_ascii() {
        true => latin == *entry,
        false => word.contains(entry),
    })
}

fn sentences(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.split(['\n', '.', '!', '?', ';', ','])
        .map(|sentence| {
            let words = sentence.split(|c: char| !c.is_alphanumeric());
            words.filter(|word| !word.is_empty()).collect::<Vec<_>>()
        })
        .filter(|words| !words.is_empty())
}

impl Wish {
    /// Only the words of the user count: the request and the notes during the
    /// run, never the plan of an agent.
    pub(in super::super) fn of(run: &Value) -> Self {
        let notes = rows(&run["steps"])
            .iter()
            .flat_map(|step| rows(&step["steering"]));
        let text = std::iter::once(&run["text"])
            .chain(notes)
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        let mut wish = Self::read(&text);
        wish.passing |= run["mode"] == "heal-ci";
        let request = run["text"].as_str().unwrap_or_default().to_lowercase();
        let words: Vec<_> = request.split_whitespace().collect();
        wish.continues = words.len() <= 6 && words.iter().any(|word| is_one_of(word, CONTINUED));
        wish
    }

    pub(super) fn read(text: &str) -> Self {
        let text = text.to_lowercase();
        let mut wish = Self::default();
        for words in sentences(&text) {
            let has = |list| words.iter().any(|word| is_one_of(word, list));
            let removes = asks_for_removal(&words);
            wish.removing |= removes;
            wish.dropping |= removes && has(TESTS);
            if !has(CHECKS) || has(IGNORED) {
                continue;
            }
            wish.passing |= has(RESULTS) || asks_for_repair(&words);
            wish.running |= has(OMISSIONS);
        }
        wish.text = text;
        wish
    }

    /// The request names this command, with or without its options.
    pub(super) fn names(&self, command: &str) -> bool {
        let words = command.split(' ');
        let name: Vec<_> = words
            .take_while(|word| !word.starts_with(['-', '.']))
            .collect();
        let name = name.join(" ").to_lowercase();
        // "cargo test" is no "go test".
        let begins = |at: usize| !self.text[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
        !name.is_empty() && self.text.match_indices(&name).any(|(at, _)| begins(at))
    }

    /// The request names this test or its file.
    pub(super) fn mentions(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        let (name, file) = match name.rsplit_once(" (") {
            Some((name, file)) => (name, file.trim_end_matches(')')),
            None => (
                name.as_str(),
                name.split([':', ' ', '>']).next().unwrap_or_default(),
            ),
        };
        let file = file.rsplit('/').next().unwrap_or_default();
        let own = name.rsplit([':', '>', '›']).next().unwrap_or_default();
        let said = |word: &str| !word.is_empty() && self.text.contains(word);
        // Go writes "TestTable/one_case".
        file.contains('.') && said(file)
            || std::iter::once(own)
                .chain(own.split('/'))
                .map(str::trim)
                .any(|own| own.chars().count() >= 6 && said(own))
    }
}

// "테스트를 고쳐 줘", "fix all the tests": the test is what gets repaired.
fn asks_for_repair(words: &[&str]) -> bool {
    words.iter().enumerate().any(|(i, word)| {
        let near = match word.is_ascii() {
            true => &words[(i + 1).min(words.len())..(i + 4).min(words.len())],
            false => &words[i.saturating_sub(1)..i],
        };
        is_one_of(word, REPAIRS) && near.iter().any(|word| is_one_of(word, CHECKS))
    })
}

// "테스트는 지우지 마", "never delete a test": this is the opposite.
fn asks_for_removal(words: &[&str]) -> bool {
    let forbids = |word: &&str| {
        let begins = |entry: &&str| word.starts_with(entry);
        matches!(*word, "마" | "말") || FORBID_BEHIND.iter().any(begins)
    };
    words.iter().enumerate().any(|(i, word)| {
        let behind = words[i + 1..].iter().take(2);
        let before = words[i.saturating_sub(3)..i].iter();
        is_one_of(word, REMOVALS)
            && !behind.clone().any(forbids)
            && !before.clone().any(|word| FORBID_BEFORE.contains(word))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_request_about_failing_tests_expects_them_to_pass() {
        for text in [
            "실패하는 테스트를 고쳐 줘",
            "테스트 고쳐줘",
            "단위테스트 수정해 주세요",
            "npm test가 통과하게 해 줘",
            "장바구니를 고쳐 줘. 끝나면 테스트가 통과하는지 확인해",
            "Fix the tests",
            "fix all failing tests",
            "Make the CI green",
            "CI가 깨졌어, 빌드가 깨진 이유를 찾아 고쳐",
        ] {
            assert!(Wish::read(text).passing, "{text}");
        }
        for text in [
            "할인 계산을 고치고 테스트를 돌려 줘",
            "할인 계산 고쳐줘",
            "테스트도 추가해 줘",
            "Fix the discount and add a test",
            "fix the login, then run the tests",
            "예전부터 실패하던 테스트는 그대로 두고 할인만 고쳐 줘",
            "ignore the failing tests, only fix the discount",
            "비밀번호 통과 규칙을 바꿔 줘",
        ] {
            assert!(!Wish::read(text).passing, "{text}");
        }
        assert!(Wish::read("건너뛴 테스트를 다시 켜 줘").running);
        assert!(Wish::read("run the skipped tests again").running);
        assert!(!Wish::read("테스트 하나는 건너뛰어도 상관없어").running);
    }

    #[test]
    fn tests_only_go_with_something_that_the_user_wants_to_go() {
        for (text, removing, dropping) in [
            ("할인 버튼을 삭제해 줘", true, false),
            ("할인 버튼과 그 테스트를 지워 줘", true, true),
            ("package.json의 lint 스크립트를 제거해 주세요", true, true),
            ("Remove the old tests", true, true),
            ("할인을 고쳐 줘. 테스트는 지우지 마", false, false),
            ("테스트를 삭제하지 말고 고쳐 주세요", false, false),
            ("테스트를 없애지 않으면 좋겠어", false, false),
            ("테스트 삭제는 하지 마세요", false, false),
            ("쓰지 않는 테스트를 삭제해 줘", true, true),
            (
                "Do not touch the header but delete the old test",
                true,
                true,
            ),
            ("Don't delete any tests", false, false),
            ("Delete the button, but never remove its tests", true, false),
            ("할인을 고쳐 줘", false, false),
        ] {
            let wish = Wish::read(text);
            assert_eq!(
                (wish.removing, wish.dropping),
                (removing, dropping),
                "{text}"
            );
        }
    }

    #[test]
    fn a_test_counts_as_named_by_its_own_name_or_its_file() {
        let wish = Wish::read("cart.test.js가 이상해. '총액을 반올림한다'와 TestTable도 봐 줘");
        for name in [
            "works (test/cart.test.js)",
            "test/cart.test.js",
            "group > 총액을 반올림한다",
            "tests/cart.test.js::adds",
            "shop/api::TestTable/bad/case_(x)",
        ] {
            assert!(wish.mentions(name), "{name}");
        }
        for name in [
            "works (test/api.test.js)",
            "봐 줘 (test/api.test.js)",
            "works",
            "shop/api::TestOther/works",
        ] {
            assert!(!wish.mentions(name), "{name}");
        }
        // The name of a test that could be a secret is only known as a digest.
        assert!(!wish.mentions(&format!("#{}", "0".repeat(64))));
    }

    #[test]
    fn a_command_is_named_with_or_without_its_options() {
        let wish = Wish::read("고친 다음 Cargo test랑 pytest를 돌려 줘");
        for (command, named) in [
            ("cargo test", true),
            ("cargo test --workspace", true),
            ("pytest", true),
            ("go test ./...", false),
            ("npm test", false),
        ] {
            assert_eq!(wish.names(command), named, "{command}");
        }
        assert!(Wish::read("go test도 확인해").names("go test ./..."));
    }

    #[test]
    fn plans_of_agents_say_nothing_about_the_wish() {
        let mut run = json!({"text":"할인 계산 고쳐줘","steps":[
            {"instruction":"실패하는 테스트를 고치세요","steering":["버튼도 봐 줘"]}]});
        assert!(!Wish::of(&run).passing);
        run["steps"][0]["steering"] = json!(["실패하는 테스트도 고쳐 줘"]);
        assert!(Wish::of(&run).passing);
        let healing = json!({"text":"CI 상태를 봐 줘","mode":"heal-ci"});
        assert!(Wish::of(&healing).passing);
        let continues = |text: &str| Wish::of(&json!({"text":text})).continues;
        assert!(continues("이어서 해 줘") && continues("Continue") && continues("다시 해 봐"));
        assert!(!continues("배송비를 바꿔 줘"));
    }
}
