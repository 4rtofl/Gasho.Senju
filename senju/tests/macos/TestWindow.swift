// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

// The window senju/tests/macos.rs has gasho-senju capture, click and type into, and the person of that test: a window
// over the main screen, white, with a square that is red until it is clicked and a text view that takes the text
// typed (Unicode: Japanese too). It writes what it is given to --out, a JSON object a line, and does what the test
// writes to --commands (a FIFO), a line each: "move X Y" moves the mouse as the person, "stopkey" presses
// Control+Option+Shift+S as the person (each key goes down, then up), "arrow" presses the right arrow as the person,
// "marks" lists the windows of the menu bar's items, "alert PID" lists the texts of the windows of the program PID,
// "close PID" presses the button of its window, and "quit PID" has it quit, as its menu does.
//
// Built by macos/ci/prepare-test.sh into an app of its own (org.4rtofl.gasho-senju.testwindow), which may send input
// (the test's preparation allows it, in CI only).
import AppKit

let arguments = CommandLine.arguments
func argument(_ name: String) -> String? {
  guard let i = arguments.firstIndex(of: name), i + 1 < arguments.count else { return nil }
  return arguments[i + 1]
}
// Globals (not bound by a guard), which the classes below may use.
let outPath = argument("--out") ?? ""
let commandsPath = argument("--commands") ?? ""
if outPath.isEmpty || commandsPath.isEmpty {
  FileHandle.standardError.write("usage: testwindow --out <file> --commands <fifo>\n".data(using: .utf8)!)
  exit(2)
}
FileManager.default.createFile(atPath: outPath, contents: nil)
let out = FileHandle(forWritingAtPath: outPath)!
let outLock = NSLock()
func say(_ object: [String: Any]) {
  let data = try! JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
  outLock.lock()
  out.write(data)
  out.write("\n".data(using: .utf8)!)
  outLock.unlock()
}

// From the top left of the screen, in points.
let square = NSRect(x: 200, y: 150, width: 100, height: 100)
let red = NSColor(srgbRed: 0xdc / 255.0, green: 0, blue: 0, alpha: 1)
let green = NSColor(srgbRed: 0, green: 0xa0 / 255.0, blue: 0, alpha: 1)

final class KeyWindow: NSWindow {
  override var canBecomeKey: Bool { true }
  override var canBecomeMain: Bool { true }
}

final class Board: NSView {
  var isGreen = false
  weak var text: NSTextView?
  override var isFlipped: Bool { true }
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
  override func draw(_ dirty: NSRect) {
    NSColor.white.setFill()
    bounds.fill()
    (isGreen ? green : red).setFill()
    square.fill()
  }
  func clicked(_ e: NSEvent, _ button: Int) {
    let p = convert(e.locationInWindow, from: nil)
    say(["click": [Int(p.x.rounded(.down)), Int(p.y.rounded(.down)), button, e.clickCount]])
    if button == 0 && square.contains(p) && !isGreen {
      isGreen = true
      needsDisplay = true
    }
    if let t = text { window?.makeFirstResponder(t) }
  }
  override func mouseDown(with e: NSEvent) { clicked(e, 0) }
  override func rightMouseDown(with e: NSEvent) { clicked(e, 1) }
  override func otherMouseDown(with e: NSEvent) { clicked(e, 2) }
}

/// Input as the person's: from a source of its own, without gasho-senju's user data.
let person = CGEventSource(stateID: .hidSystemState)

/// A key goes down or up as the person's, with the modifiers held then.
func key(_ code: CGKeyCode, down: Bool, _ flags: CGEventFlags, modifier: Bool = false) {
  let e = CGEvent(keyboardEventSource: person, virtualKey: code, keyDown: down)
  if modifier { e?.type = .flagsChanged }
  e?.flags = flags
  e?.post(tap: .cghidEventTap)
  usleep(30_000)
}

func attribute(_ e: AXUIElement, _ name: String) -> CFTypeRef? {
  var value: CFTypeRef?
  return AXUIElementCopyAttributeValue(e, name as CFString, &value) == .success ? value : nil
}

