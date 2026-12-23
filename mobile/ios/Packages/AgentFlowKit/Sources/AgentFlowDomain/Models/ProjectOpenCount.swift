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
    case failed(String?)
    case noGitHub(String?)
    case notFetched
    case syncFailed(String)
    case count(Int, atLeast: Bool, syncFailed: Bool, fetchedAt: Date? = nil)

    public static let serverSyncLimit = 100

    public static func resolve(
        states: [String], connected: Bool, connectionMessage: String?,
        lastSyncAt: String?, lastError: String?, repositoryKnown: Bool
    ) -> Self {
        guard connected else { return .noGitHub(connectionMessage) }
        let synced = lastSyncAt != nil
        let failure = lastError.flatMap { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : $0 }
        if states.isEmpty && !synced {
            if !repositoryKnown { return .noGitHub(nil) }
            return failure.map { .syncFailed($0) } ?? .notFetched
        }
        return .count(
            states.filter { $0 == "open" || $0 == "draft" }.count,
            atLeast: !synced || states.count >= serverSyncLimit,
            syncFailed: failure != nil,
            fetchedAt: lastSyncAt.flatMap(date)
        )
    }

    private static func date(_ text: String) -> Date? {
        ISO8601DateFormatter().date(from: text.replacingOccurrences(of: #"\.\d+"#, with: "", options: .regularExpression))
    }

    public var valueText: String {
        switch self {
        case .loading: return "읽는 중"
        case .failed: return "읽지 못함"
        case .noGitHub: return "GitHub 연결 없음"
        case .notFetched: return "가져온 적 없음"
        case .syncFailed: return "가져오지 못함"
        case .count(let open, let atLeast, _, _):
            if !atLeast { return "\(open)개" }
            return open == 0 ? "알 수 없음" : "\(open)개 이상"
        }
    }

    public func noteText(now: Date) -> String? {
        switch self {
        case .loading: return nil
        case .failed(let reason), .noGitHub(let reason): return reason
        case .notFetched: return "연결된 컴퓨터가 아직 GitHub에서 가져오지 않았습니다."
        case .syncFailed(let reason): return reason
        case .count(_, let atLeast, let syncFailed, let fetchedAt):
            let lines = [
                atLeast ? "일부만 가져온 목록입니다." : nil,
                syncFailed ? "마지막 가져오기 실패" : nil,
                fetchedAt.map { "\(RelativeAge.label(from: $0, now: now)) 확인" }
            ].compactMap { $0 }
            return lines.isEmpty ? nil : lines.joined(separator: " ")
        }
    }

    public func spokenText(now: Date) -> String {
        [valueText, noteText(now: now)].compactMap { $0 }.joined(separator: ", ")
    }
}
