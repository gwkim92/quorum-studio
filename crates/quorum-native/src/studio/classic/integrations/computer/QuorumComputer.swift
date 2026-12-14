// Fixed companion to the local Rust MCP gate. No command interpreter, shell,
// clipboard, authorization requests, event monitoring or global event posts.
import AppKit
import ApplicationServices
import ScreenCaptureKit

typealias Object = [String: Any]
func finish(_ value: Object) -> Never {
    if let data = try? JSONSerialization.data(withJSONObject: value) {
        FileHandle.standardOutput.write(data)
    }
    exit(0)
}
func reject(_ code: String = "denied") -> Never {
    finish(["ok": false, "error": code])
}
func permitted() -> Bool {
    AXIsProcessTrusted() && CGPreflightScreenCaptureAccess()
}
func requirePermission() {
    guard permitted(), getppid() > 1 else { reject("permission") }
}

let documents: Set<String> = [
    "com.apple.TextEdit", "com.apple.Preview", "com.apple.iWork.Pages",
    "com.apple.iWork.Keynote", "com.apple.iWork.Numbers", "com.apple.calculator"
]
let browsers: Set<String> = [
    "com.apple.Safari", "com.google.Chrome", "org.mozilla.firefox", "com.microsoft.edgemac"
]
func allowed(_ app: NSRunningApplication) -> Bool {
    guard let id = app.bundleIdentifier, let url = app.bundleURL,
          app.activationPolicy == .regular, !app.isTerminated,
          documents.contains(id) || browsers.contains(id) else { return false }
    let path = url.resolvingSymlinksInPath().path
    return path.hasPrefix("/System/Applications/") || path.hasPrefix("/Applications/")
        || path.hasPrefix("/System/Volumes/Preboot/Cryptexes/App/System/Applications/")
}
func name(_ app: NSRunningApplication) -> String {
    app.localizedName ?? app.bundleIdentifier ?? ""
}
func pause(_ seconds: Double) {
    RunLoop.current.run(until: Date(timeIntervalSinceNow: seconds))
}

// A separate modal for every action, including follow-up screenshots.
// User-supplied text appears in a read-only scroll view, never in the CTA.
func confirm(_ detail: String, literal: String? = nil) {
    requirePermission()
    let alert = NSAlert()
    alert.messageText = "Quorum에서 이 동작을 한 번 허용할까요?"
    alert.informativeText = detail + "\n로그인 화면이나 개인 정보가 보이면 거절하세요."
    alert.addButton(withTitle: "거절").keyEquivalent = "\r"
    alert.addButton(withTitle: "한 번 허용").keyEquivalent = ""
    if let value = literal {
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 360, height: 125))
        let text = NSTextView(frame: scroll.bounds)
        text.isEditable = false
        text.isVerticallyResizable = true
        text.string = value
        scroll.documentView = text
        scroll.hasVerticalScroller = true
        alert.accessoryView = scroll
    }
    if NSApp.isHidden { NSApp.unhide(nil) }
    NSApp.activate(ignoringOtherApps: true)
    let response = alert.runModal()
    NSApp.hide(nil)
    guard response == .alertSecondButtonReturn else { reject() }
    pause(0.25)
    requirePermission()
}

func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var result: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, key as CFString, &result) == .success else { return nil }
    return result
}
func related(_ element: AXUIElement, _ key: String) -> AXUIElement? {
    guard let value = attribute(element, key), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    return (value as! AXUIElement)
}
func role(_ element: AXUIElement) -> String {
    (attribute(element, kAXRoleAttribute) as? String) ?? ""
}
func safe(_ element: AXUIElement) -> Bool {
    let subrole = (attribute(element, kAXSubroleAttribute) as? String) ?? ""
    let kind = role(element)
    return !kind.isEmpty && !subrole.lowercased().contains("secure")
        && !["AXSheet", "AXDialog", "AXWebArea", "AXMenu", "AXMenuBar", "AXMenuItem"].contains(kind)
        && !(attribute(element, "AXProtectedContent") as? Bool ?? false)
}
func geometry(_ window: AXUIElement) -> CGRect {
    guard let p = attribute(window, kAXPositionAttribute), let s = attribute(window, kAXSizeAttribute),
          CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID() else { reject("target") }
    var point = CGPoint.zero
    var size = CGSize.zero
    guard AXValueGetValue(p as! AXValue, .cgPoint, &point), AXValueGetValue(s as! AXValue, .cgSize, &size),
          size.width > 0, size.height > 0 else { reject("target") }
    return CGRect(origin: point, size: size)
}

