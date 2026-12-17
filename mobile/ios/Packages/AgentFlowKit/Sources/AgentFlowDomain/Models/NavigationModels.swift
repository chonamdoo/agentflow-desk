import Foundation

public enum AppTab: String, CaseIterable, Hashable, Sendable {
    case home
    case confirmations
    case projects
    case bots

    public var title: String {
        switch self {
        case .home: return "홈"
        case .confirmations: return "확인"
        case .projects: return "프로젝트"
        case .bots: return "봇"
        }
    }
}
