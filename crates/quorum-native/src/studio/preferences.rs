// Only display preferences live here. The project path and write capabilities
// are properties of the running host.
use super::*;

pub(super) fn preferences(data: &Value) -> Value {
    let mut value = json!({"theme":"system","sidebarCollapsed":false,
        "inspectorCollapsed":true,"projectCollapsed":false,"projectName":""});
    if let Some(saved) = data.get("nativePreferences") {
        if let Ok(previous) = patch(&value, saved) {
            value = previous;
        }
    }
    value
}
pub(super) fn patch(current: &Value, body: &Value) -> Result<Value> {
    let mut value = current.clone();
    for (key, item) in body
        .as_object()
        .filter(|m| !m.is_empty())
        .ok_or("INVALID_INPUT")?
    {
        let valid = match key.as_str() {
            "theme" => matches!(item.as_str(), Some("system" | "light" | "dark")),
            "projectName" => item
                .as_str()
                .is_some_and(|s| s.chars().count() <= 48 && !s.chars().any(char::is_control)),
            "sidebarCollapsed" | "inspectorCollapsed" | "projectCollapsed" => item.is_boolean(),
            _ => false,
        };
        if !valid {
            return Err("INVALID_INPUT");
        }
        value[key] = item.clone();
    }
    Ok(value)
}
pub(super) fn preference(room: &Value) -> &str {
    room["nativeCoordinator"]
        .as_str()
        .or_else(|| room["coordinator"].as_str())
        .filter(|s| agent::program(s).is_ok())
        .unwrap_or("auto")
}
pub(super) fn change_lead(room: &mut Value, body: &Value) -> Result<()> {
    if body.get("coordinator").is_some() {
        let provider = field(body, "coordinator", 12)?;
        if provider != "auto" {
            agent::program(provider)?;
        }
        room["nativeCoordinator"] = json!(provider);
    }
    Ok(())
}
