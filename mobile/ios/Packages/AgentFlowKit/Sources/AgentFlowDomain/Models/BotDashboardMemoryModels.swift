import Foundation

public enum BotDashboardStateKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case empty
    case preview
    case confirmed
    case deleted
    case revoked

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = BotDashboardStateKind(rawValue: normalized) ?? .empty
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotDashboardStateKind(rawOptional: raw)
    }

    public var labelKo: String {
        switch self {
        case .empty:
            return "빈 대시보드"
        case .preview:
            return "미리보기"
        case .confirmed:
            return "확정됨"
        case .deleted:
            return "삭제됨"
        case .revoked:
            return "철회됨"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .empty:
            return .idle
        case .preview:
            return .needs
        case .confirmed:
            return .done
        case .deleted:
            return .failed
        case .revoked:
            return .refusal
        }
    }
}

public enum BotDashboardEvidenceKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case botMessage = "bot_message"
    case botPage = "bot_page"
    case workItem = "work_item"
    case approval = "approval"
    case memoryNote = "memory_note"
    case botRun = "bot_run"
    case unknown = "unknown"

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = BotDashboardEvidenceKind(rawValue: normalized) ?? .unknown
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotDashboardEvidenceKind(rawOptional: raw)
    }

    public var labelKo: String {
        switch self {
        case .botMessage:
            return "대화 원문"
        case .botPage:
            return "생성 문서"
        case .workItem:
            return "작업 항목"
        case .approval:
            return "승인 카드"
        case .memoryNote:
            return "봇 기억"
        case .botRun:
            return "실행 기록"
        case .unknown:
            return "근거"
        }
    }

    public var systemImage: String {
        switch self {
        case .botMessage:
            return "bubble.left.and.text.bubble.right"
        case .botPage:
            return "doc.richtext"
        case .workItem:
            return "checklist"
        case .approval:
            return "checkmark.shield"
        case .memoryNote:
            return "brain"
        case .botRun:
            return "play.rectangle"
        case .unknown:
            return "link"
        }
    }
}

public struct BotDashboardEvidenceLink: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let kind: BotDashboardEvidenceKind
    public let targetId: String
    public let label: String
    public let verified: Bool

    public var id: String { "\(kind.rawValue):\(targetId)" }

    public init(
        kind: BotDashboardEvidenceKind,
        targetId: String,
        label: String,
        verified: Bool = true
    ) {
        self.kind = kind
        self.targetId = targetId
        self.label = label
        self.verified = verified
    }

    private enum CodingKeys: String, CodingKey {
        case kind
        case targetId
        case label
        case verified
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.kind = try container.decodeIfPresent(BotDashboardEvidenceKind.self, forKey: .kind) ?? .unknown
        self.targetId = try container.decodeIfPresent(String.self, forKey: .targetId) ?? ""
        let rawLabel = try container.decodeIfPresent(String.self, forKey: .label) ?? ""
        self.label = rawLabel.isEmpty ? self.targetId : rawLabel
        self.verified = try container.decodeIfPresent(Bool.self, forKey: .verified) ?? false
    }
}

public struct BotDashboardStarterQuestion: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let questionId: String
    public let label: String
    public let prompt: String
    public let autoSend: Bool

    public var id: String { questionId }

    public init(
        questionId: String,
        label: String,
        prompt: String,
        autoSend: Bool = false
    ) {
        self.questionId = questionId
        self.label = label
        self.prompt = prompt
        self.autoSend = false
        _ = autoSend
    }

    private enum CodingKeys: String, CodingKey {
        case questionId
        case label
        case prompt
        case autoSend
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.questionId = try container.decodeIfPresent(String.self, forKey: .questionId) ?? UUID().uuidString
        self.label = try container.decodeIfPresent(String.self, forKey: .label) ?? ""
        self.prompt = try container.decodeIfPresent(String.self, forKey: .prompt) ?? ""
        _ = try container.decodeIfPresent(Bool.self, forKey: .autoSend)
        self.autoSend = false
    }
}

public enum BotDashboardDraftMode: String, Codable, Sendable, Equatable, Hashable {
    case append
    case replace
}

public struct BotDashboardStarterDraftResult: Codable, Sendable, Equatable, Hashable {
    public let draft: String
    public let mode: String
    public let preservedExistingDraft: Bool
    public let autoSend: Bool
    public let sent: Bool
    public let runCreated: Bool
    public let sideEffects: Int

    public init(
        draft: String,
        mode: String,
        preservedExistingDraft: Bool,
        autoSend: Bool = false,
        sent: Bool = false,
        runCreated: Bool = false,
        sideEffects: Int = 0
    ) {
        self.draft = draft
        self.mode = mode
        self.preservedExistingDraft = preservedExistingDraft
        self.autoSend = false
        self.sent = false
        self.runCreated = false
        self.sideEffects = sideEffects
        _ = autoSend
        _ = sent
        _ = runCreated
    }

    private enum CodingKeys: String, CodingKey {
        case draft
        case mode
        case preservedExistingDraft
        case autoSend
        case sent
        case runCreated
        case sideEffects
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.draft = try container.decodeIfPresent(String.self, forKey: .draft) ?? ""
        self.mode = try container.decodeIfPresent(String.self, forKey: .mode) ?? "insert"
        self.preservedExistingDraft = try container.decodeIfPresent(Bool.self, forKey: .preservedExistingDraft) ?? false
        self.autoSend = try container.decodeIfPresent(Bool.self, forKey: .autoSend) ?? false
        self.sent = try container.decodeIfPresent(Bool.self, forKey: .sent) ?? false
        self.runCreated = try container.decodeIfPresent(Bool.self, forKey: .runCreated) ?? false
        self.sideEffects = try container.decodeIfPresent(Int.self, forKey: .sideEffects) ?? 0
    }
}

public enum BotDashboardMilestoneStatus: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case planned
    case inProgress = "in_progress"
    case completed

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = BotDashboardMilestoneStatus(rawValue: normalized) ?? .planned
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotDashboardMilestoneStatus(rawOptional: raw)
    }

    public var labelKo: String {
        switch self {
        case .planned:
            return "예정"
        case .inProgress:
            return "진행 중"
        case .completed:
            return "봇 단계 완료"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .planned:
            return .idle
        case .inProgress:
            return .running
        case .completed:
            return .done
        }
    }
}

public struct BotDashboardMilestone: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let milestoneId: String
    public let title: String
    public let status: BotDashboardMilestoneStatus
    public let evidenceLinks: [BotDashboardEvidenceLink]
    public let codingComplete: Bool
    public let completionTruth: String

    public var id: String { milestoneId }

    public init(
        milestoneId: String,
        title: String,
        status: BotDashboardMilestoneStatus = .planned,
        evidenceLinks: [BotDashboardEvidenceLink] = [],
        codingComplete: Bool = false,
        completionTruth: String = "bot_milestone"
    ) {
        self.milestoneId = milestoneId
        self.title = title
        self.status = status
        self.evidenceLinks = evidenceLinks
        self.codingComplete = false
        self.completionTruth = completionTruth
        _ = codingComplete
    }

    private enum CodingKeys: String, CodingKey {
        case milestoneId
        case title
        case status
        case evidenceLinks
        case codingComplete
        case completionTruth
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.milestoneId = try container.decodeIfPresent(String.self, forKey: .milestoneId) ?? UUID().uuidString
        self.title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        self.status = try container.decodeIfPresent(BotDashboardMilestoneStatus.self, forKey: .status) ?? .planned
        self.evidenceLinks = try container.decodeIfPresent([BotDashboardEvidenceLink].self, forKey: .evidenceLinks) ?? []
        _ = try container.decodeIfPresent(Bool.self, forKey: .codingComplete)
        self.codingComplete = false
        self.completionTruth = try container.decodeIfPresent(String.self, forKey: .completionTruth) ?? "bot_milestone"
    }
}

public enum BotDashboardFreshness: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case fresh
    case stale
    case unknown

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = BotDashboardFreshness(rawValue: normalized) ?? .unknown
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotDashboardFreshness(rawOptional: raw)
    }

    public var labelKo: String {
        switch self {
        case .fresh:
            return "최신"
        case .stale:
            return "오래됨"
        case .unknown:
            return "미측정"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .fresh:
            return .done
        case .stale:
            return .needs
        case .unknown:
            return .idle
        }
    }
}

public enum BotDashboardMetricValueState: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case known
    case unknown

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = BotDashboardMetricValueState(rawValue: normalized) ?? .unknown
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotDashboardMetricValueState(rawOptional: raw)
    }
}

