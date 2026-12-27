import Foundation

public struct SessionAutonomy: Codable, Sendable, Equatable, Hashable {
    public let requested: String?
    public let effective: String?

    public init(requested: String? = nil, effective: String? = nil) {
        self.requested = requested
        self.effective = effective
    }

    public static func label(_ value: String) -> String {
        switch value {
        case "read_only": return "읽기 전용"
        case "supervised": return "승인 후 수정"
        case "auto": return "자동 수정"
        case "full": return "전체 허용"
        default: return "확인 안 된 권한"
        }
    }

    public var line: String? {
        if let effective, !effective.isEmpty {
            let capped = requested.map { !$0.isEmpty && $0 != effective } ?? false
            return "권한 · \(Self.label(effective))" + (capped ? " · 상한 적용" : "")
        }
        guard let requested, !requested.isEmpty else { return nil }
        return "설정한 권한 · \(Self.label(requested))"
    }
}

public struct SessionDetailSupplements: Codable, Sendable, Equatable, Hashable {
    public let limitResume: SessionLimitResume?
    public let turnTimingJson: String?

    public init(limitResume: SessionLimitResume? = nil, turnTimingJson: String? = nil) {
        self.limitResume = limitResume
        self.turnTimingJson = turnTimingJson
    }
}

public struct SessionLimitResume: Codable, Sendable, Equatable, Hashable {
    public let isScheduled: Bool
    public let failedTurnId: String
    public let resumeAt: Date?
    public let reason: String?
    public let resetsAt: Date?

    public init(isScheduled: Bool, failedTurnId: String, resumeAt: Date?, reason: String?, resetsAt: Date?) {
        self.isScheduled = isScheduled
        self.failedTurnId = failedTurnId
        self.resumeAt = resumeAt
        self.reason = reason
        self.resetsAt = resetsAt
    }

    public var title: String {
        isScheduled ? "한도 대기 중" : "한도에 닿아 멈췄어요"
    }

    public func detail(now: Date, isArchived: Bool, timeZone: TimeZone = .current) -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "ko_KR")
        formatter.timeZone = timeZone
        formatter.dateFormat = "M월 d일 a h:mm"
        var lines: [String] = []
        if let resetsAt {
            let minutes = Int((resetsAt.timeIntervalSince(now) / 60).rounded(.up))
            let remaining = minutes > 0 ? "초기화까지 \(Self.span(minutes: minutes)) 남음" : "초기화 시각 지남"
            lines.append("\(remaining) · \(formatter.string(from: resetsAt))")
        } else {
            lines.append("초기화 시각 미확인")
        }
        if isScheduled && !isArchived {
            lines.append(resumeAt.map { "\(formatter.string(from: $0))에 저절로 이어서 해요." } ?? "저절로 이어서 해요.")
        } else {
            lines.append(isArchived ? Self.reasonText("stopped") : Self.reasonText(reason))
            if !isArchived { lines.append("직접 다시 보내 주세요.") }
        }
        return lines.joined(separator: "\n")
    }

    public static func span(minutes: Int) -> String {
        minutes < 60 ? "\(minutes)분" : "\(minutes / 60)시간 \(minutes % 60)분"
    }

    private static func reasonText(_ reason: String?) -> String {
        switch reason {
        case "setting_off": return "자동 이어 하기가 꺼져 있어요."
        case "reset_unknown": return "언제 풀리는지 몰라서 이어 하지 않아요."
        case "attempts_exhausted": return "연속으로 한도에 닿아 이어 하지 않아요."
        case "stopped": return "대화가 멈추거나 보관돼서 이어 하지 않아요."
        case "expired": return "보낼 시각이 너무 지나 이어 하지 않아요."
        case "account_changed": return "계정이나 로그인, 모델이 바뀌어 이어 하지 않아요."
        case "policy_denied": return "지금 권한이나 설정으로는 이어 할 수 없어요."
        default: return "저절로 이어 하지 않아요."
        }
    }
}

public enum ProviderStreamNotes {
    public static func both(todo: Bool?, subagent: Bool?) -> String? {
        switch (todo == false, subagent == false) {
        case (true, true): return note("할 일 목록과 하위 작업을")
        case (true, false): return note("할 일 목록을")
        case (false, true): return note("하위 작업을")
        case (false, false): return nil
        }
    }

    public static func todo(_ supported: Bool?) -> String? {
        supported == false ? note("할 일 목록을") : nil
    }

