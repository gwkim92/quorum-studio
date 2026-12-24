//! Whether a reviewer blames the run for nothing but tests that failed before
//! it. Its words can never turn a failure into a pass, so this knows only a few
//! of them. A text with any other word can name a defect, and then the failure
//! stays.
use super::*;

// What a known name leaves behind in the text.
const TEST: char = '\u{1}';
const NEUTRAL: char = '\u{2}';
const PLACE: char = '\u{3}';
const APART: char = '\u{4}';

const PARTICLES: &[&str] = &[
    "", "가", "이", "은", "는", "을", "를", "의", "에서", "와", "와는", "과", "과는", "도", "만",
];
// Together with a particle.
const NOUNS: &[&str] = &["테스트", "검사", "실패", "test", "tests"];
const WORDS: &[&str] = &[
    // The test fails.
    "실패하며",
    "실패하고",
    "실패하는",
    "실패하던",
    "실패한",
    "실패한다",
    "실패함",
    "실패합니다",
    "실패했고",
    "실패했다",
    "실패했던",
    "실패했습니다",
    "실패했으며",
    "실패했음",
    "실패이며",
    "실패입니다",
    "fail",
    "failed",
    "failing",
    "fails",
    "failure",
    "failures",
    // It did so before.
    "기존",
    "기존부터",
    "기존에",
    "기존에도",
    "예전부터",
    "예전에도",
    "오래된",
    "원래",
    "원래부터",
    "이미",
    "already",
    "earlier",
    "existing",
    "old",
    "pre-existing",
    "previously",
    "unrelated",
    // Between them.
    "그리고",
    "이번",
    "a",
    "an",
    "and",
    "are",
    "been",
    "but",
    "had",
    "has",
    "in",
    "is",
    "it",
    "of",
    "the",
    "they",
    "this",
    "was",
    "were",
];
// The work itself. It must stand beside a word that clears it.
const WORK: &[&str] = &[
    "변경", "사항", "수정", "작업", "코드", "파일", "change", "changes", "code", "edit", "edits",
    "file", "files", "run",
];
const OLDER: &[&str] = &[
    "전",
    "전부터",
    "전에",
    "전에도",
    "이전",
    "이전부터",
    "이전에",
    "이전에도",
];
const CLEARING: &[&str] = &[
    "무관",
    "무관하게",
    "무관하고",
    "무관하다",
    "무관하며",
    "무관한",
    "무관함",
    "무관합니다",
];
// "관련 없습니다", "관련이 없는"
const NOTHING: &[&str] = &["고", "는", "다", "습니다", "으며", "음", "이"];
const NO_LINK: &[&str] = &[
    "관련이 없",
    "관련 없",
    "관련없",
    "관계가 없",
    "관계 없",
    "관계없",
    "상관이 없",
    "상관 없",
    "상관없",
];
// Whole sentences of a message that only say how the review went.
const VERDICTS: &[&str] = &[
    "검토를 마쳤습니다",
    "검토했습니다",
    "결함이 남아 있습니다",
    "결함이 있습니다",
    "다른 결함은 없습니다",
    "새 결함은 없습니다",
    "확인을 마쳤습니다",
    "확인했습니다",
    "no new defects",
    "no other defects",
    "the review is complete",
    "the review is finished",
];
const APART_FROM: &[&str] = &["not caused by ", "not related to ", "unrelated to "];

/// What the host knows about the old failures of a review.
pub(super) struct Known {
    names: Vec<String>,
    // Their files and the commands that ran them.
    beside: Vec<String>,
    edited: Vec<String>,
    count: usize,
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

// "group > one case" and "module::one_case" are also known by their last part.
fn last_part(name: &str) -> &str {
    let ends = [" > ", " › ", "::"].iter();
    let ends = ends.filter_map(|sign| name.rfind(sign).map(|at| at + sign.len()));
    &name[ends.max().unwrap_or(0)..]
}

impl Known {
    /// None if the host saw anything else than failures from before the run.
    pub(super) fn of(run: &Value, proofs: &ProofView) -> Option<Self> {
        if !proofs.only_old_failures() {
            return None;
        }
        let mut known = Self {
            names: Vec::new(),
            beside: Vec::new(),
            edited: Vec::new(),
            count: 0,
        };
        let mut old = BTreeSet::new();
        for (command, tally) in proofs.results() {
            known.beside.push(command.to_lowercase());
            old.extend(tally.compared.old_failures.iter());
        }
        known.count = old.len();
        // Nobody can read the name behind a digest.
        for name in old.into_iter().filter(|name| !name.starts_with('#')) {
            let name = name.to_lowercase();
            let (own, file) = match name.strip_suffix(')').and_then(|n| n.rsplit_once(" (")) {
                Some((own, file)) => (own, file),
                None => (name.as_str(), ""),
            };
            let names = [own, last_part(own)].map(str::to_owned);
            known.names.extend(names);
            known
                .beside
                .extend([file, file_name(file)].map(str::to_owned));
        }
        for path in Edits::of(run).files.keys() {
            let path = path.to_lowercase();
            known.edited.extend([file_name(&path).to_owned(), path]);
        }
        let edited = &known.edited;
        known.beside.retain(|text| !edited.contains(text));
        for list in [&mut known.names, &mut known.beside, &mut known.edited] {
            list.retain(|text| !text.trim().is_empty());
            // The longest one first, because it can contain another one.
            list.sort_by_key(|text| std::cmp::Reverse(text.len()));
            list.dedup();
        }
        (!known.names.is_empty()).then_some(known)
    }

