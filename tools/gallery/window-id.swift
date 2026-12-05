import CoreGraphics
import Foundation

guard CommandLine.arguments.count > 1, let pid = Int32(CommandLine.arguments[1]) else {
    FileHandle.standardError.write("usage: window-id.swift <pid>\n".data(using: .utf8)!)
    exit(2)
}
let info = (CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]]) ?? []
for w in info where (w[kCGWindowOwnerPID as String] as? Int32) == pid {
    let id = w[kCGWindowNumber as String] as? Int ?? -1
    let onscreen = w[kCGWindowIsOnscreen as String] as? Bool ?? false
    let layer = w[kCGWindowLayer as String] as? Int ?? 0
    let b = w[kCGWindowBounds as String] as? [String: Any] ?? [:]
    let x = b["X"] as? Double ?? 0, y = b["Y"] as? Double ?? 0
    let width = b["Width"] as? Double ?? 0, height = b["Height"] as? Double ?? 0
    print("window id=\(id) onscreen=\(onscreen) layer=\(layer) bounds=\(x),\(y),\(width)x\(height)")
}
