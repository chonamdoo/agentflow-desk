public enum AgentFlowMobileDepth: Sendable {
    case root
    case botDirectory
    case projectDetail
    case task
    case sheet

    public func showsTabs(wide: Bool) -> Bool {
        switch self {
        case .root: true
        case .botDirectory: wide
        case .projectDetail: wide
        case .task: false
        case .sheet: false
        }
    }
}
