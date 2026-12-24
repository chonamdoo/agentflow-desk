import Darwin
import Foundation

public enum HealthStudioConstants {
    public static let maxHillClimbRounds = 3
    public static let defaultWindowDays = 7
    public static let defaultListLimit = 50
    public static let maxIncidentTextBytes = 32 * 1024
    public static let maxGitRefLength = 64
    public static let defaultBaselineRef = "HEAD~1"
    public static let defaultTargetRef = "main"
}

public enum HealthWindowDays: Int, CaseIterable, Sendable, Equatable, Hashable, Identifiable {
    case seven = 7
    case fourteen = 14
    case thirty = 30
    case ninety = 90

    public var id: Int { rawValue }

    public var labelKo: String {
        "\(rawValue)일"
    }

    public var accessibilityId: String {
        "health-studio-window-\(rawValue)d"
    }
}

public enum HealthStudioTab: String, CaseIterable, Sendable, Equatable, Hashable, Identifiable {
    case botHealth = "bot-health"
    case oncallRepro = "oncall-repro"
    case hillClimb = "hill-climb"

    public var id: String { rawValue }

    public var labelKo: String {
        switch self {
        case .botHealth: return "봇·스킬 상태"
        case .oncallRepro: return "문제 재현"
        case .hillClimb: return "스킬 자동 개선"
        }
    }

    public var accessibilityId: String {
        "health-studio-tab-\(rawValue)"
    }
}

public enum BotHealthStatus: String, CaseIterable, Sendable, Equatable, Hashable {
    case healthy
    case degraded
    case failing
    case idle

    public var labelKo: String {
        switch self {
        case .healthy: return "정상"
        case .degraded: return "주의"
        case .failing: return "실패"
        case .idle: return "쉬는 중"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .healthy: return .done
        case .degraded: return .needs
        case .failing: return .failed
        case .idle: return .idle
        }
    }
}

public enum BotHealthFilter: String, CaseIterable, Sendable, Equatable, Hashable, Identifiable {
    case all
    case healthy
    case degraded
    case failing
    case idle

    public var id: String { rawValue }

    public var labelKo: String {
        switch self {
        case .all: return "전체"
        case .healthy: return "정상"
        case .degraded: return "주의"
        case .failing: return "실패"
        case .idle: return "쉬는 중"
        }
    }

    public func matches(_ status: BotHealthStatus) -> Bool {
        switch self {
        case .all: return true
        case .healthy: return status == .healthy
        case .degraded: return status == .degraded
        case .failing: return status == .failing
        case .idle: return status == .idle
        }
    }
}

public struct BotHealthEntry: Sendable, Equatable, Identifiable {
    public let botId: String
    public let slug: String
    public let displayName: String
    public let state: String
    public let pinnedSkillCount: Int
    public let totalAssistantMessages: Int
    public let doneCount: Int
    public let failedCount: Int
    public let openCount: Int
    public let successRate: Double?
    public let usageTurns: Int
    public let inputTokens: Int
    public let cacheReadTokens: Int
    public let cacheWriteTokens: Int
    public let cacheHitRatio: Double?
    public let estimatedCostUsd: Double
    public let healthStatus: BotHealthStatus

    public var id: String { botId }

    public var hasFailureSignal: Bool {
        healthStatus == .failing || healthStatus == .degraded || failedCount > 0 || openCount > 0
    }

    public init(
        botId: String,
        slug: String,
        displayName: String,
        state: String,
        pinnedSkillCount: Int,
        totalAssistantMessages: Int,
        doneCount: Int,
        failedCount: Int,
        openCount: Int,
        successRate: Double?,
        usageTurns: Int,
        inputTokens: Int,
        cacheReadTokens: Int,
        cacheWriteTokens: Int,
        cacheHitRatio: Double?,
        estimatedCostUsd: Double,
        healthStatus: BotHealthStatus
    ) {
        self.botId = botId
        self.slug = slug
        self.displayName = displayName
        self.state = state
        self.pinnedSkillCount = pinnedSkillCount
        self.totalAssistantMessages = totalAssistantMessages
        self.doneCount = doneCount
        self.failedCount = failedCount
        self.openCount = openCount
        self.successRate = successRate
        self.usageTurns = usageTurns
        self.inputTokens = inputTokens
        self.cacheReadTokens = cacheReadTokens
        self.cacheWriteTokens = cacheWriteTokens
        self.cacheHitRatio = cacheHitRatio
        self.estimatedCostUsd = estimatedCostUsd
        self.healthStatus = healthStatus
    }
}

public struct SkillHealthEntry: Sendable, Equatable, Identifiable {
    public let skillId: String
    public let pinnedBotCount: Int
    public let bundledPresent: Bool
    public let activeBots: [String]
    public let healthyBots: Int
    public let failingBots: Int

