import Foundation

public struct NaraInvisibleCharacterScanResult: Sendable, Equatable, Hashable {
    public let count: Int
    public let annotatedText: String
    public let codePoints: [String]

    public init(count: Int, annotatedText: String, codePoints: [String]) {
        self.count = count
        self.annotatedText = annotatedText
        self.codePoints = codePoints
    }

    public var hasHiddenCharacters: Bool {
        count > 0
    }
}

public enum NaraInvisibleCharacterScanner {
    private static let hiddenCategories: Set<Unicode.GeneralCategory> = [
        .format,
        .lineSeparator,
        .paragraphSeparator,
        .privateUse,
        .unassigned,
        .surrogate
    ]

    public static func isHiddenScalar(_ scalar: Unicode.Scalar) -> Bool {
        let traits = scalar.properties
        if traits.isDefaultIgnorableCodePoint || traits.isBidiControl {
            return true
        }
        if hiddenCategories.contains(traits.generalCategory) {
            return true
        }
        if traits.generalCategory == .spaceSeparator && scalar != " " {
            return true
        }
        if traits.generalCategory == .control && scalar != "\n" && scalar != "\r" && scalar != "\t" {
            return true
        }
        return false
    }

    public static func scan(_ raw: String) -> NaraInvisibleCharacterScanResult {
        var count = 0
        var codePoints: [String] = []
        var annotated = String()
        annotated.reserveCapacity(raw.count)
        for scalar in raw.unicodeScalars {
            if isHiddenScalar(scalar) {
                count += 1
                let hex = String(scalar.value, radix: 16, uppercase: true)
                let padded = hex.count < 4 ? String(repeating: "0", count: 4 - hex.count) + hex : hex
                let marker = "<U+\(padded)>"
                codePoints.append("U+\(padded)")
                annotated.append(marker)
            } else {
                annotated.unicodeScalars.append(scalar)
            }
        }
        return NaraInvisibleCharacterScanResult(
            count: count,
            annotatedText: annotated,
            codePoints: codePoints
        )
    }

    public static func totalHiddenCount(in texts: [String?]) -> Int {
        texts.compactMap { $0 }.reduce(0) { partial, text in
            partial + scan(text).count
        }
    }
}

public enum PlanApprovalValidator {
    private static let planBodyKeys: [String] = [
        "plan",
        "content",
        "markdown",
        "text",
        "rawInput",
        "raw_input"
    ]

    public static func isPlanTool(_ rawName: String?) -> Bool {
        guard let rawName else { return false }
        let normalized = String(
            rawName.unicodeScalars
                .filter { !CharacterSet.whitespacesAndNewlines.contains($0) && $0 != "_" && $0 != "-" }
                .map { Character($0) }
        ).lowercased()
        return normalized == "exitplanmode" || normalized == "planapproval" || normalized == "plan"
    }

