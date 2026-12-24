//! Which checks of the project the user asked to take away. Only a request that
//! names a script or command as the object of its verb counts, or one that
//! clearly means all tests. A request about single tests waives nothing, and
//! neither does what this does not understand: a wrong guess only makes the run
//! stricter.
use super::super::project::script_of;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in super::super) struct Removal {
    /// All tests, with everything that starts them.
    tests: bool,
    /// Names of single scripts or targets.
    named: BTreeSet<String>,
}

const VERBS: &[&str] = &["delete", "remove", "drop"];
// Only behind these, or at the beginning, a word like "remove" asks for
// something. "the remove button" and "drag and drop" do not.
const LEADS: &[&str] = &[
    ",", "and", "also", "but", "can", "could", "finally", "first", "just", "lets", "must", "now",
    "please", "should", "simply", "then", "to", "would", "you",
];
const WISHES: &[&str] = &["have", "like", "need", "sure", "want"];
const DENIALS: &[&str] = &[
    "avoid", "cannot", "cant", "dont", "never", "no", "not", "without",
];
// What ends the object of an English verb.
const ENDS: &[&str] = &[
    ",", "after", "and", "as", "at", "because", "before", "but", "by", "during", "for", "from",
    "if", "in", "inside", "instead", "into", "of", "on", "or", "since", "so", "that", "then", "to",
    "too", "under", "until", "when", "where", "which", "while", "with", "without",
];
// Behind "and" only these words make sure that another object follows, and not
// another verb.
const DETERMINERS: &[&str] = &[
    "a",
    "all",
    "an",
    "any",
    "corresponding",
    "every",
    "its",
    "old",
    "our",
    "related",
    "the",
    "their",
    "these",
    "this",
    "those",
    "unused",
];
const SUITES: &[&str] = &["test", "tests", "spec", "specs", "테스트"];
const SCRIPTS: &[&str] = &[
    "script",
    "scripts",
    "command",
    "commands",
    "target",
    "targets",
    "스크립트",
    "명령",
    "명령어",
    "타깃",
    "타겟",
];
const PARTS: &[&str] = &[
    "case",
    "cases",
    "code",
    "file",
    "files",
    "folder",
    "suite",
    "suites",
    "케이스",
    "코드",
    "파일",
    "폴더",
];
const RUNNERS: &[&str] = &["npm", "pnpm", "yarn", "bun", "make", "just", "run"];
// All tests are meant only with one of these.
const WHOLE: &[&str] = &[
    "all", "entire", "every", "whole", "모든", "전체", "모두", "전부", "싹",
];
// Any other word beside them says which tests are meant.
const NEUTRAL: &[&str] = &["the", "of", "our", "project", "프로젝트", "프로젝트의"];
// What can stand in front of the name of a script of the project. "its" and
// "related" speak of another one.
const FRONTS: &[&str] = &["a", "an", "old", "this", "unused", "package.json"];
// Behind these words a new object begins in Korean.
const LINKS: &[&str] = &[
    ",",
    "그리고",
    "package.json의",
    "package.json에서",
    "고치고",
    "바꾸고",
    "지우고",
    "만들고",
];

const STEMS: &[&str] = &["삭제", "제거", "지우", "지워", "없애"];
// Only these forms ask for it. "지우는", "삭제한" and "지워도" tell something.
const NOUN_ENDINGS: &[&str] = &[
    "해",
    "해줘",
    "해주고",
    "해주세요",
    "해라",
    "해야",
    "하고",
    "하되",
    "하며",
    "하세요",
    "하자",
];
const VERB_ENDINGS: &[&str] = &[
    "지우고",
    "지우되",
    "지우며",
    "지우세요",
    "지우자",
    "지워",
    "지워라",
    "지워야",
    "지워줘",
    "지워주고",
    "지워주세요",
    "없애",
    "없애고",
    "없애되",
    "없애라",
    "없애며",
    "없애세요",
    "없애야",
    "없애자",
    "없애줘",
    "없애주고",
    "없애주세요",
];
// "테스트 삭제" asks for it at the end or in front of these, but not in "테스트
// 삭제 버튼".
const REQUESTS: &[&str] = &[
    ",",
    "부탁",
    "부탁해",
    "부탁해요",
    "부탁드립니다",
    "바람",
    "바랍니다",
];
const ADVERBS: &[&str] = &[
    "그냥",
    "다",
    "먼저",
    "모두",
    "바로",
    "싹",
    "완전히",
    "이제",
    "전부",
    "좀",
];
const PARTICLES: &[&str] = &[
    "들까지",
    "들을",
    "들은",
    "들도",
    "들만",
    "이랑",
    "까지",
    "를",
    "을",
    "은",
    "는",
    "도",
    "만",
    "과",
    "와",
    "랑",
    "들",
    "의",
];
const JOINERS: &[&str] = &["과", "와", "랑", "이랑"];