    public var id: String { skillId }

    public var statusTone: StatusTone {
        if failingBots > 0 { return .failed }
        if !bundledPresent { return .needs }
        return .done
    }

    public var statusLabelKo: String {
        if failingBots > 0 { return "실패 \(failingBots)" }
        return bundledPresent ? "안정" : "확인 필요"
    }

    public init(
        skillId: String,
        pinnedBotCount: Int,
        bundledPresent: Bool,
        activeBots: [String],
        healthyBots: Int,
        failingBots: Int
    ) {
        self.skillId = skillId
        self.pinnedBotCount = pinnedBotCount
        self.bundledPresent = bundledPresent
        self.activeBots = activeBots
        self.healthyBots = healthyBots
        self.failingBots = failingBots
    }
}

public struct BotSkillHealthTotals: Sendable, Equatable {
    public let windowDays: Int
    public let totalBots: Int
    public let healthyBots: Int
    public let degradedBots: Int
    public let failingBots: Int
    public let idleBots: Int
    public let totalPinnedSkills: Int
    public let openOrphanedMessages: Int
    public let overallCacheHitRatio: Double?

    public var attentionBots: Int {
        degradedBots + failingBots
    }

    public init(
        windowDays: Int,
        totalBots: Int,
        healthyBots: Int,
        degradedBots: Int,
        failingBots: Int,
        idleBots: Int,
        totalPinnedSkills: Int,
        openOrphanedMessages: Int,
        overallCacheHitRatio: Double?
    ) {
        self.windowDays = windowDays
        self.totalBots = totalBots
        self.healthyBots = healthyBots
        self.degradedBots = degradedBots
        self.failingBots = failingBots
        self.idleBots = idleBots
        self.totalPinnedSkills = totalPinnedSkills
        self.openOrphanedMessages = openOrphanedMessages
        self.overallCacheHitRatio = overallCacheHitRatio
    }
}

public struct BotSkillHealthSummary: Sendable, Equatable {
    public let schemaVersion: String
    public let generatedAt: String
    public let windowDays: Int
    public let bundledSkillCount: Int
    public let summary: BotSkillHealthTotals
    public let bots: [BotHealthEntry]
    public let skills: [SkillHealthEntry]

    public var totalEstimatedCostUsd: Double {
        bots.reduce(0.0) { acc, entry in
            entry.estimatedCostUsd.isFinite && entry.estimatedCostUsd > 0 ? acc + entry.estimatedCostUsd : acc
        }
    }

    public var botsWithFailurePatterns: [BotHealthEntry] {
        bots
            .filter(\.hasFailureSignal)
            .sorted { lhs, rhs in
                let lhsRank = lhs.healthStatus == .failing ? 0 : (lhs.healthStatus == .degraded ? 1 : 2)
                let rhsRank = rhs.healthStatus == .failing ? 0 : (rhs.healthStatus == .degraded ? 1 : 2)
                if lhsRank != rhsRank { return lhsRank < rhsRank }
                if lhs.failedCount != rhs.failedCount { return lhs.failedCount > rhs.failedCount }
                if lhs.openCount != rhs.openCount { return lhs.openCount > rhs.openCount }
                return lhs.botId < rhs.botId
            }
    }

    public init(
        schemaVersion: String,
        generatedAt: String,
        windowDays: Int,
        bundledSkillCount: Int,
        summary: BotSkillHealthTotals,
        bots: [BotHealthEntry],
        skills: [SkillHealthEntry]
    ) {
        self.schemaVersion = schemaVersion
        self.generatedAt = generatedAt
        self.windowDays = windowDays
        self.bundledSkillCount = bundledSkillCount
        self.summary = summary
        self.bots = bots
        self.skills = skills
    }
}

public enum ReproSurface: String, CaseIterable, Sendable, Equatable, Hashable, Identifiable {
    case web
    case gpui
    case ios
    case android
    case api

    public var id: String { rawValue }

    public var labelKo: String {
        switch self {
        case .web: return "웹"
        case .gpui: return "데스크톱"
        case .ios: return "iOS"
        case .android: return "Android"
        case .api: return "서버 API"
        }
    }
}

public enum IncidentSeverity: String, CaseIterable, Sendable, Equatable, Hashable {
    case critical
    case high
    case medium
    case low

    public var labelKo: String {
        switch self {
        case .critical: return "치명"
        case .high: return "높음"
        case .medium: return "보통"
        case .low: return "낮음"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .critical: return .failed
        case .high: return .needs
        case .medium: return .running
        case .low: return .idle
        }
    }
}