    public static func isPlanTitle(_ title: String?) -> Bool {
        guard let title else { return false }
        let label = title.split(whereSeparator: { $0 == "(" || $0 == ":" || $0 == "[" }).first
            .map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) } ?? ""
        return isPlanTool(label)
            || label.hasPrefix("계획 승인")
            || label.lowercased().hasPrefix("plan approval")
    }

    public static func normalizePlanText(_ raw: String) -> String {
        var result = String()
        result.reserveCapacity(raw.count)
        for scalar in raw.unicodeScalars {
            switch scalar.value {
            case 0x20, 0x09, 0x0A, 0x0D:
                result.unicodeScalars.append(scalar)
            case 0x061C, 0x200B...0x200F, 0x202A...0x202E, 0x2060...0x206F, 0xFEFF, 0xE0000...0xE007F:
                continue
            default:
                if CharacterSet.whitespacesAndNewlines.contains(scalar) {
                    result.append(" ")
                } else if scalar.properties.generalCategory == .control {
                    continue
                } else {
                    result.unicodeScalars.append(scalar)
                }
            }
        }
        return result
    }

    private static func unfencePlan(_ text: String) -> String {
        guard text.hasPrefix("```") else { return text }
        var inner = String(text.dropFirst(3))
        if inner.hasSuffix("```") {
            inner = String(inner.dropLast(3))
        }
        inner = inner.trimmingCharacters(in: .whitespacesAndNewlines)
        for tag in ["markdown", "json", "text", "md"] {
            if inner.count >= tag.count {
                let prefix = String(inner.prefix(tag.count))
                if prefix.caseInsensitiveCompare(tag) == .orderedSame {
                    let rest = String(inner.dropFirst(tag.count))
                    if rest.isEmpty || rest.first == " " || rest.first == "\t" || rest.first == "\r" || rest.first == "\n" || rest.first == "{" || rest.first == "[" {
                        return rest.trimmingCharacters(in: .whitespacesAndNewlines)
                    }
                }
            }
        }
        return inner
    }

    public static func hasNonEmptyPlan(text raw: String) -> Bool {
        let normalized = normalizePlanText(raw)
        let body = unfencePlan(normalized.trimmingCharacters(in: .whitespacesAndNewlines))
        guard !body.isEmpty else { return false }
        if let data = body.data(using: .utf8),
           let json = try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed]) {
            return hasNonEmptyPlan(jsonObject: json)
        }
        return true
    }

    public static func hasNonEmptyPlan(jsonObject value: Any) -> Bool {
        if value is NSNull { return false }
        if let number = value as? NSNumber {
            _ = number
            return false
        }
        if let text = value as? String {
            return hasNonEmptyPlan(text: text)
        }
        if let list = value as? [Any] {
            return list.contains { hasNonEmptyPlan(jsonObject: $0) }
        }
        if let dict = value as? [String: Any] {
            for key in planBodyKeys {
                if let nested = dict[key], hasNonEmptyPlan(jsonObject: nested) {
                    return true
                }
            }
            return false
        }
        return false
    }

    public static func canApprovePlan(
        isPlanApproval: Bool,
        rawToolInput: String?
    ) -> Bool {
        guard isPlanApproval else { return true }
        guard let rawToolInput else { return false }
        return hasNonEmptyPlan(text: rawToolInput)
    }
}

public struct OmittedModelReason: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let reason: String
    public let count: Int
    public let samples: [String]?

    public var id: String { reason }

    public init(reason: String, count: Int, samples: [String]? = nil) {
        self.reason = reason
        self.count = count
        self.samples = samples
    }

    public var labelKo: String {
        switch reason {
        case "invalid_entry": return "형식이 맞지 않는 항목"
        case "empty_id": return "ID 누락"
        case "invalid_id": return "규칙에 맞지 않는 ID"
        case "duplicate_id": return "중복된 ID"
        case "unsupported_model": return "미지원 또는 예약 모델"
        case "policy_blocked": return "목록 상한 초과"
        default: return reason
        }
    }
}

public enum ModelDiscoveryFailureKind: String, Codable, Sendable, Equatable, Hashable {
    case allOmitted = "all_omitted"
    case authRequired = "auth_required"
    case unavailable = "unavailable"

    public var summaryKo: String {
        switch self {
        case .allOmitted: return "발견한 모델이 모두 걸러져 표시할 수 없어요."
        case .authRequired: return "로그인이 필요해 모델 목록을 불러오지 못했어요."
        case .unavailable: return "모델 목록을 확인하지 못했어요."
        }
    }
}

public struct ProviderModelDiscoveryStatus: Codable, Sendable, Equatable, Hashable {
    public let status: String?
    public let failureKind: ModelDiscoveryFailureKind?
    public let error: String?
    public let omittedModelCount: Int?
    public let omittedModelReasons: [OmittedModelReason]

    public init(
        status: String? = nil,
        failureKind: ModelDiscoveryFailureKind? = nil,
        error: String? = nil,
        omittedModelCount: Int? = nil,
        omittedModelReasons: [OmittedModelReason] = []
    ) {
        self.status = status
        self.failureKind = failureKind
        self.error = error
        self.omittedModelCount = omittedModelCount
        self.omittedModelReasons = omittedModelReasons.filter { $0.count > 0 }
    }

    public var hasNotice: Bool {
        failureKind != nil || (omittedModelCount ?? 0) > 0 || (error?.isEmpty == false)
    }