/// "지우지 마", "제거하면 안 돼" and "삭제 금지" are the opposite of a request.
pub(super) fn forbids(word: &str, behind: &[&str]) -> bool {
    let denies = |word: &&str| {
        let begins = |start: &&str| word.starts_with(start);
        matches!(*word, "마" | "말" | "안" | "못")
            || [
                "마세", "마시", "마십", "마요", "말고", "말기", "말아", "말라", "않", "안돼",
                "안되", "안됩", "금지",
            ]
            .iter()
            .any(begins)
    };
    STEMS.iter().any(|stem| word.contains(stem)) && behind.iter().take(2).any(denies)
}

impl Removal {
    pub(super) fn read(text: &str) -> Self {
        let mut all = Self::default();
        for sentence in sentences(&text.to_lowercase()) {
            let words: Vec<_> = sentence.iter().map(String::as_str).collect();
            // A request that also says what has to stay waives nothing.
            let Some(found) = Self::in_sentence(&words) else {
                return Self::default();
            };
            all.tests |= found.tests;
            all.named.extend(found.named);
        }
        all
    }

    fn in_sentence(words: &[&str]) -> Option<Self> {
        let mut found = Self::default();
        for (i, word) in words.iter().enumerate() {
            let (before, behind) = (&words[..i], &words[i + 1..]);
            if forbids(word, behind) {
                return None;
            }
            if VERBS.contains(word) && before.iter().any(|word| DENIALS.contains(word)) {
                return None;
            }
            if VERBS.contains(word) && instructs(before, behind) {
                for object in english(behind) {
                    found.add(&object);
                }
            } else if asks(word, behind) {
                for object in korean(before) {
                    found.add(&object);
                }
            }
        }
        Some(found)
    }

    // The last word says what it is, the ones in front which one. A word that
    // nobody expects there can mean something else, like "the login test
    // script" or "all flaky tests".
    fn add(&mut self, object: &[&str]) {
        let Some((head, front)) = object.split_last() else {
            return;
        };
        let known = |words: &[&str], lists: &[&[&str]]| {
            let mut words = words.iter();
            words.all(|word| lists.iter().any(|list| list.contains(word)))
        };
        let begins = [FRONTS, RUNNERS, NEUTRAL, WHOLE];
        let name = |word: &str| {
            match word {
                "tests" | "테스트" => "test",
                "린트" => "lint",
                "빌드" => "build",
                word => word,
            }
            .to_owned()
        };
        let runner = front.last().is_some_and(|word| RUNNERS.contains(word));
        if SCRIPTS.contains(head) {
            let script = front.split_last();
            let script = script.filter(|(word, front)| {
                let named = !known(&[**word], &begins) && !DETERMINERS.contains(*word);
                named && known(front, &begins)
            });
            self.named.extend(script.map(|(word, _)| name(word)));
        } else if runner || head.contains(':') {
            self.named.extend(known(front, &begins).then(|| name(head)));
        } else {
            let front = match front {
                [front @ .., suite] if PARTS.contains(head) && SUITES.contains(suite) => front,
                _ if SUITES.contains(head) => front,
                _ => return,
            };
            let whole = front.iter().any(|word| WHOLE.contains(word));
            self.tests |= whole && known(front, &[WHOLE, NEUTRAL]);
        }
    }

    /// Whether the user wants what this command starts to go.
    pub(in super::super) fn covers(&self, command: &str) -> bool {
        let target = || {
            let (program, name) = command.split_once(' ')?;
            matches!(program, "make" | "just").then_some(name)
        };
        let name = script_of(command).map(|(_, name)| name).or_else(target);
        match name {
            Some(name) => self.named.contains(name) || self.tests && starts_suite(name),
            None => self.tests,
        }
    }
}

// Scripts like test:unit go with the tests, but a linter does not.
fn starts_suite(name: &str) -> bool {
    let mut words = name.split(|c: char| !c.is_alphanumeric());
    words.any(|word| SUITES.contains(&word))
}

/// A path and the name of a script stay one word. A comma is one, too.
fn sentences(text: &str) -> Vec<Vec<String>> {
    let mut all = vec![Vec::new()];
    for line in text.split(['\n', '!', '?', ';']) {
        for word in line.split_whitespace() {
            // A particle can follow a name in quotes: `lint`를
            let plain = word.replace(['`', '"', '\'', '“', '”', '‘', '’'], "");
            let plain = plain.trim_matches(|c: char| !c.is_alphanumeric());
            if let (Some(words), false) = (all.last_mut(), plain.is_empty()) {
                words.push(plain.to_owned());
            }
            match word.chars().last() {
                Some(',') => all.last_mut().into_iter().for_each(|w| w.push(",".into())),
                Some('.' | ':') => all.push(Vec::new()),
                _ => {}
            }
        }
        all.push(Vec::new());
    }
    all
}