public struct BotDashboardMetric: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let metricId: String
    public let label: String
    public let value: Double?
    public let valueState: BotDashboardMetricValueState
    public let isZero: Bool
    public let unit: String
    public let updatedAt: Int64?
    public let staleAfterSec: Int
    public let freshness: BotDashboardFreshness
    public let stale: Bool
    public let diagnostic: String?

    public var id: String { metricId }

    public init(
        metricId: String,
        label: String,
        value: Double?,
        valueState: BotDashboardMetricValueState? = nil,
        isZero: Bool? = nil,
        unit: String = "",
        updatedAt: Int64? = nil,
        staleAfterSec: Int = 900,
        freshness: BotDashboardFreshness = .unknown,
        stale: Bool = false,
        diagnostic: String? = nil
    ) {
        self.metricId = metricId
        self.label = label
        self.value = value
        self.valueState = valueState ?? (value != nil ? .known : .unknown)
        self.isZero = isZero ?? (value == 0)
        self.unit = unit
        self.updatedAt = updatedAt
        self.staleAfterSec = staleAfterSec
        self.freshness = freshness
        self.stale = stale
        self.diagnostic = diagnostic
    }

    private enum CodingKeys: String, CodingKey {
        case metricId
        case label
        case value
        case valueState
        case isZero
        case unit
        case updatedAt
        case staleAfterSec
        case freshness
        case stale
        case diagnostic
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.metricId = try container.decodeIfPresent(String.self, forKey: .metricId) ?? UUID().uuidString
        self.label = try container.decodeIfPresent(String.self, forKey: .label) ?? self.metricId
        let decodedValue = try container.decodeIfPresent(Double.self, forKey: .value)
        self.value = decodedValue
        self.valueState = try container.decodeIfPresent(BotDashboardMetricValueState.self, forKey: .valueState)
            ?? (decodedValue != nil ? .known : .unknown)
        self.isZero = try container.decodeIfPresent(Bool.self, forKey: .isZero) ?? (decodedValue == 0)
        self.unit = try container.decodeIfPresent(String.self, forKey: .unit) ?? ""
        self.updatedAt = try container.decodeIfPresent(Int64.self, forKey: .updatedAt)
        self.staleAfterSec = try container.decodeIfPresent(Int.self, forKey: .staleAfterSec) ?? 900
        self.freshness = try container.decodeIfPresent(BotDashboardFreshness.self, forKey: .freshness) ?? .unknown
        self.stale = try container.decodeIfPresent(Bool.self, forKey: .stale) ?? (self.freshness == .stale)
        self.diagnostic = try container.decodeIfPresent(String.self, forKey: .diagnostic)
    }

    public var formattedValueKo: String {
        guard valueState == .known, let value, value.isFinite else {
            return "미측정"
        }
        let numberText: String
        if value.rounded() == value {
            numberText = Int(value).formatted()
        } else {
            numberText = value.formatted(.number.precision(.fractionLength(0...2)))
        }
        let trimmedUnit = unit.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmedUnit.isEmpty ? numberText : "\(numberText) \(trimmedUnit)"
    }
}

public enum BotDashboardDecisionStatus: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case open
    case resolved
    case dismissed

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = BotDashboardDecisionStatus(rawValue: normalized) ?? .open
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotDashboardDecisionStatus(rawOptional: raw)
    }

    public var labelKo: String {
        switch self {
        case .open:
            return "결정 필요"
        case .resolved:
            return "결정 완료"
        case .dismissed:
            return "보류·닫힘"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .open:
            return .needs
        case .resolved:
            return .done
        case .dismissed:
            return .idle
        }
    }
}

public struct BotDashboardDecisionItem: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let itemId: String
    public let title: String
    public let reason: String
    public let status: BotDashboardDecisionStatus
    public let evidenceLinks: [BotDashboardEvidenceLink]
    public let updatedAt: Int64?

    public var id: String { itemId }

    public init(
        itemId: String,
        title: String,
        reason: String = "",
        status: BotDashboardDecisionStatus = .open,
        evidenceLinks: [BotDashboardEvidenceLink] = [],
        updatedAt: Int64? = nil
    ) {
        self.itemId = itemId
        self.title = title
        self.reason = reason
        self.status = status
        self.evidenceLinks = evidenceLinks
        self.updatedAt = updatedAt
    }

    private enum CodingKeys: String, CodingKey {
        case itemId
        case title
        case reason
        case status
        case evidenceLinks
        case updatedAt
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.itemId = try container.decodeIfPresent(String.self, forKey: .itemId) ?? UUID().uuidString
        self.title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        self.reason = try container.decodeIfPresent(String.self, forKey: .reason) ?? ""
        self.status = try container.decodeIfPresent(BotDashboardDecisionStatus.self, forKey: .status) ?? .open
        self.evidenceLinks = try container.decodeIfPresent([BotDashboardEvidenceLink].self, forKey: .evidenceLinks) ?? []
        self.updatedAt = try container.decodeIfPresent(Int64.self, forKey: .updatedAt)
    }
}

public struct BotDashboardPreview: Codable, Sendable, Equatable, Hashable {
    public let previewSha256: String
    public let goal: String
    public let milestones: [BotDashboardMilestone]
    public let widgets: [String]
    public let staleAfterSec: Int
    public let starterQuestions: [BotDashboardStarterQuestion]
    public let generatedAt: Int64?
    public let previewOnly: Bool
    public let confirmed: Bool
    public let countsAsApproval: Bool

    public init(
        previewSha256: String,
        goal: String,
        milestones: [BotDashboardMilestone] = [],
        widgets: [String] = [],
        staleAfterSec: Int = 900,
        starterQuestions: [BotDashboardStarterQuestion] = [],
        generatedAt: Int64? = nil,
        previewOnly: Bool = true,
        confirmed: Bool = false,
        countsAsApproval: Bool = false
    ) {
        self.previewSha256 = previewSha256
        self.goal = goal
        self.milestones = milestones
        self.widgets = widgets
        self.staleAfterSec = staleAfterSec
        self.starterQuestions = starterQuestions
        self.generatedAt = generatedAt
        self.previewOnly = previewOnly
        self.confirmed = confirmed
        self.countsAsApproval = false
        _ = countsAsApproval
    }

    private enum CodingKeys: String, CodingKey {
        case previewSha256
        case goal
        case milestones
        case widgets
        case staleAfterSec
        case starterQuestions
        case generatedAt
        case previewOnly
        case confirmed
        case countsAsApproval
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.previewSha256 = try container.decodeIfPresent(String.self, forKey: .previewSha256) ?? ""
        self.goal = try container.decodeIfPresent(String.self, forKey: .goal) ?? ""
        self.milestones = try container.decodeIfPresent([BotDashboardMilestone].self, forKey: .milestones) ?? []
        self.widgets = try container.decodeIfPresent([String].self, forKey: .widgets) ?? []
        self.staleAfterSec = try container.decodeIfPresent(Int.self, forKey: .staleAfterSec) ?? 900
        self.starterQuestions = try container.decodeIfPresent([BotDashboardStarterQuestion].self, forKey: .starterQuestions) ?? []
        self.generatedAt = try container.decodeIfPresent(Int64.self, forKey: .generatedAt)
        self.previewOnly = try container.decodeIfPresent(Bool.self, forKey: .previewOnly) ?? true
        self.confirmed = try container.decodeIfPresent(Bool.self, forKey: .confirmed) ?? false
        _ = try container.decodeIfPresent(Bool.self, forKey: .countsAsApproval)
        self.countsAsApproval = false
    }
}

public struct BotDashboardConfirmedLayout: Codable, Sendable, Equatable, Hashable {
    public let layoutSha256: String
    public let version: Int
    public let goal: String
    public let milestones: [BotDashboardMilestone]
    public let widgets: [String]
    public let staleAfterSec: Int
    public let starterQuestions: [BotDashboardStarterQuestion]
    public let confirmedAt: Int64?
    public let confirmedBy: String?
    public let requestId: String?
    public let codingComplete: Bool
    public let completionTruth: String

    public init(
        layoutSha256: String,
        version: Int,
        goal: String,
        milestones: [BotDashboardMilestone] = [],
        widgets: [String] = [],
        staleAfterSec: Int = 900,
        starterQuestions: [BotDashboardStarterQuestion] = [],
        confirmedAt: Int64? = nil,
        confirmedBy: String? = nil,
        requestId: String? = nil,
        codingComplete: Bool = false,
        completionTruth: String = "bot_milestone"
    ) {
        self.layoutSha256 = layoutSha256
        self.version = version
        self.goal = goal
        self.milestones = milestones
        self.widgets = widgets
        self.staleAfterSec = staleAfterSec
        self.starterQuestions = starterQuestions
        self.confirmedAt = confirmedAt
        self.confirmedBy = confirmedBy
        self.requestId = requestId
        self.codingComplete = false
        self.completionTruth = completionTruth
        _ = codingComplete
    }

