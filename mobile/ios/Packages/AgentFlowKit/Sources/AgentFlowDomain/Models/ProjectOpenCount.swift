import Foundation

public enum ProjectOpenKind: String, CaseIterable, Sendable {
    case issues
    case prs

    public var title: String {
        switch self {
        case .issues: "열린 이슈"
        case .prs: "열린 PR"
        }
    }
}

public enum ProjectOpenCount: Equatable, Sendable {
    case loading
    case failed
    case noGitHub
    case notFetched
    case count(Int, atLeast: Bool, stale: Bool, fetchedAt: Date? = nil)

    public static let serverSyncLimit = 100

    public static func resolve(states: [String], connected: Bool, lastSyncAt: String?, lastError: String?) -> Self {
        let synced = lastSyncAt != nil
        if states.isEmpty && !synced {
            if !connected { return .noGitHub }
            return lastError == nil ? .notFetched : .failed
        }
        return .count(
            states.filter { $0 == "open" || $0 == "draft" }.count,
            atLeast: !synced || states.count >= serverSyncLimit,
            stale: !connected || lastError != nil,
            fetchedAt: lastSyncAt.flatMap(date)
        )
    }

    private static func date(_ text: String) -> Date? {
        ISO8601DateFormatter().date(from: text.replacingOccurrences(of: #"\.\d+"#, with: "", options: .regularExpression))
    }

    public func age(now: Date) -> String? {
        guard case .count(_, _, _, let fetchedAt?) = self else { return nil }
        return "\(RelativeAge.label(from: fetchedAt, now: now)) 확인"
    }

    public var valueText: String {
        guard case .count(let open, let atLeast, _, _) = self else { return "—" }
        if !atLeast { return String(open) }
        return open > 0 ? "\(open)개 이상" : "—"
    }

    public var noteText: String? {
        switch self {
        case .loading: return "읽는 중"
        case .failed: return "읽지 못함"
        case .noGitHub: return "GitHub 연결 없음"
        case .notFetched: return "GitHub에서 가져오기 전"
        case .count(let open, let atLeast, let stale, _):
            if atLeast && open == 0 { return "일부만 읽어 알 수 없음" }
            return stale ? "이전에 가져온 수" : nil
        }
    }

    public var spokenText: String {
        guard case .count(let open, let atLeast, _, _) = self, open > 0 || !atLeast else { return noteText ?? "" }
        let value = atLeast ? "\(open)개 이상" : "\(open)개"
        return noteText.map { "\(value), \($0)" } ?? value
    }
}