fn instructs(before: &[&str], behind: &[&str]) -> bool {
    let next = behind.first().copied().unwrap_or_default();
    match before {
        [] => next != "down",
        [.., "drag", "and" | "to"] => false,
        // "the add and remove buttons"
        [.., "and"] => {
            DETERMINERS.contains(&next) || SUITES.contains(&next) || RUNNERS.contains(&next)
        }
        [.., wish, "to"] => WISHES.contains(wish),
        [.., word] => LEADS.contains(word) && next != "down",
    }
}

fn english<'a>(mut words: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut objects = Vec::new();
    loop {
        let end = words.iter().position(|word| ENDS.contains(word));
        let end = end.unwrap_or(words.len());
        let object = words[..end].to_vec();
        if objects.is_empty() || is_another_object(&object) {
            objects.push(object);
        } else if !matches!(object[..], [first, _] if DETERMINERS.contains(&first)) {
            // Anything longer than "the banner" can be a new sentence.
            return objects;
        }
        words = match &words[end..] {
            [",", "and" | "or", rest @ ..] | ["," | "and" | "or", rest @ ..] => rest,
            _ => return objects,
        };
    }
}

// "and its tests", "and the lint script", but not "and run the tests" or "and
// all tests pass".
fn is_another_object(words: &[&str]) -> bool {
    let known = |word: &&str| DETERMINERS.contains(word) || SUITES.contains(word);
    let Some((head, front)) = words.split_last() else {
        return false;
    };
    match front {
        [first, .., _] if SCRIPTS.contains(head) && DETERMINERS.contains(first) => {
            front[..front.len() - 1].iter().all(known)
        }
        _ => {
            [SUITES, PARTS, SCRIPTS]
                .iter()
                .any(|list| list.contains(head))
                && front.iter().all(known)
        }
    }
}

fn asks(word: &str, behind: &[&str]) -> bool {
    let nouns = ["삭제", "제거"];
    let ending = nouns.iter().find_map(|noun| word.strip_prefix(noun));
    match ending {
        Some("") => behind
            .first()
            .is_none_or(|next| NOUN_ENDINGS.contains(next) || REQUESTS.contains(next)),
        Some(ending) => NOUN_ENDINGS.contains(&ending),
        None => VERB_ENDINGS.contains(&word),
    }
}

fn stem(word: &str) -> (&str, &str) {
    let found = PARTICLES.iter().find_map(|particle| {
        let stem = word.strip_suffix(particle)?;
        (!stem.is_empty()).then_some((stem, *particle))
    });
    found.unwrap_or((word, ""))
}

fn korean<'a>(words: &[&'a str]) -> Vec<Vec<&'a str>> {
    let last = words.iter().rposition(|word| !ADVERBS.contains(word));
    let Some(last) = last else {
        return Vec::new();
    };
    let (head, particle) = stem(words[last]);
    if JOINERS.contains(&particle) || particle == "의" {
        return Vec::new();
    }
    // "테스트를 전부"
    let whole = words[last + 1..].iter().find(|word| WHOLE.contains(word));
    let start = words[..last].iter().rposition(|word| begins_behind(word));
    let mut object = words[start.map_or(0, |at| at + 1)..last].to_vec();
    // "lint와 test 스크립트를"
    let joined = object.iter().rposition(|word| {
        let (_, particle) = stem(word);
        JOINERS.contains(&particle) || *word == "및"
    });
    let mut objects = Vec::new();
    if let Some(at) = joined.filter(|_| SCRIPTS.contains(&head)) {
        let mut other = object[..at].to_vec();
        other.extend((object[at] != "및").then(|| stem(object[at]).0));
        other.push(head);
        objects.push(other);
        object = object[at + 1..].to_vec();
    }
    object.splice(0..0, whole.copied());
    object.push(head);
    objects.push(object);
    objects
}

