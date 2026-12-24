//! Why a provider ended a turn. The CLIs name the same condition as a typed
//! kind, as an HTTP status or only in a sentence. Typed fields decide first,
//! because a sentence may quote another error.
use crate::studio::classic::rooms;
use serde_json::Value;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const DETAIL: usize = 200;
// Antigravity reports upstream failures as a short `⚠` notice inside an
// otherwise normal `end_turn`. Longer text is a real answer.
const NOTICE: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Failure {
    pub code: &'static str,
    /// One line in the words of the provider.
    pub detail: Option<String>,
    /// When a used-up limit opens again.
    pub resets_at: Option<String>,
    /// How long the CLI itself already waited between its own attempts.
    pub waited: Duration,
}

/// The result of a turn only carries a code. The words behind it wait here
/// for the caller.
#[derive(Clone, Default)]
pub(crate) struct Slot(Arc<Mutex<Option<Failure>>>);

impl Slot {
    fn lock(&self) -> MutexGuard<'_, Option<Failure>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(super) fn clear(&self) {
        *self.lock() = None;
    }
    pub(super) fn keep(&self, failure: Failure) -> &'static str {
        let code = failure.code;
        *self.lock() = Some(failure);
        code
    }
    pub(crate) fn get(&self) -> Option<Failure> {
        self.lock().clone()
    }
}

/// What the CLI reported on the way: its own attempts and a used-up limit.
#[derive(Default)]
pub(super) struct Notices {
    resets_at: Option<i64>,
    waited: Duration,
    announced: bool,
}

impl Notices {
    /// Names the cause the first time that the CLI repeats a request itself.
    pub(super) fn observe(&mut self, row: &Value) -> Option<&'static str> {
        self.resets_at = used_up_until(row).or(self.resets_at);
        let (cause, delay) = own_attempt(row)?;
        self.waited += delay;
        (!std::mem::replace(&mut self.announced, true)).then_some(cause)
    }

    pub(super) fn complete(&self, mut failure: Failure) -> Failure {
        failure.waited = self.waited;
        if failure.code == "QUOTA_LIMIT" && failure.resets_at.is_none() {
            failure.resets_at = self.resets_at.and_then(iso);
        }
        failure
    }
}

/// Claude and Codex announce that they send a failed request again. Such a
/// row carries an error, but the turn goes on.
fn own_attempt(row: &Value) -> Option<(&'static str, Duration)> {
    if row["type"] == "system" && row["subtype"] == "api_retry" {
        let delay = Duration::from_millis(row["retry_delay_ms"].as_f64().unwrap_or(0.0) as u64);
        // Without a status there was no answer at all.
        let cause = if row["error_status"].is_null() {
            "OFFLINE"
        } else {
            of_row(row).code
        };
        return Some((cause, delay));
    }
    (row["method"] == "error" && row["params"]["willRetry"] == true)
        .then(|| (of_row(&row["params"]).code, Duration::ZERO))
}

fn iso(at: i64) -> Option<String> {
    let at = OffsetDateTime::from_unix_timestamp(at).ok()?;
    at.format(&Rfc3339).ok()
}

fn used_up_until(row: &Value) -> Option<i64> {
    let claude = &row["rate_limit_info"];
    if claude["status"] == "rejected" {
        return claude["resetsAt"].as_i64();
    }
    let codex = &row["params"]["rateLimits"];
    [&codex["primary"], &codex["secondary"]]
        .into_iter()
        .filter(|window| {
            window["usedPercent"]
                .as_f64()
                .is_some_and(|used| used >= 100.0)
        })
        .filter_map(|window| window["resetsAt"].as_i64())
        .max()
}

/// What the screen says while a request waits for another attempt.
pub(super) fn waiting(code: &str) -> &'static str {
    if code == "OFFLINE" {
        "인터넷에 연결하지 못했습니다."
    } else {
        "제공사 서버가 혼잡합니다."
    }
}