public enum ReproApprovalStatus: String, CaseIterable, Sendable, Equatable, Hashable {
    case awaitingOwnerApproval = "awaiting_owner_approval"
    case approvedForSandbox = "approved_for_sandbox"
    case rejected = "rejected"

    public var labelKo: String {
        switch self {
        case .awaitingOwnerApproval: return "사람 승인 대기"
        case .approvedForSandbox: return "계획 승인됨"
        case .rejected: return "거절됨"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .awaitingOwnerApproval: return .needs
        case .approvedForSandbox: return .done
        case .rejected: return .refusal
        }
    }
}

public struct ParsedIncidentSignals: Sendable, Equatable {
    public let httpStatuses: [Int]
    public let errorClasses: [String]
    public let routes: [String]
    public let selectors: [String]
    public let candidateRefs: [String]
    public let featureMapJourneys: [String]

    public var isEmpty: Bool {
        httpStatuses.isEmpty
            && errorClasses.isEmpty
            && routes.isEmpty
            && selectors.isEmpty
            && candidateRefs.isEmpty
            && featureMapJourneys.isEmpty
    }

    public init(
        httpStatuses: [Int] = [],
        errorClasses: [String] = [],
        routes: [String] = [],
        selectors: [String] = [],
        candidateRefs: [String] = [],
        featureMapJourneys: [String] = []
    ) {
        self.httpStatuses = httpStatuses
        self.errorClasses = errorClasses
        self.routes = routes
        self.selectors = selectors
        self.candidateRefs = candidateRefs
        self.featureMapJourneys = featureMapJourneys
    }
}

public struct ReproStepSpec: Sendable, Equatable, Identifiable {
    public let stepIndex: Int
    public let id: String
    public let title: String
    public let tool: String
    public let targetRef: String?
    public let actionSummary: String
    public let readOnly: Bool
    public let requiresApproval: Bool
    public let maxDurationSec: Int

    public init(
        stepIndex: Int,
        id: String,
        title: String,
        tool: String,
        targetRef: String?,
        actionSummary: String,
        readOnly: Bool,
        requiresApproval: Bool,
        maxDurationSec: Int
    ) {
        self.stepIndex = stepIndex
        self.id = id
        self.title = title
        self.tool = tool
        self.targetRef = targetRef
        self.actionSummary = actionSummary
        self.readOnly = readOnly
        self.requiresApproval = requiresApproval
        self.maxDurationSec = maxDurationSec
    }
}

public struct ReproEvidenceReceipt: Sendable, Equatable {
    public let specSha256: String
    public let redactionApplied: Bool
    public let redactedFieldCount: Int
    public let paidLlmCalls: Int
    public let autoMutate: Bool
    public let notAfRunDone: Bool
    public let verifiedScope: [String]
    public let unverifiedScope: [String]

    public init(
        specSha256: String,
        redactionApplied: Bool,
        redactedFieldCount: Int,
        paidLlmCalls: Int,
        autoMutate: Bool,
        notAfRunDone: Bool,
        verifiedScope: [String],
        unverifiedScope: [String]
    ) {
        self.specSha256 = specSha256
        self.redactionApplied = redactionApplied
        self.redactedFieldCount = redactedFieldCount
        self.paidLlmCalls = paidLlmCalls
        self.autoMutate = autoMutate
        self.notAfRunDone = notAfRunDone
        self.verifiedScope = verifiedScope
        self.unverifiedScope = unverifiedScope
    }
}

public struct OncallReproPlan: Sendable, Equatable, Identifiable {
    public let schemaVersion: String
    public let planId: String
    public let createdAt: String
    public let updatedAt: String
    public let title: String
    public let incidentSummary: String
    public let surface: ReproSurface
    public let severity: IncidentSeverity
    public let baselineRef: String
    public let targetRef: String
    public let affectedRoute: String?
    public let targetUrl: String?
    public let executionMode: String
    public let approvalStatus: ReproApprovalStatus
    public let decisionActor: String?
    public let decisionReason: String?
    public let decidedAt: String?
    public let signals: ParsedIncidentSignals
    public let steps: [ReproStepSpec]
    public let evidenceReceipt: ReproEvidenceReceipt

    public var id: String { planId }