    public static func subagent(_ supported: Bool?) -> String? {
        supported == false ? note("하위 작업을") : nil
    }

    private static func note(_ subject: String) -> String {
        "이 AI는 \(subject) 실시간으로 알려 주지 않아요."
    }
}

public struct DiffRiskBriefing: Sendable, Equatable {
    public enum Tier: Sendable, Equatable {
        case low, standard, humanRequired, unknown
    }

    public let tier: Tier
    public let hardestPaths: [String]
    public let hardestTotal: Int
    public let failedChecks: Int
    public let passedChecks: Int
    public let unverifiedChecks: Int
    public let passedTruncated: Bool
    public let unverifiedTruncated: Bool
    public let isIncomplete: Bool

    public init(
        tier: Tier, hardestPaths: [String], hardestTotal: Int, failedChecks: Int, passedChecks: Int,
        unverifiedChecks: Int, passedTruncated: Bool, unverifiedTruncated: Bool, isIncomplete: Bool
    ) {
        self.tier = tier
        self.hardestPaths = hardestPaths
        self.hardestTotal = hardestTotal
        self.failedChecks = failedChecks
        self.passedChecks = passedChecks
        self.unverifiedChecks = unverifiedChecks
        self.passedTruncated = passedTruncated
        self.unverifiedTruncated = unverifiedTruncated
        self.isIncomplete = isIncomplete
    }

    public var title: String {
        let label: String
        switch tier {
        case .low: label = "위험 낮음"
        case .standard: label = "위험 보통"
        case .humanRequired: label = "사람 확인 필요"
        case .unknown: label = "위험 등급 미확인"
        }
        return "머지 전에 볼 것 · \(label)"
    }

    public var lines: [String] {
        var lines: [String] = []
        if hardestTotal > 0 {
            lines.append("되돌리기 어려운 파일 \(hardestTotal)개")
            lines.append(contentsOf: hardestPaths.prefix(3))
            let hidden = hardestTotal - min(hardestPaths.count, 3)
            if hidden > 0 { lines.append("외 \(hidden)개") }
        }
        if failedChecks > 0 { lines.append("실패한 검사 \(failedChecks)건") }
        lines.append(
            "통과한 검사 \(passedChecks)건\(passedTruncated ? " 이상" : "") · "
                + "확인 안 된 검사 \(unverifiedChecks)건\(unverifiedTruncated ? " 이상" : "")"
        )
        if isIncomplete { lines.append("일부 변경은 다 확인하지 못했어요.") }
        return lines
    }
}

public struct WorktreeConflict: Sendable, Equatable, Identifiable {
    public let id: String
    public let otherTitle: String
    public let isSameWorktree: Bool
    public let overlappingCount: Int
    public let paths: [String]

    public init(id: String, otherTitle: String, isSameWorktree: Bool, overlappingCount: Int, paths: [String]) {
        self.id = id
        self.otherTitle = otherTitle
        self.isSameWorktree = isSameWorktree
        self.overlappingCount = overlappingCount
        self.paths = paths
    }

    public var summary: String {
        let name = otherTitle.isEmpty ? "이름 없는 대화" : otherTitle
        return "‘\(name)’ · \(isSameWorktree ? "같은 작업 폴더" : "파일 \(overlappingCount)개")"
    }
}

public struct WorktreeConflictPair: Sendable, Equatable {
    public struct Side: Sendable, Equatable {
        public let id: String
        public let title: String

        public init(id: String, title: String) {
            self.id = id
            self.title = title
        }
    }

    public let first: Side
    public let second: Side
    public let isSameWorktree: Bool
    public let paths: [String]
    public let overlappingCount: Int

    public init(first: Side, second: Side, isSameWorktree: Bool, paths: [String], overlappingCount: Int) {
        self.first = first
        self.second = second
        self.isSameWorktree = isSameWorktree
        self.paths = paths
        self.overlappingCount = overlappingCount
    }

    public static func conflicts(of sessionId: String, in pairs: [WorktreeConflictPair]) -> [WorktreeConflict] {
        pairs.compactMap { pair in
            guard pair.first.id == sessionId || pair.second.id == sessionId else { return nil }
            let other = pair.first.id == sessionId ? pair.second : pair.first
            return WorktreeConflict(
                id: other.id, otherTitle: other.title, isSameWorktree: pair.isSameWorktree,
                overlappingCount: max(pair.overlappingCount, pair.paths.count), paths: pair.paths
            )
        }
    }
}