/// What a typed field proves. A broad one can be narrowed down by the
/// sentence next to it, but only to the codes that are listed with it.
type Class = (&'static str, &'static [&'static str]);
const LOGIN: Class = ("LOGIN_REQUIRED", &[]);
const QUOTA: Class = ("QUOTA_LIMIT", &["OVERLOADED"]);
const SERVER: Class = ("OVERLOADED", &["OFFLINE"]);
const NETWORK: Class = ("OFFLINE", &[]);
const CONTEXT: Class = ("CONTEXT_FULL", &[]);
const MODEL: Class = ("MODEL_UNAVAILABLE", &[]);
const REQUEST: Class = ("PROVIDER_ERROR", &["CONTEXT_FULL", "MODEL_UNAVAILABLE"]);
const OTHER: Class = ("PROVIDER_ERROR", &[]);

/// Whole phrases of known CLI versions. A single word such as "limit" or
/// "network" also appears in errors about something else.
const PHRASES: [(&str, &[&str]); 6] = [
    (
        "OVERLOADED",
        &[
            " overloaded ",
            " is at capacity ",
            " no capacity available ",
            " experiencing high demand ",
            " not your usage limit ",
            " service is currently unavailable ",
            " server side issue ",
        ],
    ),
    (
        "QUOTA_LIMIT",
        &[
            " 429 too many requests ",
            " credit balance is too low ",
            " insufficient credits ",
            " out of credits ",
            " out of usage credits ",
            " rate limit error ",
            " rate limited ",
            " hit your limit ",
            " hit your 5 hour limit ",
            " limit resets ",
            " individual quota reached ",
            " usage quota exceeded ",
            " account quota exceeded ",
            " exceeded your current quota ",
        ],
    ),
    (
        "LOGIN_REQUIRED",
        &[
            " not logged in ",
            " please run login ",
            " login expired ",
            " invalid api key ",
            " oauth token revoked ",
            " oauth token has expired ",
            " failed to authenticate ",
            " sign in again ",
            " invalid authentication credentials ",
        ],
    ),
    (
        "CONTEXT_FULL",
        &[
            " prompt is too long ",
            " s context window ",
            " exceeds the context window ",
            " maximum context length ",
            " context length exceeded ",
            " input token count exceeds ",
        ],
    ),
    (
        "MODEL_UNAVAILABLE",
        &[
            " issue with the selected model ",
            " model is not supported ",
            " model is not available ",
            " model not found ",
            " model requires a newer version ",
            " does not exist or you do not have access to it ",
        ],
    ),
    (
        "OFFLINE",
        &[
            " unable to connect to api ",
            " connection to the api was lost ",
            " check your internet connection ",
            " api error connection error ",
            " api error request timed out ",
            " error sending request for url ",
        ],
    ),
];

fn kind(name: &str) -> Option<Class> {
    if let Ok(code) = name.parse() {
        return status(code);
    }
    Some(match name {
        "authentication_failed"
        | "authentication_error"
        | "oauth_org_not_allowed"
        | "verification_required"
        | "cloud_credential_error"
        | "unauthorized"
        | "UNAUTHENTICATED" => LOGIN,
        "rate_limit"
        | "rate_limit_error"
        | "billing_error"
        | "usage_limit_reached"
        | "insufficient_quota"
        | "usageLimitExceeded"
        | "rateLimitExceeded"
        | "apiKeySpendLimitExceeded"
        | "projectSpendLimitExceeded"
        | "organizationSpendLimitExceeded"
        | "gatewaySpendLimitExceeded"
        | "RESOURCE_EXHAUSTED" => QUOTA,
        "overloaded"
        | "overloaded_error"
        | "server_error"
        | "api_error"
        | "timeout_error"
        | "serverOverloaded"
        | "internalServerError"
        | "flexUnavailable"
        | "policyCapacityUnavailable"
        | "UNAVAILABLE"
        | "INTERNAL"
        | "ABORTED"
        | "DEADLINE_EXCEEDED" => SERVER,
        "contextWindowExceeded" | "sessionBudgetExceeded" | "context_length_exceeded" => CONTEXT,
        "modelNotFound" | "model_not_found" => MODEL,
        "badRequest"
        | "invalid_request"
        | "invalid_request_error"
        | "not_found_error"
        | "INVALID_ARGUMENT"
        | "NOT_FOUND" => REQUEST,
        _ => return None,
    })
}

fn status(code: u64) -> Option<Class> {
    Some(match code {
        401 => LOGIN,
        402 | 429 => QUOTA,
        400 | 404 => REQUEST,
        408 | 500..=599 => SERVER,
        403..=499 => OTHER,
        _ => return None,
    })
}

/// Codex wraps the HTTP status in the name of the failed stage. Without a
/// status there was no answer at all.
fn codex_stage(info: &Value) -> Option<Class> {
    let (stage, reply) = info.as_object()?.iter().next()?;
    let Some(code) = reply["httpStatusCode"].as_u64() else {
        return Some(NETWORK);
    };
    // Repeated 429 answers mean a busy server. A used-up plan has its own kind.
    if stage == "responseTooManyFailedAttempts" && code == 429 {
        return Some(SERVER);
    }
    status(code)
}

/// A name that no known version uses still proves that the error is typed.
fn unknown_kind(name: &str) -> bool {
    !matches!(name, "" | "unknown" | "error" | "other")
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn typed(row: &Value) -> Option<Class> {
    let error = &row["error"];
    let info = &error["codexErrorInfo"];
    let names = || {
        [error, info, &error["code"], &error["type"]]
            .into_iter()
            .filter_map(Value::as_str)
    };
    let codes = [
        &row["api_error_status"],
        &error["code"],
        &error["data"]["httpStatusCode"],
    ];
    names()
        .find_map(kind)
        .or_else(|| codes.into_iter().filter_map(Value::as_u64).find_map(status))
        .or_else(|| codex_stage(info))
        .or_else(|| {
            // Standard JSON-RPC errors describe the call, not the account.
            let protocol = matches!(error["code"].as_i64(), Some(-32603..=-32600 | -32700));
            (protocol || names().any(unknown_kind)).then_some(OTHER)
        })
}

/// The sentences of an error row, the one meant for the user first.
fn texts(row: &Value) -> impl Iterator<Item = &str> {
    let error = &row["error"];
    let listed = [&row["errors"], &row["message"]["content"]].map(Value::as_array);
    [&row["result"], &error["message"]]
        .into_iter()
        .chain(
            listed
                .into_iter()
                .flatten()
                .flatten()
                .map(|v| v.get("text").unwrap_or(v)),
        )
        .chain([error, &error["data"]])
        .filter_map(Value::as_str)
        .filter(|text| !text.trim().is_empty())
}

/// The words of a text between single spaces, so that a phrase never
/// matches a part of a longer number or word.
fn words(text: &str) -> String {
    let mut words = String::from(" ");
    for word in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        words.push_str(word);
        words.push(' ');
    }
    words.make_ascii_lowercase();
    words
}

/// `API Error: 529 …` or `unexpected status 401 Unauthorized`.
fn stated_status(words: &str) -> Option<Class> {
    [" api error ", " http ", " status ", " status code "]
        .iter()
        .find_map(|name| {
            let (_, rest) = words.split_once(name)?;
            status(rest.split(' ').next()?.parse().ok()?)
        })
}

/// "Weekly limit reached", but not "maximum token limit exceeded".
fn limit_reached(words: &str) -> bool {
    words.starts_with(" quota exceeded ")
        || words.starts_with(" quota reached ")
        || words.match_indices(" limit ").any(|(at, marker)| {
            let kind = &words[..at];
            let state = &words[at + marker.len()..];
            [
                " rate", " usage", " spend", " 5 hour", " hourly", " daily", " weekly", " session",
            ]
            .iter()
            .any(|period| kind.ends_with(period))
                && ["reached ", "exceeded ", "hit "]
                    .iter()
                    .any(|word| state.starts_with(word))
        })
}

fn code(class: Option<Class>, said: &[String]) -> &'static str {
    let class = class.or_else(|| said.iter().find_map(|text| stated_status(text)));
    let phrase = PHRASES
        .iter()
        .filter(|(code, _)| class.is_none_or(|(_, narrower)| narrower.contains(code)))
        .find(|(code, phrases)| {
            said.iter().any(|text| {
                phrases.iter().any(|phrase| text.contains(phrase))
                    || *code == "QUOTA_LIMIT" && limit_reached(text)
            })
        });
    match (phrase, class) {
        (Some((code, _)), _) => code,
        (None, Some((code, _))) => code,
        (None, None) => "PROVIDER_ERROR",
    }
}

/// The first brace that a field name follows. Any other is part of a sentence.
fn body_start(text: &str) -> Option<usize> {
    text.match_indices('{')
        .map(|(at, _)| at)
        .find(|at| text[at + 1..].trim_start().starts_with('"'))
}

/// `API Error: 529 {"error":{"message":"Overloaded"}}` without the JSON. A
/// message may itself be a body of the server behind the provider.
fn without_body(text: &str) -> String {
    let Some(at) = body_start(text) else {
        return text.to_owned();
    };
    let before = text[..at].trim_end_matches(|c: char| c == '[' || c.is_whitespace());
    let body = serde_json::Deserializer::from_str(&text[at..])
        .into_iter::<Value>()
        .next();
    let body = body.and_then(|value| value.ok()).unwrap_or_default();
    let said = [
        &body["error"]["message"],
        &body["message"],
        &body["detail"],
        &body["error_description"],
        &body["error"],
    ];
    match said.into_iter().find_map(Value::as_str) {
        Some(said) => format!("{before} {}", without_body(said)),
        None => before.trim_end_matches(':').to_owned(),
    }
}

fn detail(text: &str) -> Option<String> {
    let said = without_body(text);
    let line = said.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if rooms::contains_credential(&line) {
        return None;
    }
    if line.chars().count() <= DETAIL {
        return Some(line);
    }
    let mut cut: String = line.chars().take(DETAIL - 1).collect();
    cut.push('…');
    Some(cut)
}

pub(super) fn of_row(row: &Value) -> Failure {
    let said: Vec<_> = texts(row).map(words).collect();
    Failure {
        code: code(typed(row), &said),
        detail: texts(row).next().and_then(detail),
        ..Failure::default()
    }
}

/// The host has not been asked about a command.
pub(super) fn unasked(code: &'static str, why: &str) -> Failure {
    Failure {
        code,
        detail: detail(why),
        ..Failure::default()
    }
}

/// An error about the launch options with which Claude has to ask. A version
/// that does not know one of them names it as well.
pub(super) fn names_the_question(row: &Value) -> bool {
    row["is_error"] == true && texts(row).any(asks_in_vain)
}

/// The same in the log of a CLI that ended without a row.
pub(super) fn asks_in_vain(text: &str) -> bool {
    let has = |line: &str, words: &[&str]| words.iter().any(|word| line.contains(word));
    text.lines().any(|line| {
        let line = line.to_ascii_lowercase();
        has(&line, &["--permission-prompt-tool", "--settings"])
            && has(&line, &["not found", "unknown option", "must be"])
    })
}

pub(super) fn said(row: &Value) -> Option<String> {
    texts(row).next().map(str::to_owned)
}

/// Only for a CLI that ended without an error row. Its log also contains
/// warnings of other programs, so just the unmistakable causes count.
pub(super) fn of_log(log: &str) -> Option<&'static str> {
    log.lines()
        .rev()
        .map(|line| code(None, &[words(line)]))
        .find(|code| matches!(*code, "QUOTA_LIMIT" | "LOGIN_REQUIRED"))
}

