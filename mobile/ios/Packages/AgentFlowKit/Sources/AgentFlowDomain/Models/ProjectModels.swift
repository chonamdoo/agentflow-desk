import Foundation

public enum ProjectMode: String, Codable, Sendable, Equatable, Hashable, CaseIterable {
    case coding
    case general
    case mixed

    public static func parse(_ raw: String?) -> ProjectMode? {
        guard let normalized = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !normalized.isEmpty else {
            return nil
        }
        return ProjectMode(rawValue: normalized)
    }

    public var labelKo: String {
        switch self {
        case .coding: return "코딩"
        case .general: return "일반"
        case .mixed: return "혼합"
        }
    }

    public var isGeneral: Bool {
        self == .general
    }
}

public struct ProjectSessionSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let projectId: String
    public let title: String
    public let status: String
    public let role: String
    public let provider: String?
    public let accountId: String?
    public let model: String?
    public let effort: String?
    public let serviceTier: String?
    public let updatedAt: Date?
    public let afRun: String?
    public let linkedCardState: CardState?
    public let archivedAt: String?
    public let pinnedAt: String?
    public let pinnedAtDate: Date?
    public let createdAt: String?
    public let createdAtDate: Date?
    public let isSideChat: Bool
    public let sideChatParentSessionId: String?
    public let purpose: String?
    public let parentSessionId: String?
    public let autonomy: SessionAutonomy?
    public let sessionMode: String?
    public let hostLoginInUse: Bool
    public let forkKind: String?
    public let contextHandoff: SessionContextHandoff?

    private enum CodingKeys: String, CodingKey {
        case id
        case projectId
        case title
        case status
        case role
        case provider
        case accountId
        case model
        case effort
        case serviceTier
        case updatedAt
        case afRun
        case linkedCardState
        case archivedAt
        case pinnedAt
        case createdAt
        case isSideChat
        case sideChatParentSessionId
        case purpose
        case parentSessionId
        case autonomy
        case sessionMode
        case hostLoginInUse
        case forkKind
        case contextHandoff
    }

    public var isWorkTask: Bool {
        PmWorkTasksContract.isWorkTaskPurpose(purpose)
    }

    public var isEverydayMode: Bool {
        guard let normalized = sessionMode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        return normalized == "general" || normalized == "ideation" || normalized == "doc"
    }

    public var isArchived: Bool {
        if archivedAt?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false { return true }
        return status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "archived"
    }

    public var isPinned: Bool {
        guard !isArchived else { return false }
        return pinnedAt?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
    }

    private init(
        id: String,
        projectId: String,
        title: String,
        status: String,
        role: String,
        provider: String?,
        accountId: String?,
        model: String?,
        effort: String?,
        serviceTier: String?,
        updatedAt: Date?,
        afRun: String?,
        linkedCardState: CardState?,
        archivedAt: String?,
        pinnedAt: String?,
        pinnedAtDate: Date?,
        createdAt: String?,
        createdAtDate: Date?,
        isSideChat: Bool,
        sideChatParentSessionId: String?,
        purpose: String?,
        parentSessionId: String?,
        autonomy: SessionAutonomy?,
        sessionMode: String?,
        hostLoginInUse: Bool,
        forkKind: String?,
        contextHandoff: SessionContextHandoff?
    ) {
        self.autonomy = autonomy
        self.sessionMode = sessionMode
        let hasAccountId = accountId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
        let hasProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
        self.hostLoginInUse = hostLoginInUse && !hasAccountId && hasProvider
        let cleanForkKind = forkKind?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.forkKind = (cleanForkKind?.isEmpty == false) ? cleanForkKind : nil
        self.contextHandoff = contextHandoff
        self.purpose = purpose
        self.parentSessionId = parentSessionId
        self.id = id
        self.projectId = projectId
        self.title = title
        self.status = status
        self.role = role
        self.provider = provider
        self.accountId = accountId
        self.model = model
        self.effort = effort
        self.serviceTier = ModelServiceTier.normalizedSelectedId(serviceTier)
        self.updatedAt = updatedAt
        self.afRun = afRun
        self.linkedCardState = linkedCardState
        self.archivedAt = archivedAt
        self.pinnedAt = pinnedAt
        self.pinnedAtDate = pinnedAtDate
        self.createdAt = createdAt
        self.createdAtDate = createdAtDate
        self.isSideChat = isSideChat
        self.sideChatParentSessionId = sideChatParentSessionId
    }

    public init(
        id: String,
        projectId: String,
        title: String,
        status: String,
        role: String = "agent",
        provider: String? = nil,
        accountId: String? = nil,
        model: String? = nil,
        effort: String? = nil,
        serviceTier: String? = nil,
        updatedAt: Date? = nil,
        afRun: String? = nil,
        linkedCardState: CardState? = nil,
        archivedAt: String? = nil,
        pinnedAt: String? = nil,
        createdAt: String? = nil,
        isSideChat: Bool = false,
        sideChatParentSessionId: String? = nil,
        purpose: String? = nil,
        parentSessionId: String? = nil,
        autonomy: SessionAutonomy? = nil,
        sessionMode: String? = nil,
        hostLoginInUse: Bool = false,
        forkKind: String? = nil,
        contextHandoff: SessionContextHandoff? = nil
    ) {
        self.init(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            serviceTier: serviceTier,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: archivedAt,
            pinnedAt: pinnedAt,
            pinnedAtDate: ConversationPinOrdering.parseTimestamp(pinnedAt),
            createdAt: createdAt,
            createdAtDate: ConversationPinOrdering.parseTimestamp(createdAt),
            isSideChat: isSideChat,
            sideChatParentSessionId: sideChatParentSessionId,
            purpose: purpose,
            parentSessionId: parentSessionId,
            autonomy: autonomy,
            sessionMode: sessionMode,
            hostLoginInUse: hostLoginInUse,
            forkKind: forkKind,
            contextHandoff: contextHandoff
        )
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            id: try container.decode(String.self, forKey: .id),
            projectId: try container.decode(String.self, forKey: .projectId),
            title: try container.decode(String.self, forKey: .title),
            status: try container.decode(String.self, forKey: .status),
            role: try container.decodeIfPresent(String.self, forKey: .role) ?? "agent",
            provider: try container.decodeIfPresent(String.self, forKey: .provider),
            accountId: try container.decodeIfPresent(String.self, forKey: .accountId),
            model: try container.decodeIfPresent(String.self, forKey: .model),
            effort: try container.decodeIfPresent(String.self, forKey: .effort),
            serviceTier: try container.decodeIfPresent(String.self, forKey: .serviceTier),
            updatedAt: try container.decodeIfPresent(Date.self, forKey: .updatedAt),
            afRun: try container.decodeIfPresent(String.self, forKey: .afRun),
            linkedCardState: try container.decodeIfPresent(CardState.self, forKey: .linkedCardState),
            archivedAt: try container.decodeIfPresent(String.self, forKey: .archivedAt),
            pinnedAt: try container.decodeIfPresent(String.self, forKey: .pinnedAt),
            createdAt: try container.decodeIfPresent(String.self, forKey: .createdAt),
            isSideChat: try container.decodeIfPresent(Bool.self, forKey: .isSideChat) ?? false,
            sideChatParentSessionId: try container.decodeIfPresent(String.self, forKey: .sideChatParentSessionId),
            purpose: try container.decodeIfPresent(String.self, forKey: .purpose),
            parentSessionId: try container.decodeIfPresent(String.self, forKey: .parentSessionId),
            autonomy: try container.decodeIfPresent(SessionAutonomy.self, forKey: .autonomy),
            sessionMode: try container.decodeIfPresent(String.self, forKey: .sessionMode),
            hostLoginInUse: try container.decodeIfPresent(Bool.self, forKey: .hostLoginInUse) ?? false,
            forkKind: try container.decodeIfPresent(String.self, forKey: .forkKind),
            contextHandoff: try container.decodeIfPresent(SessionContextHandoff.self, forKey: .contextHandoff)
        )
    }

    public static func isActiveTurnStatus(_ rawStatus: String?) -> Bool {
        guard let normalized = rawStatus?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        return normalized == "running" || normalized == "starting" || normalized == "queued"
    }

    public static func isTerminalTurnStatus(_ rawStatus: String?) -> Bool {
        guard let normalized = rawStatus?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        switch normalized {
        case "completed", "done", "failed", "error", "stopped", "interrupted":
            return true
        default:
            return false
        }
    }

    public var isActiveTurn: Bool {
        Self.isActiveTurnStatus(status)
    }

    public var isTerminalStatus: Bool {
        Self.isTerminalTurnStatus(status)
    }

    public var statusLabelKo: String {
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "running", "starting", "queued":
            return "실행 중"
        case "completed", "done":
            return "완료"
        case "stopped", "interrupted":
            return "중단"
        case "failed", "error":
            return "오류"
        default:
            return "대기"
        }
    }

    public var statusTone: StatusTone {
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "running", "starting", "queued":
            return .running
        case "completed", "done":
            return .done
        case "stopped", "interrupted":
            return .idle
        case "failed", "error":
            return .failed
        case "waiting", "needs_you", "waiting_approval":
            return .needs
        default:
            return .idle
        }
    }

    public func withLinkedCardState(_ linkedCardState: CardState?) -> ProjectSessionSummary {
        ProjectSessionSummary(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            serviceTier: serviceTier,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: archivedAt,
            pinnedAt: pinnedAt,
            pinnedAtDate: pinnedAtDate,
            createdAt: createdAt,
            createdAtDate: createdAtDate,
            isSideChat: isSideChat,
            sideChatParentSessionId: sideChatParentSessionId,
            purpose: purpose,
            parentSessionId: parentSessionId,
            autonomy: autonomy,
            sessionMode: sessionMode,
            hostLoginInUse: hostLoginInUse,
            forkKind: forkKind,
            contextHandoff: contextHandoff
        )
    }

    public func withAutonomy(_ autonomy: SessionAutonomy?) -> ProjectSessionSummary {
        ProjectSessionSummary(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            serviceTier: serviceTier,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: archivedAt,
            pinnedAt: pinnedAt,
            pinnedAtDate: pinnedAtDate,
            createdAt: createdAt,
            createdAtDate: createdAtDate,
            isSideChat: isSideChat,
            sideChatParentSessionId: sideChatParentSessionId,
            purpose: purpose,
            parentSessionId: parentSessionId,
            autonomy: autonomy,
            sessionMode: sessionMode,
            hostLoginInUse: hostLoginInUse,
            forkKind: forkKind,
            contextHandoff: contextHandoff
        )
    }

    public func withModel(_ model: String?) -> ProjectSessionSummary {
        ProjectSessionSummary(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            serviceTier: serviceTier,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: archivedAt,
            pinnedAt: pinnedAt,
            pinnedAtDate: pinnedAtDate,
            createdAt: createdAt,
            createdAtDate: createdAtDate,
            isSideChat: isSideChat,
            sideChatParentSessionId: sideChatParentSessionId,
            purpose: purpose,
            parentSessionId: parentSessionId,
            autonomy: autonomy,
            sessionMode: sessionMode,
            hostLoginInUse: hostLoginInUse,
            forkKind: forkKind,
            contextHandoff: contextHandoff
        )
    }

    public func withServiceTier(_ serviceTier: String?) -> ProjectSessionSummary {
        ProjectSessionSummary(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            serviceTier: serviceTier,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: archivedAt,
            pinnedAt: pinnedAt,
            pinnedAtDate: pinnedAtDate,
            createdAt: createdAt,
            createdAtDate: createdAtDate,
            isSideChat: isSideChat,
            sideChatParentSessionId: sideChatParentSessionId,
            purpose: purpose,
            parentSessionId: parentSessionId,
            autonomy: autonomy,
            sessionMode: sessionMode,
            hostLoginInUse: hostLoginInUse,
            forkKind: forkKind,
            contextHandoff: contextHandoff
        )
    }

    public func withModelSelection(
        provider: String?,
        accountId: String?,
        model: String?,
        effort: String?,
        serviceTier: String?
    ) -> ProjectSessionSummary {
        let nextAccountId = accountId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let nextProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines)
        let currentProvider = self.provider?.trimmingCharacters(in: .whitespacesAndNewlines)
        let keepsHostLogin = hostLoginInUse
            && nextAccountId?.isEmpty != false
            && nextProvider?.isEmpty == false
            && nextProvider?.caseInsensitiveCompare(currentProvider ?? "") == .orderedSame
        return ProjectSessionSummary(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            serviceTier: serviceTier,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: archivedAt,
            pinnedAt: pinnedAt,
            pinnedAtDate: pinnedAtDate,
            createdAt: createdAt,
            createdAtDate: createdAtDate,
            isSideChat: isSideChat,
            sideChatParentSessionId: sideChatParentSessionId,
            purpose: purpose,
            parentSessionId: parentSessionId,
            autonomy: autonomy,
            sessionMode: sessionMode,
            hostLoginInUse: keepsHostLogin,
            forkKind: forkKind,
            contextHandoff: contextHandoff
        )
    }

    public func withPinnedAt(_ pinnedAt: String?) -> ProjectSessionSummary {
        let cleaned = pinnedAt?.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalized = (isArchived || cleaned?.isEmpty != false) ? nil : cleaned
        return ProjectSessionSummary(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            serviceTier: serviceTier,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: archivedAt,
            pinnedAt: normalized,
            pinnedAtDate: ConversationPinOrdering.parseTimestamp(normalized),
            createdAt: createdAt,
            createdAtDate: createdAtDate,
            isSideChat: isSideChat,
            sideChatParentSessionId: sideChatParentSessionId,
            purpose: purpose,
            parentSessionId: parentSessionId,
            autonomy: autonomy,
            sessionMode: sessionMode,
            hostLoginInUse: hostLoginInUse,
            forkKind: forkKind,
            contextHandoff: contextHandoff
        )
    }

    public func withContextHandoff(_ contextHandoff: SessionContextHandoff?) -> ProjectSessionSummary {
        ProjectSessionSummary(
            id: id,
            projectId: projectId,
            title: title,
            status: status,
            role: role,
            provider: provider,
            accountId: accountId,
            model: model,
            effort: effort,
            serviceTier: serviceTier,
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: archivedAt,
            pinnedAt: pinnedAt,
            pinnedAtDate: pinnedAtDate,
            createdAt: createdAt,
            createdAtDate: createdAtDate,
            isSideChat: isSideChat,
            sideChatParentSessionId: sideChatParentSessionId,
            purpose: purpose,
            parentSessionId: parentSessionId,
            autonomy: autonomy,
            sessionMode: sessionMode,
            hostLoginInUse: hostLoginInUse,
            forkKind: forkKind,
            contextHandoff: contextHandoff
        )
    }
}

