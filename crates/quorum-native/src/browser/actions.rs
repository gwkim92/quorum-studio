//! Actions are scoped to the dedicated page bound by the transport. Agent
//! strings are data except for a separately approved local test script.
use super::cdp::{self, Chrome};
use crate::Result;
use serde_json::{Value, json};
use tokio::time::{Duration, sleep};

fn origin(url: &str) -> Result<String> {
    cdp::origin(url).ok_or("BROWSER_URL")
}

const INPUT: &str = "BROWSER_INPUT";
const PAGE: &str = "BROWSER_PAGE";
const DENIED: &str = "BROWSER_BLOCKED";
const EVAL: &str = "BROWSER_EXPRESSION";

pub(super) fn number(a: &Value, k: &str, default: u64, min: u64, max: u64) -> Result<u64> {
    let n = match a.get(k) {
        Some(n) => n.as_u64().ok_or(INPUT)?,
        None => default,
    };
    (min..=max).contains(&n).then_some(n).ok_or(INPUT)
}
fn string<'a>(a: &'a Value, k: &str, max: usize) -> Result<&'a str> {
    a[k].as_str()
        .filter(|s| !s.contains('\0') && s.encode_utf16().count() <= max)
        .ok_or(INPUT)
}
pub(super) fn validate(name: &str, a: &Value) -> Result<()> {
    let keys: &[&str] = match name {
        "quorum_browser_open" => &["url", "width", "height", "waitMs"],
        "quorum_browser_click" => &["x", "y", "selector", "waitMs", "capture"],
        "quorum_browser_type" => &["text", "selector", "replace", "submit", "waitMs", "capture"],
        "quorum_browser_inspect" => &["capture", "fullPage", "clearErrors"],
        "quorum_browser_eval" => &["expression"],
        _ => return Err(INPUT),
    };
    for (key, v) in a.as_object().ok_or(INPUT)? {
        if !keys.contains(&key.as_str())
            || matches!(
                key.as_str(),
                "replace" | "submit" | "fullPage" | "capture" | "clearErrors"
            ) && !v.is_boolean()
        {
            return Err(INPUT);
        }
    }
    Ok(())
}

pub(super) async fn frame(c: &mut Chrome) -> Result<Value> {
    let tree = c.call("Page.getFrameTree", json!({})).await?;
    let f = &tree["frameTree"]["frame"];
    origin(f["url"].as_str().ok_or(PAGE)?)?;
    if !f["id"].is_string() || f["unreachableUrl"].is_string() {
        return Err(PAGE);
    }
    Ok(f.clone())
}
pub(super) async fn read(c: &mut Chrome, f: &Value, source: &str) -> Result<Value> {
    let context = c
        .call(
            "Page.createIsolatedWorld",
            json!({"frameId":f["id"],"worldName":"quorum-reads"}),
        )
        .await?;
    let id = context["executionContextId"].as_u64().ok_or(PAGE)?;
    let wanted = origin(f["url"].as_str().ok_or(PAGE)?)?;
    let expression = format!(
        "(()=>{{if (location.origin !== {}) return null; {} }})()",
        json!(wanted),
        source
    );
    let mut r = c
        .call(
            "Runtime.evaluate",
            json!({"contextId":id,"expression":expression,"returnByValue":true,
        "silent":true,"userGesture":false,"includeCommandLineAPI":false,"timeout":1500}),
        )
        .await?;
    if !r["exceptionDetails"].is_null() || r["result"].get("value").is_none() {
        return Err(PAGE);
    }
    Ok(r["result"]["value"].take())
}