pub(super) fn notice_line(text: &str) -> Option<&str> {
    let line = text.trim();
    (line.len() <= NOTICE).then_some(())?;
    let rest = line.strip_prefix('⚠')?;
    Some(rest.trim_start_matches(|c: char| c == '\u{fe0f}' || c.is_whitespace()))
}

/// Text that may still become an Anti error notice. Held back from streaming.
pub(super) fn maybe_notice(text: &str) -> bool {
    notice_line(text).is_some()
        || text
            .trim_end()
            .rsplit_once('\n')
            .is_some_and(|(_, line)| notice_line(line).is_some())
}

/// `⚠ NOT_FOUND (code 404): …` or `⚠ Individual quota reached. …`, as the
/// whole answer or as the last line after partial output.
pub(super) fn of_anti(text: &str) -> Option<Failure> {
    anti_notice(text).or_else(|| anti_notice(text.trim_end().rsplit('\n').next()?))
}

fn anti_notice(text: &str) -> Option<Failure> {
    let line = notice_line(text)?;
    let class = if line
        .to_ascii_lowercase()
        .starts_with("individual quota reached")
    {
        QUOTA
    } else {
        let (status, tail) = line.split_once(" (code ")?;
        let (number, _) = tail.split_once("):")?;
        let known = !line.contains(['\r', '\n'])
            && !status.is_empty()
            && status.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit());
        if !known {
            return None;
        }
        kind(number).or_else(|| kind(status)).unwrap_or(OTHER)
    };
    Some(Failure {
        code: code(Some(class), &[words(line)]),
        detail: detail(line),
        resets_at: resets_in(line)
            .and_then(|left| iso(OffsetDateTime::now_utc().unix_timestamp() + left)),
        ..Failure::default()
    })
}

