//! Same allowance windows as lib/usage.js. Ignore unrecognized fields and
//! malformed rows; no allowance data is different from 0% remaining.
use serde_json::{Value, json};
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

pub(super) fn timestamp(value: &Value) -> Option<String> {
    let date = if let Some(epoch) = value.as_i64() {
        OffsetDateTime::from_unix_timestamp(epoch).ok()?
    } else {
        OffsetDateTime::parse(value.as_str()?, &Rfc3339).ok()?
    };
    if date.unix_timestamp() <= 0 {
        return None;
    }
    let utc = date.to_offset(UtcOffset::UTC);
    let iso = utc.format(&Rfc3339).ok()?;
    Some(format!("{}.{:03}Z", iso.get(..19)?, utc.millisecond()))
}

fn row(
    label: &str,
    period: &str,
    remaining: Option<f64>,
    disabled: bool,
    reset: &Value,
) -> Option<Value> {
    let mut item = json!({"label":label,"period":period});
    if disabled {
        item["disabled"] = json!(true);
    } else {
        let pct = remaining.filter(|n| (0.0..=100.0).contains(n))?;
        let tenths = (10.0 * pct).round() as u32;
        item["remaining"] = if tenths % 10 == 0 {
            json!(tenths / 10)
        } else {
            json!(tenths as f64 / 10.0)
        };
    }
    if let Some(reset) = timestamp(reset) {
        item["resetAt"] = json!(reset);
    }
    Some(item)
}

pub(super) fn anti(report: &Value) -> Vec<Value> {
    if report["status"] != "SUCCESS" {
        return vec![];
    }
    report["response"]
        .as_str()
        .unwrap_or("")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t').map(str::trim);
            let label = match fields.next()? {
                "Gemini Models" => "Gemini 모델",
                "Claude and GPT models" => "Claude·GPT 모델",
                _ => return None,
            };
            let period = match fields.next()? {
                "Weekly Limit Remaining" => "주간",
                "Five Hour Limit Remaining" => "5시간",
                _ => return None,
            };
            let value = fields.next()?;
            let pct = value.strip_suffix('%').and_then(|s| s.parse().ok());
            row(
                label,
                period,
                pct,
                value == "disabled",
                &json!(fields.next()),
            )
        })
        .take(12)
        .collect()
}

pub(super) fn claude(report: &Value) -> Vec<Value> {
    if report["rate_limits_available"] != true {
        return vec![];
    }
    let limits = &report["rate_limits"];
    let window = |kind: &str, item: &Value| {
        let (label, period) = match kind {
            "session" | "five_hour" => ("", "5시간"),
            "seven_day" | "weekly_all" => ("전체 모델", "주간"),
            "seven_day_sonnet" => ("Sonnet", "주간"),
            "seven_day_opus" => ("Opus", "주간"),
            "weekly_scoped" => ("지정 모델", "주간"),
            _ => return None,
        };
        let used = [
            "percent_precise",
            "percent",
            "utilization_precise",
            "utilization",
        ]
        .iter()
        .find_map(|k| item[*k].as_f64())?;
        row(label, period, Some(100.0 - used), false, &item["resets_at"])
    };
    let rows: Vec<_> = limits["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| window(item["kind"].as_str()?, item))
        .take(12)
        .collect();
    if !rows.is_empty() {
        return rows;
    }
    [
        "five_hour",
        "seven_day",
        "seven_day_sonnet",
        "seven_day_opus",
    ]
    .into_iter()
    .filter_map(|key| window(key, &limits[key]))
    .collect()
}

pub(super) fn codex(limits: &Value) -> Vec<Value> {
    let mut entries: Vec<_> = limits["rateLimitsByLimitId"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, item)| (key.as_str(), item))
        .collect();
    if entries.is_empty() {
        entries.push(("codex", &limits["rateLimits"]));
    }
    let mut rows = vec![];
    for (id, limit) in entries {
        let id = limit["limitId"].as_str().unwrap_or(id);
        if !(1..=60).contains(&id.len())
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            continue;
        }
        let label = if id == "codex" { "" } else { id };
        for item in [&limit["primary"], &limit["secondary"]] {
            let period = match item["windowDurationMins"].as_u64() {
                Some(10080) => "주간".into(),
                Some(1440) => "일간".into(),
                Some(0) | None => "사용량".into(),
                Some(min) if min % 60 == 0 => format!("{}시간", min / 60),
                Some(min) => format!("{min}분"),
            };
            let remaining = item["usedPercent"].as_f64().map(|n| 100.0 - n);
            if let Some(item) = row(label, &period, remaining, false, &item["resetsAt"]) {
                rows.push(item);
                if rows.len() >= 12 {
                    return rows;
                }
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reported_zero_and_disabled_windows_remain_distinct_from_missing() {
        let rows = anti(
            &json!({"status":"SUCCESS","response":"Gemini Models\tWeekly Limit Remaining\t0%\t2026-12-08T07:49:50Z\nClaude and GPT models\tFive Hour Limit Remaining\tdisabled\nUnrecognized\tFive Hour Limit Remaining\t13%"}),
        );
        assert_eq!(
            rows,
            vec![
                json!({"label":"Gemini 모델","period":"주간","remaining":0,"resetAt":"2026-12-08T07:49:50.000Z"}),
                json!({"label":"Claude·GPT 모델","period":"5시간","disabled":true})
            ]
        );
    }
    #[test]
    fn convert_used_percent_and_preserve_only_valid_resets() {
        let rows = claude(
            &json!({"rate_limits_available":true,"rate_limits":{"limits":[{"kind":"session","percent":6},{"kind":"weekly_all","percent":1,"percent_precise":0.3}]}}),
        );
        assert_eq!(rows[0]["remaining"], 94);
        assert_eq!(rows[1]["remaining"], 99.7);
        let rows = codex(
            &json!({"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":81,"windowDurationMins":10080,"resetsAt":1796187701},"secondary":{"usedPercent":101}}}}),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["remaining"], 19);
        assert_eq!(rows[0]["period"], "주간");
        assert!(rows[0]["resetAt"].as_str().unwrap().ends_with("Z"));
        assert_eq!(timestamp(&json!("invalid")), None);
    }
}