    private enum CodingKeys: String, CodingKey {
        case layoutSha256
        case version
        case goal
        case milestones
        case widgets
        case staleAfterSec
        case starterQuestions
        case confirmedAt
        case confirmedBy
        case requestId
        case codingComplete
        case completionTruth
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.layoutSha256 = try container.decodeIfPresent(String.self, forKey: .layoutSha256) ?? ""
        self.version = try container.decodeIfPresent(Int.self, forKey: .version) ?? 0
        self.goal = try container.decodeIfPresent(String.self, forKey: .goal) ?? ""
        self.milestones = try container.decodeIfPresent([BotDashboardMilestone].self, forKey: .milestones) ?? []
        self.widgets = try container.decodeIfPresent([String].self, forKey: .widgets) ?? []
        self.staleAfterSec = try container.decodeIfPresent(Int.self, forKey: .staleAfterSec) ?? 900
        self.starterQuestions = try container.decodeIfPresent([BotDashboardStarterQuestion].self, forKey: .starterQuestions) ?? []
        self.confirmedAt = try container.decodeIfPresent(Int64.self, forKey: .confirmedAt)
        self.confirmedBy = try container.decodeIfPresent(String.self, forKey: .confirmedBy)
        self.requestId = try container.decodeIfPresent(String.self, forKey: .requestId)
        _ = try container.decodeIfPresent(Bool.self, forKey: .codingComplete)
        self.codingComplete = false
        self.completionTruth = try container.decodeIfPresent(String.self, forKey: .completionTruth) ?? "bot_milestone"
    }
}

public struct BotDashboardSnapshot: Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let state: BotDashboardStateKind
    public let starterQuestions: [BotDashboardStarterQuestion]
    public let goal: String
    public let milestones: [BotDashboardMilestone]
    public let preview: BotDashboardPreview?
    public let confirmed: BotDashboardConfirmedLayout?
    public let confirmedVersion: Int
    public let confirmedAt: Int64?
    public let confirmedBy: String?
    public let metrics: [BotDashboardMetric]
    public let decisionItems: [BotDashboardDecisionItem]
    public let decisionsVersion: String?
    public let pendingApprovalsCount: Int
    public let staleAfterSec: Int
    public let lastDataUpdatedAt: Int64?
    public let freshness: BotDashboardFreshness
    public let stale: Bool
    public let codingComplete: Bool
    public let completionTruth: String
    public let deletedAt: Int64?
    public let revokedAt: Int64?
    public let canRestore: Bool

    public init(
        botId: String,
        state: BotDashboardStateKind = .empty,
        starterQuestions: [BotDashboardStarterQuestion] = [],
        goal: String = "",
        milestones: [BotDashboardMilestone] = [],
        preview: BotDashboardPreview? = nil,
        confirmed: BotDashboardConfirmedLayout? = nil,
        confirmedVersion: Int = 0,
        confirmedAt: Int64? = nil,
        confirmedBy: String? = nil,
        metrics: [BotDashboardMetric] = [],
        decisionItems: [BotDashboardDecisionItem] = [],
        decisionsVersion: String? = nil,
        pendingApprovalsCount: Int = 0,
        staleAfterSec: Int = 900,
        lastDataUpdatedAt: Int64? = nil,
        freshness: BotDashboardFreshness = .unknown,
        stale: Bool = false,
        codingComplete: Bool = false,
        completionTruth: String = "bot_milestone",
        deletedAt: Int64? = nil,
        revokedAt: Int64? = nil,
        canRestore: Bool = false
    ) {
        self.botId = botId
        self.state = state
        self.starterQuestions = starterQuestions
        self.goal = goal
        self.milestones = milestones
        self.preview = preview
        self.confirmed = confirmed
        self.confirmedVersion = confirmedVersion
        self.confirmedAt = confirmedAt
        self.confirmedBy = confirmedBy
        self.metrics = metrics
        self.decisionItems = decisionItems
        self.decisionsVersion = decisionsVersion
        self.pendingApprovalsCount = pendingApprovalsCount
        self.staleAfterSec = staleAfterSec
        self.lastDataUpdatedAt = lastDataUpdatedAt
        self.freshness = freshness
        self.stale = stale
        self.codingComplete = false
        self.completionTruth = completionTruth
        self.deletedAt = deletedAt
        self.revokedAt = revokedAt
        self.canRestore = canRestore
        _ = codingComplete
    }

    private enum CodingKeys: String, CodingKey {
        case botId
        case state
        case starterQuestions
        case goal
        case milestones
        case preview
        case confirmed
        case confirmedVersion
        case confirmedAt
        case confirmedBy
        case metrics
        case decisionItems
        case decisionsVersion
        case pendingApprovalsCount
        case staleAfterSec
        case lastDataUpdatedAt
        case freshness
        case stale
        case codingComplete
        case completionTruth
        case deletedAt
        case revokedAt
        case canRestore
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId) ?? ""
        self.state = try container.decodeIfPresent(BotDashboardStateKind.self, forKey: .state) ?? .empty
        self.starterQuestions = try container.decodeIfPresent([BotDashboardStarterQuestion].self, forKey: .starterQuestions) ?? []
        self.goal = try container.decodeIfPresent(String.self, forKey: .goal) ?? ""
        self.milestones = try container.decodeIfPresent([BotDashboardMilestone].self, forKey: .milestones) ?? []
        self.preview = try container.decodeIfPresent(BotDashboardPreview.self, forKey: .preview)
        self.confirmed = try container.decodeIfPresent(BotDashboardConfirmedLayout.self, forKey: .confirmed)
        self.confirmedVersion = try container.decodeIfPresent(Int.self, forKey: .confirmedVersion) ?? 0
        self.confirmedAt = try container.decodeIfPresent(Int64.self, forKey: .confirmedAt)
        self.confirmedBy = try container.decodeIfPresent(String.self, forKey: .confirmedBy)
        self.metrics = try container.decodeIfPresent([BotDashboardMetric].self, forKey: .metrics) ?? []
        self.decisionItems = try container.decodeIfPresent([BotDashboardDecisionItem].self, forKey: .decisionItems) ?? []
        self.decisionsVersion = try container.decodeIfPresent(String.self, forKey: .decisionsVersion)
        self.pendingApprovalsCount = try container.decodeIfPresent(Int.self, forKey: .pendingApprovalsCount) ?? 0
        self.staleAfterSec = try container.decodeIfPresent(Int.self, forKey: .staleAfterSec) ?? 900
        self.lastDataUpdatedAt = try container.decodeIfPresent(Int64.self, forKey: .lastDataUpdatedAt)
        self.freshness = try container.decodeIfPresent(BotDashboardFreshness.self, forKey: .freshness) ?? .unknown
        self.stale = try container.decodeIfPresent(Bool.self, forKey: .stale) ?? (self.freshness == .stale)
        _ = try container.decodeIfPresent(Bool.self, forKey: .codingComplete)
        self.codingComplete = false
        self.completionTruth = try container.decodeIfPresent(String.self, forKey: .completionTruth) ?? "bot_milestone"
        self.deletedAt = try container.decodeIfPresent(Int64.self, forKey: .deletedAt)
        self.revokedAt = try container.decodeIfPresent(Int64.self, forKey: .revokedAt)
        self.canRestore = try container.decodeIfPresent(Bool.self, forKey: .canRestore) ?? (self.state == .deleted)
    }

    public var effectiveGoal: String {
        if !goal.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return goal
        }
        if let confirmedGoal = confirmed?.goal, !confirmedGoal.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return confirmedGoal
        }
        return preview?.goal ?? ""
    }

    public var effectiveMilestones: [BotDashboardMilestone] {
        if !milestones.isEmpty {
            return milestones
        }
        if let confirmedMilestones = confirmed?.milestones, !confirmedMilestones.isEmpty {
            return confirmedMilestones
        }
        return preview?.milestones ?? []
    }
}

public struct BotDashboardConfirmMilestoneOverride: Codable, Sendable, Equatable, Hashable {
    public let milestoneId: String
    public let title: String?
    public let status: BotDashboardMilestoneStatus

    public init(milestoneId: String, title: String? = nil, status: BotDashboardMilestoneStatus) {
        self.milestoneId = milestoneId
        self.title = title
        self.status = status
    }
}

