//! What a person can read of a reply. Some steps owe the host a report in
//! JSON: only the message in it is meant for people. Any other step can give
//! JSON to the person as an example or as the answer itself. A reply that is
//! still being written can be cut off at any character.
use super::{Value, protocol_step, schema};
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
const ANSWER_KEYS: [&str; 4] = ["message", "questions", "questionOptions", "consultations"];
/// Everything else that a report can have.
const REPORT_KEYS: [&str; 17] = [
    "status",
    "reason",
    "need",
    "verdict",
    "checks",
    "findings",
    "action",
    "taskId",
    "write",
    "computerUse",
    "tasks",
    "requirements",
    "planTaskIds",
    "preset",
    "participants",
    "temporaryRoles",
    "summary",
];
const FENCE: &str = "```";
const UNREADABLE: &str =
    "에이전트의 보고가 정해진 형식과 달라 표시하지 못했습니다. 실행 기록에서 결과를 확인하세요.";

/// What a step owes the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Form {
    /// Nothing: the whole reply is for the person.
    Free,
    Work,
    Review,
    Plan,
    Decision,
    Answer,
}

impl Form {
    pub(crate) fn of(n: &Value, st: &Value) -> Self {
        // A scheduled run and the older room API get no form for an answer.
        let given = n["classic"] == true && !n["automationId"].is_string();
        match st["role"].as_str() {
            _ if st["write"] == true => Self::Work,
            Some("review") if n["requiresEdit"] == true => Self::Review,
            Some("plan") => Self::Plan,
            _ if protocol_step(n, st) => Self::Decision,
            _ if given && schema(n, st).is_some() => Self::Answer,
            _ => Self::Free,
        }
    }

    /// Whether a complete object is a report of this kind. An example can use
    /// the same names, so a value decides that only the host asks for.
    fn holds(self, json: &str) -> bool {
        let Ok(v) = serde_json::from_str::<Value>(json) else {
            return false;
        };
        match self {
            Self::Free => false,
            Self::Work => {
                matches!(v["status"].as_str(), Some("done" | "blocked"))
                    && (v["message"].is_string() || v["reason"].is_string())
            }
            Self::Review => matches!(v["verdict"].as_str(), Some("PASS" | "FIX" | "BLOCKED")),
            Self::Plan => v["tasks"].is_array(),
            Self::Decision => v["action"].is_string() || v["write"].is_boolean(),
            Self::Answer => v["questions"].is_array() || v["consultations"].is_array(),
        }
    }
}

/// The readable part of a reply that is still being written. None while
/// there is nothing to show.
pub(crate) fn readable(raw: &str, form: Form) -> Option<String> {
    read(raw, form, false)
}

/// The text of a complete reply that the host could not decode.
pub(super) fn undecoded(raw: &str, form: Form) -> String {
    read(raw, form, true).unwrap_or_else(|| match form {
        Form::Free => raw.to_owned(),
        _ => UNREADABLE.to_owned(),
    })
}

/// Whether an object that is the whole reply of a free step answers the host.
/// A session keeps the form of its earlier answers now and then. Any other
/// object, and a single example in a code fence, is for the person.
pub(super) fn answers_the_host(json: &Value, fenced: bool) -> bool {
    json.as_object().is_none_or(|object| {
        object.keys().all(|key| ANSWER_KEYS.contains(&&**key)) && (!fenced || object.len() > 1)
    })
}

/// The text of an unfinished reply that an older version stored as it came:
/// a cut-off report, an empty line and the reason for its end. None when the
/// stored text can stay.
pub(crate) fn stored_report(row: &Value) -> Option<String> {
    let text = row["text"]
        .as_str()
        .filter(|_| row["failure"].is_object())?;
    let (raw, reason) = text.rsplit_once("\n\n")?;
    let report = report(raw, Form::Work, true, true)
        .filter(|report| report.before.trim().is_empty() && report.behind.trim().is_empty())?;
    Some(match message(report.json) {
        Some(shown) if !shown.trim().is_empty() => format!("{shown}\n\n{reason}"),
        _ => reason.to_owned(),
    })
}

fn read(raw: &str, form: Form, complete: bool) -> Option<String> {
    let text = match form {
        Form::Free => match answer(raw, complete) {
            Some(json) => message(json)?,
            None => prose(raw, complete).to_owned(),
        },
        _ => told(raw, form, complete),
    };
    Some(text).filter(|text| !text.trim().is_empty())
}

/// The object of a free reply that has the form of an answer to the host and
/// nothing else, as far as it has been written.
fn answer(raw: &str, complete: bool) -> Option<&str> {
    let json = Some(raw.trim_start()).filter(|text| text.starts_with('{'))?;
    let mut known = members(json).map(|(key, _)| ANSWER_KEYS.contains(&key.as_str()));
    let fits = match known.next() {
        Some(first) => first && known.all(|known| known),
        None => !complete && first_key_is_open(json),
    };
    let whole = behind(json).is_none_or(|rest| rest.trim().is_empty());
    (fits && whole).then_some(json)
}