    public func noticeSummaryKo(providerName: String? = nil) -> String? {
        guard hasNotice else { return nil }
        let prefix = providerName.flatMap { $0.isEmpty ? nil : "\($0) · " } ?? ""
        if let failureKind {
            switch failureKind {
            case .authRequired:
                return "\(prefix)\(failureKind.summaryKo)"
            case .unavailable:
                if let error, !error.isEmpty {
                    return "\(prefix)\(failureKind.summaryKo) (\(error))"
                }
                return "\(prefix)\(failureKind.summaryKo)"
            case .allOmitted:
                let count = omittedModelCount ?? omittedModelReasons.reduce(0) { $0 + $1.count }
                let reasons = formattedReasonsKo
                if !reasons.isEmpty {
                    return "\(prefix)발견한 모델 \(count)개가 모두 제외됐어요 (\(reasons))."
                }
                return "\(prefix)\(failureKind.summaryKo)"
            }
        }
        if let count = omittedModelCount, count > 0 {
            let reasons = formattedReasonsKo
            if !reasons.isEmpty {
                return "\(prefix)목록에서 모델 \(count)개가 제외됐어요 (\(reasons))."
            }
            return "\(prefix)목록에서 모델 \(count)개가 제외됐어요."
        }
        if let error, !error.isEmpty {
            return "\(prefix)\(error)"
        }
        return nil
    }

    public var formattedReasonsKo: String {
        omittedModelReasons.map { entry in
            var text = "\(entry.labelKo) \(entry.count)개"
            if let samples = entry.samples, !samples.isEmpty {
                text += " [\(samples.prefix(3).joined(separator: ", "))]"
            }
            return text
        }.joined(separator: ", ")
    }
}

public enum EarlierTurnsLoadState: Sendable, Equatable, Hashable {
    case idle(hasMore: Bool, earlierCount: Int)
    case loading(cursor: String)
    case loaded(hasMore: Bool, earlierCount: Int)
    case end
    case failed(message: String)

    public var isLoading: Bool {
        if case .loading = self { return true }
        return false
    }

    public var hasMore: Bool {
        switch self {
        case .idle(let hasMore, _), .loaded(let hasMore, _):
            return hasMore
        case .loading, .failed:
            return true
        case .end:
            return false
        }
    }

    public var showsEndMarker: Bool {
        if case .end = self { return true }
        return false
    }

    public var buttonLabelKo: String {
        switch self {
        case .loading:
            return "이전 턴을 불러오는 중..."
        case .failed:
            return "이전 턴을 불러오지 못했어요 · 다시 시도"
        case .idle(_, let count), .loaded(_, let count):
            return count > 0 ? "이전 턴 더 보기 (\(count)개)" : "이전 턴 더 보기"
        case .end:
            return "대화의 처음이에요"
        }
    }
}

public struct ProjectSkillApprovalEntry: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let source: String
    public let slug: String
    public let sha256: String

    public var id: String { "\(source)::\(slug)::\(sha256)" }
    public var identityKey: String { "\(source)::\(slug)" }

    public init(source: String, slug: String, sha256: String) {
        self.source = source
        self.slug = slug
        self.sha256 = sha256
    }

    public var sourceLabelKo: String {
        "프로젝트 (\(source))"
    }
}

public struct ProjectSkillCandidateEntry: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let approval: ProjectSkillApprovalEntry
    public let name: String?
    public let description: String?
    public let approved: Bool

    public var id: String { approval.id }

    public init(
        approval: ProjectSkillApprovalEntry,
        name: String? = nil,
        description: String? = nil,
        approved: Bool
    ) {
        self.approval = approval
        self.name = name
        self.description = description
        self.approved = approved
    }
}

public struct ProjectSkillTrustIssueEntry: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let code: String
    public let source: String?
    public let limit: Int?

    public var id: String { "\(code)::\(source ?? "")::\(limit ?? 0)" }

    public init(code: String, source: String? = nil, limit: Int? = nil) {
        self.code = code
        self.source = source
        self.limit = limit
    }

    public var messageKo: String {
        let dir = source ?? "프로젝트"
        switch code {
        case "directory_limit":
            return "\(dir) 폴더의 스킬 수가 한도(\(limit ?? 0)개)를 넘었어요. 항목을 줄인 뒤 새로고침하세요."
        case "collision":
            return "\(dir) 폴더에 이름이 겹치는 스킬이 있어요. 중복을 정리한 뒤 새로고침하세요."
        case "reserved":
            return "\(dir) 폴더에 예약된 이름과 겹치는 스킬이 있어요. 이름을 바꾼 뒤 새로고침하세요."
        default:
            return source != nil
                ? "\(dir) 폴더의 프로젝트 스킬 승인 상태를 확인하지 못했어요."
                : "프로젝트 스킬 승인 상태를 확인하지 못했어요."
        }
    }
}

