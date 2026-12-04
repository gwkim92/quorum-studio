import Foundation
import AppKit
import CoreGraphics
import ApplicationServices
import ImageIO
import UniformTypeIdentifiers

func fail(_ message: String) -> Never {
  let payload: [String: Any] = ["ok": false, "error": message]
  if let data = try? JSONSerialization.data(withJSONObject: payload),
     let text = String(data: data, encoding: .utf8) {
    print(text)
  } else {
    print("{\"ok\":false,\"error\":\"Swift helper failed\"}")
  }
  exit(1)
}

func finish(_ payload: [String: Any]) -> Never {
  var result = payload
  result["ok"] = true
  guard let data = try? JSONSerialization.data(withJSONObject: result),
        let text = String(data: data, encoding: .utf8) else {
    fail("Failed to serialize output")
  }
  print(text)
  exit(0)
}

func readInput() -> [String: Any] {
  if isatty(STDIN_FILENO) != 0 { return [:] }
  let data = FileHandle.standardInput.readDataToEndOfFile()
  guard !data.isEmpty else { return [:] }
  let trimmed = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
  if trimmed.isEmpty { return [:] }
  guard let jsonData = trimmed.data(using: .utf8),
        let object = try? JSONSerialization.jsonObject(with: jsonData) as? [String: Any] else {
    fail("Invalid JSON input")
  }
  return object
}

func frontmostName() -> String {
  NSWorkspace.shared.frontmostApplication?.localizedName ?? ""
}

func num(_ value: Any?) -> Double? {
  if let d = value as? Double { return d }
  if let i = value as? Int { return Double(i) }
  if let n = value as? NSNumber { return n.doubleValue }
  return nil
}

func modifierFlags(_ raw: Any?) -> CGEventFlags {
  guard let list = raw as? [String] else { return [] }
  var flags: CGEventFlags = []
  for item in list {
    switch item.lowercased() {
    case "command", "cmd", "meta", "super": flags.insert(.maskCommand)
    case "shift": flags.insert(.maskShift)
    case "option", "alt": flags.insert(.maskAlternate)
    case "control", "ctrl": flags.insert(.maskControl)
    default: break
    }
  }
  return flags
}

func displayList() -> [[String: Any]] {
  var count: UInt32 = 0
  guard CGGetActiveDisplayList(0, nil, &count) == .success, count > 0 else { return [] }
  var ids = [CGDirectDisplayID](repeating: 0, count: Int(count))
  guard CGGetActiveDisplayList(count, &ids, &count) == .success else { return [] }
  let mainId = CGMainDisplayID()
  return ids.prefix(Int(count)).map { id in
    let bounds = CGDisplayBounds(id)
    return [
      "id": Int(id),
      "x": Double(bounds.origin.x),
      "y": Double(bounds.origin.y),
      "width": Double(bounds.size.width),
      "height": Double(bounds.size.height),
      "pixelWidth": CGDisplayPixelsWide(id),
      "pixelHeight": CGDisplayPixelsHigh(id),
      "main": id == mainId,
    ]
  }
}

func runStatus() {
  finish([
    "platform": "darwin",
    "accessibility": AXIsProcessTrusted(),
    "screenRecording": CGPreflightScreenCaptureAccess(),
    "frontmostApp": frontmostName(),
    "displays": displayList(),
  ])
}

func runResize(_ input: [String: Any]) {
  guard let inputPath = input["inputPath"] as? String,
        let outputPath = input["outputPath"] as? String else {
    fail("inputPath and outputPath are required")
  }
  let maxWidth = max(320, Int(num(input["maxWidth"]) ?? 1440))
  let srcUrl = URL(fileURLWithPath: inputPath) as CFURL
  let dstUrl = URL(fileURLWithPath: outputPath) as CFURL
  guard let source = CGImageSourceCreateWithURL(srcUrl, nil),
        let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
    fail("Failed to read source PNG")
  }
  let origW = image.width
  let origH = image.height
  let targetW = origW > maxWidth ? maxWidth : origW
  let targetH = origW > maxWidth ? max(1, Int((Double(origH) * Double(targetW) / Double(origW)).rounded())) : origH

  let colorSpace = image.colorSpace ?? CGColorSpaceCreateDeviceRGB()
  guard let ctx = CGContext(
    data: nil,
    width: targetW,
    height: targetH,
    bitsPerComponent: 8,
    bytesPerRow: 0,
    space: colorSpace,
    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
  ) else {
    fail("Failed to allocate resize context")
  }
  ctx.interpolationQuality = .high
  ctx.draw(image, in: CGRect(x: 0, y: 0, width: targetW, height: targetH))
  guard let resized = ctx.makeImage(),
        let dest = CGImageDestinationCreateWithURL(dstUrl, UTType.png.identifier as CFString, 1, nil) else {
    fail("Failed to create PNG destination")
  }
  CGImageDestinationAddImage(dest, resized, nil)
  guard CGImageDestinationFinalize(dest) else {
    fail("Failed to write resized PNG")
  }
  finish([
    "width": targetW,
    "height": targetH,
    "originalWidth": origW,
    "originalHeight": origH,
  ])
}