// Bind the confirmation to one frontmost standard window. Keep all events
// process-targeted even if focus changes between validation and event post.
struct Window {
    let app: NSRunningApplication
    let window: AXUIElement
    let focus: AXUIElement
    let rect: CGRect
    let id: CGWindowID
    var pid: pid_t { app.processIdentifier }
    var width: Int { min(1440, max(1, Int(rect.width))) }
    var height: Int { max(1, Int((rect.height * CGFloat(width) / rect.width).rounded())) }
    var label: String { "\(name(app)) · 창 \(id) · \(width)×\(height)" }

    init() {
        requirePermission()
        guard let app = NSWorkspace.shared.frontmostApplication, allowed(app),
              documents.contains(app.bundleIdentifier ?? "") else { reject("target") }
        let element = AXUIElementCreateApplication(app.processIdentifier)
        guard let window = related(element, kAXFocusedWindowAttribute),
              attribute(window, kAXSubroleAttribute) as? String == "AXStandardWindow",
              !(attribute(window, kAXChildrenAttribute) as? [AXUIElement] ?? []).contains(where: { role($0) == "AXSheet" }),
              let focus = related(element, kAXFocusedUIElementAttribute), safe(focus) else { reject("target") }
        let bounds = geometry(window)
        guard let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [Object],
              let row = rows.first(where: { r in
                  guard r[kCGWindowOwnerPID as String] as? pid_t == app.processIdentifier,
                        r[kCGWindowLayer as String] as? Int == 0,
                        let raw = r[kCGWindowBounds as String] as? NSDictionary,
                        let rect = CGRect(dictionaryRepresentation: raw) else { return false }
                  return rect.integral == bounds.integral
              }), let number = row[kCGWindowNumber as String] as? CGWindowID else { reject("target") }
        self.app = app
        self.window = window
        self.focus = focus
        self.rect = bounds
        self.id = number
    }
    func check(_ requireFocus: Bool = false) {
        let current = Window()
        guard current.pid == pid, current.id == id, current.rect == rect,
              CFEqual(current.window, window), !requireFocus || CFEqual(current.focus, focus)
        else { reject("target") }
    }
    func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
        guard x >= 0, y >= 0, x < CGFloat(width), y < CGFloat(height) else { reject("target") }
        return CGPoint(x: rect.minX + x * rect.width / CGFloat(width),
                       y: rect.minY + y * rect.height / CGFloat(height))
    }
    func hit(_ point: CGPoint) {
        var item: AXUIElement?
        guard rect.contains(point), AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(),
              Float(point.x), Float(point.y), &item) == .success, let hit = item, safe(hit),
              let owner = related(hit, kAXWindowAttribute), CFEqual(owner, window) else { reject("target") }
    }
}

// Scope is a local UI decision. Actions that request a follow-up image
// cannot select the display or inherit a previous choice.
enum CaptureScope {
    case window
    case primary(CGDirectDisplayID, CGRect)

    var isDisplay: Bool {
        if case .primary = self { return true }
        return false
    }

    func check(_ target: Window) {
        target.check()
        if case let .primary(id, bounds) = self {
            guard id == CGMainDisplayID(), CGDisplayIsActive(id) != 0,
                  CGDisplayBounds(id) == bounds else { reject("target") }
        }
    }
}