private final class CachedISO8601Parser: @unchecked Sendable {
    static let shared = CachedISO8601Parser()

    private let lock = NSLock()
    private let fractional: ISO8601DateFormatter
    private let standard: ISO8601DateFormatter

    private init() {
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        self.fractional = fractional
        let standard = ISO8601DateFormatter()
        standard.formatOptions = [.withInternetDateTime]
        self.standard = standard
    }

    func parse(_ raw: String?) -> Date? {
        guard let raw else { return nil }
        if let date = raw.utf8.withContiguousStorageIfAvailable(Self.parseCanonicalUTC) ?? nil {
            return date
        }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        lock.lock()
        defer { lock.unlock() }
        return fractional.date(from: trimmed) ?? standard.date(from: trimmed)
    }

    private static func parseCanonicalUTC(_ bytes: UnsafeBufferPointer<UInt8>) -> Date? {
        func matches(_ literal: StaticString, at offset: Int) -> Bool {
            offset + literal.utf8CodeUnitCount <= bytes.count
                && (0..<literal.utf8CodeUnitCount).allSatisfy { bytes[offset + $0] == literal.utf8Start[$0] }
        }
        func number(_ range: Range<Int>) -> Int? {
            var value = 0
            for index in range {
                guard (48...57).contains(bytes[index]) else { return nil }
                value = value * 10 + Int(bytes[index]) - 48
            }
            return value
        }

        guard bytes.count >= 20,
              matches("-", at: 4), matches("-", at: 7), matches("T", at: 10),
              matches(":", at: 13), matches(":", at: 16) else { return nil }
        let zoneStart = bytes[bytes.count - 1] == UInt8(ascii: "Z") ? bytes.count - 1 : bytes.count - 6
        guard zoneStart == bytes.count - 1 || matches("+00:00", at: zoneStart) else { return nil }

        var millisecond = 0
        if zoneStart != 19 {
            guard matches(".", at: 19), (23...29).contains(zoneStart),
                  number(23..<zoneStart) != nil, let value = number(20..<23) else { return nil }
            millisecond = value
        }

        guard let year = number(0..<4), year >= 1583,
              let month = number(5..<7), (1...12).contains(month),
              let day = number(8..<10), day >= 1,
              let hour = number(11..<13), hour < 24,
              let minute = number(14..<16), minute < 60,
              let second = number(17..<19), second < 60 else { return nil }
        let isLeap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
        let monthLength = month == 2 ? (isLeap ? 29 : 28) : ([4, 6, 9, 11].contains(month) ? 30 : 31)
        guard day <= monthLength else { return nil }

        let marchYear = month <= 2 ? year - 1 : year
        let marchMonth = month <= 2 ? month + 9 : month - 3
        let days = marchYear * 365 + marchYear / 4 - marchYear / 100 + marchYear / 400
            + (153 * marchMonth + 2) / 5 + day - 719_469
        let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second
        return Date(timeIntervalSince1970: Double(seconds * 1_000 + millisecond) / 1_000)
    }
}