public struct ProjectSkillTrustSnapshot: Codable, Sendable, Equatable, Hashable {
    public let version: Int?
    public let limit: Int
    public let saved: [ProjectSkillApprovalEntry]
    public let candidates: [ProjectSkillCandidateEntry]
    public let issues: [ProjectSkillTrustIssueEntry]

    public init(
        version: Int? = nil,
        limit: Int = 0,
        saved: [ProjectSkillApprovalEntry] = [],
        candidates: [ProjectSkillCandidateEntry] = [],
        issues: [ProjectSkillTrustIssueEntry] = []
    ) {
        self.version = version
        self.limit = limit
        self.saved = saved
        self.candidates = candidates
        self.issues = issues
    }
}

public struct ProjectSkillTrustEvaluation: Sendable, Equatable {
    public let trustUnavailable: Bool
    public let issues: [ProjectSkillTrustIssueEntry]
    public let approvedProjectSlugs: Set<String>
    public let unapprovedProjectSlugs: Set<String>
    public let projectCandidateSlugs: Set<String>

    public init(
        trustUnavailable: Bool,
        issues: [ProjectSkillTrustIssueEntry],
        approvedProjectSlugs: Set<String>,
        unapprovedProjectSlugs: Set<String>,
        projectCandidateSlugs: Set<String>
    ) {
        self.trustUnavailable = trustUnavailable
        self.issues = issues
        self.approvedProjectSlugs = approvedProjectSlugs
        self.unapprovedProjectSlugs = unapprovedProjectSlugs
        self.projectCandidateSlugs = projectCandidateSlugs
    }

    public static func evaluate(
        trust: ProjectSkillTrustSnapshot?,
        isError: Bool
    ) -> ProjectSkillTrustEvaluation {
        guard !isError, let trust else {
            return ProjectSkillTrustEvaluation(
                trustUnavailable: true,
                issues: [],
                approvedProjectSlugs: [],
                unapprovedProjectSlugs: [],
                projectCandidateSlugs: []
            )
        }
        var candidates = Set<String>()
        var rawApproved = Set<String>()
        var unapproved = Set<String>()
        for item in trust.candidates {
            let slug = item.approval.slug
            candidates.insert(slug)
            if item.approved {
                rawApproved.insert(slug)
            } else {
                unapproved.insert(slug)
            }
        }
        let approved = rawApproved.subtracting(unapproved)
        return ProjectSkillTrustEvaluation(
            trustUnavailable: false,
            issues: trust.issues,
            approvedProjectSlugs: approved,
            unapprovedProjectSlugs: unapproved,
            projectCandidateSlugs: candidates
        )
    }

    public func isSlashSkillAllowed(_ slug: String, source: String? = nil) -> Bool {
        guard !slug.isEmpty else { return false }
        let normalizedSource = source?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonProjectSources: Set<String> = ["user", "bundled", "product", "builtin", "system", "global"]
        if let normalizedSource, nonProjectSources.contains(normalizedSource) {
            return true
        }
        let isExplicitProjectSource: Bool = {
            guard let normalizedSource, !normalizedSource.isEmpty else { return false }
            return !nonProjectSources.contains(normalizedSource)
        }()
        let isProjectSkill = isExplicitProjectSource || projectCandidateSlugs.contains(slug)
        guard isProjectSkill else { return true }
        guard !trustUnavailable else { return false }
        if unapprovedProjectSlugs.contains(slug) { return false }
        if !issues.isEmpty {
            return approvedProjectSlugs.contains(slug)
        }
        return true
    }
}

public enum WorkflowReplayNodeState: String, Codable, Sendable, Equatable, Hashable {
    case notRun = "not_run"
    case running = "running"
    case awaitingApproval = "awaiting_approval"
    case succeeded = "succeeded"
    case failed = "failed"
    case skipped = "skipped"
    case cancelled = "cancelled"
    case unknown = "unknown"

    public init(wire: String?) {
        let normalized = (wire ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self = WorkflowReplayNodeState(rawValue: normalized) ?? .unknown
    }

    public var labelKo: String {
        switch self {
        case .notRun: return "미실행"
        case .running: return "실행 중"
        case .awaitingApproval: return "승인 대기"
        case .succeeded: return "완료"
        case .failed: return "실패"
        case .skipped: return "건너뜀"
        case .cancelled: return "취소됨"
        case .unknown: return "확인 중"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .running: return .running
        case .awaitingApproval: return .needs
        case .succeeded: return .done
        case .failed: return .failed
        case .skipped, .notRun, .cancelled, .unknown: return .idle
        }
    }
}

public struct WorkflowRunSnapshotNode: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let nodeId: String
    public let stepIndex: Int
    public let stepName: String
    public let kind: String
    public let outputKey: String?
    public let branchCount: Int?
    public let displayState: WorkflowReplayNodeState
    public let thenNextIndex: Int?
    public let elseNextIndex: Int?

