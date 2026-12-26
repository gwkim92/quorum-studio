//! A check that ran out of time says nothing about the account. The screen
//! then shows what the last complete answer said. The host decides nothing
//! from it.
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Mutex};

/// The provider, and whether the details were asked for.
type Key = (&'static str, bool);

/// The last complete answers with the account view that each belongs to. Only
/// in memory, and without any allowance: an old one must not look current.
#[derive(Default)]
pub(crate) struct Remembered(Mutex<HashMap<Key, (Value, Value)>>);

/// Whether the check of this row or of one of its profiles ran out of time.
pub(super) fn pending(row: &Value) -> bool {
    row["late"] == true
        || row["profiles"]
            .as_array()
            .is_some_and(|all| all.iter().any(|profile| profile["late"] == true))
}

fn unknown(value: &Value) -> bool {
    value.is_null() || value == ""
}

/// Takes the fields that the row does not have. What it has is newer.
fn fill(row: &mut Value, known: &Value, fields: &[&str]) {
    for field in fields {
        if unknown(&row[field]) && !unknown(&known[field]) {
            row[field] = known[field].clone();
        }
    }
}

fn fill_profiles(row: &mut Value, known: &Value, open: fn(&Value) -> bool) {
    let all = row["profiles"].as_array_mut().into_iter().flatten();
    for profile in all.filter(|profile| open(profile)) {
        let before = known["profiles"]
            .as_array()
            .and_then(|all| all.iter().find(|old| old["id"] == profile["id"]));
        if let Some(before) = before {
            fill(profile, before, &["loggedIn", "email", "plan"]);
        }
    }
}

impl Remembered {
    pub(super) fn forget(&self, id: &str) {
        if let Ok(mut all) = self.0.lock() {
            all.retain(|(provider, _), _| *provider != id);
        }
    }

    /// The background looked at the active account alone. Only an answer that
    /// says something else than before ends what was known.
    pub(super) fn contradict(&self, id: &str, link: &Value, differs: bool) {
        let ended = link["loggedIn"] == false || !link["connectionIssue"].is_null();
        if link["late"] != true && (ended || differs) {
            self.forget(id);
        }
    }

    /// Keeps a complete answer. A failure that did not come from the time
    /// ends what was known before. An unclear answer changes nothing.
    pub(super) fn learn(&self, key: Key, view: &Value, row: &Value) {
        if row["late"] == true {
            return;
        }
        if row["installed"] != true || !row["connectionIssue"].is_null() {
            return self.forget(key.0);
        }
        if !row["loggedIn"].is_boolean() {
            return;
        }
        let mut row = row.clone();
        if let Some(fields) = row.as_object_mut() {
            fields.shift_remove("quota");
        }
        if let Some(account) = row["account"].as_object_mut() {
            for field in ["creditsBalance", "creditsUnlimited", "resetCreditsCount"] {
                account.shift_remove(field);
            }
        }
        let Ok(mut all) = self.0.lock() else {
            return;
        };
        if let Some((_, known)) = all.get(&key).filter(|(seen, _)| seen == view) {
            fill_profiles(&mut row, known, |profile| profile["loggedIn"].is_null());
        }
        // The other answer about this provider is older. It must not bring
        // back a login state that has changed since.
        all.retain(|(provider, _), (_, old)| {
            *provider != key.0 || old["loggedIn"] == row["loggedIn"]
        });
        all.insert(key, (view.clone(), row));
    }

    /// Completes a late row for the screen.
    pub(super) fn complete(&self, key: Key, view: &Value, row: &mut Value) {
        if !pending(row) {
            return;
        }
        let Ok(all) = self.0.lock() else {
            return;
        };
        let known = |details| {
            all.get(&(key.0, details))
                .filter(|(seen, _)| seen == view)
                .map(|(_, row)| row)
        };
        let same = known(key.1);
        if row["late"] == true {
            // Without the same question before, the other one still tells
            // whether somebody is signed in.
            if let Some(login) = same.or_else(|| known(!key.1)) {
                fill(row, login, &["loggedIn"]);
                if login["loggedIn"] == true {
                    if let Some(fields) = row.as_object_mut() {
                        fields.shift_remove("connectionIssue");
                    }
                }
            }
            if let Some(known) = same {
                if row["defaultModel"].is_null() {
                    fill(row, known, &["defaultModel", "defaultEffort"]);
                }
                fill(
                    row,
                    known,
                    &[
                        "account",
                        "version",
                        "availableModels",
                        "hidesSecrets",
                        "ownServers",
                    ],
                );
            }
        }
        if let Some(known) = same {
            fill_profiles(row, known, |profile| profile["late"] == true);
        }
        let login = json!({"loggedIn":row["loggedIn"]});
        for profile in row["profiles"].as_array_mut().into_iter().flatten() {
            if profile["active"] == true {
                fill(profile, &login, &["loggedIn"]);
            }
        }
    }
}

#[cfg(test)]
mod tests;