public enum ConversationPinOrdering {
    public static let collapseThreshold = 5

    public struct PinnedEntry: Identifiable, Sendable, Equatable {
        public let session: ProjectSessionSummary
        public let project: ProjectSummary?

        public var id: String { session.id }

        public init(session: ProjectSessionSummary, project: ProjectSummary?) {
            self.session = session
            self.project = project
        }
    }

    public static func parseTimestamp(_ raw: String?) -> Date? {
        CachedISO8601Parser.shared.parse(raw)
    }

    public static func isActivePinned(_ session: ProjectSessionSummary) -> Bool {
        session.isPinned && !session.isArchived
    }

    public static func pinnedBefore(_ lhs: ProjectSessionSummary, _ rhs: ProjectSessionSummary) -> Bool {
        switch (lhs.pinnedAtDate, rhs.pinnedAtDate) {
        case let (left?, right?):
            if left != right {
                return left > right
            }
            return lhs.id < rhs.id
        case (.some, nil):
            return true
        case (nil, .some):
            return false
        case (nil, nil):
            let leftRaw = lhs.pinnedAt?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let rightRaw = rhs.pinnedAt?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if leftRaw != rightRaw {
                return leftRaw > rightRaw
            }
            return lhs.id < rhs.id
        }
    }

    public static func sortedForProjectDetail(_ sessions: [ProjectSessionSummary]) -> [ProjectSessionSummary] {
        let pinned = sessions.filter(isActivePinned).sorted(by: pinnedBefore)
        let rest = sessions.filter { !isActivePinned($0) }
        return pinned + rest
    }

    public static func collectPinned(
        projects: [ProjectSummary],
        projectlessSessions: [ProjectSessionSummary] = [],
        includeProjectless: Bool = true
    ) -> [PinnedEntry] {
        var entries: [PinnedEntry] = []
        var seen = Set<String>()
        for project in projects {
            for session in project.sessions where isActivePinned(session) && seen.insert(session.id).inserted {
                entries.append(PinnedEntry(session: session, project: project))
            }
        }
        if includeProjectless {
            for session in projectlessSessions where isActivePinned(session) && seen.insert(session.id).inserted {
                entries.append(PinnedEntry(session: session, project: nil))
            }
        }
        return entries.sorted { pinnedBefore($0.session, $1.session) }
    }
}

public struct SessionMessageAttachment: Codable, Sendable, Equatable, Hashable {
    public let name: String?
    public let mimeType: String?
    public let sizeBytes: Int?
    public let kind: String?

    public init(
        name: String? = nil,
        mimeType: String? = nil,
        sizeBytes: Int? = nil,
        kind: String? = nil
    ) {
        let cleanName = name?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanMime = mimeType?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleanKind = kind?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.name = (cleanName?.isEmpty == false) ? cleanName : nil
        self.mimeType = (cleanMime?.isEmpty == false) ? cleanMime : nil
        self.sizeBytes = sizeBytes
        self.kind = (cleanKind?.isEmpty == false) ? cleanKind : nil
    }

    public var isImage: Bool {
        if kind == "image" { return true }
        if let mimeType, mimeType.hasPrefix("image/") { return true }
        return false
    }

    private static func fileStem(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let dot = trimmed.lastIndex(of: "."), dot != trimmed.startIndex else {
            return trimmed.lowercased()
        }
        return String(trimmed[..<dot]).lowercased()
    }

    public func matches(_ other: SessionMessageAttachment) -> Bool {
        let bothImages = isImage && other.isImage
        if let lhsName = name, let rhsName = other.name {
            if lhsName != rhsName {
                guard bothImages && Self.fileStem(lhsName) == Self.fileStem(rhsName) else {
                    return false
                }
            }
        } else if name != nil || other.name != nil {
            return false
        }

        if let lhsMime = mimeType, let rhsMime = other.mimeType {
            if lhsMime != rhsMime && !bothImages {
                return false
            }
        } else if let lhsKind = kind, let rhsKind = other.kind, lhsKind != rhsKind {
            return false
        }

        if let lhsSize = sizeBytes, let rhsSize = other.sizeBytes {
            let mimeChangedOnImage = bothImages && mimeType != other.mimeType
            if !mimeChangedOnImage && lhsSize != rhsSize {
                return false
            }
        }
        return true
    }

    public static func matchesList(
        _ lhs: [SessionMessageAttachment],
        _ rhs: [SessionMessageAttachment]
    ) -> Bool {
        guard lhs.count == rhs.count else { return false }
        for (left, right) in zip(lhs, rhs) where !left.matches(right) {
            return false
        }
        return true
    }
}

public enum SessionMessageTurnState: String, Codable, Sendable, Equatable, Hashable {
    case sent
    case queued
    case cancelled