func postMouse(_ type: CGEventType, _ point: CGPoint, _ button: CGMouseButton, _ flags: CGEventFlags, clickState: Int64? = nil) {
  guard let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: button) else {
    fail("Failed to create mouse event")
  }
  if !flags.isEmpty { event.flags = flags }
  if let state = clickState {
    event.setIntegerValueField(.mouseEventClickState, value: state)
  }
  event.post(tap: .cghidEventTap)
}

func runClick(_ input: [String: Any]) {
  guard let x = num(input["x"]), let y = num(input["y"]) else {
    fail("x and y coordinates are required")
  }
  let point = CGPoint(x: x, y: y)
  let buttonName = (input["button"] as? String ?? "left").lowercased()
  let clicks = min(3, max(1, Int(num(input["clicks"]) ?? 1)))
  let moveOnly = (input["moveOnly"] as? Bool) ?? false
  let flags = modifierFlags(input["modifiers"])

  let mouseButton: CGMouseButton
  let downType: CGEventType
  let upType: CGEventType
  switch buttonName {
  case "right":
    mouseButton = .right; downType = .rightMouseDown; upType = .rightMouseUp
  case "middle":
    mouseButton = .center; downType = .otherMouseDown; upType = .otherMouseUp
  default:
    mouseButton = .left; downType = .leftMouseDown; upType = .leftMouseUp
  }

  postMouse(.mouseMoved, point, .left, flags)
  usleep(20_000)
  if !moveOnly {
    for count in 1...clicks {
      let state = Int64(count)
      postMouse(downType, point, mouseButton, flags, clickState: state)
      usleep(25_000)
      postMouse(upType, point, mouseButton, flags, clickState: state)
      if count < clicks { usleep(35_000) }
    }
  }
  finish(["frontmostApp": frontmostName()])
}

func runDrag(_ input: [String: Any]) {
  guard let fromX = num(input["fromX"]),
        let fromY = num(input["fromY"]),
        let toX = num(input["toX"]),
        let toY = num(input["toY"]) else {
    fail("fromX, fromY, toX, toY are required")
  }
  let steps = min(40, max(4, Int(num(input["steps"]) ?? 12)))
  let durationMs = min(3000, max(60, Int(num(input["durationMs"]) ?? 240)))
  let start = CGPoint(x: fromX, y: fromY)
  let end = CGPoint(x: toX, y: toY)

  postMouse(.mouseMoved, start, .left, [])
  usleep(25_000)
  postMouse(.leftMouseDown, start, .left, [], clickState: 1)
  let stepUs = UInt32((durationMs * 1000) / steps)
  for i in 1...steps {
    let t = Double(i) / Double(steps)
    let pt = CGPoint(x: fromX + (toX - fromX) * t, y: fromY + (toY - fromY) * t)
    postMouse(.leftMouseDragged, pt, .left, [])
    usleep(stepUs)
  }
  postMouse(.leftMouseUp, end, .left, [], clickState: 1)
  finish(["frontmostApp": frontmostName()])
}

func runScroll(_ input: [String: Any]) {
  guard let x = num(input["x"]), let y = num(input["y"]) else {
    fail("x and y coordinates are required")
  }
  let deltaX = Int32(clamping: Int(num(input["deltaX"]) ?? 0))
  let deltaY = Int32(clamping: Int(num(input["deltaY"]) ?? 0))
  let point = CGPoint(x: x, y: y)
  postMouse(.mouseMoved, point, .left, [])
  usleep(20_000)
  guard let event = CGEvent(
    scrollWheelEvent2Source: nil,
    units: .pixel,
    wheelCount: 2,
    wheel1: deltaY,
    wheel2: deltaX,
    wheel3: 0
  ) else {
    fail("Failed to create scroll event")
  }
  event.post(tap: .cghidEventTap)
  finish(["frontmostApp": frontmostName()])
}

func postKey(_ keyCode: CGKeyCode, _ flags: CGEventFlags) {
  guard let down = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: true),
        let up = CGEvent(keyboardEventSource: nil, virtualKey: keyCode, keyDown: false) else {
    fail("Failed to create keyboard event")
  }
  if !flags.isEmpty {
    down.flags = flags
    up.flags = flags
  }
  down.post(tap: .cghidEventTap)
  usleep(18_000)
  up.post(tap: .cghidEventTap)
}

