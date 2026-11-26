import Foundation

/// The four bottom tabs of the mobile IA. Settings, the notification inbox, usage and incident
/// intake are reached from the board header and settings, never from a tab.
public enum AppTab: String, CaseIterable, Hashable, Sendable {
    case board
    case briefing
    case threads
    case evidence

    public var title: String {
        switch self {
        case .board: return "보드"
        case .briefing: return "브리핑"
        case .threads: return "스레드"
        case .evidence: return "증거"
        }
    }
}