func chooseCapture(_ target: Window) -> CaptureScope {
    target.check()
    let id = CGMainDisplayID()
    let bounds = CGDisplayBounds(id)
    let alert = NSAlert()
    alert.messageText = "Quorum에서 어떤 화면을 캡처할까요?"
    alert.informativeText = target.label
        + "\n주 화면 전체에는 다른 앱과 알림도 보일 수 있습니다. 캡처한 이미지 한 장을 확인한 뒤 전송 여부를 선택하세요."
    alert.addButton(withTitle: "거절").keyEquivalent = "\r"
    alert.addButton(withTitle: "이 창만 캡처").keyEquivalent = ""
    alert.addButton(withTitle: "주 화면 전체 캡처").keyEquivalent = ""
    if NSApp.isHidden { NSApp.unhide(nil) }
    NSApp.activate(ignoringOtherApps: true)
    let answer = alert.runModal()
    NSApp.hide(nil)
    let scope: CaptureScope
    switch answer {
    case .alertSecondButtonReturn: scope = .window
    case .alertThirdButtonReturn: scope = .primary(id, bounds)
    default: reject()
    }
    pause(0.25)
    scope.check(target)
    return scope
}

func approveImage(_ png: Data, label: String) {
    requirePermission()
    guard let image = NSImage(data: png), let screen = NSScreen.main else { reject("capture") }
    let area = screen.visibleFrame
    let scale = min(1, min(area.width * 0.6 / image.size.width, area.height * 0.5 / image.size.height))
    let view = NSImageView(frame: NSRect(x: 0, y: 0, width: image.size.width * scale,
                                        height: image.size.height * scale))
    view.imageScaling = .scaleProportionallyDown
    view.image = image
    let alert = NSAlert()
    alert.messageText = "이 이미지 한 장을 전송할까요?"
    alert.informativeText = label
        + "\n현재 대화의 에이전트에 보냅니다. 로그인 정보나 개인 정보가 보이면 전송하지 마세요."
    alert.accessoryView = view
    alert.addButton(withTitle: "전송 취소").keyEquivalent = "\r"
    alert.addButton(withTitle: "한 장 전송").keyEquivalent = ""
    if NSApp.isHidden { NSApp.unhide(nil) }
    NSApp.activate(ignoringOtherApps: true)
    let answer = alert.runModal()
    NSApp.hide(nil)
    guard answer == .alertSecondButtonReturn else { reject() }
    pause(0.25)
    requirePermission()
}

@available(macOS 14.0, *)
func capture(_ target: Window, _ detail: String, choose: Bool = false) -> Never {
    target.check()
    let scope: CaptureScope
    if choose {
        scope = chooseCapture(target)
    } else {
        confirm("\(target.label)\n창 전체를 캡처해 이 대화의 에이전트에 공유합니다.")
        scope = .window
    }
    scope.check(target)
    SCShareableContent.getExcludingDesktopWindows(!scope.isDisplay, onScreenWindowsOnly: true) { content, _ in
        DispatchQueue.main.async {
            scope.check(target)
            let config = SCStreamConfiguration()
            let filter: SCContentFilter
            let label: String
            switch scope {
            case .window:
                guard let window = content?.windows.first(where: {
                    $0.windowID == target.id && $0.owningApplication?.processID == target.pid
                }) else { reject("target") }
                filter = SCContentFilter(desktopIndependentWindow: window)
                config.width = target.width
                config.height = target.height
                config.ignoreShadowsSingleWindow = true
                label = detail + " · " + target.label + " PNG"
            case let .primary(id, _):
                guard let display = content?.displays.first(where: { $0.displayID == id }),
                      display.width > 0, display.height > 0 else { reject("target") }
                filter = SCContentFilter(display: display, excludingWindows: [])
                config.width = min(1440, display.width)
                config.height = max(1, Int((Double(display.height) * Double(config.width) / Double(display.width)).rounded()))
                label = "주 화면 전체 · \(config.width)×\(config.height) PNG · 창 조작 좌표로 사용할 수 없습니다."
            }
            config.showsCursor = false
            scope.check(target)
            SCScreenshotManager.captureImage(contentFilter: filter, configuration: config) { image, _ in
                DispatchQueue.main.async {
                    guard let image = image, let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]),
                          png.count <= 3_000_000 else { reject("capture") }
                    scope.check(target)
                    // Preview and transfer the same immutable bytes. Never
                    // recapture on confirmation or save an intermediate file.
                    if choose {
                        approveImage(png, label: label)
                        scope.check(target)
                    }
                    finish(["ok": true, "confirmed": true, "text": label,
                            "scope": scope.isDisplay ? "primary" : "window",
                            "previewConfirmed": choose, "data": png.base64EncodedString()])
                }
            }
        }
    }
    RunLoop.main.run()
    reject("capture")
}