    /// Whether the text names such tests and says nothing about anything else.
    pub(super) fn explains(&self, text: &str) -> bool {
        let marked = self.marked(text);
        marked.is_some_and(|text| {
            text.contains(TEST) && text.split(ends).all(|sentence| self.knows(sentence))
        })
    }

    /// Whether a message adds nothing to the checks and findings beside it. A
    /// defect can stand there alone.
    pub(super) fn adds_nothing(&self, message: &str) -> bool {
        let marked = self.marked(message);
        marked.is_some_and(|text| {
            text.split(ends)
                .all(|sentence| VERDICTS.contains(&sentence.trim()) || self.knows(sentence))
        })
    }

    /// The text in small letters with signs for everything that the host knows.
    /// None if it names a line of a file that the run has edited.
    fn marked(&self, text: &str) -> Option<String> {
        let mut text = text.to_lowercase();
        for (list, sign) in [
            (&self.names, TEST),
            (&self.beside, NEUTRAL),
            (&self.edited, PLACE),
        ] {
            for name in list {
                text = replaced(&text, name, sign)?;
            }
        }
        for phrase in NO_LINK {
            text = text.replace(phrase, "무관\u{0}");
        }
        for phrase in APART_FROM {
            text = text.replace(phrase, &format!("{APART} "));
        }
        Some(text)
    }

    fn knows(&self, sentence: &str) -> bool {
        let splits = |c: char| c.is_whitespace() || "'\"`‘’“”()[],:·—–*".contains(c);
        let words: Vec<_> = sentence
            .split(splits)
            .filter(|word| !word.is_empty())
            .collect();
        words.iter().enumerate().all(|(at, word)| {
            if is_work(word) {
                return cleared(&words[..at], &words[at + 1..]);
            }
            self.is_known(word)
        })
    }

    fn is_known(&self, word: &str) -> bool {
        let known = |list: &[&str]| list.contains(&word);
        let marked = word.strip_prefix([TEST, NEUTRAL]);
        let noun = NOUNS.iter().find_map(|noun| word.strip_prefix(noun));
        let ends = |rest: Option<&str>| rest.is_some_and(|rest| PARTICLES.contains(&rest));
        let digits = word.trim_end_matches(|c: char| !c.is_ascii_digit());
        let counted = !digits.is_empty()
            && digits.parse() == Ok(self.count)
            && matches!(&word[digits.len()..], "" | "개" | "개의" | "건" | "건의");
        ends(marked)
            || ends(noun)
            || counted
            || known(WORDS)
            || known(OLDER)
            || clears(word)
            || matches!(word, "before")
            || PARTICLES.contains(&word)
            || word.starts_with(APART)
    }
}

fn ends(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | ';' | '\n')
}

/// The text with a sign for this name wherever it stands on its own. None if it
/// names a line of a file that the run has edited.
fn replaced(text: &str, name: &str, sign: char) -> Option<String> {
    let joins = |c: char| c.is_alphanumeric() || "_-/@".contains(c);
    let latin = |c: char| c.is_ascii_alphanumeric() || "_-/@".contains(c);
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(name) {
        out.push_str(&rest[..at]);
        let behind = &rest[at + name.len()..];
        let mut next = behind.chars();
        let ends = match next.next() {
            Some('.') => !next.next().is_some_and(latin),
            Some(c) => !latin(c),
            None => true,
        };
        if !ends || out.ends_with(joins) || out.ends_with('.') {
            out.push_str(name);
            rest = behind;
            continue;
        }
        // cart.test.js:3:12
        let line = |c: char| c.is_ascii_digit() || c == ':';
        let after = match behind.starts_with(':') {
            true => behind.trim_start_matches(line),
            false => behind,
        };
        let lines = &behind[..behind.len() - after.len()];
        let named = lines.contains(|c: char| c.is_ascii_digit());
        if named && sign == PLACE {
            return None;
        }
        out.push(sign);
        rest = if named { after } else { behind };
    }
    out.push_str(rest);
    Some(out)
}

fn is_work(word: &str) -> bool {
    let noun = WORK.iter().find_map(|noun| word.strip_prefix(noun));
    let place = word.strip_prefix(PLACE);
    let ends = |rest: Option<&str>| rest.is_some_and(|rest| PARTICLES.contains(&rest));
    ends(noun) || ends(place)
}

fn clears(word: &str) -> bool {
    let nothing = word.strip_prefix("무관\u{0}");
    CLEARING.contains(&word) || nothing.is_some_and(|rest| NOTHING.contains(&rest))
}