public struct BotDashboardConfirmInput: Codable, Sendable, Equatable, Hashable {
    public let confirm: Bool
    public let previewSha256: String
    public let requestId: String
    public let milestones: [BotDashboardConfirmMilestoneOverride]?

    public init(
        previewSha256: String,
        requestId: String = UUID().uuidString,
        milestones: [BotDashboardConfirmMilestoneOverride]? = nil
    ) {
        self.confirm = true
        self.previewSha256 = previewSha256
        self.requestId = requestId
        self.milestones = milestones
    }
}

public struct BotDashboardConfirmOutcome: Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let confirmed: BotDashboardConfirmedLayout?
    public let confirmedVersion: Int
    public let confirmedAt: Int64?
    public let requestId: String?
    public let idempotentReplay: Bool
    public let codingComplete: Bool

    public init(
        botId: String,
        confirmed: BotDashboardConfirmedLayout? = nil,
        confirmedVersion: Int,
        confirmedAt: Int64? = nil,
        requestId: String? = nil,
        idempotentReplay: Bool = false,
        codingComplete: Bool = false
    ) {
        self.botId = botId
        self.confirmed = confirmed
        self.confirmedVersion = confirmedVersion
        self.confirmedAt = confirmedAt
        self.requestId = requestId
        self.idempotentReplay = idempotentReplay
        self.codingComplete = false
        _ = codingComplete
    }

    private enum CodingKeys: String, CodingKey {
        case botId
        case confirmed
        case confirmedVersion
        case confirmedAt
        case requestId
        case idempotentReplay
        case codingComplete
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId) ?? ""
        self.confirmed = try container.decodeIfPresent(BotDashboardConfirmedLayout.self, forKey: .confirmed)
        self.confirmedVersion = try container.decodeIfPresent(Int.self, forKey: .confirmedVersion) ?? 0
        self.confirmedAt = try container.decodeIfPresent(Int64.self, forKey: .confirmedAt)
        self.requestId = try container.decodeIfPresent(String.self, forKey: .requestId)
        self.idempotentReplay = try container.decodeIfPresent(Bool.self, forKey: .idempotentReplay) ?? false
        _ = try container.decodeIfPresent(Bool.self, forKey: .codingComplete)
        self.codingComplete = false
    }
}

public struct BotToneFile: Codable, Sendable, Equatable, Hashable {
    public let fileName: String
    public let content: String
    public let sha256: String
    public let bytes: Int
    public let updatedAt: Int64

    public init(
        fileName: String,
        content: String,
        sha256: String = "",
        bytes: Int = 0,
        updatedAt: Int64 = 0
    ) {
        self.fileName = fileName
        self.content = content
        self.sha256 = sha256
        self.bytes = bytes
        self.updatedAt = updatedAt
    }

    private enum CodingKeys: String, CodingKey {
        case fileName
        case content
        case sha256
        case bytes
        case updatedAt
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.fileName = try container.decodeIfPresent(String.self, forKey: .fileName) ?? "tone.md"
        self.content = try container.decodeIfPresent(String.self, forKey: .content) ?? ""
        self.sha256 = try container.decodeIfPresent(String.self, forKey: .sha256) ?? ""
        self.bytes = try container.decodeIfPresent(Int.self, forKey: .bytes) ?? self.content.utf8.count
        self.updatedAt = try container.decodeIfPresent(Int64.self, forKey: .updatedAt) ?? 0
    }
}

public struct BotPageSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let pageId: String
    public let botId: String
    public let ownerId: String
    public let title: String
    public let sourceKind: String
    public let currentVersion: Int
    public let approvedVersion: Int?
    public let visibility: String
    public let allowedReaders: [String]
    public let compiledSha256: String
    public let compilerVersion: String
    public let expiresAt: Int64?
    public let revokedAt: Int64?
    public let createdAt: Int64
    public let updatedAt: Int64

    public var id: String { pageId }

    public var isRevoked: Bool { revokedAt != nil }

    public var sourceKindLabelKo: String {
        switch sourceKind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "markdown", "md":
            return "마크다운"
        case "html", "webpage", "report_html":
            return "HTML 문서"
        case "report":
            return "리포트"
        case "dashboard":
            return "대시보드"
        case "json", "data":
            return "구조화 데이터"
        case "deck", "slides":
            return "슬라이드"
        default:
            return sourceKind.isEmpty ? "문서" : sourceKind
        }
    }

    public init(
        pageId: String,
        botId: String,
        ownerId: String = "",
        title: String,
        sourceKind: String = "markdown",
        currentVersion: Int = 1,
        approvedVersion: Int? = nil,
        visibility: String = "owner_only",
        allowedReaders: [String] = [],
        compiledSha256: String = "",
        compilerVersion: String = "v1",
        expiresAt: Int64? = nil,
        revokedAt: Int64? = nil,
        createdAt: Int64 = 0,
        updatedAt: Int64 = 0
    ) {
        self.pageId = pageId
        self.botId = botId
        self.ownerId = ownerId
        self.title = title
        self.sourceKind = sourceKind
        self.currentVersion = currentVersion
        self.approvedVersion = approvedVersion
        self.visibility = visibility
        self.allowedReaders = allowedReaders
        self.compiledSha256 = compiledSha256
        self.compilerVersion = compilerVersion
        self.expiresAt = expiresAt
        self.revokedAt = revokedAt
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }

    private enum CodingKeys: String, CodingKey {
        case pageId
        case botId
        case ownerId
        case title
        case sourceKind
        case currentVersion
        case approvedVersion
        case visibility
        case allowedReaders
        case compiledSha256
        case compilerVersion
        case expiresAt
        case revokedAt
        case createdAt
        case updatedAt
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.pageId = try container.decodeIfPresent(String.self, forKey: .pageId) ?? UUID().uuidString
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId) ?? ""
        self.ownerId = try container.decodeIfPresent(String.self, forKey: .ownerId) ?? ""
        self.title = try container.decodeIfPresent(String.self, forKey: .title) ?? self.pageId
        self.sourceKind = try container.decodeIfPresent(String.self, forKey: .sourceKind) ?? "markdown"
        self.currentVersion = try container.decodeIfPresent(Int.self, forKey: .currentVersion) ?? 1
        self.approvedVersion = try container.decodeIfPresent(Int.self, forKey: .approvedVersion)
        self.visibility = try container.decodeIfPresent(String.self, forKey: .visibility) ?? "owner_only"
        self.allowedReaders = try container.decodeIfPresent([String].self, forKey: .allowedReaders) ?? []
        self.compiledSha256 = try container.decodeIfPresent(String.self, forKey: .compiledSha256) ?? ""
        self.compilerVersion = try container.decodeIfPresent(String.self, forKey: .compilerVersion) ?? "v1"
        self.expiresAt = try container.decodeIfPresent(Int64.self, forKey: .expiresAt)
        self.revokedAt = try container.decodeIfPresent(Int64.self, forKey: .revokedAt)
        self.createdAt = try container.decodeIfPresent(Int64.self, forKey: .createdAt) ?? 0
        self.updatedAt = try container.decodeIfPresent(Int64.self, forKey: .updatedAt) ?? 0
    }
}

public struct BotPageBundleSection: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let heading: String
    public let body: String

    public init(id: String? = nil, heading: String, body: String) {
        self.id = id ?? "\(heading):\(body.prefix(24))"
        self.heading = heading
        self.body = body
    }

    private enum CodingKeys: String, CodingKey {
        case id
        case heading
        case title
        case body
        case text
        case content
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let heading = try container.decodeIfPresent(String.self, forKey: .heading)
            ?? (try container.decodeIfPresent(String.self, forKey: .title))
            ?? ""
        let body = try container.decodeIfPresent(String.self, forKey: .body)
            ?? (try container.decodeIfPresent(String.self, forKey: .text))
            ?? (try container.decodeIfPresent(String.self, forKey: .content))
            ?? ""
        let decodedId = try container.decodeIfPresent(String.self, forKey: .id)
        self.id = decodedId ?? "\(heading):\(body.prefix(24))"
        self.heading = heading
        self.body = body
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encode(heading, forKey: .heading)
        try container.encode(body, forKey: .body)
    }
}

public enum BotHtmlPreviewNode: Codable, Sendable, Equatable, Hashable, Identifiable {
    case heading(level: Int, text: String)
    case paragraph(text: String)
    case quote(text: String)
    case code(text: String)
    case list(ordered: Bool, items: [String])
    case table(caption: String?, headers: [String], rows: [[String]])
    case divider