    public init(
        schemaVersion: String,
        planId: String,
        createdAt: String,
        updatedAt: String,
        title: String,
        incidentSummary: String,
        surface: ReproSurface,
        severity: IncidentSeverity,
        baselineRef: String,
        targetRef: String,
        affectedRoute: String?,
        targetUrl: String?,
        executionMode: String,
        approvalStatus: ReproApprovalStatus,
        decisionActor: String?,
        decisionReason: String?,
        decidedAt: String?,
        signals: ParsedIncidentSignals,
        steps: [ReproStepSpec],
        evidenceReceipt: ReproEvidenceReceipt
    ) {
        self.schemaVersion = schemaVersion
        self.planId = planId
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.title = title
        self.incidentSummary = incidentSummary
        self.surface = surface
        self.severity = severity
        self.baselineRef = baselineRef
        self.targetRef = targetRef
        self.affectedRoute = affectedRoute
        self.targetUrl = targetUrl
        self.executionMode = executionMode
        self.approvalStatus = approvalStatus
        self.decisionActor = decisionActor
        self.decisionReason = decisionReason
        self.decidedAt = decidedAt
        self.signals = signals
        self.steps = steps
        self.evidenceReceipt = evidenceReceipt
    }
}

public struct OncallReproRunsSnapshot: Sendable, Equatable {
    public let schemaVersion: String
    public let generatedAt: String
    public let total: Int
    public let awaitingApproval: Int
    public let approved: Int
    public let rejected: Int
    public let runs: [OncallReproPlan]

    public init(
        schemaVersion: String,
        generatedAt: String,
        total: Int,
        awaitingApproval: Int,
        approved: Int,
        rejected: Int,
        runs: [OncallReproPlan]
    ) {
        self.schemaVersion = schemaVersion
        self.generatedAt = generatedAt
        self.total = total
        self.awaitingApproval = awaitingApproval
        self.approved = approved
        self.rejected = rejected
        self.runs = runs
    }

    public func upserting(_ plan: OncallReproPlan) -> OncallReproRunsSnapshot {
        var nextRuns = runs
        if let idx = nextRuns.firstIndex(where: { $0.planId == plan.planId }) {
            nextRuns[idx] = plan
        } else {
            nextRuns.insert(plan, at: 0)
        }
        let nextAwaiting = nextRuns.filter { $0.approvalStatus == .awaitingOwnerApproval }.count
        let nextApproved = nextRuns.filter { $0.approvalStatus == .approvedForSandbox }.count
        let nextRejected = nextRuns.filter { $0.approvalStatus == .rejected }.count
        return OncallReproRunsSnapshot(
            schemaVersion: schemaVersion,
            generatedAt: generatedAt,
            total: max(total, nextRuns.count),
            awaitingApproval: nextAwaiting,
            approved: nextApproved,
            rejected: nextRejected,
            runs: nextRuns
        )
    }
}

public struct CreateOncallReproPlanInput: Sendable, Equatable {
    public let title: String
    public let incidentSummary: String
    public let errorLog: String?
    public let surface: ReproSurface
    public let baselineRef: String
    public let targetRef: String
    public let affectedRoute: String?
    public let targetUrl: String?

    public init(
        title: String,
        incidentSummary: String,
        errorLog: String? = nil,
        surface: ReproSurface = .web,
        baselineRef: String = HealthStudioConstants.defaultBaselineRef,
        targetRef: String = HealthStudioConstants.defaultTargetRef,
        affectedRoute: String? = nil,
        targetUrl: String? = nil
    ) {
        self.title = title
        self.incidentSummary = incidentSummary
        self.errorLog = errorLog
        self.surface = surface
        self.baselineRef = baselineRef
        self.targetRef = targetRef
        self.affectedRoute = affectedRoute
        self.targetUrl = targetUrl
    }
}

public enum ReproDraftValidationError: Error, Sendable, Equatable {
    case emptyIncident
    case invalidBaselineRef
    case invalidTargetRef
    case invalidTargetUrl
    case payloadTooLarge

    public var messageKo: String {
        switch self {
        case .emptyIncident:
            return "장애 제목, 요약, 오류 로그 중 하나 이상을 입력해 주세요."
        case .invalidBaselineRef:
            return "기준 커밋 이름 형식이 올바르지 않습니다. 브랜치명, 태그명 또는 커밋 해시를 확인해 주세요."
        case .invalidTargetRef:
            return "비교 대상 이름 형식이 올바르지 않습니다. 브랜치명, 태그명 또는 커밋 해시를 확인해 주세요."
        case .invalidTargetUrl:
            return "허용되지 않거나 올바르지 않은 URL입니다. 로컬 또는 공개 http/https 주소만 입력해 주세요."
        case .payloadTooLarge:
            return "입력 내용이 허용 크기(32KB)를 넘었습니다. 핵심 로그만 추려 다시 입력해 주세요."
        }
    }
}