/// The elements of `role` in the windows of the program `pid`, by accessibility.
func elements(_ pid: String, _ role: String) -> [AXUIElement] {
  func inside(_ e: AXUIElement) -> [AXUIElement] {
    if attribute(e, kAXRoleAttribute) as? String == role { return [e] }
    return (attribute(e, kAXChildrenAttribute) as? [AXUIElement] ?? []).flatMap(inside)
  }
  let app = AXUIElementCreateApplication(pid_t(pid) ?? 0)
  return (attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []).flatMap(inside)
}

func command(_ line: String) {
  let parts = line.split(separator: " ").map(String.init)
  switch parts.first {
  case "move" where parts.count == 3:
    let p = CGPoint(x: Double(parts[1]) ?? 0, y: Double(parts[2]) ?? 0)
    CGEvent(mouseEventSource: person, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?
      .post(tap: .cghidEventTap)
    say(["done": "move"])
  case "stopkey":
    // kVK_Control, kVK_Option, kVK_Shift
    let modifiers: [(CGKeyCode, CGEventFlags)] = [
      (0x3b, .maskControl), (0x3a, .maskAlternate), (0x38, .maskShift),
    ]
    var held: CGEventFlags = []
    for (code, flag) in modifiers {
      held.insert(flag)
      key(code, down: true, held, modifier: true)
    }
    // kVK_ANSI_S
    key(0x01, down: true, held)
    key(0x01, down: false, held)
    for (code, flag) in modifiers.reversed() {
      held.remove(flag)
      key(code, down: false, held, modifier: true)
    }
    say(["done": "stopkey"])
  case "arrow":
    // kVK_RightArrow
    key(0x7c, down: true, [])
    key(0x7c, down: false, [])
    say(["done": "arrow"])
  case "marks":
    let list = (CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]]) ?? []
    // kCGStatusWindowLevel: the menu bar's items.
    let owners = list.filter { ($0[kCGWindowLayer as String] as? Int) == 25 }
      .compactMap { $0[kCGWindowOwnerName as String] as? String }
    say(["marks": owners])
  case "alert" where parts.count == 2:
    say(["alert": elements(parts[1], kAXStaticTextRole).compactMap { attribute($0, kAXValueAttribute) as? String }])
  case "close" where parts.count == 2:
    for button in elements(parts[1], kAXButtonRole) {
      AXUIElementPerformAction(button, kAXPressAction as CFString)
    }
    say(["done": "close"])
  case "quit" where parts.count == 2:
    NSRunningApplication(processIdentifier: pid_t(parts[1]) ?? 0)?.terminate()
    say(["done": "quit"])
  default:
    say(["unknown": line])
  }
}

final class Delegate: NSObject, NSApplicationDelegate, NSTextViewDelegate {
  var window: KeyWindow!
  var text: NSTextView!

  func applicationDidFinishLaunching(_ n: Notification) {
    let screen = NSScreen.screens[0]
    let frame = screen.frame
    window = KeyWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
    window.setFrame(frame, display: true)
    let board = Board(frame: NSRect(origin: .zero, size: frame.size))
    text = NSTextView(frame: NSRect(x: 200, y: 320, width: 900, height: 160))
    text.isRichText = false
    text.font = NSFont.systemFont(ofSize: 24)
    text.isAutomaticQuoteSubstitutionEnabled = false
    text.isAutomaticDashSubstitutionEnabled = false
    text.isAutomaticTextReplacementEnabled = false
    text.isAutomaticSpellingCorrectionEnabled = false
    text.isContinuousSpellCheckingEnabled = false
    text.isAutomaticTextCompletionEnabled = false
    text.delegate = self
    board.addSubview(text)
    board.text = text
    window.contentView = board
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(text)
    NSApp.activate(ignoringOtherApps: true)
    say(["ready": true, "screen": [Int(frame.width), Int(frame.height)], "scale": screen.backingScaleFactor])
    Thread.detachNewThread {
      guard let f = fopen(commandsPath, "r") else {
        say(["error": "cannot open \(commandsPath)"])
        return
      }
      var line: UnsafeMutablePointer<CChar>? = nil
      var size = 0
      while getline(&line, &size, f) > 0 {
        let text = String(cString: line!).trimmingCharacters(in: .whitespacesAndNewlines)
        DispatchQueue.main.async { command(text) }
      }
    }
  }

  func textDidChange(_ n: Notification) {
    say(["text": text.string])
  }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = Delegate()
app.delegate = delegate
app.run()
