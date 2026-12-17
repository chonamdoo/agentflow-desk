import AppKit

final class Probe: NSObject {
    var count = 0
    @objc func clicked(_ sender: NSButton) {
        count += 1
        print("pressed", count, sender.title, app.isActive ? "active" : "background")
        if sender.title == "새로고침" { sender.title = "완료" }
        else if sender.title == "완료" { sender.title = "새로고침" }
        print("state", count, sender.title)
        fflush(stdout)
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let probe = Probe()
let window = NSWindow(contentRect: NSRect(x: 50, y: 50, width: 340, height: 182),
                      styleMask: [.titled], backing: .buffered, defer: false)
window.animationBehavior = .none
window.ignoresMouseEvents = true
window.title = "AgentFlow Button Test"
for (index, title) in ["새로고침","중복","중복","비활성","유지"].enumerated() {
    let button = NSButton(title: title, target: probe, action: #selector(Probe.clicked(_:)))
    button.frame = NSRect(x: 40, y: 146 - index * 35, width: 260, height: 32)
    button.isEnabled = title != "비활성"
    window.contentView?.addSubview(button)
}
window.orderBack(nil)
let foreground = NSWorkspace.shared.frontmostApplication?.processIdentifier
var previousPosition = NSEvent.mouseLocation
let stop = Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("stop-fixture")
let deadline = ProcessInfo.processInfo.systemUptime + 60
let clock = Timer.scheduledTimer(withTimeInterval: 0.02, repeats: true) { _ in
    if FileManager.default.fileExists(atPath: stop.path) || ProcessInfo.processInfo.systemUptime >= deadline {
        app.terminate(nil)
        return
    }
    if app.isActive { print("fixtureActive") }
    if NSWorkspace.shared.frontmostApplication?.processIdentifier != foreground { print("foregroundChanged") }
    let position = NSEvent.mouseLocation
    if previousPosition != position { print("pointerChanged") }
    previousPosition = position
    fflush(stdout)
}
print("window", window.windowNumber)
fflush(stdout)
app.run()