public enum ReproPlanDraftValidation {
    public static func validate(_ draft: CreateOncallReproPlanInput) -> Result<CreateOncallReproPlanInput, ReproDraftValidationError> {
        let title = draft.title.trimmingCharacters(in: .whitespacesAndNewlines)
        let summary = draft.incidentSummary.trimmingCharacters(in: .whitespacesAndNewlines)
        let errorLog = draft.errorLog?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanErrorLog = (errorLog?.isEmpty == false) ? errorLog : nil
        let route = draft.affectedRoute?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanRoute = (route?.isEmpty == false) ? route : nil
        let rawUrl = draft.targetUrl?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanUrl = (rawUrl?.isEmpty == false) ? rawUrl : nil

        guard !title.isEmpty || !summary.isEmpty || cleanErrorLog != nil else {
            return .failure(.emptyIncident)
        }

        let rawBaseline = draft.baselineRef.trimmingCharacters(in: .whitespacesAndNewlines)
        let baselineRef = rawBaseline.isEmpty ? HealthStudioConstants.defaultBaselineRef : rawBaseline
        guard isSafeGitRef(baselineRef) else {
            return .failure(.invalidBaselineRef)
        }

        let rawTarget = draft.targetRef.trimmingCharacters(in: .whitespacesAndNewlines)
        let targetRef = rawTarget.isEmpty ? HealthStudioConstants.defaultTargetRef : rawTarget
        guard isSafeGitRef(targetRef) else {
            return .failure(.invalidTargetRef)
        }

        if let cleanUrl, !isSafeTargetUrl(cleanUrl) {
            return .failure(.invalidTargetUrl)
        }

        let candidate = CreateOncallReproPlanInput(
            title: title,
            incidentSummary: summary,
            errorLog: cleanErrorLog,
            surface: draft.surface,
            baselineRef: baselineRef,
            targetRef: targetRef,
            affectedRoute: cleanRoute,
            targetUrl: cleanUrl
        )
        guard serializedJsonByteCount(candidate) <= HealthStudioConstants.maxIncidentTextBytes else {
            return .failure(.payloadTooLarge)
        }

        return .success(candidate)
    }

    private struct EncodableDraftPayload: Encodable {
        let title: String
        let incidentSummary: String
        let errorLog: String?
        let surface: String
        let baselineRef: String
        let targetRef: String
        let affectedRoute: String?
        let targetUrl: String?
    }

    private static func serializedJsonByteCount(_ input: CreateOncallReproPlanInput) -> Int {
        let payload = EncodableDraftPayload(
            title: input.title,
            incidentSummary: input.incidentSummary,
            errorLog: input.errorLog,
            surface: input.surface.rawValue,
            baselineRef: input.baselineRef,
            targetRef: input.targetRef,
            affectedRoute: input.affectedRoute,
            targetUrl: input.targetUrl
        )
        if let data = try? JSONEncoder().encode(payload) {
            return data.count
        }
        return HealthStudioConstants.maxIncidentTextBytes + 1
    }

    public static func isSafeGitRef(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count <= HealthStudioConstants.maxGitRefLength else {
            return false
        }
        let forbiddenPrefixes = ["-", "/", ".", "^", "~"]
        let forbiddenSuffixes = ["/", ".", ".lock", "~", "^"]
        let forbiddenSubstrings = ["..", "//", "@{", "\\", "~~", "^^"]
        if forbiddenPrefixes.contains(where: { trimmed.hasPrefix($0) })
            || forbiddenSuffixes.contains(where: { trimmed.hasSuffix($0) })
            || forbiddenSubstrings.contains(where: { trimmed.contains($0) }) {
            return false
        }
        for component in trimmed.split(separator: "/", omittingEmptySubsequences: false) {
            if component.isEmpty || component.hasPrefix(".") || component.hasSuffix(".lock") {
                return false
            }
        }
        return trimmed.utf8.allSatisfy { byte in
            (byte >= 48 && byte <= 57)
                || (byte >= 65 && byte <= 90)
                || (byte >= 97 && byte <= 122)
                || byte == 46
                || byte == 95
                || byte == 45
                || byte == 47
                || byte == 126
                || byte == 94
        }
    }

    public static func isSafeTargetUrl(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let components = URLComponents(string: trimmed),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let rawHost = components.host else {
            return false
        }
        let unbracketed = rawHost.hasPrefix("[") && rawHost.hasSuffix("]")
            ? String(rawHost.dropFirst().dropLast())
            : rawHost
        let host = unbracketed.trimmingCharacters(in: CharacterSet(charactersIn: ".")).lowercased()
        guard !host.isEmpty else {
            return false
        }
        if host == "localhost" {
            return true
        }
        if host == "metadata.google.internal"
            || host == "metadata.goog"
            || host.hasSuffix(".internal")
            || host.hasSuffix(".local")
            || host.hasSuffix(".localhost") {
            return false
        }
        if host.contains(":") {
            let zoneStripped = host.split(separator: "%", maxSplits: 1).first.map(String.init) ?? host
            guard let v6Blocked = checkIpv6Blocked(zoneStripped) else {
                return false
            }
            return !v6Blocked
        }
        if isNonStandardNumericIpLiteral(host) {
            return false
        }
        if let v4Blocked = checkIpv4Blocked(host) {
            return !v4Blocked
        }
        return true
    }