/// A reply to the host as people read it. A report is replaced by the message
/// in it. An example stays, and so does everything around them.
fn told(raw: &str, form: Form, complete: bool) -> String {
    let mut parts = Vec::new();
    let mut rest = raw;
    while let Some(report) = report(rest, form, parts.is_empty(), complete) {
        parts.push(prose(report.before, true).to_owned());
        parts.push(message(report.json).unwrap_or_default());
        rest = report.behind.trim_start();
    }
    parts.push(prose(rest, complete).to_owned());
    parts.retain(|part| !part.trim().is_empty());
    parts.join("\n\n")
}

/// A report between the text before it and the text behind it.
struct Report<'a> {
    before: &'a str,
    json: &'a str,
    behind: &'a str,
}

/// Where a line of a reply stands.
enum Place {
    Text,
    /// In a code fence from this offset on that can still hold a report.
    Fence(usize),
    Code,
}

/// The first report in a text. `first` tells that the reply begins here. An
/// object at its very beginning counts as the report until it turns out to be
/// something else.
fn report(text: &str, form: Form, first: bool, complete: bool) -> Option<Report<'_>> {
    let found = |at: usize, json, behind| {
        Some(Report {
            before: &text[..at],
            json,
            behind,
        })
    };
    let mut place = Place::Text;
    let mut offset = 0;
    while let Some(line) = text[offset..].split_inclusive('\n').next() {
        let start = line.trim();
        let typing = !complete && !line.ends_with('\n');
        let mut next = offset + line.len();
        if start.starts_with(FENCE) {
            place = match place {
                Place::Text if json_fence(start, typing) => Place::Fence(offset),
                Place::Text => Place::Code,
                _ => Place::Text,
            };
        } else if start.starts_with('{') && !matches!(place, Place::Code) {
            let json = text[offset..].trim_start();
            let (at, fenced) = match place {
                Place::Fence(at) => (at, true),
                _ => (offset, false),
            };
            let alone = first && text[..at].trim().is_empty();
            let Some(rest) = behind(json) else {
                // Nothing inside of an example is a report either.
                return found(at, json, "").filter(|_| is_begun(json, alone, complete));
            };
            let end = if fenced {
                behind_fence(rest, complete)
            } else {
                Some(rest)
            };
            let object = &json[..json.len() - rest.len()];
            if let Some(end) = end.filter(|end| {
                form.holds(object) || alone && end.trim().is_empty() && has_no_other_key(object)
            }) {
                return found(at, object, end);
            }
            next = text.len() - rest.len();
            if fenced {
                place = Place::Code;
            }
        } else if matches!(place, Place::Text) {
            if typing && !start.is_empty() && FENCE.starts_with(start) {
                return found(offset, "", "");
            }
        } else if !start.is_empty() {
            place = Place::Code;
        }
        offset = next;
    }
    match place {
        Place::Fence(at) if !complete => found(at, "", ""),
        _ => None,
    }
}

/// Whether an object that is not closed is a report, as far as it can tell.
fn is_begun(json: &str, alone: bool, complete: bool) -> bool {
    match members(json).next() {
        _ if alone && !complete => true,
        Some(_) => has_no_other_key(json),
        None => alone || first_key_is_open(json),
    }
}

fn has_no_other_key(json: &str) -> bool {
    members(json)
        .all(|(key, _)| ANSWER_KEYS.contains(&key.as_str()) || REPORT_KEYS.contains(&key.as_str()))
}

fn json_fence(line: &str, typing: bool) -> bool {
    let language = line.trim().trim_start_matches('`');
    language.is_empty()
        || language.eq_ignore_ascii_case("json")
        || typing && "json".starts_with(language)
}

/// What follows a code fence whose object is closed. None if there is more
/// in the fence than this object.
fn behind_fence(rest: &str, complete: bool) -> Option<&str> {
    let rest = rest.trim_start();
    match rest.strip_prefix(FENCE) {
        Some(end) => Some(end.trim_start_matches('`')),
        None => (rest.is_empty() || !complete && FENCE.starts_with(rest)).then_some(""),
    }
}

fn message(json: &str) -> Option<String> {
    ["message", "summary"].iter().find_map(|wanted| {
        let (_, value) = members(json).find(|(key, _)| key == wanted)?;
        Some(string(value)?.0)
    })
}

