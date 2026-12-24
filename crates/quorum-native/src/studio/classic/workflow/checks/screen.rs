//! The look at the screen that a review owes. It takes the address of a page
//! and a permission, and the user may give both after the run has ended.
use super::*;
use std::path::Path;

#[cfg(all(test, target_os = "macos"))]
mod tests;

/// The last step of an ended run, if it is a review with a look at the screen.
fn owed(run: &Value) -> Option<usize> {
    let (step, earlier) = rows(&run["steps"]).split_last()?;
    let owed = step["browserRequired"] == true
        && step["role"] == "review"
        && matches!(step["status"].as_str(), Some("failed" | "stopped"))
        && earlier.iter().all(|s| s["status"] == "done");
    owed.then_some(earlier.len())
}

/// Only the final check in the browser is left.
pub(crate) fn browser_review(run: &Value) -> bool {
    owed(run).is_some()
}

/// The run as the user starts it again with this grant, if its review then gets
/// a browser.
fn reopened(run: &Value, index: usize, grant: &Value, project: &Path) -> Option<Value> {
    let mut next = run.clone();
    let fields = next.as_object_mut()?;
    // This click is about all that is left of the run, and no automatic attempt.
    fields.shift_remove("retryScope");
    fields.shift_remove("quotaRetryOf");
    next["nativeAccess"] = grant.clone();
    next["browserRetry"] = json!({"prior":run["id"],"stepId":run["steps"][index]["stepId"],
        "url":run["browserVerification"]["url"],"grant":grant});
    next["steps"][index]
        .as_object_mut()?
        .shift_remove("browserProof");
    crate::browser::opens_again(&next, index, project).then_some(next)
}

/// The screen, and what the run was allowed before and still is. Nothing else
/// that the user allowed in the meantime comes along.
fn grant(room: &Value, run: &Value, project: &Path) -> Option<Value> {
    let now = current_access(room, run, project);
    let before = &run["nativeAccess"];
    if now["computerUse"] != true || !before.is_null() && before["workspace"] != now["workspace"] {
        return None;
    }
    let kept = |key: &str| before[key] == true && now[key] == true;
    // Full access that one task was given ended with that task.
    let shared = run["retryScope"].is_null() || run["retryScope"]["prior"]["fullAccess"] == true;
    // It includes the tests. The run says so as soon as it starts, and the page
    // opens only for the grant of this click.
    let full = shared && kept("fullAccess");
    Some(json!({"workspace":project,"fullAccess":full,
        "allowTestShell":full || kept("allowTestShell"),"computerUse":true}))
}

fn name_page(run: &mut Value, url: &str) {
    run["authoredBrowserTarget"] = json!(url);
    run["browserVerification"]["url"] = json!(url);
}

/// The user starts an ended run again, perhaps with the address of a page. If
/// all that is left is a review that may look at the screen by now, this click
/// opens the page for that one review.
pub(crate) fn look_again(
    room: &Value,
    run: &mut Value,
    project: &Path,
    remote: bool,
    url: &Value,
) -> Result<()> {
    let Some(index) = owed(run) else {
        return Ok(());
    };
    if !url.is_null() {
        let url = url
            .as_str()
            .filter(|url| crate::browser::valid_review_url(url));
        name_page(run, url.ok_or("BROWSER_URL")?);
    }
    let grant = grant(room, run, project).filter(|_| !remote);
    if let Some(next) = grant.and_then(|grant| reopened(run, index, &grant, project)) {
        *run = next;
        return Ok(());
    }
    // Something else ended this review. It starts again without a page and says
    // what it could not see.
    if run["steps"][index]["reviewStop"] != "browser" {
        return Ok(());
    }
    let never = run["nativeAccess"]["computerUse"] != true;
    let allowed = rooms::access(room, project, "computerUse");
    Err(if remote || run["isolated"] == true {
        "RETRY_GRANT"
    } else if never && !allowed {
        "PERMISSION_REQUIRED"
    } else if allowed && browser_target(run).is_none() {
        "BROWSER_URL"
    } else {
        "RETRY_GRANT"
    })
}

// What the user can give, so that the next review opens the page.
fn missing(room: &Value, run: &Value, index: usize) -> &'static str {
    let project = Path::new(room["workspace"].as_str().unwrap_or_default());
    let known = browser_target(run).is_some();
    let possible = || {
        let mut run = run.clone();
        if !known {
            name_page(&mut run, "http://localhost:65535/");
        }
        let grant = json!({"workspace":project,"computerUse":true});
        reopened(&run, index, &grant, project).is_some()
    };
    if run["isolated"] == true {
        return "작업 사본의 화면은 열 수 없습니다. 변경 사항을 적용한 뒤 직접 확인하세요.";
    }
    if !possible() {
        return "이 요청에서는 화면을 열 수 없습니다. 직접 확인하세요.";
    }
    match (known, rooms::access(room, project, "computerUse")) {
        (false, false) => "확인할 로컬 페이지 주소와 컴퓨터 사용 권한이 필요합니다.",
        (false, true) => "확인할 로컬 페이지 주소가 필요합니다.",
        (true, false) => "화면을 확인하려면 컴퓨터 사용을 허용하세요.",
        (true, true) => "다시 검토하면 화면을 확인합니다.",
    }
}

/// Why nobody has seen on the screen what a check of this review asks for.
pub(super) fn unseen(room: &Value, run: &Value, index: usize, look: &Value) -> &'static str {
    match look["reason"].as_str() {
        Some("BROWSER_URL" | "PERMISSION_REQUIRED") => missing(room, run, index),
        Some("BROWSER_NOT_OPEN") => "검토자가 페이지를 열지 않았습니다.",
        Some("BROWSER_PAGE" | "BROWSER_TIMEOUT" | "BROWSER_NAVIGATE_TIMEOUT") => {
            "페이지를 열지 못했습니다. 개발 서버가 실행 중인지 확인하세요."
        }
        Some("BROWSER_MISSING") => "Google Chrome이 없어 화면을 열지 못했습니다.",
        Some("BROWSER_ACTION_REQUIRED") => "검토자가 화면에서 클릭하거나 입력하지 않았습니다.",
        Some("BROWSER_RESULT_REQUIRED") => "검토자가 조작한 뒤의 화면을 확인하지 않았습니다.",
        Some("BROWSER_UNCHANGED") => "화면을 조작했지만 달라진 내용이 없습니다.",
        Some("BROWSER_REVISION") => "화면을 확인한 뒤에 파일이 바뀌었습니다.",
        _ => "화면 확인을 마치지 못했습니다.",
    }
}