    private static func isNonStandardNumericIpLiteral(_ host: String) -> Bool {
        let parts = host.split(separator: ".", omittingEmptySubsequences: false)
        guard !parts.isEmpty, parts.count <= 4 else { return false }
        let allNumericLike = parts.allSatisfy { part in
            guard !part.isEmpty else { return false }
            if part.hasPrefix("0x") {
                return part.dropFirst(2).allSatisfy(\.isHexDigit) && part.count > 2
            }
            return part.allSatisfy(\.isNumber)
        }
        guard allNumericLike else { return false }
        if parts.count < 4 {
            return true
        }
        return parts.contains { part in
            part.hasPrefix("0x") || (part.count > 1 && part.hasPrefix("0"))
        }
    }

    private static func checkIpv4Blocked(_ host: String) -> Bool? {
        var addr = in_addr()
        guard host.withCString({ inet_pton(AF_INET, $0, &addr) }) == 1 else {
            return nil
        }
        let raw = UInt32(bigEndian: addr.s_addr)
        let a = UInt8((raw >> 24) & 0xff)
        let b = UInt8((raw >> 16) & 0xff)
        return isBlockedIpv4Octets(a: a, b: b)
    }

    private static func checkIpv6Blocked(_ host: String) -> Bool? {
        var addr = in6_addr()
        guard host.withCString({ inet_pton(AF_INET6, $0, &addr) }) == 1 else {
            return nil
        }
        let bytes = withUnsafeBytes(of: addr) { Array($0) }
        guard bytes.count == 16 else { return true }
        let isLoopback = bytes[0..<15].allSatisfy { $0 == 0 } && bytes[15] == 1
        if isLoopback {
            return false
        }
        let isUnspecified = bytes.allSatisfy { $0 == 0 }
        if isUnspecified {
            return true
        }
        let isIpv4Mapped = bytes[0..<10].allSatisfy { $0 == 0 } && bytes[10] == 0xff && bytes[11] == 0xff
        if isIpv4Mapped {
            return isBlockedIpv4Octets(a: bytes[12], b: bytes[13])
        }
        let isIpv4Compatible = bytes[0..<12].allSatisfy { $0 == 0 }
        if isIpv4Compatible {
            return isBlockedIpv4Octets(a: bytes[12], b: bytes[13])
        }
        let isNat64 = bytes[0] == 0x00 && bytes[1] == 0x64 && bytes[2] == 0xff && bytes[3] == 0x9b
            && bytes[4..<12].allSatisfy { $0 == 0 }
        if isNat64 {
            return isBlockedIpv4Octets(a: bytes[12], b: bytes[13])
        }
        let isMulticast = bytes[0] == 0xff
        let isUniqueLocal = (bytes[0] & 0xfe) == 0xfc
        let isLinkLocal = bytes[0] == 0xfe && (bytes[1] & 0xc0) == 0x80
        return isMulticast || isUniqueLocal || isLinkLocal
    }

    private static func isBlockedIpv4Octets(a: UInt8, b: UInt8) -> Bool {
        if a == 127 { return false }
        if a == 10 || a == 0 { return true }
        if a == 169 && b == 254 { return true }
        if a == 172 && (16...31).contains(b) { return true }
        if a == 192 && b == 168 { return true }
        if a == 100 && (64...127).contains(b) { return true }
        if a >= 224 { return true }
        return false
    }
}

public struct HillClimbRoundSummary: Sendable, Equatable, Identifiable {
    public let roundNumber: Int
    public let candidateLabel: String
    public let incumbentScore: Double
    public let candidateScore: Double
    public let scoreDelta: Double
    public let accepted: Bool
    public let reason: String
    public let estimatedCostUsd: Double

    public var id: Int { roundNumber }

    public init(
        roundNumber: Int,
        candidateLabel: String,
        incumbentScore: Double,
        candidateScore: Double,
        scoreDelta: Double,
        accepted: Bool,
        reason: String,
        estimatedCostUsd: Double
    ) {
        self.roundNumber = roundNumber
        self.candidateLabel = candidateLabel
        self.incumbentScore = incumbentScore
        self.candidateScore = candidateScore
        self.scoreDelta = scoreDelta
        self.accepted = accepted
        self.reason = reason
        self.estimatedCostUsd = estimatedCostUsd
    }
}

