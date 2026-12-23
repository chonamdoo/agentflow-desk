import Foundation

public enum AppTab: String, CaseIterable, Hashable, Sendable {
    case home
    case confirmations
    case projects
    case bots

    public var navigationTitle: String {
        self == .bots ? "내 봇과 그룹" : title
    }

    public var title: String {
        switch self {
        case .home: return "대화"
        case .confirmations: return "확인"
        case .projects: return "프로젝트"
        case .bots: return "봇"
        }
    }
}
