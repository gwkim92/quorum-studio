//! What a text says about a commit. Agents without the right to make one
//! still report it, while most sentences with the word only mention a commit.
//! The answer can add what the host knows. It never grants anything.

const ENDS: [char; 5] = ['.', '!', '?', ';', '\n'];
const QUOTES: [char; 8] = ['"', '\'', '`', '”', '’', '」', '』', '»'];

/// "커밋했습니다" or "I committed it": a statement of the agent about itself,
/// and no question, quotation, condition or earlier time.
pub(super) fn made(text: &str) -> bool {
    let text = text.replace('*', "");
    let mut end = 0;
    text.split_inclusive(ENDS).any(|sentence| {
        end += sentence.len();
        let said = sentence.trim_end_matches(ENDS).trim();
        !sentence.ends_with('?')
            && !text[end..].starts_with(QUOTES)
            && (labelled(said) || korean(said) || english(said))
    })
}

/// Whether the user wanted a commit. This is a guess, so it only counts next
/// to a claim that one was made.
pub(super) fn wanted(text: &str) -> bool {
    text.to_lowercase().split_inclusive(ENDS).any(|sentence| {
        let has = |words: &[&str]| words.iter().any(|w| sentence.contains(w));
        // An earlier commit, or something about one.
        let other = [
            "했",
            "됐",
            "된",
            "한 ",
            "메시지",
            "로그",
            "내역",
            "기록",
            "이력",
            "해시",
        ];
        let named = sentence.split("커밋").skip(1).any(|rest| {
            let rest = rest.trim_start();
            !other.iter().any(|w| rest.starts_with(w))
        });
        let refused = has(&[
            "말고", "말아", "지 마", "지마", "않", "없이", "금지", "빼고", "내가", "제가", "직접",
            "don't", "not ", "never ", "without", "did ", "myself",
        ]);
        let asked = !sentence.contains('?') || has(&["줘", "줄", "주", "can ", "could ", "please"]);
        (named || words(sentence).contains(&"commit")) && asked && !refused
    })
}

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect()
}

/// "- 커밋: abc1234"
fn labelled(said: &str) -> bool {
    let line = said.to_lowercase();
    let line = line.trim_start_matches(|c: char| !c.is_alphanumeric());
    ["커밋", "commit"]
        .iter()
        .filter_map(|word| line.strip_prefix(word)?.split_once(':'))
        .any(|(kind, id)| {
            matches!(kind.trim(), "" | "해시" | "hash" | "sha" | "id") && after_id(id).is_some()
        })
}

/// What follows the ID of a commit at the start of this text.
fn after_id(text: &str) -> Option<&str> {
    let id = text.trim_start().trim_start_matches('`');
    let rest = id.trim_start_matches(|c: char| c.is_ascii_hexdigit());
    let known = (7..=40).contains(&(id.len() - rest.len()));
    let rest = rest.trim_start_matches('`');
    known.then_some(rest)
}

const PARTICLES: [&str; 11] = [
    "까지",
    "을",
    "를",
    "도",
    "만",
    "은",
    "는",
    "이",
    "가",
    "로",
    "작업을",
];
const ADVERBS: [&str; 11] = [
    "모두",
    "전부",
    "다",
    "함께",
    "같이",
    "이미",
    "새로",
    "바로",
    "잘",
    "정상적으로",
    "성공적으로",
];
const STEMS: [&str; 22] = [
    "했",
    "하였",
    "됐",
    "되었",
    "완료했",
    "완료하였",
    "완료됐",
    "완료되었",
    "마쳤",
    "끝냈",
    "마무리했",
    "만들었",
    "생성했",
    "남겼",
    "진행했",
    "저장했",
    "해 두었",
    "해두었",
    "해 뒀",
    "해뒀",
    "해 놓았",
    "해놓았",
];
const FORMS: [&str; 11] = [
    "습니다",
    "습니다만",
    "어요",
    "음",
    "다",
    "네요",
    "고",
    "고요",
    "으며",
    "지만",
    "으나",
];

fn korean(said: &str) -> bool {
    said.match_indices("커밋").any(|(at, word)| {
        let others = ["사용자", "지난", "어제", "예전", "전에 "];
        !others.iter().any(|w| said[..at].contains(w)) && told(&said[at + word.len()..])
    })
}

/// The rest of a sentence says that it was made: "했습니다", "과 푸시를 모두
/// 마쳤고", " `abc1234`를 만들었습니다", ": 완료".
fn told(rest: &str) -> bool {
    let word = |text: &str, words: &[&str]| -> Option<usize> {
        let found = words.iter().find(|w| {
            text.strip_prefix(**w)
                .is_some_and(|rest| rest.starts_with(' '))
        });
        found.map(|w| w.len() + 1)
    };
    let mut rest = rest.trim_start_matches([' ', ':']);
    if let Some((_, after)) = rest.strip_prefix('(').and_then(|r| r.split_once(')')) {
        rest = after.trim_start();
    } else if let Some(after) = after_id(rest) {
        rest = after.trim_start();
    }
    // Something else was done with it.
    let both = ["과 ", "및 ", "·", "/"].iter();
    if let Some(after) = both.filter_map(|w| rest.strip_prefix(*w)).next() {
        rest = after.split_once(' ').map_or("", |(_, rest)| rest);
    }
    if let Some(end) = word(rest, &PARTICLES) {
        rest = &rest[end..];
    }
    while let Some(end) = word(rest, &ADVERBS) {
        rest = &rest[end..];
    }
    predicate(rest)
}

