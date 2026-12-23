//! What a person can read of a reply. Some replies are reports in JSON: only
//! their message is meant for people, the rest belongs to the host. A reply
//! that is still being written can be cut off at any character.
use serde_json::Value;
use std::str::CharIndices;

const TAGS: [&str; 10] = [
    "HABLYU_RESULT",
    "HABLYU_DECISION",
    "HABLYU_CONSULT",
    "HABLYU_QUESTIONS",
    "HABLYU_BRIEF",
    "HABLYU_TASKS",
    "REVIEW_VERDICT",
    "VERIFY_VERDICT",
    "SHIP_VERDICT",
    "VERIFY_CHECKS",
];
const REPORT_KEYS: [&str; 12] = [
    "message",
    "status",
    "reason",
    "need",
    "verdict",
    "checks",
    "findings",
    "action",
    "write",
    "tasks",
    "questions",
    "consultations",
];
const FENCE: &str = "```";
const UNREADABLE: &str =
    "에이전트의 보고가 정해진 형식과 달라 표시하지 못했습니다. 실행 기록에서 결과를 확인하세요.";

/// The readable part of a reply that is still being written. None while
/// there is nothing to show. `report` marks the steps that owe the host a
/// report. Anywhere else, JSON after a few words is an example.
pub(crate) fn readable(raw: &str, report: bool) -> Option<String> {
    read(raw, report, false)
}

/// The text of a complete reply that the host could not decode.
pub(super) fn undecoded(raw: &str, report: bool) -> String {
    match read(raw, report, true) {
        Some(text) => text,
        None if report => UNREADABLE.to_owned(),
        // The person asked for this JSON.
        None => raw.to_owned(),
    }
}

/// The text of an unfinished reply that an older version stored as it came:
/// a cut-off report, an empty line and the reason for its end. None when the
/// stored text can stay.
pub(crate) fn stored_report(row: &Value) -> Option<String> {
    let text = row["text"]
        .as_str()
        .filter(|_| row["failure"].is_object())?;
    let (raw, reason) = text.rsplit_once("\n\n")?;
    let report = object(raw, true).filter(|json| is_report(json, false))?;
    Some(match message(report) {
        Some(shown) if !shown.trim().is_empty() => format!("{shown}\n\n{reason}"),
        _ => reason.to_owned(),
    })
}

fn read(raw: &str, report: bool, complete: bool) -> Option<String> {
    let text = match object(raw, complete) {
        Some(json) => message(json)?,
        None => prose(raw, report, complete).to_owned(),
    };
    Some(text).filter(|text| !text.trim().is_empty())
}

/// The object of a reply that is nothing but JSON, with or without a code
/// fence. While it is being written, an opening fence can still become one.
fn object(raw: &str, complete: bool) -> Option<&str> {
    let text = raw.trim_start();
    let body = if text.starts_with(FENCE) {
        let (line, body) = text.split_once('\n').unwrap_or((text, ""));
        if !json_fence(line, !complete && body.is_empty()) {
            return None;
        }
        body.trim_start()
    } else if !complete && FENCE.starts_with(text) {
        ""
    } else {
        return text.starts_with('{').then_some(text);
    };
    (body.starts_with('{') || !complete && body.is_empty()).then_some(body)
}

fn json_fence(line: &str, typing: bool) -> bool {
    let language = line.trim().trim_start_matches('`');
    language.is_empty()
        || language.eq_ignore_ascii_case("json")
        || typing && "json".starts_with(language)
}

fn message(json: &str) -> Option<String> {
    ["message", "summary"].iter().find_map(|wanted| {
        let (_, value) = members(json).find(|(key, _)| key == wanted)?;
        Some(string(value)?.0)
    })
}

/// Prose without the lines at its end that are addressed to the host.
fn prose(raw: &str, report: bool, complete: bool) -> &str {
    let end = if report {
        report_start(raw, complete)
    } else {
        raw.len()
    };
    let mut text = raw[..end].trim_end();
    while !text.is_empty() {
        let start = text.rfind('\n').map_or(0, |end| end + 1);
        if !for_host(&text[start..], complete) {
            break;
        }
        text = text[..start].trim_end();
    }
    text
}

fn for_host(line: &str, complete: bool) -> bool {
    let line = line.trim();
    let marks = ['`', '*', '_'];
    let bare = line.trim_matches(marks);
    let (word, rest) = bare.split_once(char::is_whitespace).unwrap_or((bare, ""));
    let word = word.trim_end_matches(marks);
    let typing = !complete && rest.is_empty() && (!word.is_empty() || line.len() < 3);
    TAGS.contains(&word) || typing && TAGS.iter().any(|tag| tag.starts_with(word))
}