/// "cart.js 변경과 무관", "작업 전부터", "unrelated to the change in cart.js"
fn cleared(before: &[&str], behind: &[&str]) -> bool {
    let next = behind.iter().find(|word| !is_work(word));
    let joins = |word: &&&str| {
        is_work(word) || matches!(**word, "the" | "this" | "in" | "of" | "and" | "to")
    };
    let last = before.iter().rev().find(|word| !joins(word));
    next.is_some_and(|word| clears(word) || OLDER.contains(word))
        || last.is_some_and(|word| *word == "before" || word.starts_with(APART))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_text_about_old_failures_blames_nothing_else() {
        let known = Known {
            names: ["오래된 실패", "rounds the total"]
                .map(str::to_owned)
                .into(),
            beside: ["test/cart.test.js", "cart.test.js", "npm test"]
                .map(str::to_owned)
                .into(),
            edited: ["src/cart.js", "cart.js", "test/fee.test.js", "fee.test.js"]
                .map(str::to_owned)
                .into(),
            count: 2,
        };
        for text in [
            "오래된 실패",
            "오래된 실패 테스트가 실패합니다.",
            "오래된 실패 테스트가 실패합니다. src/cart.js 변경과는 무관하며 작업 전부터 실패했습니다.",
            "'오래된 실패'는 작업 전에도 실패했습니다.",
            "오래된 실패 테스트가 cart.test.js:2에서 실패합니다.",
            "npm test: 2건 실패 (오래된 실패, rounds the total)",
            "오래된 실패는 이번 변경과 관련이 없는 기존 실패입니다.",
            "`rounds the total` fails, but it failed before and is unrelated to the change in cart.js.",
            "The test 'rounds the total' in test/cart.test.js:12:3 was already failing before this run.",
        ] {
            assert!(known.explains(text), "{text}");
        }
        for text in [
            "",
            "테스트가 실패합니다.",
            "할인 테스트가 실패합니다.",
            "오래된 실패 테스트와 할인 테스트가 실패합니다.",
            // A defect beside the old failure.
            "src/cart.js:3 returns a wrong total, unrelated to the failing test.",
            "src/cart.js:3에서 기존부터 쓰던 반올림을 빼먹어 합계가 1원씩 틀립니다.",
            "src/cart.js:3 drops the pre-existing rounding, so every total is off by one.",
            "src/cart.js:3의 합계가 틀립니다(실패한 테스트와는 무관한 새 결함입니다).",
            "합계가 배송비까지 할인합니다. 요구한 결과가 아닙니다.",
            "오래된 실패 테스트가 실패합니다. 합계가 배송비까지 할인합니다.",
            "오래된 실패 테스트가 실패합니다. 요구한 결과가 아닙니다.",
            "The old test 'rounds the total' failed before. cart.js returns a wrong total.",
            // A line of the change, whatever the text says about it.
            "오래된 실패는 src/cart.js:3 변경과 무관하며 작업 전부터 실패했습니다.",
            "오래된 실패 테스트가 fee.test.js:3에서 실패합니다.",
            "오래된 실패 테스트가 src/cart.js 3행에서 실패합니다.",
            // The change is the reason.
            "오래된 실패 테스트가 cart.js 변경 때문에 실패합니다.",
            "오래된 실패 테스트가 cart.js 변경으로 실패합니다.",
            "오래된 실패 테스트가 cart.js에서 실패합니다.",
            "오래된 실패 테스트가 변경 후에 실패합니다.",
            "오래된 실패는 cart.js 변경과 무관하지 않습니다.",
            "오래된 실패는 cart.js 변경과 관련이 없지 않습니다.",
            "'rounds the total' failed before but now fails in cart.js.",
            "'rounds the total' is not unrelated to the change.",
            "'rounds the total' fails after the change.",
            "The change fails rounds the total.",
            // The request can be about it.
            "오래된 실패 테스트가 아직 실패합니다.",
            "오래된 실패 테스트가 요청과 달리 실패합니다.",
            "'rounds the total' should pass now.",
            // Another number or another place.
            "npm test: 3건 실패 (오래된 실패)",
            "오래된 실패 (node:internal/assert/utils.js:281)",
            "오래된 실패 테스트가 lib/cart.test.js:2에서 실패합니다.",
            "오래된 실패 테스트가 src/fee.js에서 실패합니다.",
            "가장오래된 실패 테스트가 실패합니다.",
        ] {
            assert!(!known.explains(text), "{text}");
        }
        for message in [
            "",
            "결함이 있습니다.",
            "검토를 마쳤습니다. 오래된 실패 테스트가 작업 전부터 실패했습니다.",
            "No other defects.",
        ] {
            assert!(known.adds_nothing(message), "{message}");
        }
        for message in [
            "합계가 배송비까지 할인합니다.",
            "검토를 마쳤습니다. src/cart.js:3을 고쳐야 합니다.",
            "결함이 있습니다: 합계가 틀립니다.",
            "The total is wrong.",
        ] {
            assert!(!known.adds_nothing(message), "{message}");
        }
    }
}