public struct HillClimbRunSummary: Sendable, Equatable, Identifiable {
    public let runId: String
    public let skillId: String
    public let skillVersion: String
    public let verdict: String
    public let baselineScore: Double
    public let bestScore: Double
    public let skillLift: Double
    public let roundsExecuted: Int
    public let maxRounds: Int
    public let hardMaxRoundsCap: Int
    public let cumulativeRoundsUsed: Int
    public let paidLlmCalls: Int
    public let benchmarkSha256: String?
    public let blindAbWinner: String?
    public let requiresOwnerApprovalToSwapPin: Bool
    public let updatedAt: String?
    public let rounds: [HillClimbRoundSummary]

    public var id: String { runId }

    public var verdictLabelKo: String {
        switch verdict {
        case "PASS": return "개선 통과"
        case "ESCALATE_STEP_BACK": return "상한 도달 · 재검토"
        case "BLOCKED_ARCH_GAP": return "구조 개선 필요"
        case "BENCHMARK_TAMPERED": return "봉인 검증 실패"
        case "BUDGET_EXCEEDED": return "예산 상한 도달"
        default: return "확인 필요"
        }
    }

    public var verdictTone: StatusTone {
        switch verdict {
        case "PASS": return .done
        case "ESCALATE_STEP_BACK": return .needs
        case "BLOCKED_ARCH_GAP", "BENCHMARK_TAMPERED": return .failed
        case "BUDGET_EXCEEDED": return .refusal
        default: return .idle
        }
    }

    public var blindAbWinnerLabelKo: String {
        switch blindAbWinner {
        case "candidate": return "후보안 우세"
        case "incumbent": return "기존안 유지"
        default: return "비교 대기"
        }
    }

    public init(
        runId: String,
        skillId: String,
        skillVersion: String,
        verdict: String,
        baselineScore: Double,
        bestScore: Double,
        skillLift: Double,
        roundsExecuted: Int,
        maxRounds: Int,
        hardMaxRoundsCap: Int,
        cumulativeRoundsUsed: Int,
        paidLlmCalls: Int,
        benchmarkSha256: String?,
        blindAbWinner: String?,
        requiresOwnerApprovalToSwapPin: Bool,
        updatedAt: String?,
        rounds: [HillClimbRoundSummary]
    ) {
        self.runId = runId
        self.skillId = skillId
        self.skillVersion = skillVersion
        self.verdict = verdict
        self.baselineScore = baselineScore
        self.bestScore = bestScore
        self.skillLift = skillLift
        self.roundsExecuted = roundsExecuted
        self.maxRounds = maxRounds
        self.hardMaxRoundsCap = hardMaxRoundsCap
        self.cumulativeRoundsUsed = cumulativeRoundsUsed
        self.paidLlmCalls = paidLlmCalls
        self.benchmarkSha256 = benchmarkSha256
        self.blindAbWinner = blindAbWinner
        self.requiresOwnerApprovalToSwapPin = requiresOwnerApprovalToSwapPin
        self.updatedAt = updatedAt
        self.rounds = rounds
    }
}

public struct HillClimbRunsSnapshot: Sendable, Equatable {
    public let schemaVersion: String
    public let generatedAt: String
    public let hardMaxRoundsCap: Int
    public let offlineLayerZeroDefault: Bool
    public let totalRuns: Int
    public let passingRuns: Int
    public let escalatedRuns: Int
    public let runs: [HillClimbRunSummary]

    public init(
        schemaVersion: String,
        generatedAt: String,
        hardMaxRoundsCap: Int,
        offlineLayerZeroDefault: Bool,
        totalRuns: Int,
        passingRuns: Int,
        escalatedRuns: Int,
        runs: [HillClimbRunSummary]
    ) {
        self.schemaVersion = schemaVersion
        self.generatedAt = generatedAt
        self.hardMaxRoundsCap = hardMaxRoundsCap
        self.offlineLayerZeroDefault = offlineLayerZeroDefault
        self.totalRuns = totalRuns
        self.passingRuns = passingRuns
        self.escalatedRuns = escalatedRuns
        self.runs = runs
    }
}

public enum HealthStudioErrorContext: Sendable, Equatable {
    case healthSummary
    case reproRuns
    case createReproPlan
    case hillClimb
}

public enum HealthStudioFormat {
    public static func percent(_ ratio: Double?) -> String {
        guard let ratio, ratio.isFinite else { return "—" }
        let clamped = min(max(ratio, 0), 1)
        let pct = (clamped * 1000).rounded() / 10
        return String(format: "%.1f%%", pct)
    }

    public static func scorePercent(_ score: Double) -> String {
        guard score.isFinite else { return "—" }
        let pct = (score * 1000).rounded() / 10
        return String(format: "%.1f%%", pct)
    }