    public var id: String {
        switch self {
        case .heading(let level, let text): return "h\(level):\(text)"
        case .paragraph(let text): return "p:\(text)"
        case .quote(let text): return "q:\(text)"
        case .code(let text): return "c:\(text)"
        case .list(let ordered, let items): return "l:\(ordered):\(items.joined(separator: "|"))"
        case .table(let caption, let headers, let rows):
            return "t:\(caption ?? ""):\(headers.joined(separator: "|")):\(rows.count)"
        case .divider: return "hr"
        }
    }

    private enum CodingKeys: String, CodingKey {
        case kind
        case level
        case text
        case ordered
        case items
        case caption
        case headers
        case rows
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try container.decode(String.self, forKey: .kind)
        switch kind {
        case "heading":
            let level = try container.decode(Int.self, forKey: .level)
            let text = try container.decode(String.self, forKey: .text)
            self = .heading(level: level, text: text)
        case "paragraph":
            self = .paragraph(text: try container.decode(String.self, forKey: .text))
        case "quote":
            self = .quote(text: try container.decode(String.self, forKey: .text))
        case "code":
            self = .code(text: try container.decode(String.self, forKey: .text))
        case "list":
            self = .list(
                ordered: try container.decode(Bool.self, forKey: .ordered),
                items: try container.decode([String].self, forKey: .items)
            )
        case "table":
            self = .table(
                caption: try container.decodeIfPresent(String.self, forKey: .caption),
                headers: try container.decode([String].self, forKey: .headers),
                rows: try container.decode([[String]].self, forKey: .rows)
            )
        case "divider":
            self = .divider
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .kind,
                in: container,
                debugDescription: "Unsupported html preview node kind: \(kind)"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .heading(let level, let text):
            try container.encode("heading", forKey: .kind)
            try container.encode(level, forKey: .level)
            try container.encode(text, forKey: .text)
        case .paragraph(let text):
            try container.encode("paragraph", forKey: .kind)
            try container.encode(text, forKey: .text)
        case .quote(let text):
            try container.encode("quote", forKey: .kind)
            try container.encode(text, forKey: .text)
        case .code(let text):
            try container.encode("code", forKey: .kind)
            try container.encode(text, forKey: .text)
        case .list(let ordered, let items):
            try container.encode("list", forKey: .kind)
            try container.encode(ordered, forKey: .ordered)
            try container.encode(items, forKey: .items)
        case .table(let caption, let headers, let rows):
            try container.encode("table", forKey: .kind)
            try container.encodeIfPresent(caption, forKey: .caption)
            try container.encode(headers, forKey: .headers)
            try container.encode(rows, forKey: .rows)
        case .divider:
            try container.encode("divider", forKey: .kind)
        }
    }
}

public struct BotHtmlResultPreview: Codable, Sendable, Equatable, Hashable {
    public static let expectedSchema = "afdesk.html-preview/1"

    public let schema: String
    public let supported: Bool
    public let nodes: [BotHtmlPreviewNode]
    public let strippedCount: Int
    public let truncated: Bool
    public let unsupportedReason: String?

    public init(
        schema: String = expectedSchema,
        supported: Bool,
        nodes: [BotHtmlPreviewNode],
        strippedCount: Int = 0,
        truncated: Bool = false,
        unsupportedReason: String? = nil
    ) {
        self.schema = schema
        self.supported = supported
        self.nodes = nodes
        self.strippedCount = strippedCount
        self.truncated = truncated
        self.unsupportedReason = unsupportedReason
    }

    private enum CodingKeys: String, CodingKey {
        case schema
        case supported
        case nodes
        case strippedCount
        case truncated
        case unsupportedReason
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.schema = try container.decode(String.self, forKey: .schema)
        self.supported = try container.decode(Bool.self, forKey: .supported)
        self.nodes = try container.decode([BotHtmlPreviewNode].self, forKey: .nodes)
        self.strippedCount = try container.decodeIfPresent(Int.self, forKey: .strippedCount) ?? 0
        self.truncated = try container.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
        self.unsupportedReason = try container.decodeIfPresent(String.self, forKey: .unsupportedReason)
    }

    public var isValidSchema: Bool {
        schema == Self.expectedSchema
    }
}

public struct BotPageBundleContent: Codable, Sendable, Equatable, Hashable {
    public let pageId: String
    public let title: String
    public let sourceKind: String
    public let summary: String?
    public let bodyText: String
    public let rawContent: String?
    public let sections: [BotPageBundleSection]

    public init(
        pageId: String,
        title: String,
        sourceKind: String,
        summary: String? = nil,
        bodyText: String = "",
        rawContent: String? = nil,
        sections: [BotPageBundleSection] = []
    ) {
        self.pageId = pageId
        self.title = title
        self.sourceKind = sourceKind
        self.summary = summary
        self.bodyText = bodyText
        self.rawContent = rawContent
        self.sections = sections
    }

    private enum CodingKeys: String, CodingKey {
        case pageId
        case title
        case sourceKind
        case summary
        case markdown
        case html
        case htmlSource
        case text
        case body
        case content
        case sections
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.pageId = try container.decodeIfPresent(String.self, forKey: .pageId) ?? ""
        self.title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        self.sourceKind = try container.decodeIfPresent(String.self, forKey: .sourceKind) ?? "markdown"
        self.summary = try container.decodeIfPresent(String.self, forKey: .summary)
        let markdown = try container.decodeIfPresent(String.self, forKey: .markdown)
        let html = try container.decodeIfPresent(String.self, forKey: .html)
        let htmlSource = try container.decodeIfPresent(String.self, forKey: .htmlSource)
        let text = try container.decodeIfPresent(String.self, forKey: .text)
        let body = try container.decodeIfPresent(String.self, forKey: .body)
        let content = try container.decodeIfPresent(String.self, forKey: .content)
        self.rawContent = [htmlSource, content, html]
            .compactMap { $0 }
            .first
        self.bodyText = [markdown, text, body, content, html, htmlSource]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty } ?? ""
        self.sections = try container.decodeIfPresent([BotPageBundleSection].self, forKey: .sections) ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(pageId, forKey: .pageId)
        try container.encode(title, forKey: .title)
        try container.encode(sourceKind, forKey: .sourceKind)
        try container.encodeIfPresent(summary, forKey: .summary)
        try container.encode(bodyText, forKey: .body)
        try container.encodeIfPresent(rawContent, forKey: .content)
        try container.encode(sections, forKey: .sections)
    }
}

public struct BotPageBundleResponse: Codable, Sendable, Equatable, Hashable {
    public let page: BotPageSummary
    public let bundle: BotPageBundleContent
    public let htmlPreview: BotHtmlResultPreview?
    public var deadline: BotPageDeadline?

    private enum CodingKeys: String, CodingKey {
        case page
        case bundle
        case htmlPreview
    }

    public init(
        page: BotPageSummary,
        bundle: BotPageBundleContent,
        htmlPreview: BotHtmlResultPreview? = nil
    ) {
        self.page = page
        self.bundle = bundle
        self.htmlPreview = htmlPreview
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.page = try container.decode(BotPageSummary.self, forKey: .page)
        self.bundle = try container.decode(BotPageBundleContent.self, forKey: .bundle)
        if let decoded = try? container.decodeIfPresent(BotHtmlResultPreview.self, forKey: .htmlPreview),
           decoded.isValidSchema {
            self.htmlPreview = decoded
        } else {
            self.htmlPreview = nil
        }
    }
}

public enum BotMemoryProvenance: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case owner
    case verified
    case proposed
    case unverified

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        switch normalized {
        case "owner":
            self = .owner
        case "verified":
            self = .verified
        case "bot_proposed", "proposed":
            self = .proposed
        default:
            self = .unverified
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotMemoryProvenance(rawOptional: raw)
    }

    public var labelKo: String {
        switch self {
        case .owner:
            return "소유자 작성"
        case .verified:
            return "소유자 승인"
        case .proposed:
            return "봇 제안"
        case .unverified:
            return "미검증"
        }
    }
}

public enum BotMemoryNoteStatus: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case active
    case pending
    case proposed
    case quarantined
    case forgotten
    case expired
    case revoked
    case unknown

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        switch normalized {
        case "active":
            self = .active
        case "pending":
            self = .pending
        case "proposed":
            self = .proposed
        case "quarantined":
            self = .quarantined
        case "forgotten":
            self = .forgotten
        case "expired":
            self = .expired
        case "revoked":
            self = .revoked
        default:
            self = .unknown
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotMemoryNoteStatus(rawOptional: raw)
    }

    public var labelKo: String {
        switch self {
        case .active:
            return "활성"
        case .pending, .proposed:
            return "승인 대기"
        case .quarantined:
            return "격리됨"
        case .forgotten:
            return "철회·삭제됨"
        case .expired:
            return "만료됨"
        case .revoked:
            return "철회됨"
        case .unknown:
            return "알 수 없음"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .active:
            return .done
        case .pending, .proposed:
            return .needs
        case .quarantined, .forgotten, .revoked:
            return .refusal
        case .expired, .unknown:
            return .idle
        }
    }

    public var isPendingApproval: Bool {
        self == .pending || self == .proposed
    }

    public var canApprove: Bool {
        self == .pending || self == .proposed || self == .quarantined
    }

    public var canForget: Bool {
        self != .forgotten && self != .revoked
    }

    public var isInactive: Bool {
        self == .forgotten || self == .expired || self == .revoked || self == .unknown
    }
}

