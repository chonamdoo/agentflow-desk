#if os(macOS)
import AppKit
import SwiftUI
import XCTest

@MainActor
final class RenderedScreen {
    private let window: NSWindow

    init(_ view: some View, colorScheme: ColorScheme = .light, width: CGFloat = 390, height: CGFloat = 1600) {
        Self.setAccessibilityTree(enabled: true)
        let host = NSHostingView(rootView: AnyView(view.environment(\.colorScheme, colorScheme)))
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: height),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = host
        settle()
    }

    private static func setAccessibilityTree(enabled: Bool) {
        let setter = NSSelectorFromString("accessibilitySetValue:forAttribute:")
        guard NSApplication.shared.responds(to: setter) else { return XCTFail("접근성 트리를 바꿀 수 없습니다") }
        NSApplication.shared.perform(setter, with: NSNumber(value: enabled), with: "AXEnhancedUserInterface" as NSString)
    }

    func settle() {
        window.contentView?.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.02))
    }

    func element(_ id: String) -> NSAccessibilityElementProtocol? {
        elements().first { ($0 as AnyObject).accessibilityIdentifier?() == id }
    }

    func shows(_ text: String) -> Bool {
        elements().contains { element in
            ["accessibilityLabel", "accessibilityValue"].map(NSSelectorFromString).contains { word in
                guard element.responds(to: word) else { return false }
                return (element.perform(word)?.takeUnretainedValue() as? String)?.contains(text) == true
            }
        }
    }

    func isEnabled(_ id: String) -> Bool {
        (element(id) as AnyObject?)?.isAccessibilityEnabled?() ?? false
    }

    func frame(_ id: String) -> NSRect? {
        (element(id) as AnyObject?)?.accessibilityFrame?()
    }

    func press(_ id: String, file: StaticString = #filePath, line: UInt = #line) {
        settle()
        guard let target = element(id) as AnyObject? else { return XCTFail("화면에 없습니다: \(id)", file: file, line: line) }
        XCTAssertEqual(target.isAccessibilityEnabled?(), true, "꺼져 있습니다: \(id)", file: file, line: line)
        XCTAssertEqual(target.accessibilityPerformPress?(), true, "눌리지 않았습니다: \(id)", file: file, line: line)
        settle()
    }

    func assertDisabled(_ id: String, file: StaticString = #filePath, line: UInt = #line) {
        settle()
        guard let target = element(id) as AnyObject? else { return XCTFail("화면에 없습니다: \(id)", file: file, line: line) }
        XCTAssertEqual(target.isAccessibilityEnabled?(), false, "켜져 있습니다: \(id)", file: file, line: line)
    }

    func close() {
        window.close()
        Self.setAccessibilityTree(enabled: false)
    }

    private func elements() -> [NSAccessibilityElementProtocol] {
        var found: [NSAccessibilityElementProtocol] = []
        var queue: [Any] = [window]
        while !queue.isEmpty {
            let next = queue.removeFirst()
            if let element = next as? NSAccessibilityElementProtocol { found.append(element) }
            queue += (next as AnyObject).accessibilityChildren?() ?? []
        }
        return found
    }
}

@MainActor
func waitUntilShown(
    _ message: String,
    file: StaticString = #filePath,
    line: UInt = #line,
    _ condition: @MainActor () -> Bool
) async {
    for _ in 0..<200 {
        if condition() { return }
        try? await Task.sleep(for: .milliseconds(10))
    }
    XCTFail("기다렸지만 바뀌지 않았습니다: \(message)", file: file, line: line)
}
#endif
