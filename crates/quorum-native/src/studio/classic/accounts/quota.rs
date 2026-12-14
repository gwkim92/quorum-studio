//! Normalize provider-specific quota windows independently of their UI labels.
//! Only a matching scope contributes to routing or recovery.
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
    id: &str,
    scope: &str,
    label: &str,
    period: &str,
    remaining: Option<f64>,
    disabled: bool,
    reset: &Value,
) -> Option<Value> {
    let mut item = json!({"windowId":id,"scope":scope,"label":label,"period":period});
    if disabled {
        item["disabled"] = json!(true);
    } else {
        let pct = remaining.filter(|n| (0.0..=100.0).contains(n))?;
        // Rounding belongs in the UI. A positive fraction must never stop a turn.
        item["remaining"] = if pct.fract() == 0.0 {
            json!(pct as u32)
        } else {
            json!(pct)
        };
    }
    if !reset.is_null() && reset != "" {
        item["resetAt"] = json!(timestamp(reset)?);
    }
    Some(item)
}

// Compare the list and legacy views after normalizing units and timestamps.
// The same slot cannot describe two different durations in one snapshot.
// Conflicts stay scoped so a disputed Opus counter cannot affect Sonnet.
fn merge(rows: &mut Vec<Value>, item: Value) {
    fn slot(row: &Value) -> Option<&str> {
        row["windowId"].as_str()?.split(':').next()
    }
    if let Some(previous) = rows
        .iter_mut()
        .find(|v| v["scope"] == item["scope"] && slot(v) == slot(&item))
    {
        if *previous != item {
            previous["conflict"] = json!(true);
        }
    } else if rows.len() < 12 {
        // Keep checking later duplicates even after the display cap.
        rows.push(item);
    }
}

pub(super) fn anti(report: &Value) -> Vec<Value> {
    if report["status"] != "SUCCESS" {
        return vec![];
    }
    let mut rows = vec![];
    for item in report["response"]
        .as_str()
        .unwrap_or("")
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t').map(str::trim);
            let (scope, label) = match fields.next()? {
                "Gemini Models" => ("gemini", "Gemini 모델"),
                "Claude and GPT models" => ("claude-gpt", "Claude·GPT 모델"),
                _ => return None,
            };
            let (id, period) = match fields.next()? {
                "Weekly Limit Remaining" => ("week", "주간"),
                "Five Hour Limit Remaining" => ("session", "5시간"),
                _ => return None,
            };
            let value = fields.next()?;
            let pct = value.strip_suffix('%').and_then(|s| s.parse().ok());
            row(
                id,
                scope,
                label,
                period,
                pct,
                value == "disabled",
                &json!(fields.next()),
            )
        })
    {
        merge(&mut rows, item);
    }
    rows
}

pub(super) fn claude(report: &Value) -> Vec<Value> {
    if report["rate_limits_available"] != true {
        return vec![];
    }
    let limits = &report["rate_limits"];
    let window = |kind: &str, item: &Value| {
        let (id, scope, label, period) = match kind {
            "session" | "five_hour" => ("session", "", "", "5시간"),
            "seven_day" | "weekly_all" => ("week", "", "전체 모델", "주간"),
            "seven_day_sonnet" => ("week", "sonnet", "Sonnet", "주간"),
            "seven_day_opus" => ("week", "opus", "Opus", "주간"),
            // An unidentified group is display-only. It cannot be assumed universal.
            "weekly_scoped" => ("week", "unknown", "지정 모델", "주간"),
            _ => return None,
        };
        let used = [
            "percent_precise",
            "utilization_precise",
            "percent",
            "utilization",
        ]
        .iter()
        .find_map(|k| item.get(*k).filter(|v| !v.is_null()))?
        .as_f64()?;
        row(
            id,
            scope,
            label,
            period,
            Some(100.0 - used),
            false,
            &item["resets_at"],
        )
    };
    let mut rows = vec![];
    for item in limits["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| window(item["kind"].as_str()?, item))
    {
        merge(&mut rows, item);
    }
    // Some versions include legacy scoped counters alongside the list.
    // Preserve missing windows without counting equivalent aliases twice.
    for key in [
        "five_hour",
        "seven_day",
        "seven_day_sonnet",
        "seven_day_opus",
    ] {
        if let Some(item) = window(key, &limits[key]) {
            merge(&mut rows, item);
        }
    }
    rows
}

pub(super) fn codex(limits: &Value) -> Vec<Value> {
    let mut entries: Vec<_> = limits["rateLimitsByLimitId"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, item)| (key.as_str(), item))
        .collect();
    // The top-level ordinary plan and the model-specific map can coexist.
    let primary = &limits["rateLimits"];
    let main_id = primary["limitId"].as_str().unwrap_or("codex");
    if primary.is_object() {
        entries.insert(0, (main_id, primary));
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
        let scope = label;
        for slot in ["primary", "secondary"] {
            let item = &limit[slot];
            let minutes = item["windowDurationMins"].as_u64().unwrap_or(0);
            let window = format!("{slot}:{minutes}");
            let period = match item["windowDurationMins"].as_u64() {
                Some(10080) => "주간".into(),
                Some(1440) => "일간".into(),
                Some(0) | None => "사용량".into(),
                Some(min) if min % 60 == 0 => format!("{}시간", min / 60),
                Some(min) => format!("{min}분"),
            };
            let remaining = item["usedPercent"].as_f64().map(|n| 100.0 - n);
            if let Some(item) = row(
                &window,
                scope,
                label,
                &period,
                remaining,
                false,
                &item["resetsAt"],
            ) {
                merge(&mut rows, item);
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
                json!({"windowId":"week","scope":"gemini","label":"Gemini 모델","period":"주간","remaining":0,"resetAt":"2026-12-08T07:49:50.000Z"}),
                json!({"windowId":"session","scope":"claude-gpt","label":"Claude·GPT 모델","period":"5시간","disabled":true})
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
