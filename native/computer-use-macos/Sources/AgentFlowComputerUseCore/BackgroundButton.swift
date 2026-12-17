import ApplicationServices
import Foundation

struct BackgroundInputGuard {
    private let foreground: pid_t
    private let pointer: CGPoint
    private let motion: [UInt32]

    static func counters() -> [UInt32] {
        let types: [CGEventType] = [.mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged]
        return types.map { CGEventSource.counterForEventType(.combinedSessionState, eventType: $0) }
    }

    init(target: pid_t, active: Bool, foreground: pid_t?, pointer: CGPoint?, motion: [UInt32] = counters()) throws {
        self.foreground = try BackgroundButton.requireBackground(target: target, active: active, foreground: foreground)
        guard let pointer, pointer.x.isFinite, pointer.y.isFinite else {
            throw HelperError(code: .outOfScope, message: "Cannot confirm pointer position")
        }
        self.pointer = pointer
        self.motion = motion
    }

    func unchanged(active: Bool, foreground: pid_t?, pointer: CGPoint?, motion: [UInt32] = counters()) -> Bool {
        !active && self.foreground == foreground && self.pointer == pointer && self.motion == motion
    }
}

struct BackgroundButton {
    let title: String
    let windowId: CGWindowID

    init(_ params: JSONValue) throws {
        guard let fields = params.objectValue,
              fields.count == 3,
              params.string(forKey: "bundleId") != nil,
              let title = params.string(forKey: "backgroundButton"),
              !title.isEmpty, title.unicodeScalars.count <= 256,
              title == title.trimmingCharacters(in: .whitespacesAndNewlines),
              !title.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }),
              let raw = params.double(forKey: "windowId"),
              let id = CGWindowID(exactly: raw), id > 0 else {
            throw HelperError(code: .invalidParams, message: "Expected only bundleId, windowId and an exact backgroundButton title")
        }
        self.title = title
        self.windowId = id
    }

    static func requireBackground(target: pid_t, active: Bool, foreground: pid_t?) throws -> pid_t {
        guard let foreground, foreground > 0, foreground != target, !active else {
            throw HelperError(code: .outOfScope, message: "Target must be in the background")
        }
        return foreground
    }

    func uniqueMatch<Node>(
        in root: Node,
        limit: Int,
        inspect: (Node) throws -> (buttonTitle: String?, children: [Node])
    ) throws -> Node {
        var pending = [root]
        var remaining = limit
        var match: Node?
        while let node = pending.popLast() {
            remaining -= 1
            let item = try inspect(node)
            guard pending.count + item.children.count <= remaining else {
                throw HelperError(code: .outOfScope, message: "Window tree too large to confirm a unique button")
            }
            if item.buttonTitle == title {
                guard match == nil else {
                    throw HelperError(code: .outOfScope, message: "More than one matching button in the window")
                }
                match = node
            }
            pending.append(contentsOf: item.children)
        }
        guard let match else {
            throw HelperError(code: .notFound, message: "No matching button in the window")
        }
        return match
    }
}

struct BackgroundClickResult: Encodable {
    let performed: Bool
    let verified: Bool
    let method = "ax_background"
    let summary: String
    let lookupMs: Double
    let pressMs: Double
    let verificationMs: Double
}
