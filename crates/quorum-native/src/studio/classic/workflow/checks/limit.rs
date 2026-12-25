//! How long the check of a project may take. It is a setting of the room, in
//! minutes, beside the check itself.
use super::*;

const USUAL: f64 = 5.0;
pub(super) const LONGEST: u64 = 60;

fn minutes(room: &Value) -> f64 {
    let chosen = room["verifyLimit"].as_f64();
    chosen
        .filter(|minutes| *minutes > 0.0 && *minutes <= LONGEST as f64)
        .unwrap_or(USUAL)
}

pub(crate) fn check_minutes(room: &Value) -> u64 {
    minutes(room).ceil() as u64
}

fn seconds(room: &Value) -> u64 {
    (minutes(room) * 60.0).ceil() as u64
}

pub(crate) fn check_seconds(shared: &Shared, id: &str) -> Result<u64> {
    let s = shared.lock().map_err(|_| "STATE")?;
    let room = rows(&s.data["rooms"]).iter().find(|room| room["id"] == id);
    room.map(seconds).ok_or("ROOM_NOT_FOUND")
}

/// Somebody who saves other settings does not choose the usual limit.
pub(crate) fn choose_limit(room: &mut Value, minutes: &Value) -> Result<()> {
    let minutes = minutes
        .as_u64()
        .filter(|minutes| (1..=LONGEST).contains(minutes))
        .ok_or(INVALID)?;
    if minutes != check_minutes(room) {
        room["verifyLimit"] = json!(minutes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_gives_its_check_between_one_minute_and_an_hour() {
        let mut room = json!({});
        assert_eq!(seconds(&room), 300);
        choose_limit(&mut room, &json!(5)).unwrap();
        assert_eq!(room, json!({}));
        for minutes in [1, 60, 5] {
            choose_limit(&mut room, &json!(minutes)).unwrap();
            assert_eq!(check_minutes(&room), minutes);
            assert_eq!(seconds(&room), minutes * 60);
        }
        for wrong in [json!(0), json!(61), json!("5"), json!(2.5), Value::Null] {
            assert_eq!(choose_limit(&mut room, &wrong), Err(INVALID));
        }
        assert_eq!(check_minutes(&room), 5);
        // A damaged value counts as none.
        for stored in [json!(-1), json!(0), json!(9000), json!("x")] {
            assert_eq!(seconds(&json!({"verifyLimit":stored})), 300);
        }
    }
}