func completed(_ text: String) -> Never {
    finish(["ok": true, "confirmed": true, "text": text])
}
func handleApp(_ args: Object) -> Never {
    let action = args["action"] as? String
    if action == "list" {
        confirm("실행 중인 지원 앱의 이름과 활성 상태를 이 대화의 에이전트에 공유합니다.")
        let list = NSWorkspace.shared.runningApplications.filter(allowed).map { name($0) + ($0.isActive ? " (활성)" : "") }
        completed("실행 중인 지원 앱  " + list.joined(separator: ", "))
    }
    guard action == "focus" || action == "open" else { reject() }
    let requested = (args["app"] as? String ?? "com.apple.Safari").lowercased()
    guard let app = NSWorkspace.shared.runningApplications.first(where: {
        allowed($0) && [name($0).lowercased(), $0.bundleIdentifier?.lowercased()].contains(requested)
    }) else { reject("target") }
    if action == "open" {
        guard browsers.contains(app.bundleIdentifier ?? ""), let raw = args["url"] as? String,
              let url = URL(string: raw), ["https", "http"].contains(url.scheme),
              url.user == nil, url.password == nil, url.port == nil,
              let host = url.host, host.contains("."), !host.hasSuffix(".local"), !host.hasSuffix(".localhost"),
              host.last?.isLetter == true, let bundle = app.bundleURL else { reject() }
        confirm("\(name(app))에서 다음 웹 주소를 엽니다.", literal: raw)
        guard allowed(app) else { reject("target") }
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        NSWorkspace.shared.open([url], withApplicationAt: bundle, configuration: config) { result, error in
            guard result?.processIdentifier == app.processIdentifier, error == nil else { reject("target") }
            completed("\(name(app))에서 주소를 열었습니다.")
        }
        RunLoop.main.run()
        reject("target")
    }
    confirm("\(name(app)) 앱으로 전환합니다.")
    guard allowed(app), app.activate(options: []) else { reject("target") }
    pause(0.35)
    guard app.isActive else { reject("target") }
    if args["capture"] as? Bool == true, documents.contains(app.bundleIdentifier ?? ""), #available(macOS 14.0, *) {
        let target = Window()
        guard target.pid == app.processIdentifier else { reject("target") }
        capture(target, "앱 전환")
    }
    completed("\(name(app)) 앱으로 전환했습니다.")
}

func mouse(_ target: Window, _ type: CGEventType, _ point: CGPoint,
           button: CGMouseButton = .left, flags: CGEventFlags = [], count: Int = 0) {
    guard let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point,
                              mouseButton: button) else { reject() }
    event.flags = flags
    event.setIntegerValueField(.mouseEventClickState, value: Int64(count))
    event.postToPid(target.pid)
}

func press(_ target: Window, code: CGKeyCode, flags: CGEventFlags = [], text: String? = nil) {
    target.check(true)
    guard let down = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: true),
          let up = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: false) else { reject() }
    for event in [down, up] {
        event.flags = flags
        if let text = text {
            var units = Array(text.utf16)
            event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
        }
        event.postToPid(target.pid)
    }
}

func keyCode(_ raw: String, _ flags: CGEventFlags) -> CGKeyCode {
    let key = raw.lowercased()
    let codes: [String: CGKeyCode] = [
        "a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,"b":11,
        "q":12,"w":13,"e":14,"r":15,"y":16,"t":17,"1":18,"2":19,"3":20,"4":21,
        "6":22,"5":23,"9":25,"7":26,"8":28,"0":29,"o":31,"u":32,"i":34,"p":35,
        "return":36,"enter":36,"l":37,"j":38,"k":40,"n":45,"m":46,"tab":48,
        "space":49,"delete":51,"backspace":51,"escape":53,"esc":53,"home":115,
        "pageup":116,"forwarddelete":117,"end":119,"pagedown":121,"left":123,
        "right":124,"down":125,"up":126
    ]
    guard let code = codes[key], !flags.contains(.maskControl),
          !flags.contains(.maskCommand) || (["a","z","b","i","u","left","right","up","down"].contains(key)
            && !flags.contains(.maskAlternate)) else { reject() }
    return code
}