fn begins_behind(word: &str) -> bool {
    LINKS.contains(&word) || word.ends_with("하고")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gone(text: &str) -> Vec<&'static str> {
        let removal = Removal::read(text);
        let known = [
            "npm test",
            "npm run test:unit",
            "npm run lint",
            "make test",
            "cargo test",
        ];
        let covered = known.into_iter().filter(|name| removal.covers(name));
        covered.collect()
    }

    const ALL: &[&str] = &["npm test", "npm run test:unit", "make test", "cargo test"];

    #[test]
    fn only_the_check_that_the_user_names_may_go() {
        let test = &["npm test", "make test"][..];
        for (text, waived) in [
            (
                "package.json의 lint 스크립트를 제거해 주세요",
                &["npm run lint"][..],
            ),
            ("`lint` 스크립트를 지워 줘", &["npm run lint"]),
            ("린트 스크립트 삭제해줘", &["npm run lint"]),
            ("test:unit을 제거해 줘", &["npm run test:unit"]),
            ("npm run lint를 없애 줘", &["npm run lint"]),
            (
                "lint와 test 스크립트를 모두 삭제해 줘",
                &["npm test", "npm run lint", "make test"],
            ),
            ("테스트 스크립트를 삭제하고 배너를 고쳐 줘", test),
            ("make test 타깃을 지워 줘", test),
            (
                "Remove the lint script from package.json",
                &["npm run lint"],
            ),
            (
                "Please remove the \"test\" script, then fix the banner",
                test,
            ),
            ("Fix the banner and remove the test script", test),
            ("Remove the banner and the lint script", &["npm run lint"]),
            ("We need to delete npm run lint", &["npm run lint"]),
            ("배너를 고치고 test 스크립트를 삭제해 줘", test),
            ("Delete the old test script", test),
            ("테스트를 전부 지워 줘", ALL),
            ("모든 테스트를 지워 줘", ALL),
            ("프로젝트의 테스트 파일을 모두 삭제해 줘", ALL),
            ("Remove all tests", ALL),
            ("Delete the entire test suite", ALL),
            ("Delete the button, the banner, and all tests", ALL),
            ("Do not touch the header. Delete all the test files", ALL),
        ] {
            assert_eq!(gone(text), waived, "{text}");
        }
    }

    #[test]
    fn a_request_about_single_tests_waives_no_check() {
        for text in [
            "Fix the discount and remove the flaky test",
            "Remove the skipped test and fix the total",
            "중복된 테스트를 삭제하고 할인을 고쳐 줘",
            "쿠폰 테스트를 지우고 합계를 고쳐 줘",
            "Remove the old tests",
            "Remove all flaky tests",
            "Remove all of its tests",
            "Delete the tests",
            "Delete the test files",
            "Delete the button and its tests",
            "Remove the login test script",
            "Remove the widget and its test script",
            "테스트를 지워 줘",
            "테스트 파일 삭제 부탁드립니다",
            "할인 버튼과 그 테스트를 지워 줘",
            "테스트와 할인 버튼을 지워 줘",
            "쿠폰 관련 모든 테스트를 지워 줘",
            "쿠폰 테스트를 전부 지워 줘",
            "장바구니의 테스트를 모두 삭제해 줘",
            "광고 테스트 스크립트를 지워 줘",
            "e2e 테스트 스크립트를 지워 줘",
            "모든 테스트를 지워 줘. 할인 테스트는 지우지 마",
        ] {
            assert_eq!(gone(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn removing_something_else_says_nothing_about_the_tests() {
        for text in [
            "Remove the banner and make sure that all tests still pass",
            "Remove the unused banner and run the tests",
            "Remove the banner, then run the tests",
            "Remove the banner and all tests should pass",
            "Remove the banner and test the cart",
            "Remove the test banner",
            "Remove the code that the tests do not use",
            "Fix the drag and drop of the cart and run the tests",
            "Fix the drop-down and the tests",
            "Fix the drop down and the tests",
            "Drop down menus and the tests are broken",
            "Fix the remove button and the tests",
            "Fix the add and remove buttons and the tests",
            "Fix the button to delete the test",
            "Do not remove any tests",
            "Don't delete the tests",
            "Do not, under any circumstances, delete the tests",
            "Delete the button, but never remove its tests",
            "Remove the test script but never delete the tests",
            "배너를 제거하되 테스트는 지우지 마",
            "테스트 스크립트는 지우고 다른 테스트는 지우지 마",
            "할인 배너를 제거해 줘",
            "안 쓰는 할인 배너 코드를 제거하고 테스트를 실행해 줘",
            "할인 배너를 삭제하고 npm test로 확인해 줘",
            "할인 배너를 삭제해 줘. 끝나면 테스트를 실행해 줘",
            "테스트에서 쓰는 배너를 지워 줘",
            "테스트와 관련 없는 배너를 지워 줘",
            "기존 테스트와 같은 이름의 배너를 지워 줘",
            "테스트 삭제 버튼을 고쳐 줘",
            "테스트를 지우는 버튼을 고쳐 줘",
            "테스트를 삭제한 이유를 알려 줘",
            "테스트를 지워도 되는지 알려 줘",
            "테스트를 삭제하면 안 돼",
            "테스트 삭제는 하지 마세요",
            "테스트 삭제 금지",
        ] {
            assert_eq!(gone(text), [""; 0], "{text}");
        }
    }
}