    public var isSent: Bool {
        self == .sent
    }
}

public enum SessionUnsentDraftPolicy {
    public static func appendUnsentText(_ unsentText: String, to existingDraft: String) -> String {
        let trimmedUnsent = unsentText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedUnsent.isEmpty else { return existingDraft }
        if existingDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return trimmedUnsent
        }
        let trimmedEnd = existingDraft.replacingOccurrences(
            of: #"[ \t\r\n]+$"#,
            with: "",
            options: .regularExpression
        )
        return "\(trimmedEnd)\n\(trimmedUnsent)"
    }
}

public struct ProjectSessionMessage: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let threadId: String?
    public let turnId: String?
    public let clientMessageId: String?
    public let role: BotChatRole
    public let content: String
    public let rawText: String
    public let attachments: [SessionMessageAttachment]
    public let createdAt: Date?
    public let isError: Bool
    public let genuiBlocksJson: String?
    public let turnState: SessionMessageTurnState
    public let hasAttachments: Bool
    public let sideChatDelivery: SideChatDeliveryOrigin?
    public let sideChatDeliveryStatus: SideChatDeliveryStatus?
    public let isNotice: Bool
    public let noticeLevel: String?
    public let noticeCode: String?
    public let contextHandoff: SessionContextHandoff?

    public var restorableUnsentText: String? {
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    public init(
        id: String,
        threadId: String? = nil,
        turnId: String? = nil,
        clientMessageId: String? = nil,
        role: BotChatRole,
        content: String,
        rawText: String? = nil,
        attachments: [SessionMessageAttachment] = [],
        createdAt: Date? = nil,
        isError: Bool = false,
        genuiBlocksJson: String? = nil,
        turnState: SessionMessageTurnState = .sent,
        hasAttachments: Bool? = nil,
        sideChatDelivery: SideChatDeliveryOrigin? = nil,
        sideChatDeliveryStatus: SideChatDeliveryStatus? = nil,
        isNotice: Bool = false,
        noticeLevel: String? = nil,
        noticeCode: String? = nil,
        contextHandoff: SessionContextHandoff? = nil
    ) {
        self.id = id
        self.threadId = threadId
        self.turnId = turnId
        self.clientMessageId = clientMessageId
        self.role = role
        self.content = content
        self.rawText = rawText ?? content
        self.attachments = attachments
        self.createdAt = createdAt
        self.isError = isError
        self.genuiBlocksJson = genuiBlocksJson
        self.turnState = turnState
        self.hasAttachments = hasAttachments ?? !attachments.isEmpty
        self.sideChatDelivery = sideChatDelivery
        self.sideChatDeliveryStatus = sideChatDeliveryStatus
        self.isNotice = isNotice
        self.noticeLevel = noticeLevel
        self.noticeCode = noticeCode
        self.contextHandoff = contextHandoff
    }

    private enum CodingKeys: String, CodingKey {
        case id
        case threadId
        case turnId
        case clientMessageId
        case role
        case content
        case rawText
        case attachments
        case createdAt
        case isError
        case genuiBlocksJson
        case turnState
        case hasAttachments
        case sideChatDelivery
        case sideChatDeliveryStatus
        case isNotice
        case noticeLevel
        case noticeCode
        case contextHandoff
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let id = try container.decode(String.self, forKey: .id)
        let threadId = try container.decodeIfPresent(String.self, forKey: .threadId)
        let turnId = try container.decodeIfPresent(String.self, forKey: .turnId)
        let clientMessageId = try container.decodeIfPresent(String.self, forKey: .clientMessageId)
        let role = try container.decode(BotChatRole.self, forKey: .role)
        let content = try container.decode(String.self, forKey: .content)
        let rawText = try container.decodeIfPresent(String.self, forKey: .rawText)
        let attachments = try container.decodeIfPresent([SessionMessageAttachment].self, forKey: .attachments) ?? []
        let createdAt = try container.decodeIfPresent(Date.self, forKey: .createdAt)
        let isError = try container.decodeIfPresent(Bool.self, forKey: .isError) ?? false
        let genuiBlocksJson = try container.decodeIfPresent(String.self, forKey: .genuiBlocksJson)
        let turnState = try container.decodeIfPresent(SessionMessageTurnState.self, forKey: .turnState) ?? .sent
        let hasAttachments = try container.decodeIfPresent(Bool.self, forKey: .hasAttachments) ?? !attachments.isEmpty
        let sideChatDelivery = try container.decodeIfPresent(SideChatDeliveryOrigin.self, forKey: .sideChatDelivery)
        let sideChatDeliveryStatus = try container.decodeIfPresent(SideChatDeliveryStatus.self, forKey: .sideChatDeliveryStatus)
        let isNotice = try container.decodeIfPresent(Bool.self, forKey: .isNotice) ?? false
        let noticeLevel = try container.decodeIfPresent(String.self, forKey: .noticeLevel)
        let noticeCode = try container.decodeIfPresent(String.self, forKey: .noticeCode)
        let contextHandoff = try container.decodeIfPresent(SessionContextHandoff.self, forKey: .contextHandoff)
        self.init(
            id: id,
            threadId: threadId,
            turnId: turnId,
            clientMessageId: clientMessageId,
            role: role,
            content: content,
            rawText: rawText,
            attachments: attachments,
            createdAt: createdAt,
            isError: isError,
            genuiBlocksJson: genuiBlocksJson,
            turnState: turnState,
            hasAttachments: hasAttachments,
            sideChatDelivery: sideChatDelivery,
            sideChatDeliveryStatus: sideChatDeliveryStatus,
            isNotice: isNotice,
            noticeLevel: noticeLevel,
            noticeCode: noticeCode,
            contextHandoff: contextHandoff
        )
    }
}

public enum SessionReportedTodoStatus: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case pending
    case inProgress = "in_progress"
    case completed
    case cancelled
    case unknown

    public init(rawOptional: String?) {
        switch rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "pending", "open", "todo":
            self = .pending
        case "in_progress", "running", "active":
            self = .inProgress
        case "completed", "done":
            self = .completed
        case "cancelled", "canceled", "dropped":
            self = .cancelled
        default:
            self = .unknown
        }
    }

    public var labelKo: String {
        switch self {
        case .pending:
            return "대기"
        case .inProgress:
            return "진행 중"
        case .completed:
            return "완료"
        case .cancelled:
            return "취소"
        case .unknown:
            return "미확인"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .pending, .unknown:
            return .idle
        case .inProgress:
            return .running
        case .completed:
            return .done
        case .cancelled:
            return .refusal
        }
    }
}

public struct SessionReportedTodoEntry: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let text: String
    public let status: SessionReportedTodoStatus

    public init(id: String, text: String, status: SessionReportedTodoStatus) {
        self.id = id
        self.text = text
        self.status = status
    }
}

public struct SessionReportedTodoList: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let turnId: String?
    public let status: String
    public let todos: [SessionReportedTodoEntry]

    public init(
        id: String,
        turnId: String? = nil,
        status: String = "in_progress",
        todos: [SessionReportedTodoEntry] = []
    ) {
        self.id = id
        self.turnId = turnId
        self.status = status
        self.todos = todos
    }

    public var completedCount: Int {
        todos.filter { $0.status == .completed }.count
    }

    public var totalCount: Int {
        todos.count
    }
}