/// `Resets in 46h20m15s.`
fn resets_in(text: &str) -> Option<i64> {
    let (_, rest) = text.split_once("Resets in ")?;
    let (mut total, mut number) = (0, 0);
    for c in rest.chars() {
        let unit = match c {
            '0'..='9' if number < 100_000 => {
                number = number * 10 + i64::from(c.to_digit(10)?);
                continue;
            }
            'd' => 86_400,
            'h' => 3_600,
            'm' => 60,
            's' => 1,
            _ => break,
        };
        total += number * unit;
        number = 0;
    }
    (total > 0).then_some(total)
}

/// Older hosts saved ACP transport notices as Antigravity answers.
/// Use only for legacy Antigravity rows without a receipt.
pub(crate) fn legacy_anti_notice(text: &str) -> bool {
    of_anti(text).is_some()
}

/// Claude has no conversation to resume. Never infer that from an error
/// that names another reason.
pub(super) fn lost_session(row: &Value) -> bool {
    (row["api_error_status"] == 404 || typed(row).is_none()) && texts(row).any(expired_session)
}

// Only used for a failed resume RPC or a Claude startup failure before
// the first event. Never infer a restart from an in-progress turn's text.
pub(super) fn expired_session(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "no conversation found",
        "no rollout found",
        "could not resume",
        "cannot resume",
        "resume is unavailable",
    ]
    .iter()
    .any(|p| text.contains(p))
        || ["session", "thread", "conversation"].iter().any(|noun| {
            text.split_once(noun).is_some_and(|(_, rest)| {
                ["not found", "expired", "invalid", "unknown", "missing"]
                    .iter()
                    .any(|p| rest.contains(p))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text_code(text: &str) -> &'static str {
        code(None, &[words(text)])
    }

    #[test]
    fn only_rate_or_usage_failures_are_quota_text() {
        for text in [
            "You've hit your limit · resets 3pm (Asia/Seoul)",
            "You've hit your 5-hour limit",
            "Claude AI usage limit reached|1736000000",
            "5-hour limit reached ∙ resets 2pm",
            "Weekly limit reached",
            "Session limit reached • resets 11pm",
            "Credit balance is too low",
            "API Error: 429 Too Many Requests",
            "rate_limit_error",
            "Individual quota reached.",
        ] {
            assert_eq!(text_code(text), "QUOTA_LIMIT", "{text}");
        }
        for text in [
            "port 4290 refused",
            "connect ECONNREFUSED 127.0.0.1:1429",
            "connect ECONNREFUSED 127.0.0.1:429",
            "Request failed: disk quota exceeded",
            "Failed to query rate limits or credit balance",
            "Maximum token limit exceeded",
            "the limit is 10",
            "",
        ] {
            assert_eq!(text_code(text), "PROVIDER_ERROR", "{text}");
        }
    }

    // The sentences of the installed CLIs, as they arrive without a type.
    #[test]
    fn a_sentence_names_its_cause() {
        for (text, expected) in [
            ("Not logged in · Please run /login", "LOGIN_REQUIRED"),
            ("Invalid API key · Please run /login", "LOGIN_REQUIRED"),
            ("Invalid API key, unable to check quota", "LOGIN_REQUIRED"),
            (
                "Failed to authenticate. API Error: 401 OAuth token has expired.",
                "LOGIN_REQUIRED",
            ),
            (
                "Your access token could not be refreshed. Please log out and sign in again.",
                "LOGIN_REQUIRED",
            ),
            (
                "API Error: 529 {\"error\":{\"message\":\"Overloaded\"}}",
                "OVERLOADED",
            ),
            ("API Error: 500 Internal server error", "OVERLOADED"),
            (
                "API Error: Repeated 529 Overloaded errors. The API is at capacity.",
                "OVERLOADED",
            ),
            (
                "API Error: Server is temporarily limiting requests (not your usage limit)",
                "OVERLOADED",
            ),
            (
                "Selected model is at capacity. Please try a different model.",
                "OVERLOADED",
            ),
            ("API Error: Connection error.", "OFFLINE"),
            ("API Error: Unable to connect to API (ENOTFOUND)", "OFFLINE"),
            (
                "API Error: Connection to the API was lost (ECONNRESET)",
                "OFFLINE",
            ),
            ("Prompt is too long", "CONTEXT_FULL"),
            (
                "Codex ran out of room in the model's context window. Start a new thread.",
                "CONTEXT_FULL",
            ),
            (
                "There's an issue with the selected model (x). It may not exist.",
                "MODEL_UNAVAILABLE",
            ),
            (
                "The 'x' model is not supported when using Codex with a ChatGPT account.",
                "MODEL_UNAVAILABLE",
            ),
        ] {
            assert_eq!(text_code(text), expected, "{text}");
        }
    }

    #[test]
    fn a_typed_field_decides_before_a_sentence() {
        let claude = |kind: &str, text: &str| json!({"type":"assistant","error":kind,"message":{"content":[{"type":"text","text":text}]}});
        let codex = |info: Value, text: &str| json!({"status":"failed","error":{"message":text,"codexErrorInfo":info}});
        for (row, expected) in [
            (
                json!({"is_error":true,"errors":["Claude AI usage limit reached|1736000000"]}),
                "QUOTA_LIMIT",
            ),
            (
                json!({"is_error":true,"api_error_status":429,"result":"x"}),
                "QUOTA_LIMIT",
            ),
            (claude("rate_limit", ""), "QUOTA_LIMIT"),
            (
                claude("billing_error", "Credit balance is too low"),
                "QUOTA_LIMIT",
            ),
            (claude("unknown", "Weekly limit reached"), "QUOTA_LIMIT"),
            (
                claude("authentication_failed", "Usage limit reached"),
                "LOGIN_REQUIRED",
            ),
            (claude("overloaded", "Overloaded"), "OVERLOADED"),
            (
                claude("server_error", "API Error: 500 Internal server error"),
                "OVERLOADED",
            ),
            (
                claude("server_error", "Unable to connect to API (ENOTFOUND)"),
                "OFFLINE",
            ),
            (
                claude("invalid_request", "Prompt is too long"),
                "CONTEXT_FULL",
            ),
            (
                claude("invalid_request", "API Error: 400 messages: at least one"),
                "PROVIDER_ERROR",
            ),
            (claude("model_not_found", ""), "MODEL_UNAVAILABLE"),
            (
                claude("account_on_hold", "Weekly limit reached"),
                "PROVIDER_ERROR",
            ),
            (
                json!({"api_error_status":401,"result":"HTTP 429 Too Many Requests"}),
                "LOGIN_REQUIRED",
            ),
            (codex(json!("usageLimitExceeded"), ""), "QUOTA_LIMIT"),
            (
                codex(json!({"httpConnectionFailed":{"httpStatusCode":429}}), ""),
                "QUOTA_LIMIT",
            ),
            (
                codex(
                    json!({"responseTooManyFailedAttempts":{"httpStatusCode":429}}),
                    "exceeded retry limit, last status: 429 Too Many Requests",
                ),
                "OVERLOADED",
            ),
            (
                codex(
                    json!({"httpConnectionFailed":{"httpStatusCode":503}}),
                    "HTTP 429",
                ),
                "OVERLOADED",
            ),
            (
                codex(
                    json!({"responseStreamDisconnected":{"httpStatusCode":null}}),
                    "",
                ),
                "OFFLINE",
            ),
            (
                codex(json!("unauthorized"), "Usage limit reached"),
                "LOGIN_REQUIRED",
            ),
            (codex(json!("contextWindowExceeded"), ""), "CONTEXT_FULL"),
            (
                codex(json!("badRequest"), "The 'x' model is not supported"),
                "MODEL_UNAVAILABLE",
            ),
            (codex(json!("serverOverloaded"), ""), "OVERLOADED"),
            (codex(json!("cyberPolicy"), "Overloaded"), "PROVIDER_ERROR"),
            (
                codex(json!("other"), "Selected model is at capacity."),
                "OVERLOADED",
            ),
            (
                json!({"error":{"code":403,"message":"rate_limit_error"}}),
                "PROVIDER_ERROR",
            ),
            (
                json!({"error":{"code":-32000,"message":"Quota exceeded for this account"}}),
                "QUOTA_LIMIT",
            ),
            (
                json!({"error":{"code":-32603,"message":"Usage limit reached"}}),
                "PROVIDER_ERROR",
            ),
        ] {
            assert_eq!(of_row(&row).code, expected, "{row}");
        }
    }

    #[test]
    fn anti_notices_are_failures_but_answers_are_not() {
        for (text, expected) in [
            (
                "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n",
                "PROVIDER_ERROR",
            ),
            (
                "⚠️ RESOURCE_EXHAUSTED (code 429): Resource has been exhausted.",
                "QUOTA_LIMIT",
            ),
            (
                "⚠ RESOURCE_EXHAUSTED (code 429): No capacity available for model x on the server",
                "OVERLOADED",
            ),
            (
                "파일을 확인했습니다.\n⚠ UNAVAILABLE (code 503): The service is currently unavailable.",
                "OVERLOADED",
            ),
            (
                "⚠ UNAUTHENTICATED (code 16): Request had invalid authentication credentials.",
                "LOGIN_REQUIRED",
            ),
        ] {
            assert_eq!(of_anti(text).unwrap().code, expected, "{text}");
        }
        for answer in [
            "⚠ 주의: 이 함수는 404를 반환할 수 있습니다.",
            "결론: `NOT_FOUND (code 404)`는 정상 경로입니다.",
            "⚠ NOT_FOUND 처리 누락",
            "⚠ NOT_FOUND (code 404): Requested entity was not found.\n예시입니다.",
            &format!("⚠ NOT_FOUND (code 404): {}", "가".repeat(400)),
        ] {
            assert_eq!(of_anti(answer), None, "{answer}");
        }
        assert!(maybe_notice("\n⚠ NOT_"));
        assert!(!maybe_notice("결론"));
    }

    #[test]
    fn a_used_up_limit_carries_its_reset_time() {
        let notice = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 46h20m15s.";
        assert_eq!(resets_in(notice), Some(46 * 3600 + 20 * 60 + 15));
        assert_eq!(resets_in("Resets in a while."), None);
        let failure = of_anti(notice).unwrap();
        assert_eq!(failure.code, "QUOTA_LIMIT");
        assert!(failure.resets_at.is_some());

        let mut notices = Notices::default();
        notices.observe(
            &json!({"method":"account/rateLimits/updated","params":{"rateLimits":{
            "primary":{"usedPercent":100,"resetsAt":1798000000},
            "secondary":{"usedPercent":40,"resetsAt":1799000000}}}}),
        );
        let quota = of_row(&json!({"error":{"codexErrorInfo":"usageLimitExceeded"}}));
        assert_eq!(
            notices.complete(quota).resets_at.as_deref(),
            Some("2026-12-23T04:26:40Z")
        );
        // The same window says nothing about another failure.
        let other = of_row(&json!({"error":{"codexErrorInfo":"serverOverloaded"}}));
        assert_eq!(notices.complete(other).resets_at, None);
    }

    #[test]
    fn a_repeated_request_is_announced_once_and_its_waits_add_up() {
        let retry = |status: Value| {
            json!({"type":"system","subtype":"api_retry","error":"server_error",
                "error_status":status,"retry_delay_ms":32000.5})
        };
        let mut notices = Notices::default();
        assert_eq!(notices.observe(&json!({"type":"stream_event"})), None);
        assert_eq!(notices.observe(&retry(Value::Null)), Some("OFFLINE"));
        assert_eq!(notices.observe(&retry(json!(529))), None);
        assert_eq!(
            notices.complete(Failure::default()).waited,
            Duration::from_secs(64)
        );
        let codex = json!({"method":"error","params":{"willRetry":true,
            "error":{"message":"Reconnecting... 1/5","codexErrorInfo":"serverOverloaded"}}});
        assert_eq!(Notices::default().observe(&codex), Some("OVERLOADED"));
    }

    #[test]
    fn the_detail_is_one_short_line_without_json_or_secrets() {
        for (text, line) in [
            (
                "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}",
                Some("API Error: 529 Overloaded"),
            ),
            (
                "{\"detail\":\"The 'x' model is not supported.\"}",
                Some("The 'x' model is not supported."),
            ),
            // Known words may be missing, cut off or packed into another body.
            (
                "API Error: 400 {\"type\":\"error\",\"error\":{\"type\":\"x\"}}",
                Some("API Error: 400"),
            ),
            (
                "unexpected status 400:\n{\n  \"code\": 7\n}",
                Some("unexpected status 400"),
            ),
            ("API Error: 529 {\"error\":{\"mess", Some("API Error: 529")),
            ("{\"error\":\"invalid_grant\"}", Some("invalid_grant")),
            (
                "[{\"error\":{\"message\":\"{\\\"error\\\":{\\\"message\\\":\\\"Busy\\\"}}\"}}]",
                Some("Busy"),
            ),
            ("{\"code\":7}", None),
            ("\n첫  줄입니다.\n둘째 줄입니다.", Some("첫 줄입니다.")),
            ("{broken", Some("{broken")),
            ("Request failed: api_key=9f86d081884c7d65", None),
        ] {
            assert_eq!(detail(text).as_deref(), line, "{text}");
        }
        assert_eq!(detail(&"가".repeat(900)).unwrap().chars().count(), DETAIL);
        // The names of secrets alone hide nothing.
        for line in [
            "Invalid API key · Please run /login",
            "Failed to authenticate. OAuth token has expired.",
            "Your access token could not be refreshed. Please sign in again.",
            "Input token count exceeds the maximum of 1048576.",
        ] {
            assert_eq!(detail(line).as_deref(), Some(line));
        }
    }

    #[test]
    fn a_log_only_proves_a_limit_or_a_missing_login() {
        for (log, cause) in [
            (
                "warning: retrying\nNot logged in · Please run /login\nbye",
                Some("LOGIN_REQUIRED"),
            ),
            ("rate_limit_error", Some("QUOTA_LIMIT")),
            ("mcp server: Unable to connect to API", None),
        ] {
            assert_eq!(of_log(log), cause, "{log}");
        }
    }
}
