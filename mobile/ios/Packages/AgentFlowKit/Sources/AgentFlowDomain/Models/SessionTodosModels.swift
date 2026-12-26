import Foundation

public enum TodoPlanSource: String, Codable, Sendable, Equatable, Hashable {
    case nativeTool = "native_tool"
    case fallbackMcp = "fallback_mcp"
    case observedProvisional = "observed_provisional"
    case unknown = "unknown"

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = TodoPlanSource(rawValue: cleaned) ?? .unknown
    }
}

public enum WorkItemEditor: String, Codable, Sendable, Equatable, Hashable {
    case human
    case agent
    case system
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        self = WorkItemEditor(rawOptional: raw)
    }

    public init(rawOptional: String?) {
        let cleaned = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = WorkItemEditor(rawValue: cleaned) ?? .unknown
    }

    public var labelKo: String {
        switch self {
        case .human:
            return "사람 편집"
        case .agent:
            return "AI 편집"
        case .system:
            return "시스템"
        case .unknown:
            return "미확인 편집자"
        }
    }
}

public enum WorkItemConflictCode: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case revisionConflict = "work_item_revision_conflict"
    case humanProtected = "work_item_human_protected"
    case terminalLocked = "work_item_terminal_locked"
    case idempotencyMismatch = "work_item_idempotency_mismatch"
    case dependencyIncomplete = "work_item_dependency_incomplete"
    case limitExceeded = "work_item_limit_exceeded"

    public var messageKo: String {
        switch self {
        case .revisionConflict:
            return "다른 기기나 턴에서 항목이 이미 변경되었습니다(구버전 충돌). 최신 목록을 다시 불러왔습니다."
        case .humanProtected:
            return "사람이 만들거나 고정한 항목은 AI가 덮어쓸 수 없습니다."
        case .terminalLocked:
            return "이미 끝난 항목이거나 사람이 직접 확인해야 하는 상태입니다."
        case .idempotencyMismatch:
            return "같은 요청 식별자로 다른 내용이 전달되어 거절되었습니다."
        case .dependencyIncomplete:
            return "먼저 끝내야 하는 작업 항목이 아직 완료되지 않았습니다."
        case .limitExceeded:
            return "세션 체크리스트 최대 개수(200개)를 초과했습니다."
        }
    }
}

public struct ActiveTodoPlanEntry: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let entryId: String
    public let nativeId: String?
    public let position: Int
    public let entryRevision: Int
    public let text: String
    public let status: SessionReportedTodoStatus
    public let source: TodoPlanSource
    public let supersedesId: String?

    public var id: String { entryId }

    public init(
        entryId: String,
        nativeId: String? = nil,
        position: Int,
        entryRevision: Int = 1,
        text: String,
        status: SessionReportedTodoStatus,
        source: TodoPlanSource = .unknown,
        supersedesId: String? = nil
    ) {
        self.entryId = entryId
        self.nativeId = nativeId
        self.position = position
        self.entryRevision = entryRevision
        self.text = text
        self.status = status
        self.source = source
        self.supersedesId = supersedesId
    }

    private enum CodingKeys: String, CodingKey {
        case entryId
        case nativeId
        case position
        case entryRevision
        case text
        case status
        case source
        case supersedesId
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.entryId = try container.decode(String.self, forKey: .entryId)
        self.nativeId = try container.decodeIfPresent(String.self, forKey: .nativeId)
        self.position = try container.decode(Int.self, forKey: .position)
        self.entryRevision = try container.decodeIfPresent(Int.self, forKey: .entryRevision) ?? 1
        self.text = try container.decode(String.self, forKey: .text)
        let rawStatus = try container.decodeIfPresent(String.self, forKey: .status)
        self.status = SessionReportedTodoStatus(rawOptional: rawStatus)
        self.source = try container.decodeIfPresent(TodoPlanSource.self, forKey: .source) ?? .unknown
        self.supersedesId = try container.decodeIfPresent(String.self, forKey: .supersedesId)
    }
}

public struct ActiveTodoPlan: Codable, Sendable, Equatable, Hashable {
    public let planId: String
    public let rootThreadId: String
    public let generation: Int
    public let planRevision: Int
    public let active: Bool
    public let source: TodoPlanSource
    public let turnId: String
    public let lastSeq: Int64
    public let entries: [ActiveTodoPlanEntry]

    public var isExplicitlyCleared: Bool {
        !active && entries.isEmpty
    }

    public var completedCount: Int {
        entries.filter { $0.status == .completed }.count
    }

    public var totalCount: Int {
        entries.count
    }

    public static func deduplicatingEntries(_ entries: [ActiveTodoPlanEntry]) -> [ActiveTodoPlanEntry] {
        var seen = Set<String>()
        return entries.filter { seen.insert($0.entryId).inserted }
    }

    private enum CodingKeys: String, CodingKey {
        case planId
        case rootThreadId
        case generation
        case planRevision
        case active
        case source
        case turnId
        case lastSeq
        case entries
    }

    public init(
        planId: String,
        rootThreadId: String,
        generation: Int,
        planRevision: Int,
        active: Bool,
        source: TodoPlanSource,
        turnId: String,
        lastSeq: Int64,
        entries: [ActiveTodoPlanEntry]
    ) {
        self.planId = planId
        self.rootThreadId = rootThreadId
        self.generation = generation
        self.planRevision = planRevision
        self.active = active
        self.source = source
        self.turnId = turnId
        self.lastSeq = lastSeq
        self.entries = Self.deduplicatingEntries(entries)
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let decodedEntries = try container.decode([ActiveTodoPlanEntry].self, forKey: .entries)
        self.init(
            planId: try container.decode(String.self, forKey: .planId),
            rootThreadId: try container.decode(String.self, forKey: .rootThreadId),
            generation: try container.decode(Int.self, forKey: .generation),
            planRevision: try container.decode(Int.self, forKey: .planRevision),
            active: try container.decode(Bool.self, forKey: .active),
            source: try container.decode(TodoPlanSource.self, forKey: .source),
            turnId: try container.decode(String.self, forKey: .turnId),
            lastSeq: try container.decode(Int64.self, forKey: .lastSeq),
            entries: decodedEntries
        )
    }
}

public enum ActiveTodoPlanState: Sendable, Equatable {
    case neverEmitted
    case cleared(ActiveTodoPlan)
    case active(ActiveTodoPlan)

    public init(_ plan: ActiveTodoPlan?) {
        guard let plan else {
            self = .neverEmitted
            return
        }
        if plan.entries.isEmpty {
            self = .cleared(plan)
        } else {
            self = .active(plan)
        }
    }
}