public enum SessionSubagentLifecycleStatus: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case queued
    case running
    case completed
    case failed
    case stopped
    case interrupted
    case disconnected
    case unknown

    public init(rawOptional: String?) {
        switch rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "queued", "pending", "starting":
            self = .queued
        case "running", "in_progress", "active":
            self = .running
        case "completed", "done", "succeeded":
            self = .completed
        case "failed", "error":
            self = .failed
        case "stopped", "cancelled", "canceled":
            self = .stopped
        case "interrupted":
            self = .interrupted
        case "disconnected", "lost", "connection_lost":
            self = .disconnected
        default:
            self = .unknown
        }
    }

    public var labelKo: String {
        switch self {
        case .queued:
            return "대기"
        case .running:
            return "실행 중"
        case .completed:
            return "종료(완료)"
        case .failed:
            return "실패"
        case .stopped:
            return "중단됨"
        case .interrupted:
            return "연결·실행 중단"
        case .disconnected:
            return "연결 단절"
        case .unknown:
            return "상태 미확인"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .queued, .unknown:
            return .idle
        case .running:
            return .running
        case .completed:
            return .done
        case .failed:
            return .failed
        case .stopped, .interrupted, .disconnected:
            return .needs
        }
    }
}

public struct SessionSubagentStats: Codable, Sendable, Equatable, Hashable {
    public let totalTokens: Int?
    public let toolUses: Int?
    public let durationMs: Int?

    public init(totalTokens: Int? = nil, toolUses: Int? = nil, durationMs: Int? = nil) {
        self.totalTokens = totalTokens
        self.toolUses = toolUses
        self.durationMs = durationMs
    }
}

public enum SubagentStopStatus: String, Codable, Sendable, Equatable, Hashable {
    case requested
    case unknown
}

public enum SubagentStopPhase: Sendable, Equatable, Hashable {
    case stopping(controlId: String)
    case requested
    case unknown
    case notice(String)
}

public struct SessionObservedSubagent: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let turnId: String?
    public let childThreadId: String
    public let status: SessionSubagentLifecycleStatus
    public let agentType: String?
    public let model: String?
    public let waiting: String?
    public let unconfirmed: Bool
    public let description: String?
    public let summary: String?
    public let stats: SessionSubagentStats?
    public let controllable: Bool
    public let controlId: String?
    public private(set) var startedAt: Date?

    private enum CodingKeys: String, CodingKey {
        case id
        case turnId
        case childThreadId
        case status
        case agentType
        case model
        case waiting
        case unconfirmed
        case description
        case summary
        case stats
    }

    public init(
        id: String,
        turnId: String? = nil,
        childThreadId: String,
        status: SessionSubagentLifecycleStatus,
        agentType: String? = nil,
        model: String? = nil,
        waiting: String? = nil,
        unconfirmed: Bool = false,
        description: String? = nil,
        summary: String? = nil,
        stats: SessionSubagentStats? = nil,
        controllable: Bool = false,
        controlId: String? = nil,
        startedAt: Date? = nil
    ) {
        self.id = id
        self.turnId = turnId
        self.childThreadId = childThreadId
        self.startedAt = startedAt
        self.status = status
        self.agentType = agentType
        let cleanModel = model?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.model = (cleanModel?.isEmpty == false) ? cleanModel : nil
        let cleanWaiting = waiting?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.waiting = (cleanWaiting?.isEmpty == false) ? cleanWaiting : nil
        self.unconfirmed = unconfirmed
        self.description = description
        self.summary = summary
        self.stats = stats
        if controllable,
           status == .running,
           !unconfirmed,
           let controlId,
           !controlId.isEmpty,
           controlId.trimmingCharacters(in: .whitespacesAndNewlines) == controlId {
            self.controllable = true
            self.controlId = controlId
        } else {
            self.controllable = false
            self.controlId = nil
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(String.self, forKey: .id)
        self.turnId = try container.decodeIfPresent(String.self, forKey: .turnId)
        self.childThreadId = try container.decode(String.self, forKey: .childThreadId)
        self.status = try container.decode(SessionSubagentLifecycleStatus.self, forKey: .status)
        self.agentType = try container.decodeIfPresent(String.self, forKey: .agentType)
        let cleanModel = try container.decodeIfPresent(String.self, forKey: .model)?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.model = (cleanModel?.isEmpty == false) ? cleanModel : nil
        let cleanWaiting = try container.decodeIfPresent(String.self, forKey: .waiting)?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.waiting = (cleanWaiting?.isEmpty == false) ? cleanWaiting : nil
        self.unconfirmed = try container.decodeIfPresent(Bool.self, forKey: .unconfirmed) ?? false
        self.description = try container.decodeIfPresent(String.self, forKey: .description)
        self.summary = try container.decodeIfPresent(String.self, forKey: .summary)
        self.stats = try container.decodeIfPresent(SessionSubagentStats.self, forKey: .stats)
        self.controllable = false
        self.controlId = nil
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encodeIfPresent(turnId, forKey: .turnId)
        try container.encode(childThreadId, forKey: .childThreadId)
        try container.encode(status, forKey: .status)
        try container.encodeIfPresent(agentType, forKey: .agentType)
        try container.encodeIfPresent(model, forKey: .model)
        try container.encodeIfPresent(waiting, forKey: .waiting)
        if unconfirmed {
            try container.encode(unconfirmed, forKey: .unconfirmed)
        }
        try container.encodeIfPresent(description, forKey: .description)
        try container.encodeIfPresent(summary, forKey: .summary)
        try container.encodeIfPresent(stats, forKey: .stats)
    }

    public var effectiveControlId: String? {
        guard controllable,
              status == .running,
              !unconfirmed,
              let controlId,
              !controlId.isEmpty,
              controlId.trimmingCharacters(in: .whitespacesAndNewlines) == controlId else {
            return nil
        }
        return controlId
    }

    public var waitingLabelKo: String? {
        guard let raw = waiting?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            return nil
        }
        switch raw {
        case "approval": return "승인 대기"
        case "usage_limit", "rate_limit", "budget": return "한도 대기"
        case "turn": return "차례 대기"
        default: return "대기 중"
        }
    }

    public func isEffectivelyUnconfirmed(parentTurnActive: Bool = true) -> Bool {
        unconfirmed || ((status == .running || status == .queued) && !parentTurnActive)
    }

    public func isActivelyRunning(parentTurnActive: Bool = true) -> Bool {
        (status == .running || status == .queued) && !isEffectivelyUnconfirmed(parentTurnActive: parentTurnActive)
    }

    public func effectiveStatusLabelKo(parentTurnActive: Bool = true) -> String {
        if isEffectivelyUnconfirmed(parentTurnActive: parentTurnActive) {
            return "확인할 수 없음"
        }
        if status == .running, let waitingLabelKo {
            return waitingLabelKo
        }
        if status == .unknown {
            return "확인할 수 없음"
        }
        return status.labelKo
    }

    public func effectiveStatusTone(parentTurnActive: Bool = true) -> StatusTone {
        if isEffectivelyUnconfirmed(parentTurnActive: parentTurnActive) {
            return .needs
        }
        if status == .running && waitingLabelKo != nil {
            return .needs
        }
        if status == .unknown {
            return .needs
        }
        return status.tone
    }

    public func strippingControl() -> SessionObservedSubagent {
        guard controllable || controlId != nil else { return self }
        return SessionObservedSubagent(
            id: id,
            turnId: turnId,
            childThreadId: childThreadId,
            status: status,
            agentType: agentType,
            model: model,
            waiting: waiting,
            unconfirmed: unconfirmed,
            description: description,
            summary: summary,
            stats: stats,
            controllable: false,
            controlId: nil,
            startedAt: startedAt
        )
    }

    public func keepingStart(of earlier: SessionObservedSubagent) -> SessionObservedSubagent {
        mergingRealtimeUpdate(from: earlier)
    }

    public func mergingRealtimeUpdate(from earlier: SessionObservedSubagent) -> SessionObservedSubagent {
        let resolvedChildThreadId = childThreadId.isEmpty ? earlier.childThreadId : childThreadId
        let resolvedDescription: String? = {
            if let description, !description.isEmpty { return description }
            return earlier.description
        }()
        let resolvedWaiting: String? = (status == .running || status == .queued)
            ? (waiting ?? earlier.waiting)
            : nil
        return SessionObservedSubagent(
            id: id,
            turnId: turnId ?? earlier.turnId,
            childThreadId: resolvedChildThreadId,
            status: status,
            agentType: agentType ?? earlier.agentType,
            model: model ?? earlier.model,
            waiting: resolvedWaiting,
            unconfirmed: unconfirmed,
            description: resolvedDescription,
            summary: summary ?? earlier.summary,
            stats: stats ?? earlier.stats,
            controllable: controllable,
            controlId: controlId,
            startedAt: startedAt ?? earlier.startedAt
        )
    }

    public func elapsedSeconds(at now: Date) -> TimeInterval? {
        if let durationMs = stats?.durationMs { return TimeInterval(durationMs) / 1000 }
        return status == .running ? startedAt.map { now.timeIntervalSince($0) } : nil
    }

    public static func sanitizedControls(
        _ subagents: [SessionObservedSubagent],
        sessionId: String
    ) -> [SessionObservedSubagent] {
        let trimmedSessionId = sessionId.trimmingCharacters(in: .whitespacesAndNewlines)
        var counts: [String: Int] = [:]
        for child in subagents {
            if let controlId = child.effectiveControlId {
                counts[controlId, default: 0] += 1
            }
        }
        return subagents.map { child in
            guard let controlId = child.effectiveControlId,
                  controlId != trimmedSessionId,
                  counts[controlId] == 1 else {
                return child.strippingControl()
            }
            return child
        }
    }
}