    public var id: String { nodeId }

    public init(
        nodeId: String,
        stepIndex: Int,
        stepName: String,
        kind: String,
        outputKey: String? = nil,
        branchCount: Int? = nil,
        displayState: WorkflowReplayNodeState,
        thenNextIndex: Int? = nil,
        elseNextIndex: Int? = nil
    ) {
        self.nodeId = nodeId
        self.stepIndex = stepIndex
        self.stepName = stepName
        self.kind = kind
        self.outputKey = outputKey
        self.branchCount = branchCount
        self.displayState = displayState
        self.thenNextIndex = thenNextIndex
        self.elseNextIndex = elseNextIndex
    }
}

public struct WorkflowRunSnapshot: Codable, Sendable, Equatable, Hashable {
    public let version: Int?
    public let definitionSha256: String?
    public let behaviorSha256: String?
    public let nodes: [WorkflowRunSnapshotNode]

    public init(
        version: Int? = nil,
        definitionSha256: String? = nil,
        behaviorSha256: String? = nil,
        nodes: [WorkflowRunSnapshotNode] = []
    ) {
        self.version = version
        self.definitionSha256 = definitionSha256
        self.behaviorSha256 = behaviorSha256
        self.nodes = nodes
    }
}

public struct WorkflowRunStepRecord: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let nodeId: String
    public let stepIndex: Int
    public let attempt: Int
    public let stepName: String
    public let kind: String
    public let status: String
    public let displayState: WorkflowReplayNodeState
    public let outputKey: String?
    public let inputSummary: String?
    public let outputSummary: String?
    public let reasonCode: String?
    public let startedAt: Int64?
    public let endedAt: Int64?

    public var id: String { "\(nodeId)-\(attempt)" }

    public init(
        nodeId: String,
        stepIndex: Int,
        attempt: Int,
        stepName: String,
        kind: String,
        status: String,
        displayState: WorkflowReplayNodeState,
        outputKey: String? = nil,
        inputSummary: String? = nil,
        outputSummary: String? = nil,
        reasonCode: String? = nil,
        startedAt: Int64? = nil,
        endedAt: Int64? = nil
    ) {
        self.nodeId = nodeId
        self.stepIndex = stepIndex
        self.attempt = attempt
        self.stepName = stepName
        self.kind = kind
        self.status = status
        self.displayState = displayState
        self.outputKey = outputKey
        self.inputSummary = inputSummary
        self.outputSummary = outputSummary
        self.reasonCode = reasonCode
        self.startedAt = startedAt
        self.endedAt = endedAt
    }
}

public struct WorkflowRunReplayDetail: Sendable, Equatable, Hashable {
    public let workflowRun: WorkflowRunSummary?
    public let snapshot: WorkflowRunSnapshot?
    public let steps: [WorkflowRunStepRecord]

    public init(
        workflowRun: WorkflowRunSummary?,
        snapshot: WorkflowRunSnapshot?,
        steps: [WorkflowRunStepRecord]
    ) {
        self.workflowRun = workflowRun
        self.snapshot = snapshot
        self.steps = steps
    }
}

public struct WorkflowTrialUsage: Codable, Sendable, Equatable, Hashable {
    public let modelCalls: Int
    public let tokens: Int
    public let elapsedMs: Int64

    public init(modelCalls: Int = 0, tokens: Int = 0, elapsedMs: Int64 = 0) {
        self.modelCalls = modelCalls
        self.tokens = tokens
        self.elapsedMs = elapsedMs
    }
}

public struct WorkflowTrialStepSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let stepIndex: Int
    public let stepName: String?
    public let kind: String?
    public let status: String
    public let displayState: WorkflowReplayNodeState
    public let reasonCode: String?

    public var id: Int { stepIndex }

    public init(
        stepIndex: Int,
        stepName: String? = nil,
        kind: String? = nil,
        status: String,
        displayState: WorkflowReplayNodeState,
        reasonCode: String? = nil
    ) {
        self.stepIndex = stepIndex
        self.stepName = stepName
        self.kind = kind
        self.status = status
        self.displayState = displayState
        self.reasonCode = reasonCode
    }
}