public struct BotMemoryNote: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let noteId: String
    public let rev: Int
    public let title: String
    public let body: String
    public let bodySha256: String
    public let provenance: BotMemoryProvenance
    public let status: BotMemoryNoteStatus
    public let sourceRunId: String?
    public let sourceTaint: Int
    public let sourceRef: String?
    public let scopeRef: String?
    public let pinned: Bool
    public let priority: Int
    public let expiresAt: Int64?
    public let createdAt: Int64
    public let updatedAt: Int64
    public let expiryNoticeEmitted: Bool

    public var id: String { noteId }

    public init(
        botId: String,
        noteId: String,
        rev: Int = 1,
        title: String,
        body: String,
        bodySha256: String = "",
        provenance: BotMemoryProvenance = .owner,
        status: BotMemoryNoteStatus = .active,
        sourceRunId: String? = nil,
        sourceTaint: Int = 0,
        sourceRef: String? = nil,
        scopeRef: String? = nil,
        pinned: Bool = false,
        priority: Int = 0,
        expiresAt: Int64? = nil,
        createdAt: Int64 = 0,
        updatedAt: Int64 = 0,
        expiryNoticeEmitted: Bool = false
    ) {
        self.botId = botId
        self.noteId = noteId
        self.rev = rev
        self.title = title
        self.body = body
        self.bodySha256 = bodySha256
        self.provenance = provenance
        self.status = status
        self.sourceRunId = sourceRunId
        self.sourceTaint = sourceTaint
        self.sourceRef = sourceRef
        self.scopeRef = scopeRef
        self.pinned = pinned
        self.priority = priority
        self.expiresAt = expiresAt
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.expiryNoticeEmitted = expiryNoticeEmitted
    }

    private enum CodingKeys: String, CodingKey {
        case botId
        case noteId
        case rev
        case title
        case body
        case bodySha256
        case provenance
        case status
        case sourceRunId
        case sourceTaint
        case sourceRef
        case scopeRef
        case pinned
        case priority
        case expiresAt
        case createdAt
        case updatedAt
        case expiryNoticeEmitted
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId) ?? ""
        self.noteId = try container.decodeIfPresent(String.self, forKey: .noteId) ?? UUID().uuidString
        self.rev = try container.decodeIfPresent(Int.self, forKey: .rev) ?? 1
        self.title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        self.body = try container.decodeIfPresent(String.self, forKey: .body) ?? ""
        self.bodySha256 = try container.decodeIfPresent(String.self, forKey: .bodySha256) ?? ""
        self.provenance = try container.decodeIfPresent(BotMemoryProvenance.self, forKey: .provenance) ?? .unverified
        self.status = try container.decodeIfPresent(BotMemoryNoteStatus.self, forKey: .status) ?? .unknown
        self.sourceRunId = try container.decodeIfPresent(String.self, forKey: .sourceRunId)
        self.sourceTaint = try container.decodeIfPresent(Int.self, forKey: .sourceTaint) ?? 0
        self.sourceRef = try container.decodeIfPresent(String.self, forKey: .sourceRef)
        self.scopeRef = try container.decodeIfPresent(String.self, forKey: .scopeRef)
        self.pinned = try container.decodeIfPresent(Bool.self, forKey: .pinned) ?? false
        self.priority = try container.decodeIfPresent(Int.self, forKey: .priority) ?? 0
        self.expiresAt = try container.decodeIfPresent(Int64.self, forKey: .expiresAt)
        self.createdAt = try container.decodeIfPresent(Int64.self, forKey: .createdAt) ?? 0
        self.updatedAt = try container.decodeIfPresent(Int64.self, forKey: .updatedAt) ?? 0
        self.expiryNoticeEmitted = try container.decodeIfPresent(Bool.self, forKey: .expiryNoticeEmitted) ?? false
    }

    public func effectiveStatus(at nowMillis: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) -> BotMemoryNoteStatus {
        if status == .active, let expiresAt, expiresAt <= nowMillis {
            return .expired
        }
        return status
    }
}

public struct BotMemoryPackNote: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let noteId: String
    public let rev: Int
    public let title: String
    public let body: String
    public let bodySha256: String
    public let provenance: BotMemoryProvenance
    public let sourceRef: String?
    public let scopeRef: String?
    public let pinned: Bool
    public let priority: Int
    public let updatedAt: Int64
    public let byteLength: Int

    public var id: String { noteId }

    public init(
        noteId: String,
        rev: Int = 1,
        title: String,
        body: String,
        bodySha256: String = "",
        provenance: BotMemoryProvenance = .owner,
        sourceRef: String? = nil,
        scopeRef: String? = nil,
        pinned: Bool = false,
        priority: Int = 0,
        updatedAt: Int64 = 0,
        byteLength: Int = 0
    ) {
        self.noteId = noteId
        self.rev = rev
        self.title = title
        self.body = body
        self.bodySha256 = bodySha256
        self.provenance = provenance
        self.sourceRef = sourceRef
        self.scopeRef = scopeRef
        self.pinned = pinned
        self.priority = priority
        self.updatedAt = updatedAt
        self.byteLength = byteLength
    }

    private enum CodingKeys: String, CodingKey {
        case noteId
        case rev
        case title
        case body
        case bodySha256
        case provenance
        case sourceRef
        case scopeRef
        case pinned
        case priority
        case updatedAt
        case byteLength
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.noteId = try container.decodeIfPresent(String.self, forKey: .noteId) ?? UUID().uuidString
        self.rev = try container.decodeIfPresent(Int.self, forKey: .rev) ?? 1
        self.title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        self.body = try container.decodeIfPresent(String.self, forKey: .body) ?? ""
        self.bodySha256 = try container.decodeIfPresent(String.self, forKey: .bodySha256) ?? ""
        self.provenance = try container.decodeIfPresent(BotMemoryProvenance.self, forKey: .provenance) ?? .owner
        self.sourceRef = try container.decodeIfPresent(String.self, forKey: .sourceRef)
        self.scopeRef = try container.decodeIfPresent(String.self, forKey: .scopeRef)
        self.pinned = try container.decodeIfPresent(Bool.self, forKey: .pinned) ?? false
        self.priority = try container.decodeIfPresent(Int.self, forKey: .priority) ?? 0
        self.updatedAt = try container.decodeIfPresent(Int64.self, forKey: .updatedAt) ?? 0
        self.byteLength = try container.decodeIfPresent(Int.self, forKey: .byteLength) ?? 0
    }
}

public struct BotMemoryPackSnapshot: Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let generatedAt: Int64
    public let memoryGeneration: Int
    public let notes: [BotMemoryPackNote]
    public let renderedText: String
    public let totalBytes: Int
    public let estimatedTokens: Int
    public let memoryTokenCap: Int?
    public let memoryPackSha256: String
    public let renderedSha256: String
    public let skippedNoteIds: [String]

    public init(
        botId: String,
        generatedAt: Int64 = 0,
        memoryGeneration: Int = 0,
        notes: [BotMemoryPackNote] = [],
        renderedText: String = "",
        totalBytes: Int = 0,
        estimatedTokens: Int = 0,
        memoryTokenCap: Int? = nil,
        memoryPackSha256: String = "",
        renderedSha256: String = "",
        skippedNoteIds: [String] = []
    ) {
        self.botId = botId
        self.generatedAt = generatedAt
        self.memoryGeneration = memoryGeneration
        self.notes = notes
        self.renderedText = renderedText
        self.totalBytes = totalBytes
        self.estimatedTokens = estimatedTokens
        self.memoryTokenCap = memoryTokenCap
        self.memoryPackSha256 = memoryPackSha256
        self.renderedSha256 = renderedSha256
        self.skippedNoteIds = skippedNoteIds
    }

    private enum CodingKeys: String, CodingKey {
        case botId
        case generatedAt
        case memoryGeneration
        case notes
        case renderedText
        case totalBytes
        case estimatedTokens
        case memoryTokenCap
        case memoryPackSha256
        case renderedSha256
        case skippedNoteIds
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId) ?? ""
        self.generatedAt = try container.decodeIfPresent(Int64.self, forKey: .generatedAt) ?? 0
        self.memoryGeneration = try container.decodeIfPresent(Int.self, forKey: .memoryGeneration) ?? 0
        self.notes = try container.decodeIfPresent([BotMemoryPackNote].self, forKey: .notes) ?? []
        self.renderedText = try container.decodeIfPresent(String.self, forKey: .renderedText) ?? ""
        self.totalBytes = try container.decodeIfPresent(Int.self, forKey: .totalBytes) ?? 0
        self.estimatedTokens = try container.decodeIfPresent(Int.self, forKey: .estimatedTokens) ?? 0
        self.memoryTokenCap = try container.decodeIfPresent(Int.self, forKey: .memoryTokenCap)
        self.memoryPackSha256 = try container.decodeIfPresent(String.self, forKey: .memoryPackSha256) ?? ""
        self.renderedSha256 = try container.decodeIfPresent(String.self, forKey: .renderedSha256) ?? ""
        self.skippedNoteIds = try container.decodeIfPresent([String].self, forKey: .skippedNoteIds) ?? []
    }
}