public struct FollowupSuggestion: Codable, Sendable, Equatable, Hashable {
    public let prompt: String
    public let label: String?

    public init(prompt: String, label: String? = nil) {
        self.prompt = prompt
        self.label = label
    }
}

public struct SessionFollowups: Codable, Sendable, Equatable, Hashable {
    public static let maxCount = 4

    public let itemId: String
    public let turnId: String?
    public let suggestions: [FollowupSuggestion]

    public init(itemId: String, turnId: String? = nil, suggestions: [FollowupSuggestion]) {
        self.itemId = itemId
        self.turnId = turnId
        self.suggestions = Array(
            suggestions.compactMap { entry -> FollowupSuggestion? in
                let prompt = entry.prompt.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !prompt.isEmpty else { return nil }
                let label = entry.label?.trimmingCharacters(in: .whitespacesAndNewlines)
                return FollowupSuggestion(
                    prompt: prompt,
                    label: (label?.isEmpty == false) ? label : nil
                )
            }
            .prefix(Self.maxCount)
        )
    }
}

public struct FollowupsSettings: Codable, Sendable, Equatable, Hashable {
    public let enabled: Bool
    public let sendOnClick: Bool

    public init(enabled: Bool = true, sendOnClick: Bool = false) {
        self.enabled = enabled
        self.sendOnClick = sendOnClick
    }
}

public struct QueuedSessionMessage: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let sessionId: String
    public let text: String
    public let sender: String?
    public let createdAt: Date?
    public let editable: Bool?
    public let attachmentCount: Int
    public let turnId: String?
    public let state: String?

    public init(
        id: String,
        sessionId: String,
        text: String,
        sender: String? = nil,
        createdAt: Date? = nil,
        editable: Bool? = nil,
        attachmentCount: Int = 0,
        turnId: String? = nil,
        state: String? = nil
    ) {
        self.id = id
        self.sessionId = sessionId
        self.text = text
        self.sender = sender
        self.createdAt = createdAt
        self.editable = editable
        self.attachmentCount = attachmentCount
        self.turnId = turnId
        self.state = state
    }

    public var isParkedByHost: Bool { state == "held" }

    public var resolvedTurnId: String? {
        if let clean = turnId?.trimmingCharacters(in: .whitespacesAndNewlines), !clean.isEmpty {
            return clean
        }
        if id.hasPrefix("turn-") {
            let suffix = String(id.dropFirst("turn-".count)).trimmingCharacters(in: .whitespacesAndNewlines)
            return suffix.isEmpty ? nil : suffix
        }
        return nil
    }

    public var isFromPerson: Bool {
        guard let sender = sender?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !sender.isEmpty else {
            return false
        }
        return sender == "user" || sender == "owner"
    }
}

public enum QueuedMessageBlock: Sendable, Equatable {
    case open
    case parked
    case behindParked

    public static func resolve(_ messageId: String, in queue: [QueuedSessionMessage]) -> QueuedMessageBlock {
        var sawParked = false
        for message in queue {
            if message.id == messageId {
                if message.isParkedByHost { return .parked }
                return sawParked ? .behindParked : .open
            }
            sawParked = sawParked || message.isParkedByHost
        }
        return .open
    }

    public var statusKo: String? {
        switch self {
        case .open: return nil
        case .parked: return "멈춘 말이에요. 연결된 컴퓨터에서 보내거나 지울 수 있어요."
        case .behindParked: return "멈춘 말 뒤에서 기다리고 있어요."
        }
    }
}

public enum QueuedMessageUnarchiveNotice {
    public static func messageKo(
        for messages: [QueuedSessionMessage],
        sessionTitle: String? = nil
    ) -> String? {
        let total = messages.count
        guard total > 0 else { return nil }
        let held = messages.filter(\.isParkedByHost).count
        let prefix = sessionTitle.map { "\($0) 대화의 보관을 해제했어요." } ?? "보관을 해제했어요."
        if held >= total {
            return "\(prefix) 기다리는 말 \(total)개는 휴대폰 권한이 바뀌어 멈춰 있어요. 컴퓨터에서 보내거나 지워 주세요."
        }
        if held > 0 {
            return "\(prefix) 기다리는 말 \(total)개는 자동으로 보내지 않아요. 이 중 \(held)개는 휴대폰 권한이 바뀌어 멈춰 있어 컴퓨터에서 보내거나 지워 주세요."
        }
        return "\(prefix) 기다리는 말 \(total)개는 자동으로 보내지 않아요. 하나씩 보내거나 지울 수 있어요."
    }

    public static func archiveBannerKo(
        sessionTitle: String,
        messages: [QueuedSessionMessage]?
    ) -> String {
        guard let messages else {
            return "\(sessionTitle) 대화의 보관을 해제했어요. 기다리는 말이 있는지 확인하지 못했어요."
        }
        if let queued = messageKo(for: messages, sessionTitle: sessionTitle) {
            return queued
        }
        return "\(sessionTitle) 대화의 보관을 해제했어요."
    }
}

public enum SessionAccessState: Sendable, Equatable {
    case accessible
    case unavailable(statusCode: Int?, code: String?)

    public var isUnavailable: Bool {
        if case .unavailable = self { return true }
        return false
    }
}