func perform(_ action: String, _ args: Object, _ target: Window) -> String {
    func number(_ key: String) -> Double {
        guard let n = args[key] as? Double, n.isFinite, abs(n) <= 20000 else { reject() }
        return n
    }
    var flags: CGEventFlags = []
    let mods = args["modifiers"] as? [String] ?? []
    for mod in mods {
        switch mod {
        case "command","cmd","meta","super": flags.insert(.maskCommand)
        case "shift": flags.insert(.maskShift)
        case "option","alt": flags.insert(.maskAlternate)
        case "control","ctrl": flags.insert(.maskControl)
        default: reject()
        }
    }
    let prefix = mods.isEmpty ? "" : mods.joined(separator: "+") + "+"
    func approve(_ description: String, literal: String? = nil, keyboard: Bool = false) {
        confirm(target.label + "\n" + description, literal: literal)
        target.check(keyboard)
    }
    switch action {
    case "click", "scroll":
        let x = number("x"), y = number("y")
        let point = target.point(x, y)
        if action == "scroll" {
            let dx = Int32(number("deltaX")), dy = Int32(number("deltaY"))
            guard abs(dx) <= 4000, abs(dy) <= 4000 else { reject() }
            approve("(\(x), \(y))에서 가로 \(dx), 세로 \(dy)픽셀 스크롤합니다.")
            target.hit(point)
            guard let event = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2,
                                      wheel1: dy, wheel2: dx, wheel3: 0) else { reject() }
            event.location = point
            event.postToPid(target.pid)
            return "스크롤"
        }
        let clicks = Int(number("clicks"))
        let move = args["moveOnly"] as? Bool == true
        let button: CGMouseButton, down: CGEventType, up: CGEventType, title: String
        switch args["button"] as? String {
        case "left": (button, down, up, title) = (.left, .leftMouseDown, .leftMouseUp, "왼쪽")
        case "right": (button, down, up, title) = (.right, .rightMouseDown, .rightMouseUp, "오른쪽")
        case "middle": (button, down, up, title) = (.center, .otherMouseDown, .otherMouseUp, "가운데")
        default: reject()
        }
        guard (1...3).contains(clicks) else { reject() }
        let label = move ? "포인터 이동" : "\(title) 버튼 \(clicks)회 클릭"
        approve("(\(x), \(y))에서 \(prefix)\(label)")
        target.hit(point)
        mouse(target, .mouseMoved, point, flags: flags)
        if !move {
            for i in 1...clicks {
                target.check()
                target.hit(point)
                mouse(target, down, point, button: button, flags: flags, count: i)
                mouse(target, up, point, button: button, flags: flags, count: i)
                if i < clicks { usleep(35000) }
            }
        }
        return label
    case "drag":
        let x = number("fromX"), y = number("fromY"), tx = number("toX"), ty = number("toY")
        let start = target.point(x, y), end = target.point(tx, ty)
        let steps = Int(number("steps")), duration = Int(number("durationMs"))
        guard (4...40).contains(steps), (60...3000).contains(duration) else { reject() }
        approve("(\(x), \(y))에서 (\(tx), \(ty))까지 \(duration)ms 동안 끕니다.")
        target.hit(start)
        target.hit(end)
        mouse(target, .leftMouseDown, start, count: 1)
        for i in 1...steps {
            let t = Double(i) / Double(steps)
            let point = target.point(x + t * (tx - x), y + t * (ty - y))
            target.check()
            target.hit(point)
            mouse(target, .leftMouseDragged, point)
            usleep(UInt32(duration * 1000 / steps))
        }
        target.check()
        mouse(target, .leftMouseUp, end, count: 1)
        return "드래그"
    case "type":
        guard let text = args["text"] as? String, (1...4000).contains(text.utf16.count),
              role(target.focus) == "AXTextArea" else { reject() }
        let submit = args["submit"] as? Bool == true
        approve("아래 글을 입력합니다." + (submit ? " 이어서 Return 키를 누릅니다." : ""),
                literal: text, keyboard: true)
        // Split on Unicode scalar boundaries. Never touch the pasteboard.
        var chunk = ""
        for scalar in text.unicodeScalars {
            if chunk.utf16.count >= 15 {
                press(target, code: 0, text: chunk)
                chunk = ""
            }
            chunk.unicodeScalars.append(scalar)
        }
        if !chunk.isEmpty { press(target, code: 0, text: chunk) }
        if submit { press(target, code: 36) }
        return "텍스트 입력"
    case "key":
        guard let key = args["key"] as? String else { reject() }
        let code = keyCode(key, flags)
        approve("\(prefix)\(key) 키를 누릅니다.", keyboard: true)
        press(target, code: code, flags: flags)
        return "키 입력"
    case "wait":
        let milliseconds = number("waitMs")
        guard (0...10000).contains(milliseconds) else { reject() }
        approve("\(Int(milliseconds))ms 동안 기다립니다.")
        pause(milliseconds / 1000)
        return "대기 완료"
    default: reject()
    }
}