func runType(_ input: [String: Any]) {
  guard let text = input["text"] as? String else {
    fail("text is required")
  }
  let submit = (input["submit"] as? Bool) ?? false
  let pureAscii = text.count <= 200 && text.unicodeScalars.allSatisfy { $0.value >= 32 && $0.value < 127 }
  if pureAscii {
    let units = Array(text.utf16)
    var index = 0
    while index < units.count {
      let end = min(units.count, index + 16)
      var slice = Array(units[index..<end])
      guard let down = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: true),
            let up = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: false) else {
        fail("Failed to create unicode event")
      }
      down.keyboardSetUnicodeString(stringLength: slice.count, unicodeString: &slice)
      up.keyboardSetUnicodeString(stringLength: slice.count, unicodeString: &slice)
      down.post(tap: .cghidEventTap)
      up.post(tap: .cghidEventTap)
      usleep(12_000)
      index = end
    }
  } else {
    let pasteboard = NSPasteboard.general
    let previous = pasteboard.string(forType: .string)
    pasteboard.clearContents()
    pasteboard.setString(text, forType: .string)
    postKey(9, .maskCommand) // Cmd+V
    usleep(120_000)
    pasteboard.clearContents()
    if let previous {
      pasteboard.setString(previous, forType: .string)
    }
  }
  if submit {
    usleep(60_000)
    postKey(36, []) // Return
  }
  finish(["frontmostApp": frontmostName()])
}

let keyCodes: [String: CGKeyCode] = [
  "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
  "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17,
  "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "=": 24, "9": 25, "7": 26,
  "-": 27, "8": 28, "0": 29, "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35,
  "return": 36, "enter": 36, "l": 37, "j": 38, "'": 39, "k": 40, ";": 41, "\\": 42,
  ",": 43, "/": 44, "n": 45, "m": 46, ".": 47, "tab": 48, "space": 49, "`": 50,
  "delete": 51, "backspace": 51, "escape": 53, "esc": 53,
  "f17": 64, "f18": 79, "f19": 80, "f20": 90,
  "f5": 96, "f6": 97, "f7": 98, "f3": 99, "f8": 100, "f9": 101, "f11": 103,
  "f13": 105, "f16": 106, "f14": 107, "f10": 109, "f12": 111, "f15": 113,
  "home": 115, "pageup": 116, "forwarddelete": 117, "f4": 118, "end": 119,
  "f2": 120, "pagedown": 121, "f1": 122, "left": 123, "right": 124, "down": 125, "up": 126,
]

func runKey(_ input: [String: Any]) {
  guard let rawKey = input["key"] as? String else {
    fail("key is required")
  }
  let name = rawKey.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
  guard let code = keyCodes[name] else {
    fail("Unsupported key: \(rawKey)")
  }
  let flags = modifierFlags(input["modifiers"])
  postKey(code, flags)
  finish(["frontmostApp": frontmostName()])
}

func execOpen(_ args: [String]) -> Int32 {
  let proc = Process()
  proc.executableURL = URL(fileURLWithPath: "/usr/bin/open")
  proc.arguments = args
  do {
    try proc.run()
    proc.waitUntilExit()
    return proc.terminationStatus
  } catch {
    return 1
  }
}

func runApps(_ input: [String: Any]) {
  let action = (input["action"] as? String ?? "list").lowercased()
  let regularApps = NSWorkspace.shared.runningApplications.filter { $0.activationPolicy == .regular }
  switch action {
  case "list":
    let list: [[String: Any]] = regularApps.map { app in
      [
        "name": app.localizedName ?? "",
        "bundleId": app.bundleIdentifier ?? "",
        "active": app.isActive,
        "pid": Int(app.processIdentifier),
      ]
    }
    finish(["frontmostApp": frontmostName(), "apps": list])
  case "focus":
    guard let target = (input["app"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !target.isEmpty else {
      fail("app is required")
    }
    let lowered = target.lowercased()
    if let match = regularApps.first(where: {
      ($0.localizedName ?? "").lowercased() == lowered || ($0.bundleIdentifier ?? "").lowercased() == lowered
    }) {
      match.unhide()
      match.activate(options: [.activateAllWindows])
      usleep(200_000)
      finish(["frontmostApp": frontmostName()])
    }
    guard execOpen(["-a", target]) == 0 else {
      fail("Could not open application: \(target)")
    }
    usleep(350_000)
    finish(["frontmostApp": frontmostName()])
  case "open":
    guard let url = (input["url"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !url.isEmpty else {
      fail("url is required")
    }
    var args: [String] = []
    if let app = (input["app"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !app.isEmpty {
      args += ["-a", app]
    }
    args.append(url)
    guard execOpen(args) == 0 else {
      fail("Could not open URL: \(url)")
    }
    usleep(350_000)
    finish(["frontmostApp": frontmostName()])
  default:
    fail("Unsupported apps action: \(action)")
  }
}

guard CommandLine.arguments.count >= 2 else {
  fail("Missing subcommand")
}

let subcommand = CommandLine.arguments[1]
if subcommand == "status" { runStatus() }
let input = readInput()

switch subcommand {
case "resize": runResize(input)
case "click": runClick(input)
case "drag": runDrag(input)
case "scroll": runScroll(input)
case "type": runType(input)
case "key": runKey(input)
case "apps": runApps(input)
default: fail("Unknown subcommand: \(subcommand)")
}