public struct BotMemoryCreateInput: Sendable, Equatable, Hashable {
    public let title: String
    public let body: String
    public let pinned: Bool
    public let priority: Int
    public let sourceRef: String?
    public let scopeRef: String?

    public init(
        title: String,
        body: String,
        pinned: Bool = false,
        priority: Int = 0,
        sourceRef: String? = nil,
        scopeRef: String? = nil
    ) {
        self.title = title
        self.body = body
        self.pinned = pinned
        self.priority = priority
        self.sourceRef = sourceRef
        self.scopeRef = scopeRef
    }
}

public struct BotMemoryUpdateInput: Sendable, Equatable, Hashable {
    public let expectedRev: Int
    public let title: String
    public let body: String
    public let pinned: Bool
    public let priority: Int
    public let sourceRef: String?
    public let scopeRef: String?
    public let expiresAt: Int64?

    public init(
        expectedRev: Int,
        title: String,
        body: String,
        pinned: Bool = false,
        priority: Int = 0,
        sourceRef: String? = nil,
        scopeRef: String? = nil,
        expiresAt: Int64? = nil
    ) {
        self.expiresAt = expiresAt
        self.expectedRev = expectedRev
        self.title = title
        self.body = body
        self.pinned = pinned
        self.priority = priority
        self.sourceRef = sourceRef
        self.scopeRef = scopeRef
    }
}

public struct BotMemoryNoteEdit: Sendable, Equatable {
    public var title: String
    public var body: String
    public var pinned: Bool
    public private(set) var base: BotMemoryNote

    public init(note: BotMemoryNote) {
        title = note.title
        body = note.body
        pinned = note.pinned
        base = note
    }

    public mutating func acceptLatest(_ note: BotMemoryNote) {
        guard note.botId == base.botId, note.noteId == base.noteId else { return }
        base = note
    }

    public var isComplete: Bool {
        [title, body].allSatisfy { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    }

    public var input: BotMemoryUpdateInput {
        BotMemoryUpdateInput(
            expectedRev: base.rev,
            title: title,
            body: body,
            pinned: pinned,
            priority: base.priority,
            sourceRef: base.sourceRef,
            scopeRef: base.scopeRef,
            expiresAt: base.expiresAt
        )
    }

    public func target(in notes: [BotMemoryNote], botId: String?) -> BotMemoryEditTarget {
        guard base.botId == botId,
              let latest = notes.first(where: { $0.noteId == base.noteId }),
              latest.effectiveStatus() == .active else { return .gone }
        return latest.rev == base.rev ? .current : .changed(latest)
    }
}

public enum BotMemoryEditTarget: Sendable, Equatable {
    case current
    case changed(BotMemoryNote)
    case gone

    public var blockedMessageKo: String? {
        switch self {
        case .current: nil
        case .changed: "다른 곳에서 바뀐 최신 내용을 먼저 확인해 주세요."
        case .gone: "이 기억은 철회되었거나 만료되어 수정할 수 없습니다."
        }
    }
}

public struct BotMemoryApproveInput: Sendable, Equatable, Hashable {
    public let expectedRev: Int
    public let expectedBodySha256: String
    public let editedTitle: String?
    public let editedBody: String?
    public let pinned: Bool
    public let priority: Int
    public let scopeRef: String?

    public init(
        expectedRev: Int,
        expectedBodySha256: String,
        editedTitle: String? = nil,
        editedBody: String? = nil,
        pinned: Bool = false,
        priority: Int = 0,
        scopeRef: String? = nil
    ) {
        self.expectedRev = expectedRev
        self.expectedBodySha256 = expectedBodySha256
        self.editedTitle = editedTitle
        self.editedBody = editedBody
        self.pinned = pinned
        self.priority = priority
        self.scopeRef = scopeRef
    }
}

public struct BotMemoryGraphEdge: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let scopeLabel: String
    public let sourceLabel: String
    public let targetTitle: String
    public let injectionStateLabel: String
    public let tone: StatusTone

    public init(
        id: String,
        scopeLabel: String,
        sourceLabel: String,
        targetTitle: String,
        injectionStateLabel: String,
        tone: StatusTone
    ) {
        self.id = id
        self.scopeLabel = scopeLabel
        self.sourceLabel = sourceLabel
        self.targetTitle = targetTitle
        self.injectionStateLabel = injectionStateLabel
        self.tone = tone
    }
}

public struct BotMemoryGraphSummary: Sendable, Equatable, Hashable {
    public let activeBotNoteCount: Int
    public let proposedBotNoteCount: Int
    public let quarantinedBotNoteCount: Int
    public let inactiveBotNoteCount: Int
    public let injectedPackNoteCount: Int
    public let skippedPackNoteCount: Int
    public let distinctScopes: [String]
    public let globalApprovedCount: Int
    public let auditEntryCount: Int
    public let edges: [BotMemoryGraphEdge]

    public static func build(
        botId: String,
        notes: [BotMemoryNote],
        pack: BotMemoryPackSnapshot?,
        globalMemories: [RecallMemory],
        auditEntries: [RecallAuditEntry],
        nowMillis: Int64 = Int64(Date().timeIntervalSince1970 * 1000)
    ) -> BotMemoryGraphSummary {
        let injectedIds = Set(pack?.notes.map(\.noteId) ?? [])
        let skippedIds = Set(pack?.skippedNoteIds ?? [])
        var scopes: [String] = []
        var seenScopes: Set<String> = []
        var edges: [BotMemoryGraphEdge] = []

        for note in notes {
            let scopeLabel: String
            if let ref = note.scopeRef?.trimmingCharacters(in: .whitespacesAndNewlines), !ref.isEmpty {
                scopeLabel = "범위 · \(ref)"
            } else {
                scopeLabel = "봇 전용"
            }
            if seenScopes.insert(scopeLabel).inserted {
                scopes.append(scopeLabel)
            }
            let sourceLabel: String
            if let source = note.sourceRef?.trimmingCharacters(in: .whitespacesAndNewlines), !source.isEmpty {
                sourceLabel = source
            } else if let runId = note.sourceRunId?.trimmingCharacters(in: .whitespacesAndNewlines), !runId.isEmpty {
                sourceLabel = "실행 \(runId)"
            } else {
                sourceLabel = note.provenance.labelKo
            }
            let resolvedStatus = note.effectiveStatus(at: nowMillis)
            let injectionLabel: String
            let tone: StatusTone
            if resolvedStatus == .quarantined {
                injectionLabel = "격리됨(주입 차단)"
                tone = .refusal
            } else if resolvedStatus == .expired {
                injectionLabel = "만료됨(주입 차단)"
                tone = .idle
            } else if resolvedStatus == .unknown {
                injectionLabel = "상태 미확인(미주입)"
                tone = .idle
            } else if resolvedStatus.isInactive {
                injectionLabel = "철회·비활성(주입 차단)"
                tone = .refusal
            } else if resolvedStatus.isPendingApproval {
                injectionLabel = "승인 대기(미주입)"
                tone = .needs
            } else if injectedIds.contains(note.noteId) {
                injectionLabel = "팩 주입 포함"
                tone = .done
            } else if skippedIds.contains(note.noteId) {
                injectionLabel = "중복·예산·범위로 제외"
                tone = .idle
            } else {
                injectionLabel = "활성 저장"
                tone = .idle
            }
            edges.append(
                BotMemoryGraphEdge(
                    id: "bot:\(note.noteId)",
                    scopeLabel: scopeLabel,
                    sourceLabel: sourceLabel,
                    targetTitle: note.title.isEmpty ? note.noteId : note.title,
                    injectionStateLabel: injectionLabel,
                    tone: tone
                )
            )
        }

        for global in globalMemories {
            let scopeLabel = global.visibilityLabelKo
            if seenScopes.insert(scopeLabel).inserted {
                scopes.append(scopeLabel)
            }
            let isRevoked = !global.isActive
            let sourceSessionLabel = UserFacingCopy.isOpaqueIdentifier(global.sourceSessionId)
                ? "연결된 대화"
                : "세션 \(global.sourceSessionId)"
            let memoryTitle = UserFacingCopy.isOpaqueIdentifier(global.memoryId)
                ? "승인된 기억"
                : "기억 \(global.memoryId)"
            edges.append(
                BotMemoryGraphEdge(
                    id: "global:\(global.memoryId)",
                    scopeLabel: scopeLabel,
                    sourceLabel: sourceSessionLabel,
                    targetTitle: memoryTitle,
                    injectionStateLabel: isRevoked ? "철회됨(재주입 차단)" : "승인 지속 기억",
                    tone: isRevoked ? .refusal : .done
                )
            )
        }

        return BotMemoryGraphSummary(
            activeBotNoteCount: notes.filter { $0.effectiveStatus(at: nowMillis) == .active }.count,
            proposedBotNoteCount: notes.filter { $0.effectiveStatus(at: nowMillis).isPendingApproval }.count,
            quarantinedBotNoteCount: notes.filter { $0.effectiveStatus(at: nowMillis) == .quarantined }.count,
            inactiveBotNoteCount: notes.filter { $0.effectiveStatus(at: nowMillis).isInactive }.count,
            injectedPackNoteCount: pack?.notes.count ?? 0,
            skippedPackNoteCount: pack?.skippedNoteIds.count ?? 0,
            distinctScopes: scopes,
            globalApprovedCount: globalMemories.filter(\.isActive).count,
            auditEntryCount: auditEntries.count,
            edges: edges
        )
    }
}