/// Where a report begins after some prose, or the end of the text.
fn report_start(text: &str, complete: bool) -> usize {
    let mut inside = false;
    let mut fence = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = line.trim();
        let typing = !complete && !line.ends_with('\n');
        if start.starts_with(FENCE) {
            inside = !inside;
            fence = (inside && json_fence(start, typing)).then_some(offset);
        } else if start.starts_with('{') && (!inside || fence.is_some()) {
            if is_report(text[offset..].trim_start(), complete) {
                return fence.unwrap_or(offset);
            }
            fence = None;
        } else if typing && !inside && !start.is_empty() && FENCE.starts_with(start) {
            return offset;
        } else if !start.is_empty() {
            fence = None;
        }
        offset += line.len();
    }
    fence.filter(|_| !complete).unwrap_or(text.len())
}

/// The first member tells a report from an example while it is being
/// written. A complete one has to have more in common with a report.
fn is_report(json: &str, complete: bool) -> bool {
    let mut keys = members(json).map(|(key, _)| REPORT_KEYS.contains(&key.as_str()));
    if complete {
        keys.filter(|known| *known).count() >= 2
    } else {
        keys.next().unwrap_or_else(|| first_key_is_open(json))
    }
}

fn first_key_is_open(json: &str) -> bool {
    let body = json[1..].trim_start();
    match string(body) {
        Some((_, rest)) => rest.is_none_or(|rest| rest.trim().is_empty()),
        None => body.is_empty(),
    }
}

/// The members of an object as far as they have been written, each with the
/// text from its value on.
struct Members<'a>(&'a str);

fn members(json: &str) -> Members<'_> {
    Members(json.strip_prefix('{').unwrap_or_default())
}

impl<'a> Iterator for Members<'a> {
    type Item = (String, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let text = self
            .0
            .trim_start_matches(|c: char| c == ',' || c.is_whitespace());
        let (key, rest) = string(text)?;
        let value = rest?.trim_start().strip_prefix(':')?.trim_start();
        self.0 = skip(value).unwrap_or_default();
        Some((key, value))
    }
}

/// What follows a complete value. None when the value is cut off.
fn skip(value: &str) -> Option<&str> {
    let mut rest = value;
    let mut depth = 0_usize;
    loop {
        rest = match rest.chars().next()? {
            ',' if depth == 0 => return Some(rest),
            '"' => string(rest)?.1?,
            c => {
                match c {
                    '{' | '[' => depth += 1,
                    '}' | ']' => depth = depth.checked_sub(1)?,
                    _ => {}
                }
                &rest[c.len_utf8()..]
            }
        };
    }
}

/// Decode a string up to its closing quote, or as far as it has been
/// written. The second value is what follows a closed string.
fn string(text: &str) -> Option<(String, Option<&str>)> {
    let body = text.strip_prefix('"')?;
    let mut decoded = String::new();
    let mut chars = body.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some((decoded, Some(&body[at + 1..]))),
            '\\' => match escape(&mut chars) {
                Some(c) => decoded.push(c),
                None => break,
            },
            c => decoded.push(c),
        }
    }
    Some((decoded, None))
}

/// The rest of an escape sequence. None when it is cut off.
fn escape(chars: &mut CharIndices) -> Option<char> {
    Some(match chars.next()?.1 {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'b' => '\u{8}',
        'f' => '\u{c}',
        'u' => return unicode(chars),
        c => c,
    })
}