    public static func liftPoints(_ delta: Double) -> String {
        guard delta.isFinite else { return "0.0%p" }
        let pts = (delta * 1000).rounded() / 10
        let sign = pts > 0 ? "+" : ""
        return "\(sign)\(String(format: "%.1f", pts))%p"
    }

    public static func usd(_ amount: Double) -> String {
        guard amount.isFinite, amount > 0 else { return "$0.00" }
        if amount < 0.01 {
            return String(format: "$%.4f", amount)
        }
        return UsageFormat.usd(amount)
    }

    public static func tokenCount(_ count: Int) -> String {
        guard count > 0 else { return "0" }
        if count >= 1_000_000 {
            return String(format: "%.1fM", Double(count) / 1_000_000.0)
        }
        if count >= 1_000 {
            return String(format: "%.1fK", Double(count) / 1_000.0)
        }
        return "\(count)"
    }

    public static func decisionActorLabelKo(_ rawActor: String) -> String {
        let trimmed = rawActor.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("desktop_owner:") {
            return "Mac Nara 소유자"
        }
        if trimmed.hasPrefix("ssh_attach:") {
            return "원격 세션 소유자"
        }
        return "승인 처리자"
    }

    public static func translateErrorKo(
        code: String?,
        fallback: String,
        context: HealthStudioErrorContext = .healthSummary
    ) -> String {
        switch code {
        case "capability_unavailable":
            return "현재 확장 기능이 꺼져 있어 문제 재현을 사용할 수 없습니다."
        case "host_boot_hold":
            return "호스트가 대기 잠금 상태입니다. 잠금을 해제한 뒤 다시 시도해 주세요."
        case "owner_approval_required", "desktop_owner_required":
            return "재현 계획 승인·거절은 Mac Nara 소유자 세션에서만 할 수 있습니다."
        case "mobile_readonly", "mobile_scope_denied", "mobile_forbidden", "forbidden", "http_403":
            if context == .createReproPlan {
                return "보기 전용으로 연결된 기기에서는 새 재현 계획을 만들 수 없습니다."
            }
            return "이 정보를 조회할 권한이 없습니다. 데스크톱에서 연결 권한을 확인해 주세요."
        case "invalid_git_ref":
            return "기준 커밋 또는 비교 대상 이름 형식이 올바르지 않습니다."
        case "invalid_target_url":
            return "허용되지 않거나 올바르지 않은 URL입니다. 로컬 또는 공개 http/https 주소만 입력해 주세요."
        case "empty_incident", "missing_title_or_summary":
            return "장애 제목, 요약, 오류 로그 중 하나 이상을 입력해 주세요."
        case "payload_too_large":
            return "입력 내용이 허용 크기(32KB)를 넘었습니다. 핵심 로그만 추려 다시 입력해 주세요."
        case "already_decided":
            return "이미 승인 또는 거절 처리가 끝난 계획입니다."
        case "plan_not_found":
            return "요청한 재현 계획을 찾지 못했습니다. 새로고침해 목록을 확인해 주세요."
        case "repro_queue_full":
            return "승인 대기 중인 계획이 최대치에 도달했습니다. Mac Nara에서 기존 계획을 먼저 처리해 주세요."
        case "invalid_window_days":
            return "집계 기간은 1일에서 90일 사이로 선택해 주세요."
        case "invalid_limit":
            return "조회 개수 설정이 올바르지 않습니다."
        case "invalid_json":
            return "요청 데이터 형식이 올바르지 않습니다."
        case "secret_redaction_failed":
            return "민감 정보가 남아 있어 안전을 위해 요청을 차단했습니다."
        case "unauthorized", "http_401":
            return "인증이 필요합니다. 데스크톱에서 다시 연결해 주세요."
        case "http_503":
            return "서버가 일시적으로 응답할 수 없습니다. 잠시 후 다시 시도해 주세요."
        case "http_500", "http_502", "http_504":
            return "서버에서 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요."
        default:
            let trimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.hasPrefix("HTTP ") {
                if trimmed == "HTTP 403" {
                    return translateErrorKo(code: "http_403", fallback: "", context: context)
                }
                if trimmed == "HTTP 401" {
                    return translateErrorKo(code: "http_401", fallback: "", context: context)
                }
                if trimmed == "HTTP 503" {
                    return translateErrorKo(code: "http_503", fallback: "", context: context)
                }
                return "서버에서 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요."
            }
            if let code, !code.isEmpty {
                return UserFacingCopy.refusalMessageKo(code: code, fallback: trimmed)
            }
            return trimmed.isEmpty ? "요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요." : trimmed
        }
    }
}