public struct ProjectSessionDetail: Codable, Sendable, Equatable, Hashable {
    public let session: ProjectSessionSummary
    public let messages: [ProjectSessionMessage]
    public let hasResolvedCardState: Bool
    public let reportedTodoLists: [SessionReportedTodoList]
    public let activeTodoPlan: ActiveTodoPlan?
    public let observedSubagents: [SessionObservedSubagent]
    public let userQuestions: [SessionUserQuestion]
    public let followups: SessionFollowups?
    public let queuedMessages: [QueuedSessionMessage]
    public let completionChecks: [CompletionCheck]
    public let automaticReturns: [AutomaticReturn]
    public let activeTurnStartedAt: Date?
    public let activeTurnId: String?
    public let supplements: SessionDetailSupplements?
    public let activityCards: [SessionActivityCard]
    public let workTasks: PmWorkTasksView?
    public let hasMoreTurns: Bool
    public let earlierTurns: Int
    public let oldestTurnId: String?
    public let pendingToolProgressLabel: String?

    public init(
        session: ProjectSessionSummary,
        messages: [ProjectSessionMessage] = [],
        hasResolvedCardState: Bool = false,
        reportedTodoLists: [SessionReportedTodoList] = [],
        activeTodoPlan: ActiveTodoPlan? = nil,
        observedSubagents: [SessionObservedSubagent] = [],
        userQuestions: [SessionUserQuestion] = [],
        followups: SessionFollowups? = nil,
        queuedMessages: [QueuedSessionMessage] = [],
        completionChecks: [CompletionCheck] = [],
        automaticReturns: [AutomaticReturn] = [],
        activeTurnStartedAt: Date? = nil,
        activeTurnId: String? = nil,
        supplements: SessionDetailSupplements? = nil,
        activityCards: [SessionActivityCard] = [],
        workTasks: PmWorkTasksView? = nil,
        hasMoreTurns: Bool = false,
        earlierTurns: Int = 0,
        oldestTurnId: String? = nil,
        pendingToolProgressLabel: String? = nil
    ) {
        self.supplements = supplements
        self.session = session
        self.messages = messages
        self.hasResolvedCardState = hasResolvedCardState
        self.reportedTodoLists = reportedTodoLists
        self.activeTodoPlan = activeTodoPlan
        self.observedSubagents = observedSubagents
        self.userQuestions = userQuestions
        self.followups = followups
        self.queuedMessages = queuedMessages
        self.completionChecks = completionChecks
        self.automaticReturns = automaticReturns
        self.activeTurnStartedAt = activeTurnStartedAt
        self.activeTurnId = activeTurnId
        self.activityCards = activityCards
        self.workTasks = workTasks
        self.hasMoreTurns = hasMoreTurns
        self.earlierTurns = earlierTurns
        self.oldestTurnId = oldestTurnId
        self.pendingToolProgressLabel = pendingToolProgressLabel
    }

    public func resolvingCardState(session: ProjectSessionSummary, isResolved: Bool) -> ProjectSessionDetail {
        ProjectSessionDetail(
            session: session,
            messages: messages,
            hasResolvedCardState: isResolved,
            reportedTodoLists: reportedTodoLists,
            activeTodoPlan: activeTodoPlan,
            observedSubagents: observedSubagents,
            userQuestions: userQuestions,
            followups: followups,
            queuedMessages: queuedMessages,
            completionChecks: completionChecks,
            automaticReturns: automaticReturns,
            activeTurnStartedAt: activeTurnStartedAt,
            activeTurnId: activeTurnId,
            supplements: supplements,
            activityCards: activityCards,
            workTasks: workTasks,
            hasMoreTurns: hasMoreTurns,
            earlierTurns: earlierTurns,
            oldestTurnId: oldestTurnId,
            pendingToolProgressLabel: pendingToolProgressLabel
        )
    }
}

public struct ProjectSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let name: String
    public let path: String
    public let activeSessions: Int
    public let needsYouCount: Int
    public let cardState: CardState
    public let defaultProvider: String?
    public let defaultModel: String?
    public let sessions: [ProjectSessionSummary]
    public var projectMode: ProjectMode?
    public var codeScopeGlobs: [String]?
    package var pinned: Bool?
    package var defaultBranch: String?
    package var defaultEffort: String?
    package var autonomy: String?
    package var githubRepository: String?
    package var isGitRepo: Bool?

    public var isGeneralProject: Bool {
        projectMode == .general
    }

    public init(
        id: String,
        name: String,
        path: String,
        activeSessions: Int,
        needsYouCount: Int,
        cardState: CardState,
        defaultProvider: String? = nil,
        defaultModel: String? = nil,
        sessions: [ProjectSessionSummary] = [],
        projectMode: ProjectMode? = nil,
        codeScopeGlobs: [String]? = nil
    ) {
        self.id = id
        self.name = name
        self.path = path
        self.activeSessions = activeSessions
        self.needsYouCount = needsYouCount
        self.cardState = cardState
        self.defaultProvider = defaultProvider
        self.defaultModel = defaultModel
        self.sessions = sessions
        self.projectMode = projectMode
        self.codeScopeGlobs = codeScopeGlobs
    }

    public func withSessions(_ sessions: [ProjectSessionSummary]) -> ProjectSummary {
        var copy = ProjectSummary(
            id: id,
            name: name,
            path: path,
            activeSessions: activeSessions,
            needsYouCount: needsYouCount,
            cardState: cardState,
            defaultProvider: defaultProvider,
            defaultModel: defaultModel,
            sessions: sessions,
            projectMode: projectMode,
            codeScopeGlobs: codeScopeGlobs
        )
        copy.pinned = pinned
        copy.defaultBranch = defaultBranch
        copy.defaultEffort = defaultEffort
        copy.autonomy = autonomy
        copy.githubRepository = githubRepository
        copy.isGitRepo = isGitRepo
        return copy
    }
}

public struct IssueSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let projectId: String
    public let number: Int
    public let title: String
    public let cardState: CardState
    public let assignee: String?

    public init(
        id: String,
        projectId: String,
        number: Int,
        title: String,
        cardState: CardState,
        assignee: String? = nil
    ) {
        self.id = id
        self.projectId = projectId
        self.number = number
        self.title = title
        self.cardState = cardState
        self.assignee = assignee
    }
}

public struct EstopState: Codable, Sendable, Equatable, Hashable {
    public let active: Bool
    public let estopEpoch: Int
    public let reason: String?
    public let updatedAt: Date?

    public init(active: Bool, estopEpoch: Int, reason: String? = nil, updatedAt: Date? = nil) {
        self.active = active
        self.estopEpoch = estopEpoch
        self.reason = reason
        self.updatedAt = updatedAt
    }

    public static let inactive = EstopState(active: false, estopEpoch: 0)
}

public struct OrchestratorPromptReceipt: Sendable, Equatable, Hashable {
    public let sessionId: String?
    public let turnId: String?
    public let itemId: String?
    public let clientMessageId: String?
    public let status: String

    public init(
        sessionId: String?,
        turnId: String? = nil,
        itemId: String? = nil,
        clientMessageId: String? = nil,
        status: String
    ) {
        self.sessionId = sessionId
        self.turnId = turnId
        self.itemId = itemId
        self.clientMessageId = clientMessageId
        self.status = status
    }
}

public struct OrchestratorMessage: Identifiable, Codable, Sendable, Equatable, Hashable {
    public enum Role: String, Codable, Sendable, Equatable, Hashable {
        case user
        case orchestrator
        case system
    }

    public let id: String
    public let turnId: String?
    public let clientMessageId: String?
    public let role: Role
    public let text: String
    public let rawText: String
    public let attachments: [SessionMessageAttachment]
    public let timestamp: Date
    public let isError: Bool
    public let genuiBlocksJson: String?
    public let turnState: SessionMessageTurnState
    public let hasAttachments: Bool

