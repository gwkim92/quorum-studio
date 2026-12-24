//! What a review found is gone when the files it is about are back.
use super::*;
use std::collections::BTreeSet;

/// Whether everything that the review of this run left open is about files
/// that were taken back. What names no file, or one that is still changed,
/// stays open.
pub(in crate::studio::classic) fn solved(
    room: &Value,
    n: &Value,
    back: &BTreeSet<&str>,
    left: &BTreeSet<&str>,
) -> bool {
    if failing_project_check(n) || proof(n).is_some() {
        return false;
    }
    let step = review_step(n);
    let report = report(room, n, step);
    let checks = checks(step, report);
    let text = |row: &Value| {
        let part = |key: &str| row[key].as_str().unwrap_or_default();
        let whole = row.as_str().map(str::to_owned);
        whole.unwrap_or_else(|| [part("evidence"), part("recheckCommand")].join("\n"))
    };
    // A finding without a word says nothing about any file.
    let findings = rows(&report["nativeFindings"]).iter().map(text);
    let failed = checks.iter().filter(|c| c["status"] != "passed").map(text);
    let mut open = findings
        .filter(|text| !text.trim().is_empty())
        .chain(failed)
        .peekable();
    open.peek().is_some()
        && open.all(|text| {
            let named = |paths: &BTreeSet<&str>| paths.iter().any(|path| names(&text, path));
            named(back) && !named(left)
        })
}

/// Whether the text speaks of this file, by its path or by its name alone.
/// The name in another folder is another file.
fn names(text: &str, path: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let said = |name: &str, below: bool| {
        !name.is_empty()
            && text.match_indices(name).any(|(at, _)| {
                let before = text[..at].chars().next_back();
                let mut after = text[at + name.len()..].chars();
                let ends = match after.next() {
                    Some('.') => !after.next().is_some_and(part),
                    Some(c) => !part(c) && c != '/',
                    None => true,
                };
                let starts = match before {
                    Some('/') => below,
                    Some(c) => !part(c) && c != '.',
                    None => true,
                };
                starts && ends
            })
    };
    let name = path.rsplit('/').next().unwrap_or(path);
    said(path, name != path) || said(name, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_by_its_path_or_its_name() {
        let path = "src/cart.js";
        for text in [
            "src/cart.js 1행: 할인이 두 번 적용됩니다.",
            "할인은 src/cart.js에서 두 번 적용됩니다.",
            "See ./src/cart.js.",
            "`cart.js`의 합계가 다릅니다.",
            "/work/project/src/cart.js:12",
        ] {
            assert!(names(text, path), "{text}");
        }
        for text in [
            "할인이 두 번 적용됩니다.",
            "lib/cart.js 1행",
            "src/cart.json",
            "src/cart.js.map",
            "my-cart.js",
            "",
        ] {
            assert!(!names(text, path), "{text}");
        }
        assert!(names("a.txt가 비어 있습니다", "a.txt"));
        assert!(!names("docs/a.txt가 비어 있습니다", "a.txt"));
    }
}