public struct WorkflowTrialReceiptSummary: Codable, Sendable, Equatable, Hashable {
    public let behaviorSha256: String?
    public let policyEpoch: Int?
    public let toolsSha256: String?
    public let adoptionExpiresAt: Int64?
    public let badgeExpiresAt: Int64?
    public let botPolicyPins: [String: String]?

    public init(
        behaviorSha256: String? = nil,
        policyEpoch: Int? = nil,
        toolsSha256: String? = nil,
        adoptionExpiresAt: Int64? = nil,
        badgeExpiresAt: Int64? = nil,
        botPolicyPins: [String: String]? = nil
    ) {
        self.behaviorSha256 = behaviorSha256
        self.policyEpoch = policyEpoch
        self.toolsSha256 = toolsSha256
        self.adoptionExpiresAt = adoptionExpiresAt
        self.badgeExpiresAt = badgeExpiresAt
        self.botPolicyPins = botPolicyPins
    }
}

public struct WorkflowTrialDetail: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let trialId: String
    public let botId: String
    public let projectId: String?
    public let sourceWorkflowId: String?
    public let status: String
    public let reasonCode: String?
    public let revision: Int
    public let generation: Int
    public let attempt: Int
    public let triggerProfile: String?
    public let usage: WorkflowTrialUsage
    public let steps: [WorkflowTrialStepSummary]
    public let verifiedTrialReceipt: WorkflowTrialReceiptSummary?
    public let nextAction: String?
    public let isRunDoneTruth: Bool

    public var id: String { trialId }

    public init(
        trialId: String,
        botId: String,
        projectId: String? = nil,
        sourceWorkflowId: String? = nil,
        status: String,
        reasonCode: String? = nil,
        revision: Int = 0,
        generation: Int = 0,
        attempt: Int = 0,
        triggerProfile: String? = nil,
        usage: WorkflowTrialUsage = WorkflowTrialUsage(),
        steps: [WorkflowTrialStepSummary] = [],
        verifiedTrialReceipt: WorkflowTrialReceiptSummary? = nil,
        nextAction: String? = nil,
        isRunDoneTruth: Bool = false
    ) {
        self.trialId = trialId
        self.botId = botId
        self.projectId = projectId
        self.sourceWorkflowId = sourceWorkflowId
        self.status = status
        self.reasonCode = reasonCode
        self.revision = revision
        self.generation = generation
        self.attempt = attempt
        self.triggerProfile = triggerProfile
        self.usage = usage
        self.steps = steps
        self.verifiedTrialReceipt = verifiedTrialReceipt
        self.nextAction = nextAction
        self.isRunDoneTruth = isRunDoneTruth
    }

    public var statusLabelKo: String {
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "drafting": return "초안 준비 중"
        case "running": return "시범 실행 중"
        case "repairing": return "개선 중"
        case "awaiting_confirmation", "confirming": return "확인 대기"
        case "passed": return "검증 통과"
        case "adopted": return "적용됨"
        case "failed": return "실패"
        case "cancelled": return "취소됨"
        case "expired": return "만료됨"
        default: return status
        }
    }
}

public enum RemoteEnvironmentFormatters {
    public static func disambiguatedName(
        label: String,
        hostId: String?,
        allLabels: [String]
    ) -> String {
        let trimmed = label.trimmingCharacters(in: .whitespacesAndNewlines)
        let duplicateCount = allLabels.filter {
            $0.trimmingCharacters(in: .whitespacesAndNewlines).caseInsensitiveCompare(trimmed) == .orderedSame
        }.count
        guard duplicateCount > 1,
              let rawId = hostId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawId.isEmpty else {
            return trimmed
        }
        let shortId = String(rawId.prefix(6))
        return "\(trimmed) · \(shortId)"
    }
}

public enum RemoteReadinessStatus: Sendable, Equatable {
    case noRegisteredHost
    case hostOffline(reason: String)
    case setupQueryFailed(reason: String)
    case setupIncompleteDesktopOnly
    case providerDisabled(provider: String)
    case cliUnavailable(provider: String, brokenPath: String?, reason: String?, fixCommand: String?)
    case isolatedProfileUnauthenticated(provider: String)
    case ready(deferredToSession: Bool)