fn unicode(chars: &mut CharIndices) -> Option<char> {
    let unit = hex(chars)?;
    if !(0xD800..0xDC00).contains(&unit) {
        return Some(char::from_u32(unit).unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    // An emoji takes two escapes. Wait for the second one.
    let mut ahead = chars.clone();
    if ahead.next()?.1 == '\\' && ahead.next()?.1 == 'u' {
        let low = hex(&mut ahead)?;
        if (0xDC00..0xE000).contains(&low) {
            *chars = ahead;
            return char::from_u32(0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00));
        }
    }
    Some(char::REPLACEMENT_CHARACTER)
}

fn hex(chars: &mut CharIndices) -> Option<u32> {
    (0..4).try_fold(0, |value, _| {
        Some(value * 16 + chars.next()?.1.to_digit(16)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MESSAGE: &str = "할인 순서를 고쳤습니다.\n\"쿠폰\" C:\\shop\\cart\t끝 🌏 <a>";

    fn work() -> Value {
        json!({"message":MESSAGE,"status":"done","reason":"none","need":""})
    }

    /// Every possible cut, as the text arrives.
    fn cuts(text: &str) -> impl Iterator<Item = &str> {
        text.char_indices()
            .map(|(at, c)| &text[..at + c.len_utf8()])
    }

    #[test]
    fn a_report_shows_its_message_and_nothing_else_wherever_it_is_cut() {
        // Some programs write every other character as an escape.
        let escaped = work()
            .to_string()
            .chars()
            .map(|c| match c.is_ascii() {
                true => c.to_string(),
                false => c
                    .encode_utf16(&mut [0; 2])
                    .iter()
                    .map(|unit| format!("\\u{unit:04x}"))
                    .collect(),
            })
            .collect::<String>();
        let late = json!({"verdict":"FIX","checks":[{"id":"a","message":"안쪽 {\"message\":\"가짜\"}"}],
            "write":false,"count":-1.5e3,"message":MESSAGE});
        let pretty = serde_json::to_string_pretty(&work()).unwrap();
        for text in [
            work().to_string(),
            escaped,
            late.to_string(),
            format!("```json\n{pretty}\n```"),
            format!("\n```\n{pretty}\n```\n"),
        ] {
            for report in [true, false] {
                for cut in cuts(&text) {
                    if let Some(shown) = readable(cut, report) {
                        assert!(MESSAGE.starts_with(&shown), "{shown:?} from {cut:?}");
                    }
                }
                assert_eq!(readable(&text, report).as_deref(), Some(MESSAGE));
            }
        }
    }

    #[test]
    fn json_without_a_message_waits_and_stays_when_the_person_asked_for_it() {
        let asked = r#"{"name":"shop","scripts":{"message":"build"}}"#;
        assert!(cuts(asked).all(|cut| readable(cut, false).is_none()));
        assert_eq!(undecoded(asked, false), asked);
        assert_eq!(undecoded(asked, true), UNREADABLE);
        assert_eq!(undecoded(r#"{"status":"done","reason"#, true), UNREADABLE);
        assert_eq!(undecoded(r#"{"message":"여기까지"#, true), "여기까지");
    }

    #[test]
    fn lines_for_the_host_never_appear_while_they_are_typed() {
        for tail in [
            "\nHABLYU_RESULT done",
            "\n`HABLYU_RESULT` blocked permission testShell",
            "\n\nHABLYU_QUESTIONS [{\"question\":\"어느 쪽인가요?\"}]\nHABLYU_CONSULT []",
            "\nREVIEW_VERDICT PASS\n",
        ] {
            let text = format!("끝냈습니다.{tail}");
            for cut in cuts(&text) {
                let shown = readable(cut, false).unwrap();
                assert!("끝냈습니다.".starts_with(&shown), "{shown:?} from {cut:?}");
            }
            assert_eq!(undecoded(&text, false), "끝냈습니다.");
        }
        // One capital letter is an answer once the reply is complete.
        assert_eq!(undecoded("정답은\nH", false), "정답은\nH");
    }

    #[test]
    fn a_report_after_prose_is_hidden_but_an_example_is_not() {
        let report =
            json!({"message":"통과","verdict":"PASS","checks":[],"findings":[]}).to_string();
        for text in [
            format!("검토했습니다.\n\n```json\n{report}\n```"),
            format!("검토했습니다.\n{report}"),
        ] {
            for cut in cuts(&text) {
                let shown = readable(cut, true).unwrap();
                assert!("검토했습니다.".starts_with(&shown), "{shown:?}");
            }
            assert_eq!(undecoded(&text, true), "검토했습니다.");
        }
        let example = "설정은 이렇습니다.\n```json\n{\n  \"name\": \"shop\"\n}\n```\n저장했습니다.";
        assert_eq!(readable(example, true).as_deref(), Some(example));
        let reply = "서버는 이렇게 답합니다.\n{\"status\":\"ok\"}\n확인했습니다.";
        assert_eq!(undecoded(reply, true), reply);
        assert_eq!(readable(reply, false).as_deref(), Some(reply));
        let code = "이렇게 바꿨습니다.\n```js\nfunction a()\n{\n  return {\"message\":1};\n}\n```";
        assert_eq!(readable(code, true).as_deref(), Some(code));
        assert_eq!(undecoded(code, true), code);
    }
}