    public var restorableUnsentText: String? {
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    public init(
        id: String,
        turnId: String? = nil,
        clientMessageId: String? = nil,
        role: Role,
        text: String,
        rawText: String? = nil,
        attachments: [SessionMessageAttachment] = [],
        timestamp: Date,
        isError: Bool = false,
        genuiBlocksJson: String? = nil,
        turnState: SessionMessageTurnState = .sent,
        hasAttachments: Bool? = nil
    ) {
        self.id = id
        self.turnId = turnId
        self.clientMessageId = clientMessageId
        self.role = role
        self.text = text
        self.rawText = rawText ?? text
        self.attachments = attachments
        self.timestamp = timestamp
        self.isError = isError
        self.genuiBlocksJson = genuiBlocksJson
        self.turnState = turnState
        self.hasAttachments = hasAttachments ?? !attachments.isEmpty
    }

    private enum CodingKeys: String, CodingKey {
        case id
        case turnId
        case clientMessageId
        case role
        case text
        case rawText
        case attachments
        case timestamp
        case isError
        case genuiBlocksJson
        case turnState
        case hasAttachments
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let id = try container.decode(String.self, forKey: .id)
        let turnId = try container.decodeIfPresent(String.self, forKey: .turnId)
        let clientMessageId = try container.decodeIfPresent(String.self, forKey: .clientMessageId)
        let role = try container.decode(Role.self, forKey: .role)
        let text = try container.decode(String.self, forKey: .text)
        let rawText = try container.decodeIfPresent(String.self, forKey: .rawText)
        let attachments = try container.decodeIfPresent([SessionMessageAttachment].self, forKey: .attachments) ?? []
        let timestamp = try container.decode(Date.self, forKey: .timestamp)
        let isError = try container.decodeIfPresent(Bool.self, forKey: .isError) ?? false
        let genuiBlocksJson = try container.decodeIfPresent(String.self, forKey: .genuiBlocksJson)
        let turnState = try container.decodeIfPresent(SessionMessageTurnState.self, forKey: .turnState) ?? .sent
        let hasAttachments = try container.decodeIfPresent(Bool.self, forKey: .hasAttachments) ?? !attachments.isEmpty
        self.init(
            id: id,
            turnId: turnId,
            clientMessageId: clientMessageId,
            role: role,
            text: text,
            rawText: rawText,
            attachments: attachments,
            timestamp: timestamp,
            isError: isError,
            genuiBlocksJson: genuiBlocksJson,
            turnState: turnState,
            hasAttachments: hasAttachments
        )
    }
}

public struct ParsedHomeProjectDirective: Sendable, Equatable, Hashable {
    public let projectName: String
    public let content: String

    public init(projectName: String, content: String) {
        self.projectName = projectName
        self.content = content
    }
}

public func parseHomeProjectDirective(_ text: String) -> ParsedHomeProjectDirective? {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    let prefixLength: Int
    if trimmed.hasPrefix("/pm") {
        prefixLength = 3
    } else if trimmed.hasPrefix("/project") {
        prefixLength = 8
    } else {
        return nil
    }
    let afterCommand = trimmed.dropFirst(prefixLength)
    guard let firstScalar = afterCommand.unicodeScalars.first,
          CharacterSet.whitespacesAndNewlines.contains(firstScalar) else {
        return nil
    }
    let rest = String(afterCommand).trimmingCharacters(in: .whitespacesAndNewlines)
    guard !rest.isEmpty else { return nil }
    if let quote = rest.first, quote == "\"" || quote == "'" {
        let afterOpening = rest.index(after: rest.startIndex)
        guard let endQuote = rest[afterOpening...].firstIndex(of: quote) else {
            return nil
        }
        let projectName = String(rest[afterOpening..<endQuote]).trimmingCharacters(in: .whitespacesAndNewlines)
        let afterClosing = rest.index(after: endQuote)
        let content = String(rest[afterClosing...]).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !projectName.isEmpty, !content.isEmpty else { return nil }
        return ParsedHomeProjectDirective(projectName: projectName, content: content)
    }
    guard let splitIdx = rest.firstIndex(where: { $0.isWhitespace }) else {
        return nil
    }
    let projectName = String(rest[..<splitIdx]).trimmingCharacters(in: .whitespacesAndNewlines)
    let content = String(rest[rest.index(after: splitIdx)...]).trimmingCharacters(in: .whitespacesAndNewlines)
    guard !projectName.isEmpty, !content.isEmpty else { return nil }
    return ParsedHomeProjectDirective(projectName: projectName, content: content)
}

public func homeProjectAmbiguityMessage(_ reason: String) -> String {
    switch reason {
    case "multiple_matches":
        return "같은 이름의 프로젝트가 여러 개 있어요. 요청을 전달할 프로젝트를 선택해 주세요."
    case "released_name":
        return "이미 정리된 프로젝트 이름이에요. 활성 프로젝트 중에서 선택해 주세요."
    default:
        return "일치하는 프로젝트를 찾지 못했어요. 요청을 전달할 프로젝트를 아래에서 선택해 주세요."
    }
}

public struct HomeProjectCandidate: Identifiable, Sendable, Equatable, Hashable {
    public let projectId: String
    public let projectName: String
    public let targetEpoch: String

    public var id: String { "\(projectId):\(targetEpoch)" }

    public init(projectId: String, projectName: String, targetEpoch: String) {
        self.projectId = projectId
        self.projectName = projectName
        self.targetEpoch = targetEpoch
    }
}

public struct HomeProjectRequestInput: Sendable, Equatable, Hashable {
    public let content: String
    public let targetProjectId: String?
    public let projectName: String?
    public let targetEpoch: String?
    public let homeMessageId: String?
    public let requestId: String?
    public let whenBusy: String?
    public let materialRef: MaterialRef?

    public init(
        content: String,
        targetProjectId: String? = nil,
        projectName: String? = nil,
        targetEpoch: String? = nil,
        homeMessageId: String? = nil,
        requestId: String? = nil,
        whenBusy: String? = nil,
        materialRef: MaterialRef? = nil
    ) {
        self.content = content
        self.targetProjectId = targetProjectId
        self.projectName = projectName
        self.targetEpoch = targetEpoch
        self.homeMessageId = homeMessageId
        self.requestId = requestId
        self.whenBusy = whenBusy
        self.materialRef = materialRef
    }
}

public struct ConfirmHomeProjectRequestInput: Sendable, Equatable, Hashable {
    public let content: String
    public let targetProjectId: String
    public let targetEpoch: String

    public init(content: String, targetProjectId: String, targetEpoch: String) {
        self.content = content
        self.targetProjectId = targetProjectId
        self.targetEpoch = targetEpoch
    }
}

public enum HomeProjectRequestResult: Sendable, Equatable, Hashable {
    case delivered(bindingId: String, homeMessageId: String, projectId: String, sessionId: String)
    case ambiguous(
        bindingId: String,
        homeMessageId: String,
        reason: String,
        candidates: [HomeProjectCandidate],
        wakes: Int
    )
}

public enum HomeProjectRequestUiState: Sendable, Equatable {
    case idle
    case sending(targetLabel: String, content: String)
    case ambiguous(
        bindingId: String,
        reason: String,
        content: String,
        candidates: [HomeProjectCandidate],
        confirmingProjectId: String?,
        error: String?
    )
    case delivered(
        bindingId: String,
        projectId: String,
        projectName: String,
        sessionId: String,
        content: String
    )
    case error(targetLabel: String, content: String, message: String)
}
