import AppKit
import CoreGraphics
import Foundation
import Vision

func fail(_ message: String) -> Never {
    fputs("native_journey: \(message)\n", stderr)
    exit(2)
}

guard CommandLine.arguments.count >= 3,
      let targetPID = Int32(CommandLine.arguments[1]) else {
    fail("usage: native_journey.swift PID action [text] [dx dy]")
}
let action = CommandLine.arguments[2]
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
guard let window = windows.first(where: {
    ($0[kCGWindowOwnerPID as String] as? Int32) == targetPID &&
    ($0[kCGWindowLayer as String] as? Int) == 0 &&
    ($0[kCGWindowName as String] as? String) == "DeskBound"
}), let windowID = window[kCGWindowNumber as String] as? CGWindowID,
      let bounds = window[kCGWindowBounds as String] as? [String: CGFloat],
      let left = bounds["X"], let top = bounds["Y"],
      let width = bounds["Width"], let height = bounds["Height"] else {
    fail("could not identify an on-screen DeskBound window owned by PID \(targetPID)")
}
guard AXIsProcessTrusted() else {
    fail("macOS Accessibility permission is required for CGEvent input. Enable it for the invoking terminal/Python runner in System Settings → Privacy & Security → Accessibility, then retry.")
}

func focusOwnedApplication() {
    guard let application = NSRunningApplication(processIdentifier: targetPID),
          application.activate(options: []) else {
        fail("could not activate the owned DeskBound process")
    }
    for _ in 0..<20 {
        if NSWorkspace.shared.frontmostApplication?.processIdentifier == targetPID { return }
        usleep(50_000)
    }
    fail("owned DeskBound process did not become the foreground application")
}

func requireOwnedFocus() {
    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == targetPID else {
        fail("foreground application changed; refusing to send input")
    }
}

func click(_ x: CGFloat, _ y: CGFloat) {
    guard x >= 0, y >= 0, x < width, y < height else {
        fail("pointer target is outside the owned DeskBound window")
    }
    focusOwnedApplication()
    let point = CGPoint(x: left + x, y: top + y)
    guard let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: point, mouseButton: .left),
          let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: point, mouseButton: .left) else {
        fail("could not create a native pointer event")
    }
    requireOwnedFocus()
    down.post(tap: .cghidEventTap)
    usleep(70_000)
    up.post(tap: .cghidEventTap)
}

func type(_ text: String) {
    focusOwnedApplication()
    for character in text {
        var units = Array(String(character).utf16)
        guard let down = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: true),
              let up = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: false) else {
            fail("could not create a native keyboard event")
        }
        down.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
        up.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
        requireOwnedFocus()
        down.post(tap: .cghidEventTap)
        up.post(tap: .cghidEventTap)
    }
}

func textCenter(_ needle: String) -> CGPoint {
    let imagePath = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("deskbound-native-\(targetPID)-\(UUID().uuidString).png")
    let capture = Process()
    capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    capture.arguments = ["-x", "-l", String(windowID), imagePath.path]
    do { try capture.run(); capture.waitUntilExit() }
    catch { fail("could not capture the owned DeskBound window: \(error)") }
    guard capture.terminationStatus == 0,
          let source = CGImageSourceCreateWithURL(imagePath as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
        try? FileManager.default.removeItem(at: imagePath)
        fail("could not capture the owned DeskBound window for OCR; check Screen Recording permission")
    }
    try? FileManager.default.removeItem(at: imagePath)
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = false
    do { try VNImageRequestHandler(cgImage: image).perform([request]) }
    catch { fail("OCR failed: \(error)") }
    let observations = request.results ?? []
    guard let match = observations.first(where: {
        ($0.topCandidates(1).first?.string.localizedCaseInsensitiveContains(needle)) == true
    }) else {
        let visible = observations.compactMap { $0.topCandidates(1).first?.string }.joined(separator: " | ")
        fail("visible text \(needle.debugDescription) was not found; OCR saw: \(visible)")
    }
    let box = match.boundingBox
    return CGPoint(x: box.midX * width, y: (1 - box.midY) * height)
}

switch action {
case "click":
    guard CommandLine.arguments.count >= 4 else { fail("click requires a visible text target") }
    let point = textCenter(CommandLine.arguments[3])
    click(point.x, point.y)
    print("clicked visible text: \(CommandLine.arguments[3])")
case "offset":
    guard CommandLine.arguments.count >= 6,
          let dx = Double(CommandLine.arguments[4]), let dy = Double(CommandLine.arguments[5]) else { fail("offset requires target dx dy") }
    let point = textCenter(CommandLine.arguments[3])
    click(point.x + dx, point.y + dy)
    print("clicked relative to visible text: \(CommandLine.arguments[3])")
case "type":
    guard CommandLine.arguments.count >= 4 else { fail("type requires text") }
    type(CommandLine.arguments[3])
    print("typed \(CommandLine.arguments[3].count) characters")
case "state":
    print("window=\(windowID) bounds=\(bounds)")
default:
    fail("unknown action \(action)")
}