/// Text without the lines at its end that are addressed to the host.
fn prose(raw: &str, complete: bool) -> &str {
    let mut text = raw.trim_end();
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

/// What follows an object. None while it is not closed.
fn behind(json: &str) -> Option<&str> {
    let mut rest = json;
    let mut depth = 0_usize;
    loop {
        rest = match rest.chars().next()? {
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
        if depth == 0 {
            return Some(rest);
        }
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
    const FORMS: [Form; 5] = [
        Form::Work,
        Form::Review,
        Form::Plan,
        Form::Decision,
        Form::Answer,
    ];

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
        let answer = json!({"message":MESSAGE,"questions":[],"questionOptions":[]}).to_string();
        let pretty = serde_json::to_string_pretty(&work()).unwrap();
        for (text, form) in [
            (work().to_string(), Form::Work),
            (escaped, Form::Work),
            (late.to_string(), Form::Review),
            (format!("```json\n{pretty}\n```"), Form::Work),
            (format!("\n```\n{pretty}\n```\n"), Form::Work),
            (answer.clone(), Form::Answer),
            // A session can keep the form when nobody asks for it any more.
            (answer, Form::Free),
        ] {
            for cut in cuts(&text) {
                if let Some(shown) = readable(cut, form) {
                    assert!(MESSAGE.starts_with(&shown), "{shown:?} from {cut:?}");
                }
            }
            assert_eq!(readable(&text, form).as_deref(), Some(MESSAGE));
            assert_eq!(undecoded(&text, form), MESSAGE);
        }
    }

    #[test]
    fn every_name_in_a_form_of_the_host_is_known() {
        let mut run = json!({"classic":true,"mode":"discuss","pool":["codex"],"requiresEdit":true});
        for step in [
            json!({"role":"decide"}),
            json!({"role":"steer"}),
            json!({"role":"plan"}),
            json!({"role":"work","write":true}),
            json!({"role":"work","stepId":"answer"}),
        ] {
            let form = schema(&run, &step).unwrap();
            for key in form["properties"].as_object().unwrap().keys() {
                assert!(has_no_other_key(&json!({key:1}).to_string()), "{key}");
            }
            assert_ne!(Form::of(&run, &step), Form::Free);
        }
        let review = json!({"role":"review"});
        let form = super::super::review_schema(&run, &review).unwrap();
        for key in form["properties"].as_object().unwrap().keys() {
            assert!(has_no_other_key(&json!({key:1}).to_string()), "{key}");
        }
        assert_eq!(Form::of(&run, &review), Form::Review);
        run["named"] = json!(true);
        let answer = json!({"role":"work","stepId":"answer"});
        assert_eq!(Form::of(&run, &answer), Form::Free);
    }

    #[test]
    fn json_in_a_free_answer_is_for_the_person() {
        let fence = "```json\n{ \"message\": \"Not found\", \"code\": 404 }\n```";
        for text in [
            format!("{fence}\n\n찾는 주문이 없으면 위와 같이 응답합니다.\n\n1. code는 HTTP 상태입니다."),
            fence.into(),
            "```json\n{ \"summary\": \"요약 A\" }\n```\n\n둘째 예시입니다.\n\n```json\n{ \"summary\": \"요약 B\" }\n```".into(),
            "```\n{ \"message\": \"hi\" }\n```\n설명입니다.".into(),
            "```json\n{\"message\":\"hi\"}\n```".into(),
            r#"{"message":"안녕"} 형식으로 보내면 됩니다. 나머지는 선택입니다."#.into(),
            "{\"message\":\"시작\"}\n{\"message\":\"실패\"}".into(),
            r#"{"title":"주간 회의","summary":"배포 일정","actions":["서버 점검"]}"#.into(),
            r#"{"to":"고객","message":"배송이 늦어집니다","code":17}"#.into(),
            r#"{"message":"배송이 늦어집니다","to":"고객"}"#.into(),
            r#"[{"message":"첫째"},{"message":"둘째"}]"#.into(),
        ] as [String; 11]
        {
            assert_eq!(undecoded(&text, Form::Free), text);
            assert_eq!(readable(&text, Form::Free), Some(text.clone()));
            for cut in cuts(&text) {
                let shown = readable(cut, Form::Free).unwrap_or_default();
                // So far it can still be an answer to the host.
                let open = cut.starts_with("{\"message\":")
                    && cut
                        .split_once('}')
                        .is_none_or(|(_, rest)| rest.trim().is_empty());
                assert!(text.starts_with(&shown) || open, "{shown:?} from {cut:?}");
            }
        }
    }

    #[test]
    fn a_report_loses_neither_the_text_behind_it_nor_an_example() {
        let report = work();
        for (text, shown) in [
            (
                format!("{report}\n\n남은 일은 없습니다.\nHABLYU_RESULT done"),
                format!("{MESSAGE}\n\n남은 일은 없습니다."),
            ),
            (
                format!("```json\n{report}\n```\n남은 일은 없습니다."),
                format!("{MESSAGE}\n\n남은 일은 없습니다."),
            ),
            (
                format!("먼저 확인했습니다.\n{report} 끝입니다."),
                format!("먼저 확인했습니다.\n\n{MESSAGE}\n\n끝입니다."),
            ),
            (
                format!("{report}{}", json!({"message":"둘째","status":"done"})),
                format!("{MESSAGE}\n\n둘째"),
            ),
        ] {
            for cut in cuts(&text) {
                let part = readable(cut, Form::Work).unwrap_or_default();
                assert!(shown.starts_with(&part), "{part:?} from {cut:?}");
            }
            assert_eq!(undecoded(&text, Form::Work), shown);
        }
        for example in [
            r#"{ "message": "Not found" } 를 돌려주도록 바꿨습니다."#,
            "```json\n{ \"message\": \"Not found\", \"code\": 404 }\n```\n\n위 형식으로 바꿨습니다.",
            "{\"status\":\"error\",\"message\":\"Not found\"}\n\n위 형식으로 바꿨습니다.",
            "응답은 이렇습니다.\n{\"status\":\"ok\",\"message\":\"정상\"}\n확인했습니다.",
            "```json\n{\"message\":\"a\"}\n{\"message\":\"b\"}\n```\n두 줄을 남깁니다.",
            "{\n  \"rows\": [\n    {\"message\":\"a\",\"status\":\"done\"}\n  ]\n}\n이런 목록입니다.",
            r#"{"name":"shop","version":"1.0.0"}"#,
        ] {
            for form in FORMS {
                assert_eq!(undecoded(example, form), example, "{form:?}");
                assert_eq!(readable(example, form).as_deref(), Some(example));
            }
        }
    }

    #[test]
    fn a_report_without_a_message_waits_and_is_explained_at_the_end() {
        let asked = r#"{"status":"done","reason":"none"}"#;
        assert!(cuts(asked).all(|cut| readable(cut, Form::Work).is_none()));
        for raw in [
            asked,
            r#"{"status":"done","reason"#,
            r#"{message: "따옴표 없는 이름", status: "done"}"#,
        ] {
            assert_eq!(undecoded(raw, Form::Work), UNREADABLE);
            assert_eq!(undecoded(raw, Form::Free), raw);
        }
        let begun = r#"{"message":"여기까지"#;
        assert_eq!(undecoded(begun, Form::Work), "여기까지");
        assert_eq!(undecoded(begun, Form::Free), "여기까지");
        let example = r#"{"code":404,"message":"여기까지"#;
        assert_eq!(undecoded(example, Form::Work), example);
        assert_eq!(undecoded(example, Form::Free), example);
    }

    #[test]
    fn lines_for_the_host_never_appear_while_they_are_typed() {
        for tail in [
            "\nHABLYU_RESULT done",
            "\n`HABLYU_RESULT` blocked permission testShell",
            "\n\nHABLYU_QUESTIONS [{\"question\":\"어느 쪽인가요?\"}]\nHABLYU_CONSULT []",
            "\nREVIEW_VERDICT PASS\n",
        ] {
            for start in ["끝냈습니다.", "{\"a\":1}\n끝냈습니다."] {
                let text = format!("{start}{tail}");
                for cut in cuts(&text) {
                    let shown = readable(cut, Form::Free).unwrap_or_default();
                    assert!(start.starts_with(&shown), "{shown:?} from {cut:?}");
                }
                assert_eq!(undecoded(&text, Form::Free), start);
            }
        }
        // One capital letter is an answer once the reply is complete.
        assert_eq!(undecoded("정답은\nH", Form::Free), "정답은\nH");
    }

    #[test]
    fn a_report_after_prose_is_replaced_but_an_example_is_not() {
        let report =
            json!({"message":"통과","verdict":"PASS","checks":[],"findings":[]}).to_string();
        for text in [
            format!("검토했습니다.\n\n```json\n{report}\n```"),
            format!("검토했습니다.\n{report}"),
        ] {
            for cut in cuts(&text) {
                let shown = readable(cut, Form::Review).unwrap();
                assert!("검토했습니다.\n\n통과".starts_with(&shown), "{shown:?}");
            }
            assert_eq!(undecoded(&text, Form::Review), "검토했습니다.\n\n통과");
        }
        for example in [
            "설정은 이렇습니다.\n```json\n{\n  \"name\": \"shop\"\n}\n```\n저장했습니다.",
            "서버는 이렇게 답합니다.\n{\"status\":\"ok\"}\n확인했습니다.",
            "이렇게 바꿨습니다.\n```js\nfunction a()\n{\n  return {\"message\":1};\n}\n```",
        ] {
            assert_eq!(readable(example, Form::Work).as_deref(), Some(example));
            assert_eq!(undecoded(example, Form::Work), example);
        }
    }
}