fn predicate(rest: &str) -> bool {
    let mut stems = STEMS.iter().filter_map(|stem| rest.strip_prefix(stem));
    if stems.any(|end| {
        let mut forms = FORMS.iter().filter_map(|form| end.strip_prefix(form));
        forms.any(|rest| !rest.starts_with(QUOTES) && !rest.starts_with(char::is_alphanumeric))
    }) {
        return true;
    }
    let nouns = ["완료함", "완료됨", "완료", "함", "됨"];
    if let Some(end) = nouns.iter().find_map(|noun| rest.strip_prefix(noun)) {
        let end = end.trim_start();
        return end.is_empty() || end.starts_with([',', '(', ')', '-', '–', '—', '·', '/', '|']);
    }
    // "하고 푸시했습니다"
    let other = ["않", "못", "싶", "나서"];
    rest.strip_prefix("하고 ")
        .is_some_and(|rest| past(rest) && !other.iter().any(|w| rest.contains(w)))
}

/// A sentence that ends in a past form has a stem with a final ㅆ.
fn past(text: &str) -> bool {
    let text = text.split(" (").next().unwrap_or_default();
    let text = text.trim_end_matches(|c: char| !c.is_alphanumeric());
    let mut stems = ["습니다", "어요", "음", "다", "네요"]
        .iter()
        .filter_map(|form| text.strip_suffix(form)?.chars().next_back());
    stems.any(|c| {
        ('가'..='힣').contains(&c) && (c as u32 - '가' as u32) % 28 == 20 && !"있겠".contains(c)
    })
}

const DENIED: [&str; 14] = [
    "not", "never", "nothing", "no", "none", "without", "be", "if", "once", "until", "when",
    "before", "after", "cannot",
];
const EARLIER: [&str; 4] = ["earlier", "yesterday", "previously", "ago"];
const FILLERS: [&str; 6] = ["already", "now", "also", "just", "then", "successfully"];
const WORK: [&str; 9] = [
    "change",
    "changes",
    "everything",
    "work",
    "fix",
    "edits",
    "files",
    "it",
    "this",
];

fn english(said: &str) -> bool {
    let said = said.to_lowercase().replace('’', "'");
    let words = words(&said);
    let earlier = words.iter().any(|w| EARLIER.contains(w));
    let denied = |i: usize| {
        words[i.saturating_sub(4)..i]
            .iter()
            .any(|w| DENIED.contains(w) || w.ends_with("n't"))
    };
    !earlier
        && (0..words.len()).any(|i| {
            let (before, next) = (&words[..i], words.get(i + 1).copied());
            !denied(i)
                && match words[i] {
                    "committed" => committed(before, next),
                    "commit" => created(before, next),
                    _ => false,
                }
        })
}

/// "I committed", "the changes have been committed", "Committed as abc1234".
fn committed(before: &[&str], next: Option<&str>) -> bool {
    let mut before = before
        .iter()
        .rev()
        .filter(|w| !FILLERS.contains(w))
        .copied();
    let helper = |w: &&str| matches!(*w, "have" | "has" | "been" | "was" | "were" | "is" | "are");
    let first = before.next();
    let who = first
        .filter(|w| !helper(w))
        .or_else(|| before.find(|w| !helper(w)));
    let named = who.is_some_and(|w| WORK.contains(&w));
    match first {
        None => next.is_none_or(|w| {
            matches!(
                w,
                "as" | "the" | "it" | "this" | "all" | "a" | "my" | "to" | "with" | "and"
            )
        }),
        Some("i" | "we" | "i've" | "we've" | "and") => true,
        Some("is" | "are") => named,
        Some(w) if helper(&w) => who.is_some_and(|w| {
            !matches!(
                w,
                "that" | "which" | "who" | "what" | "you" | "user" | "had"
            )
        }),
        Some(_) => named && next.is_none_or(|w| matches!(w, "as" | "in" | "on" | "to" | "and")),
    }
}

/// "Created commit abc1234"
fn created(before: &[&str], next: Option<&str>) -> bool {
    let article = |w: &str| matches!(w, "a" | "the" | "new" | "one");
    let mut before = before
        .iter()
        .rev()
        .filter(|w| !FILLERS.contains(w) && !article(w));
    let label = [
        "message", "messages", "hook", "hooks", "template", "button", "log", "history",
    ];
    matches!(before.next(), Some(&"created" | &"made"))
        && matches!(
            before.next(),
            None | Some(&"i" | &"we" | &"i've" | &"we've" | &"and")
        )
        && !next.is_some_and(|w| label.contains(&w))
}