let data = FileHandle.standardInput.readDataToEndOfFile()
guard data.count <= 32000, let request = try? JSONSerialization.jsonObject(with: data) as? Object,
      let action = request["action"] as? String else { reject() }
if action == "status" {
    if #available(macOS 14.0, *) {
        finish(["ok": true, "accessibility": AXIsProcessTrusted(), "screenRecording": CGPreflightScreenCaptureAccess()])
    }
    reject("permission")
}
// Display literal source and return data separately. This action never
// performs input, reads the screen or depends on Accessibility permission.
if action == "browserReview" {
    guard getppid() > 1, let origin = request["origin"] as? String,
          let output = request["output"] as? Bool, let value = request["text"] as? String,
          origin.utf16.count < 128, !value.isEmpty, value.utf16.count <= (output ? 4000 : 2000) else { reject() }
    _ = NSApplication.shared
    NSApp.setActivationPolicy(.accessory)
    let alert = NSAlert()
    alert.messageText = output ? "실행 결과를 에이전트에 보낼까요?" : "전용 Chrome에서 이 코드를 한 번 실행할까요?"
    alert.informativeText = origin + "\n" + (output
        ? "아래 내용만 현재 대화의 에이전트에 보냅니다. 민감한 정보가 있으면 취소하세요."
        : "이 코드는 페이지를 변경하거나 이 주소로 요청을 보낼 수 있습니다. 코드를 모두 검토하세요. 결과는 다음 화면에서 확인한 뒤 전송할 수 있습니다.")
    let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 480, height: 240))
    scroll.hasVerticalScroller = true
    let text = NSTextView(frame: scroll.contentView.bounds)
    text.isEditable = false
    text.isRichText = false
    text.isVerticallyResizable = true
    text.textContainer?.widthTracksTextView = true
    text.maxSize = NSSize(width: scroll.contentSize.width, height: CGFloat.greatestFiniteMagnitude)
    text.font = NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)
    text.string = value
    scroll.documentView = text
    alert.accessoryView = scroll
    alert.addButton(withTitle: "취소").keyEquivalent = "\r"
    alert.addButton(withTitle: output ? "결과 전송" : "한 번 실행").keyEquivalent = ""
    NSApp.activate(ignoringOtherApps: true)
    guard alert.runModal() == .alertSecondButtonReturn, getppid() > 1 else { reject() }
    finish(["ok":true, "confirmed":true])
}
guard #available(macOS 14.0, *), let args = request["args"] as? Object else { reject() }
requirePermission()
_ = NSApplication.shared
NSApp.setActivationPolicy(.accessory)
if action == "app" { handleApp(args) }
let target = Window()
if action == "screen" {
    guard args.isEmpty else { reject() }
    capture(target, "창 캡처", choose: true)
}
let result = perform(action, args, target)
if args["capture"] as? Bool == true {
    pause(0.2)
    capture(target, result)
}
completed(result + " · " + name(target.app))
