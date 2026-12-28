import Cocoa

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
class Pad: NSView {
  override var acceptsFirstResponder: Bool { true }
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
  override func mouseDown(with event: NSEvent) {
    print("click")
    fflush(stdout)
    window?.makeFirstResponder(self)
  }
  var input = ""
  override func keyDown(with event: NSEvent) {
    input += event.characters ?? ""
    if input == "Abc123!" {
      print("matched")
      fflush(stdout)
      app.terminate(nil)
    }
  }
}
class Panel: NSWindow { override var canBecomeKey: Bool { true } }
let frame = NSScreen.main!.frame
let win = Panel(
  contentRect: NSRect(x: frame.midX - 180, y: frame.midY - 70, width: 360, height: 140),
  styleMask: .borderless, backing: .buffered, defer: false)
win.backgroundColor = .systemGreen
win.level = .floating
win.contentView = Pad(frame: NSRect(x: 0, y: 0, width: 360, height: 140))
let label = NSTextField(labelWithString: "Bookscreen input test")
label.frame.origin = NSPoint(x: 20, y: 100)
win.contentView!.addSubview(label)
app.activate(ignoringOtherApps: true)
win.makeKeyAndOrderFront(nil)
Timer.scheduledTimer(withTimeInterval: 55, repeats: false) { _ in app.terminate(nil) }
print("ready", frame)
fflush(stdout)
app.run()