public enum BotDashboardMemoryPolicy {
    public static let codingCompletionBoundaryNoticeKo = "봇 대시보드 단계 완료는 코딩 작업의 완료 판정이 아니며 별도로 추적됩니다."
    public static let previewNotApprovalNoticeKo = "미리보기 표시 상태는 실행 승인이 아닙니다. 소유자가 확정해야 저장됩니다."
    public static let toneNextTurnNoticeKo = "저장한 말투는 다음 새 턴의 실제 입력부터 적용됩니다."
    public static let toneMobileRestrictionKo = "말투 파일은 데스크톱 소유자 또는 SSH 연결에서만 바꿀 수 있습니다."
    public static let backupRestoreBoundaryNoticeKo = "전체 백업 복원은 보안상 데스크톱 로컬 소유자 세션에서만 실행할 수 있습니다. 철회된 기억은 복원이나 캐시 재구성 뒤에도 소유자 승인 없이 다시 주입되지 않습니다."

    public static func canMutate(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        isConnected: Bool
    ) -> Bool {
        isConnected
            && scope == .standard
            && !estopActive
            && hostMode != .bootHold
            && hostMode != .quarantine
            && hostMode != .adopting
    }

    public static func mutationDisabledReasonKo(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        isConnected: Bool
    ) -> String? {
        if !isConnected {
            return "Nara에 연결되어 있지 않아 조회만 가능합니다."
        }
        if estopActive {
            return "전체 정지 상태에서는 변경할 수 없습니다."
        }
        if hostMode == .bootHold || hostMode == .quarantine || hostMode == .adopting {
            return "호스트 점검·잠금 중에는 변경할 수 없습니다."
        }
        if scope == .readonly || scope == nil {
            return "보기 전용 연결에서는 변경할 수 없습니다. 표준 권한 기기에서 변경해 주세요."
        }
        return nil
    }

    public static func userFacingError(_ error: Error) -> String {
        if let domainError = error as? DomainError {
            switch domainError {
            case .unauthorized:
                return "기기 권한이 철회되었거나 만료되었습니다. 다시 연결한 뒤 확인하세요."
            case .actionForbiddenOnMobile:
                return "보기 전용 연결에서는 변경할 수 없습니다."
            case .serverRefused(let code, let message):
                let lowered = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                switch lowered {
                case "mobile_readonly", "readonly_scope", "forbidden":
                    return "보기 전용 연결 또는 권한 부족으로 변경이 거절되었습니다."
                case "owner_confirmation_required", "local_confirmation_required":
                    return "소유자 확인 권한이 필요한 작업입니다."
                case "dashboard_revoked":
                    return "대시보드 접근이 철회되어 열거나 변경할 수 없습니다."
                case "dashboard_deleted":
                    return "삭제된 대시보드입니다. 먼저 복원한 뒤 변경해 주세요."
                case "page_revoked":
                    return "철회된 문서입니다. 재접근이 거절되었습니다."
                case "page_expired":
                    return "만료된 문서입니다. 더 이상 열 수 없습니다."
                case "preview_sha_mismatch", "preview_required", "request_id_conflict":
                    return "대시보드 미리보기 상태가 바뀌었습니다. 최신 상태를 다시 불러온 뒤 확정해 주세요."
                case "draft_replace_requires_explicit_confirm":
                    return "작성 중인 초안을 덮어쓰려면 명시적 확인이 필요합니다."
                case "note_forgotten", "invalid_note_status":
                    return "이미 철회되었거나 바꿀 수 없는 기억입니다."
                case "memory_revision_conflict", "revision_conflict", "stale_revision", "conflict", "http_409":
                    return "다른 기기나 턴에서 먼저 변경되었습니다. 최신 목록을 다시 불러와 확인해 주세요."
                default:
                    return UserFacingCopy.refusalMessageKo(code: code, fallback: message)
                }
            case .transportFailure:
                return "서버에 연결할 수 없습니다. 네트워크 상태를 확인한 뒤 다시 시도해 주세요."
            default:
                return domainError.userFacingMessageKo
            }
        }
        return UserFacingCopy.errorMessageKo(error)
    }

    public static func isMemoryConflict(_ error: Error) -> Bool {
        guard case DomainError.serverRefused(let code, _) = error else { return false }
        return ["memory_revision_conflict", "note_forgotten", "invalid_note_status"].contains(code)
    }

    public static func isRevokedError(_ error: Error) -> Bool {
        guard case DomainError.serverRefused(let code, _) = error else { return false }
        let lowered = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return lowered == "dashboard_revoked" || lowered == "page_revoked" || lowered == "page_expired"
    }
}

public protocol BotDashboardMemoryClientProtocol: Sendable {
    func fetchDashboard(botId: String) async throws -> BotDashboardSnapshot
    func applyStarterDraft(
        botId: String,
        questionId: String?,
        prompt: String?,
        currentDraft: String,
        mode: BotDashboardDraftMode,
        explicitReplace: Bool
    ) async throws -> BotDashboardStarterDraftResult
    func previewDashboard(
        botId: String,
        goal: String,
        milestones: [BotDashboardMilestone]
    ) async throws -> BotDashboardPreview
    func confirmDashboard(
        botId: String,
        input: BotDashboardConfirmInput
    ) async throws -> BotDashboardConfirmOutcome
    func updateDecisions(
        botId: String,
        items: [BotDashboardDecisionItem],
        expectedVersion: String?
    ) async throws -> [BotDashboardDecisionItem]
    func deleteDashboard(botId: String) async throws -> BotDashboardSnapshot
    func restoreDashboard(botId: String) async throws -> BotDashboardSnapshot
    func revokeDashboard(botId: String) async throws
    func fetchTone(botId: String) async throws -> BotToneFile?
    func listPages(botId: String) async throws -> [BotPageSummary]
    func fetchPageBundle(botId: String, pageId: String) async throws -> BotPageBundleResponse
    func revokePage(botId: String, pageId: String) async throws
    func listMemoryNotes(botId: String, includeInactive: Bool) async throws -> [BotMemoryNote]
    func fetchMemoryPack(botId: String, scopeRef: String?) async throws -> BotMemoryPackSnapshot
    func createMemoryNote(botId: String, input: BotMemoryCreateInput) async throws -> BotMemoryNote
    func updateMemoryNote(botId: String, noteId: String, input: BotMemoryUpdateInput) async throws -> BotMemoryNote
    func approveMemoryProposal(botId: String, noteId: String, input: BotMemoryApproveInput) async throws -> BotMemoryNote
    func forgetMemoryNote(botId: String, noteId: String, expectedRev: Int) async throws
}