    public var stepNumber: Int {
        switch self {
        case .noRegisteredHost: return 1
        case .hostOffline: return 2
        case .setupQueryFailed: return 3
        case .setupIncompleteDesktopOnly: return 4
        case .providerDisabled: return 5
        case .cliUnavailable: return 6
        case .isolatedProfileUnauthenticated: return 7
        case .ready: return 8
        }
    }

    public var titleKo: String {
        switch self {
        case .noRegisteredHost: return "등록한 호스트가 없어요"
        case .hostOffline: return "호스트에 연결할 수 없어요"
        case .setupQueryFailed: return "초기 설정 상태를 확인하지 못했어요"
        case .setupIncompleteDesktopOnly: return "데스크톱 초기 설정이 필요해요"
        case .providerDisabled(let p): return "\(p) 프로바이더가 꺼져 있어요"
        case .cliUnavailable(let p, _, _, _): return "\(p) 실행 가능한 CLI가 없어요"
        case .isolatedProfileUnauthenticated(let p): return "\(p) 전용 프로필 로그인이 필요해요"
        case .ready(let deferred): return deferred ? "세션 시작 시 확인" : "준비됨"
        }
    }

    public var detailKo: String {
        switch self {
        case .noRegisteredHost:
            return "원격 호스트를 먼저 등록해 주세요."
        case .hostOffline(let reason):
            return reason
        case .setupQueryFailed(let reason):
            return "\(reason) 재조회 전까지 설정 완료 여부를 확정하지 않아요."
        case .setupIncompleteDesktopOnly:
            return "초기 설정 완료는 로컬 데스크톱 소유자만 저장할 수 있어요."
        case .providerDisabled:
            return "컴퓨터 설정에서 프로바이더를 켜면 사용할 수 있어요."
        case .cliUnavailable(_, let path, let reason, let fix):
            var parts: [String] = []
            if let path, !path.isEmpty { parts.append("경로: \(path)") }
            if let reason, !reason.isEmpty { parts.append(reason) }
            if let fix, !fix.isEmpty { parts.append("복구 명령: \(fix)") }
            return parts.isEmpty ? "CLI가 설치되지 않았어요." : parts.joined(separator: " · ")
        case .isolatedProfileUnauthenticated:
            return "호스트 전역 CLI 로그인과 별도로 전용 프로필 인증이 필요해요."
        case .ready(let deferred):
            return deferred ? "첫 대화를 시작할 때 로그인 상태를 확인해요." : "이 환경에서 바로 작업할 수 있어요."
        }
    }
}

public enum RemoteReadinessEvaluator {
    public static func evaluate(
        hasHost: Bool,
        isOffline: Bool,
        offlineReason: String?,
        hostMode: HostMode?,
        requiresRepair: Bool,
        setupQueryError: String?,
        setupCompleted: Bool?,
        providerName: String? = nil,
        providerEnabled: Bool = true,
        cliAvailable: Bool = true,
        brokenPath: String? = nil,
        brokenReason: String? = nil,
        fixCommand: String? = nil,
        isolatedProfileNeedsAuth: Bool = false,
        loginDeferredToSession: Bool = false
    ) -> RemoteReadinessStatus {
        if !hasHost {
            return .noRegisteredHost
        }
        if requiresRepair {
            return .hostOffline(reason: "기기 연결이 철회되었거나 만료됐어요. 기기를 다시 등록해 주세요.")
        }
        if let hostMode, hostMode != .normal {
            return .hostOffline(reason: "호스트 상태(\(hostMode.rawValue)) 때문에 연결할 수 없어요.")
        }
        if isOffline {
            return .hostOffline(reason: offlineReason?.isEmpty == false ? offlineReason! : "호스트 연결이 끊겨 있어요.")
        }
        if let setupQueryError, !setupQueryError.isEmpty {
            return .setupQueryFailed(reason: setupQueryError)
        }
        if setupCompleted == false {
            return .setupIncompleteDesktopOnly
        }
        let targetProvider = providerName ?? "프로바이더"
        if !providerEnabled {
            return .providerDisabled(provider: targetProvider)
        }
        if !cliAvailable {
            return .cliUnavailable(
                provider: targetProvider,
                brokenPath: brokenPath,
                reason: brokenReason,
                fixCommand: fixCommand
            )
        }
        if isolatedProfileNeedsAuth {
            return .isolatedProfileUnauthenticated(provider: targetProvider)
        }
        return .ready(deferredToSession: loginDeferredToSession)
    }
}