// Parse a narrow read-only projection. Never evaluate the supplied string,
// even in the isolated world. In particular no assignments, callbacks, or
// arbitrary property lookups (e.g. cookies, storage, prototypes) are possible.
fn projection(input: &str) -> Result<String> {
    let s = input.trim().trim_end_matches(';').trim_end();
    let simple = match s {
        "document.title" => "document.title.slice(0,4000)",
        "document.readyState" => "document.readyState",
        "location.href" | "window.location.href" | "document.URL" => {
            "location.origin + location.pathname"
        }
        "location.pathname" | "window.location.pathname" => "location.pathname",
        "location.origin" | "window.location.origin" => "location.origin",
        "document.body.innerText" | "document.body.textContent" => {
            "document.body?.innerText.slice(0,4000)"
        }
        "window.innerWidth" | "innerWidth" => "innerWidth",
        "window.innerHeight" | "innerHeight" => "innerHeight",
        "window.scrollX" | "scrollX" => "scrollX",
        "window.scrollY" | "scrollY" => "scrollY",
        "document.documentElement.scrollHeight" => "document.documentElement.scrollHeight",
        "document.documentElement.scrollWidth" => "document.documentElement.scrollWidth",
        "document.body.scrollHeight" => "document.body?.scrollHeight",
        "document.body.scrollWidth" => "document.body?.scrollWidth",
        _ => "",
    };
    if !simple.is_empty() {
        return Ok(format!("return ({simple}) ?? null;"));
    }
    let (mode, rest) = ["querySelector", "querySelectorAll", "getElementById"]
        .into_iter()
        .find_map(|m| s.strip_prefix(&format!("document.{m}(")).map(|r| (m, r)))
        .ok_or(EVAL)?;
    let (quoted, field) = rest
        .rsplit_once(")?.")
        .or_else(|| rest.rsplit_once(")."))
        .ok_or(EVAL)?;
    let quoted = quoted.trim();
    let arg = if let Some(inner) = quoted.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
        if inner.contains(['\'', '\\']) {
            return Err(EVAL);
        }
        inner.to_owned()
    } else {
        serde_json::from_str::<String>(quoted).map_err(|_| EVAL)?
    };
    if arg.trim().is_empty() || arg.encode_utf16().count() > 400 || arg.contains('\0') {
        return Err(EVAL);
    }
    // An attribute selector could probe non-rendered values a character
    // at a time. Allow ordinary tag, class, id and descendant selectors.
    if mode != "getElementById"
        && !arg
            .chars()
            .all(|ch| ch.is_alphanumeric() || ".#_ -*>,+".contains(ch))
    {
        return Err(EVAL);
    }
    let element = format!("document.{mode}({})", json!(arg));
    if mode == "querySelectorAll" {
        return if field == "length" {
            Ok(format!("return {element}.length;"))
        } else {
            Err(EVAL)
        };
    }
    let value = match field {
        "innerText" | "textContent" => "el.innerText?.slice(0,4000)",
        "id" => "el.id.slice(0,400)",
        "tagName" => "el.tagName",
        "className" => "String(el.className).slice(0,400)",
        "value" => "el.matches('input,select,textarea') ? el.value.slice(0,4000) : null",
        "checked" => "!!el.checked",
        "disabled" => "!!el.disabled",
        "childElementCount" => "el.childElementCount",
        "getBoundingClientRect()" => "el.getBoundingClientRect().toJSON()",
        _ => return Err(EVAL),
    };
    Ok(format!(
        r#"const el={element};
        if(!el || !el.checkVisibility({{checkOpacity:true,checkVisibilityCSS:true}}) ||
            el.closest('script,style,template,noscript,[hidden],[inert],input[type=password],input[type=file],input[type=hidden]') ||
            /password|one-time-code|cc-|secret|token|api.?key/i.test([el.autocomplete,el.id,el.name].join(' ')))return null;
        return ({value}) ?? null;"#
    ))
}

const DOM: &str = r#"
const interactive=[];
const nodes=document.querySelectorAll('a[href],button,input,select,textarea,[role=button],[contenteditable=true]');
for(let n=0;n<Math.min(nodes.length,2000) && interactive.length<35;n++){
    const el=nodes[n], r=el.getBoundingClientRect();
    if(r.height<=0 || r.width<=0 || !el.checkVisibility({checkVisibilityCSS:true,checkOpacity:true}))continue;
    const label=(el.innerText || el.getAttribute('aria-label') || el.getAttribute('placeholder') ||
      el.name || el.id || el.tagName).replace(/\s+/g,' ').trim().slice(0,60);
    interactive.push({tag:el.tagName.toLowerCase(),label,x:Math.round(r.left+r.width/2),y:Math.round(r.top+r.height/2)});
}
return {title:document.title.slice(0,300),url:(location.origin+location.pathname).slice(0,2000),
    text:(document.body?.innerText||'').trim().slice(0,2400),interactive};
"#;

// Prefer a compositor overlay over inserting a cursor element into the app's DOM.
async fn cursor(c: &mut Chrome, x: f64, y: f64) -> Result<()> {
    c.call("DOM.enable", json!({})).await?;
    c.call("Overlay.enable", json!({})).await?;
    c.call("Overlay.highlightQuad",json!({"quad":[x,y,x+17.,y+7.,x+8.,y+10.,x+6.,y+18.],
        "color":{"r":31,"g":106,"b":244,"a":0.95},"outlineColor":{"r":255,"g":255,"b":255,"a":1.0}})).await?;
    Ok(())
}

async fn interact(c: &mut Chrome, a: &Value, typing: bool) -> Result<(f64, f64)> {
    let selector = if a.get("selector").is_some() {
        string(a, "selector", 400)?.trim()
    } else {
        ""
    };
    let by_position = !typing && selector.is_empty();
    let text = if typing { string(a, "text", 4000)? } else { "" };
    if typing && selector.is_empty() && text.is_empty() {
        return Err(INPUT);
    }
    if by_position || a.get("x").is_some() || a.get("y").is_some() {
        for (k, max) in [("x", 10000.), ("y", 20000.)] {
            if !a[k].as_f64().is_some_and(|v| (0.0..=max).contains(&v)) {
                return Err(INPUT);
            }
        }
    }
    let f = frame(c).await?;
    let args = json!({"selector":selector,"typing":typing,"replace":a["replace"]!=false,
        "x":a["x"],"y":a["y"],"position":by_position});
    let script = format!("const a={args};")
        + r#"
const el=a.selector ? document.querySelector(a.selector) :
    a.typing ? document.activeElement : document.elementFromPoint(a.x,a.y);
if(!el || el.closest('iframe,object,embed,input[type=file],input[type=password],input[type=hidden],a[download], [inert]') ||
    el.disabled || !el.checkVisibility({checkVisibilityCSS:true,checkOpacity:true}))return null;
const link=el.closest('a[href],area[href]');
if(link && (new URL(link.href,location.href).origin!==location.origin ||
    !/^https?:$/.test(link.protocol) || link.target && link.target!=='_self'))return null;
if (el.closest('label')?.control?.type==='file') return null;
if(!a.position)el.scrollIntoView({block:'center',inline:'center',behavior:'instant'});
const r=el.getBoundingClientRect();
const x=a.position?a.x:r.left+r.width/2,y=a.position?a.y:r.top+r.height/2;
if(x<0||y<0||x>=innerWidth||y>=innerHeight||!el.contains(document.elementFromPoint(x,y)))return null;
if(a.typing){
    if(!el.isContentEditable && !(el.tagName==='TEXTAREA' ||
        el.tagName==='INPUT' && /^(text|email|search|tel|url|number)$/.test(el.type)))return null;
    if(el.readOnly || /password|one-time-code|cc-/i.test(el.autocomplete||'')) return null;
    el.focus({preventScroll:true});
    if(document.activeElement!==el)return null;
    if(a.replace) {
        if(el.isContentEditable){
            const range=document.createRange();range.selectNodeContents(el);
            const selection=getSelection();selection.removeAllRanges();selection.addRange(range);
        } else { el.select(); }
    }
}
return {x,y};
"#;
    let pt = read(c, &f, &script).await?;
    let (x, y) = (
        pt["x"].as_f64().ok_or("BROWSER_ELEMENT")?,
        pt["y"].as_f64().ok_or("BROWSER_ELEMENT")?,
    );
    if frame(c).await?["loaderId"] != f["loaderId"] {
        return Err(DENIED);
    }
    // Some headless builds do not have the optional overlay domain.
    let _ = cursor(c, x, y).await;
    if !typing {
        c.call(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseMoved","x":x,"y":y}),
        )
        .await?;
        for event in ["mousePressed", "mouseReleased"] {
            c.call(
                "Input.dispatchMouseEvent",
                json!({"type":event,"x":x,"y":y,
                "button":"left","buttons":if event=="mousePressed"{1}else{0},"clickCount":1}),
            )
            .await?;
        }
    } else {
        if !text.is_empty() {
            c.call("Input.insertText", json!({"text":text})).await?;
        } else if a["replace"] != false {
            key(c, "Backspace", 8).await?;
        }
        if a["submit"] == true {
            key(c, "Enter", 13).await?;
        }
    }
    Ok((x, y))
}
async fn key(c: &mut Chrome, key: &str, code: u32) -> Result<()> {
    for event in ["keyDown", "keyUp"] {
        c.call(
            "Input.dispatchKeyEvent",
            json!({"type":event,"key":key,"code":key,
            "windowsVirtualKeyCode":code,"text":if key=="Enter"&&event=="keyDown"{"\r"}else{""}}),
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn open(c: &mut Chrome, a: &Value) -> Result<()> {
    let url = string(a, "url", 2000)?.trim();
    let target = origin(url)?;
    let width = number(a, "width", 1280, 320, 2560)?;
    let height = number(a, "height", 800, 320, 2000)?;
    c.call(
        "Emulation.setDeviceMetricsOverride",
        json!({"width":width,"height":height,
        "deviceScaleFactor":1,"mobile":false}),
    )
    .await?;
    if !c.is_headless() {
        let _ = c.call("Overlay.hideHighlight", json!({})).await;
    }
    let nav = c.call("Page.navigate", json!({"url":url})).await?;
    if nav["errorText"].as_str().is_some_and(|s| !s.is_empty()) || nav["isDownload"] == true {
        return Err(PAGE);
    }
    let attempts = if c.is_headless() { 600 } else { 80 };
    for _ in 0..attempts {
        let tree = c.call("Page.getFrameTree", json!({})).await?;
        let current = &tree["frameTree"]["frame"];
        if current["id"] == nav["frameId"]
            && (!nav["loaderId"].is_string() || current["loaderId"] == nav["loaderId"])
            && current["url"] != "about:blank"
        {
            if origin(current["url"].as_str().ok_or(PAGE)?)? != target
                || current["unreachableUrl"].is_string()
            {
                return Err(DENIED);
            }
            if c.is_headless() {
                if c.is_loaded(&current["loaderId"]) {
                    return Ok(());
                }
            } else if let Ok(ready) = read(c, current, "return document.readyState;").await {
                if ready == "complete" || ready == "interactive" {
                    return Ok(());
                }
            }
        }
        sleep(Duration::from_millis(50)).await;
    }
    Err("BROWSER_TIMEOUT")
}

pub(super) async fn capture(c: &mut Chrome, full: bool) -> Result<(Value, bool)> {
    let mut params = json!({"format":"png","captureBeyondViewport":full});
    let mut clipped = false;
    if full {
        let m = c.call("Page.getLayoutMetrics", json!({})).await?;
        let width = m["cssLayoutViewport"]["clientWidth"]
            .as_f64()
            .ok_or(PAGE)?
            .clamp(1., 2560.);
        let content = m["cssContentSize"]["height"].as_f64().ok_or(PAGE)?;
        let height = content.ceil().clamp(1., 10000.);
        clipped = content > height;
        params["clip"] = json!({"x":0,"y":0,"width":width,"height":height,"scale":1});
    }
    let mut shot = c.call("Page.captureScreenshot", params).await?;
    let data = shot["data"].take();
    if !data
        .as_str()
        .is_some_and(|s| !s.is_empty() && s.len() <= 6 * 1024 * 1024)
    {
        return Err("BROWSER_CAPTURE_SIZE");
    }
    Ok((
        json!({"type":"image","mimeType":"image/png","data":data}),
        clipped,
    ))
}

pub(super) async fn act(c: &mut Chrome, name: &str, args: &Value) -> Result<Value> {
    validate(name, args)?;
    let wait = number(args, "waitMs", 400, 0, 10000)?;
    let inspect = name == "quorum_browser_inspect";
    let mut extra = None;
    let mut point = None;
    match name {
        "quorum_browser_open" => open(c, args).await?,
        "quorum_browser_click" | "quorum_browser_type" => {
            point = Some(interact(c, args, name == "quorum_browser_type").await?);
        }
        "quorum_browser_inspect" => (),
        "quorum_browser_eval" => {
            let input = string(args, "expression", 2000)?;
            let Ok(source) = projection(input) else {
                return super::checks::evaluate(c, input).await;
            };
            let f = frame(c).await?;
            extra = Some(read(c, &f, &source).await?.to_string());
        }
        _ => return Err(INPUT),
    }
    if !inspect && extra.is_none() && wait > 0 {
        sleep(Duration::from_millis(wait)).await;
    }
    let f = frame(c).await?;
    let dom = read(
        c,
        &f,
        if inspect {
            DOM
        } else {
            r#"return {title:document.title.slice(0,300),
        url:(location.origin+location.pathname).slice(0,2000)};"#
        },
    )
    .await?;
    let mut lines = vec![format!(
        "{} · {}",
        dom["title"].as_str().ok_or(PAGE)?,
        dom["url"].as_str().ok_or(PAGE)?
    )];
    let mut image = None;
    if let Some(result) = extra {
        lines.push(format!(
            "평가 결과\n{}",
            result.chars().take(4000).collect::<String>()
        ));
    } else if args["capture"] != false {
        match capture(c, args["fullPage"] == true).await {
            Ok((shot, clipped)) => {
                if clipped {
                    lines.push("화면 높이가 10,000픽셀을 넘어 아래쪽을 잘랐습니다.".to_owned());
                }
                image = Some(shot);
            }
            Err("BROWSER_CAPTURE_SIZE") => {
                lines.push("화면이 전송 용량을 넘어 이미지를 제외했습니다.".to_owned())
            }
            Err(e) => return Err(e),
        }
    }
    if frame(c).await?["loaderId"] != f["loaderId"] {
        return Err(DENIED);
    }
    let errors = c.errors(args["clearErrors"] == true);
    for e in errors.iter().rev().take(10).rev() {
        lines.push(e.chars().take(300).collect());
    }
    if inspect {
        if let Some(els) = dom["interactive"].as_array() {
            for el in els {
                lines.push(format!(
                    "{}[{}] ({}, {})",
                    el["tag"].as_str().unwrap_or(""),
                    el["label"].as_str().unwrap_or(""),
                    el["x"],
                    el["y"]
                ));
            }
        }
        lines.push(dom["text"].as_str().unwrap_or("").to_owned());
    }
    let mut content = vec![
        json!({"type":"text","text":lines.join("\n").chars().take(12000).collect::<String>()}),
    ];
    content.extend(image);
    let mut meta = super::preview::counts(&errors);
    meta["preview"] = super::preview::target(f["url"].as_str().ok_or(PAGE)?, point);
    Ok(json!({"content":content,"_meta":meta}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_explicit_dom_reads() {
        for s in [
            "document.title",
            "document.body.innerText",
            "document.querySelector('#output')?.textContent",
            "document.getElementById(\"query\").value",
            "document.querySelectorAll('main > button.active').length",
            "document.querySelector('button').getBoundingClientRect()",
        ] {
            assert!(projection(s).is_ok(), "{s}");
        }
        for s in [
            "",
            "document.cookie",
            "window.localStorage",
            "document.body.innerHTML",
            "document.querySelector('#output').click()",
            "document.querySelectorAll('input[value]').length",
            "document.querySelector('x').constructor",
            "document.title = 'changed'",
            "location.href = 'about:blank'",
            "document.body.innerText; document.title",
        ] {
            assert_eq!(projection(s), Err(EVAL), "{s}");
        }
    }
    #[test]
    fn arguments_are_closed_and_utf16_bounded() {
        assert_eq!(
            validate(
                "quorum_browser_click",
                &json!({"x":1,"y":2,"capture":false})
            ),
            Ok(())
        );
        assert_eq!(
            validate("quorum_browser_type", &json!({"text":"a","replace":1})),
            Err(INPUT)
        );
        assert_eq!(
            validate(
                "quorum_browser_eval",
                &json!({"expression":"document.title","contextId":1})
            ),
            Err(INPUT)
        );
        assert_eq!(
            validate("quorum_browser_open", &json!({"url":"x","profile":"old"})),
            Err(INPUT)
        );
        assert_eq!(number(&json!({}), "waitMs", 400, 0, 10000), Ok(400));
        assert_eq!(
            number(&json!({"waitMs":10001}), "waitMs", 400, 0, 10000),
            Err(INPUT)
        );
        assert_eq!(
            string(&json!({"text":"😀".repeat(2001)}), "text", 4000),
            Err(INPUT)
        );
    }
}
