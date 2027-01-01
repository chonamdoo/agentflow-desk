import Foundation

/// Server execution pipeline mode for a bot (`single_pass` or `rewrite_and_execute`).
public enum BotExecutionMode: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case singlePass = "single_pass"
    case rewriteAndExecute = "rewrite_and_execute"

    public init(rawOptional: String?) {
        let normalized = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch normalized {
        case Self.rewriteAndExecute.rawValue:
            self = .rewriteAndExecute
        default:
            self = .singlePass
        }
    }

    public var isDeepDrill: Bool {
        self == .rewriteAndExecute
    }
}

public enum BotToolActivityKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case tool
    case skill
    case bot
}

public struct BotToolActivity: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let kind: BotToolActivityKind
    public let name: String
    public let detail: String?

    public init(id: String? = nil, kind: BotToolActivityKind, name: String, detail: String? = nil) {
        let cleanedDetail = detail?.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalizedDetail = (cleanedDetail?.isEmpty == false) ? cleanedDetail : nil
        self.id = id ?? "\(kind.rawValue):\(name):\(normalizedDetail ?? "")"
        self.kind = kind
        self.name = name
        self.detail = normalizedDetail
    }

    public var displayLabelKo: String {
        switch kind {
        case .skill:
            return "스킬 · \(name)"
        case .bot:
            let handle = name.hasPrefix("@") ? name : "@\(name)"
            return "협업 · \(handle)"
        case .tool:
            return "도구 · \(name)"
        }
    }
}

public enum BotChatRole: String, Codable, Sendable, Equatable, Hashable {
    case user
    case assistant
    case system
    case tool

    public init(rawOptional: String?) {
        switch rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "user", "owner":
            self = .user
        case "assistant", "bot":
            self = .assistant
        case "system":
            self = .system
        case "tool":
            self = .tool
        default:
            self = .assistant
        }
    }
}

public enum BotMessagePhase: String, Codable, Sendable, Equatable, Hashable {
    case pending
    case pass1
    case pass2
    case done
    case failed
    case unknown

    public init(rawOptional: String?) {
        switch rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "pending":
            self = .pending
        case "pass1":
            self = .pass1
        case "pass2":
            self = .pass2
        case "done":
            self = .done
        case "failed":
            self = .failed
        default:
            self = .unknown
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try? container.decode(String.self)
        self = BotMessagePhase(rawOptional: raw)
    }

    public var isFinal: Bool {
        self == .done || self == .failed
    }

    public var isInProgress: Bool {
        self == .pending || self == .pass1 || self == .pass2
    }
}

public struct BotChatMessage: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let messageId: String
    public let conversationId: String
    public let botId: String
    public let seq: Int
    public let role: BotChatRole
    public let content: String
    public let linkedRunId: String?
    public let linkedApprovalId: String?
    public let statusCode: String?
    public let reasonCode: String?
    public let toolEvents: [BotToolActivity]
    public let createdAt: Date?
    public let contentRevision: Int?
    public let phase: BotMessagePhase
    public let isFinal: Bool?

    public var id: String { messageId }

    public var isFinalPhase: Bool {
        phase.isFinal
    }

    public var isInProgress: Bool {
        phase.isInProgress
    }

    private enum CodingKeys: String, CodingKey {
        case messageId
        case conversationId
        case botId
        case seq
        case role
        case content
        case linkedRunId
        case linkedApprovalId
        case statusCode
        case reasonCode
        case toolEvents
        case createdAt
        case contentRevision
        case phase
        case isFinal
    }

    public init(
        messageId: String,
        conversationId: String = "",
        botId: String = "",
        seq: Int = 0,
        role: BotChatRole,
        content: String,
        linkedRunId: String? = nil,
        linkedApprovalId: String? = nil,
        statusCode: String? = nil,
        reasonCode: String? = nil,
        toolEvents: [BotToolActivity] = [],
        createdAt: Date? = nil,
        contentRevision: Int? = nil,
        phase: BotMessagePhase = .unknown,
        isFinal: Bool? = nil
    ) {
        self.messageId = messageId
        self.conversationId = conversationId
        self.botId = botId
        self.seq = seq
        self.role = role
        self.content = content
        self.linkedRunId = linkedRunId
        self.linkedApprovalId = linkedApprovalId
        self.statusCode = statusCode
        self.reasonCode = reasonCode
        self.toolEvents = toolEvents
        self.createdAt = createdAt
        self.contentRevision = contentRevision
        self.phase = phase
        self.isFinal = isFinal
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.messageId = try container.decode(String.self, forKey: .messageId)
        self.conversationId = try container.decodeIfPresent(String.self, forKey: .conversationId) ?? ""
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId) ?? ""
        self.seq = try container.decodeIfPresent(Int.self, forKey: .seq) ?? 0
        self.role = try container.decodeIfPresent(BotChatRole.self, forKey: .role) ?? .assistant
        self.content = try container.decodeIfPresent(String.self, forKey: .content) ?? ""
        self.linkedRunId = try container.decodeIfPresent(String.self, forKey: .linkedRunId)
        self.linkedApprovalId = try container.decodeIfPresent(String.self, forKey: .linkedApprovalId)
        self.statusCode = try container.decodeIfPresent(String.self, forKey: .statusCode)
        self.reasonCode = try container.decodeIfPresent(String.self, forKey: .reasonCode)
        self.toolEvents = try container.decodeIfPresent([BotToolActivity].self, forKey: .toolEvents) ?? []
        self.createdAt = try container.decodeIfPresent(Date.self, forKey: .createdAt)
        self.contentRevision = try container.decodeIfPresent(Int.self, forKey: .contentRevision)
        let rawPhase = try? container.decodeIfPresent(String.self, forKey: .phase)
        self.phase = BotMessagePhase(rawOptional: rawPhase)
        self.isFinal = try? container.decodeIfPresent(Bool.self, forKey: .isFinal)
    }

    public func withToolEvents(_ nextToolEvents: [BotToolActivity]) -> BotChatMessage {
        BotChatMessage(
            messageId: messageId,
            conversationId: conversationId,
            botId: botId,
            seq: seq,
            role: role,
            content: content,
            linkedRunId: linkedRunId,
            linkedApprovalId: linkedApprovalId,
            statusCode: statusCode,
            reasonCode: reasonCode,
            toolEvents: nextToolEvents,
            createdAt: createdAt,
            contentRevision: contentRevision,
            phase: phase,
            isFinal: isFinal
        )
    }
}

public struct BotChatThread: Sendable, Equatable, Hashable {
    public let conversationId: String?
    public let messages: [BotChatMessage]

    public init(conversationId: String? = nil, messages: [BotChatMessage] = []) {
        self.conversationId = conversationId
        self.messages = messages
    }
}

public struct BotChatSendResult: Sendable, Equatable, Hashable {
    public let conversationId: String?
    public let linkedRunId: String?
    public let userMessage: BotChatMessage?
    public let assistantMessage: BotChatMessage?

    public init(
        conversationId: String? = nil,
        linkedRunId: String? = nil,
        userMessage: BotChatMessage? = nil,
        assistantMessage: BotChatMessage? = nil
    ) {
        self.conversationId = conversationId
        self.linkedRunId = linkedRunId
        self.userMessage = userMessage
        self.assistantMessage = assistantMessage
    }
}

public struct BotStopTarget: Hashable, Sendable {
    public let botId: String
    public let conversationId: String
    public let messageId: String

    public init(
        botId: String,
        conversationId: String,
        messageId: String
    ) {
        self.botId = botId
        self.conversationId = conversationId
        self.messageId = messageId
    }
}

public struct BotStopKey: Hashable, Sendable {
    public let generation: Int
    public let target: BotStopTarget

    public init(generation: Int, target: BotStopTarget) {
        self.generation = generation
        self.target = target
    }
}

public enum BotStopPhase: Equatable, Sendable {
    case inFlight
    case requested
    case unconfirmed(String)

    public var isInProgress: Bool {
        switch self {
        case .inFlight, .requested:
            return true
        case .unconfirmed:
            return false
        }
    }
}

public struct BotStopRecord: Equatable, Sendable {
    public let requestId: Int
    public let phase: BotStopPhase

    public init(requestId: Int, phase: BotStopPhase) {
        self.requestId = requestId
        self.phase = phase
    }
}

public struct BotChatPollPolicy: Sendable, Equatable {
    public let activeIntervalSeconds: TimeInterval
    public let idleIntervalSeconds: TimeInterval
    public let maxActivePolls: Int

    public init(
        activeIntervalSeconds: TimeInterval = 2,
        idleIntervalSeconds: TimeInterval = 10,
        maxActivePolls: Int = 180
    ) {
        self.activeIntervalSeconds = activeIntervalSeconds
        self.idleIntervalSeconds = idleIntervalSeconds
        self.maxActivePolls = maxActivePolls
    }

    public static let `default` = BotChatPollPolicy()

    public static func activeMessageIds(in messages: [BotChatMessage]) -> [String] {
        messages
            .filter { $0.role == .assistant && $0.phase.isInProgress }
            .map(\.messageId)
            .sorted()
    }

    public static func hasInProgressAssistantMessage(in messages: [BotChatMessage]) -> Bool {
        !activeMessageIds(in: messages).isEmpty
    }

    public func nextStep(
        hasActiveTurn: Bool,
        activePolls: Int
    ) -> (delaySeconds: TimeInterval, nextActivePolls: Int)? {
        guard hasActiveTurn else {
            return nil
        }
        if activePolls < maxActivePolls {
            return (activeIntervalSeconds, activePolls + 1)
        }
        return (idleIntervalSeconds, activePolls)
    }
}

public enum BotProfilePreset: Int, CaseIterable, Codable, Sendable {
    case circle, hexagon, drop, triangle, cloud, shield, egg, star
    case cat, flower, heart, gem, rabbit, ghost, leaf, bear

    public static let count = 16
    public static let fallbackPaletteCount = 7

    public static func fnv1a64(_ value: String) -> UInt64 {
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        for byte in value.utf8 {
            hash ^= UInt64(byte)
            hash = hash &* 0x0000_0100_0000_01b3
        }
        return hash
    }

    public static func fallbackIndex(for fallbackKey: String, paletteLength: Int = fallbackPaletteCount) -> Int {
        let len = max(paletteLength, 1)
        return Int(fnv1a64(fallbackKey) % UInt64(len))
    }

    public static func resolve(
        avatarSeed: String?,
        fallbackKey: String,
        paletteLength: Int = fallbackPaletteCount
    ) -> BotProfilePreset {
        let len = max(paletteLength, 1)
        if let seed = avatarSeed?.trimmingCharacters(in: .whitespacesAndNewlines), !seed.isEmpty,
           seed.hasPrefix("preset:") {
            let raw = seed.dropFirst(7).trimmingCharacters(in: .whitespacesAndNewlines)
            if !raw.isEmpty, raw.allSatisfy({ $0.isASCII && $0.isNumber }), let index = UInt64(raw) {
                let resolved = index < UInt64(count) ? Int(index) : Int(index % UInt64(len))
                if let preset = BotProfilePreset(rawValue: resolved) {
                    return preset
                }
            }
        }
        return BotProfilePreset(rawValue: fallbackIndex(for: fallbackKey, paletteLength: len)) ?? .circle
    }

    public init?(seed: String?) {
        guard let seed else { return nil }
        let trimmed = seed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("preset:") else { return nil }
        let raw = trimmed.dropFirst(7).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty, raw.allSatisfy({ $0.isASCII && $0.isNumber }), let index = UInt64(raw) else { return nil }
        let resolved = index < UInt64(Self.count) ? Int(index) : Int(index % UInt64(Self.fallbackPaletteCount))
        self.init(rawValue: resolved)
    }

    public var localizedLabelKo: String {
        switch self {
        case .circle: "원"
        case .hexagon: "육각형"
        case .drop: "물방울"
        case .triangle: "삼각형"
        case .cloud: "구름"
        case .shield: "방패"
        case .egg: "달걀"
        case .star: "별"
        case .cat: "고양이"
        case .flower: "꽃"
        case .heart: "하트"
        case .gem: "보석"
        case .rabbit: "토끼"
        case .ghost: "유령"
        case .leaf: "잎사귀"
        case .bear: "곰"
        }
    }
}

public struct BotSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let slug: String
    public let displayName: String
    public let role: String
    public let state: BotCharacterState
    public let serverState: String?
    public let cardState: CardState
    public let autonomyLevel: Int
    public let policyEpoch: Int
    public let pendingApprovals: Int
    public let activeRunId: String?
    public let avatarURL: URL?
    public let avatarPreset: BotProfilePreset?
    public let executionMode: BotExecutionMode
    public let writeMode: String?

    public init(
        id: String,
        slug: String,
        displayName: String,
        role: String,
        state: BotCharacterState,
        serverState: String? = nil,
        cardState: CardState,
        autonomyLevel: Int,
        policyEpoch: Int,
        pendingApprovals: Int,
        activeRunId: String? = nil,
        avatarURL: URL? = nil,
        avatarPreset: BotProfilePreset? = nil,
        executionMode: BotExecutionMode = .singlePass,
        writeMode: String? = nil
    ) {
        self.id = id
        self.slug = slug
        self.displayName = displayName
        self.role = role
        self.state = state
        self.serverState = serverState
        self.cardState = cardState
        self.autonomyLevel = autonomyLevel
        self.policyEpoch = policyEpoch
        self.pendingApprovals = pendingApprovals
        self.activeRunId = activeRunId
        self.avatarURL = avatarURL
        self.avatarPreset = avatarPreset
        self.executionMode = executionMode
        self.writeMode = writeMode
    }

    public var resolvedAvatarPreset: BotProfilePreset {
        avatarPreset ?? BotProfilePreset.resolve(avatarSeed: nil, fallbackKey: id)
    }

    public var visualIdentity: BotVisualIdentity {
        BotVisualIdentity.derived(from: id)
    }

    public var approvalMode: ApprovalMode {
        ApprovalMode(autonomyLevel: autonomyLevel)
    }
}

public struct DeliverableReceipt: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let runId: String
    public let type: String
    public let artifactSha256: String
    public let sealedSha256: String?
    public let gitSha: String?
    public let verifiedChecks: [String]
    public let unverifiedChecks: [String]
    public let sealedAt: Date?

    public init(
        id: String,
        runId: String,
        type: String,
        artifactSha256: String,
        sealedSha256: String?,
        gitSha: String? = nil,
        verifiedChecks: [String] = [],
        unverifiedChecks: [String] = [],
        sealedAt: Date? = nil
    ) {
        self.id = id
        self.runId = runId
        self.type = type
        self.artifactSha256 = artifactSha256
        self.sealedSha256 = sealedSha256
        self.gitSha = gitSha
        self.verifiedChecks = verifiedChecks
        self.unverifiedChecks = unverifiedChecks
        self.sealedAt = sealedAt
    }

    public var primaryActionLabelKo: String {
        UserFacingCopy.deliverableActionLabelKo(self)
    }
}

public struct AuthoritySummary: Sendable, Equatable, Hashable {
    public let title: String
    public let runId: String
    public let sha256: String
    public let gitSha: String?
    public let facts: [AuthorityFact]
    public let diagnosticFacts: [AuthorityFact]
    public let exitCode: AfExitCode?

    public init(
        title: String,
        runId: String,
        sha256: String,
        gitSha: String? = nil,
        facts: [AuthorityFact],
        diagnosticFacts: [AuthorityFact] = [],
        exitCode: AfExitCode? = nil
    ) {
        self.title = title
        self.runId = runId
        self.sha256 = sha256
        self.gitSha = gitSha
        self.facts = facts
        self.diagnosticFacts = diagnosticFacts
        self.exitCode = exitCode
    }
}

public struct AuthorityFact: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let value: String

    public init(id: String? = nil, label: String, value: String) {
        self.id = id ?? label
        self.label = label
        self.value = value
    }
}

public struct DiffHunkLine: Identifiable, Sendable, Equatable, Hashable {
    public enum Kind: String, Sendable, Equatable, Hashable {
        case context
        case addition
        case deletion
    }

    public let id: String
    public let oldLine: Int?
    public let newLine: Int?
    public let kind: Kind
    public let text: String

    public init(id: String, oldLine: Int?, newLine: Int?, kind: Kind, text: String) {
        self.id = id
        self.oldLine = oldLine
        self.newLine = newLine
        self.kind = kind
        self.text = text
    }
}

public struct DiffFile: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let path: String
    public let additions: Int
    public let deletions: Int
    public let lines: [DiffHunkLine]

    public init(id: String? = nil, path: String, additions: Int, deletions: Int, lines: [DiffHunkLine]) {
        self.id = id ?? path
        self.path = path
        self.additions = additions
        self.deletions = deletions
        self.lines = lines
    }
}

public enum IntegrationAuthKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case oauth = "oauth"
    case headerOrKey = "header_or_key"
    case none = "none"
    case unknown = "unknown"

    public init(rawOptional: String?) {
        guard let raw = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            self = .unknown
            return
        }
        self = IntegrationAuthKind(rawValue: raw) ?? .unknown
    }

    public var labelKo: String {
        switch self {
        case .oauth: return "OAuth"
        case .headerOrKey: return "헤더/키 인증"
        case .none: return "인증 없음"
        case .unknown: return "연결됨"
        }
    }
}

public struct McpInstallSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let installId: String
    public let titleKo: String
    public let transport: String
    public let riskTier: String
    public let pinnedVersion: String
    public let enabled: Bool
    public let targetBotIds: [String]
    public let lastTestOk: Bool?
    public let lastToolCount: Int?
    public let authKind: IntegrationAuthKind?

    public var id: String { installId }

    public init(
        installId: String,
        titleKo: String,
        transport: String,
        riskTier: String,
        pinnedVersion: String,
        enabled: Bool,
        targetBotIds: [String],
        lastTestOk: Bool? = nil,
        lastToolCount: Int? = nil,
        authKind: IntegrationAuthKind? = nil
    ) {
        self.installId = installId
        self.titleKo = titleKo
        self.transport = transport
        self.riskTier = riskTier
        self.pinnedVersion = pinnedVersion
        self.enabled = enabled
        self.targetBotIds = targetBotIds
        self.lastTestOk = lastTestOk
        self.lastToolCount = lastToolCount
        self.authKind = authKind
    }

    public func isAttached(toBot botId: String) -> Bool {
        enabled && targetBotIds.contains(botId)
    }

    public func attachmentLabelKo(forBot botId: String) -> String {
        isAttached(toBot: botId) ? "연결됨" : "연결 안 됨"
    }

    public func attachmentTone(forBot botId: String) -> StatusTone {
        isAttached(toBot: botId) ? .done : .idle
    }

    public func botStatusDetailKo(forBot botId: String) -> String {
        if isAttached(toBot: botId) {
            return "\(transport) · \(healthLabelKo)"
        }
        if !enabled {
            return "\(transport) · 비활성"
        }
        return "\(transport) · 이 봇에 연결 안 됨"
    }

    public var healthLabelKo: String {
        if lastTestOk == true {
            return "정상 · \(lastToolCount ?? 0)도구"
        }
        if lastTestOk == false {
            return "연결 오류"
        }
        return "미점검"
    }
}

// MARK: - BB-6: Bot Built-in Browser

public enum BotBrowserStepKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case open
    case snapshot
    case screenshot
    case extract
    case click
    case type
    case close

    public var labelKo: String {
        switch self {
        case .open: return "열기"
        case .snapshot: return "화면 읽기"
        case .screenshot: return "화면 캡처"
        case .extract: return "내용 추출"
        case .click: return "클릭"
        case .type: return "입력"
        case .close: return "닫기"
        }
    }

    public var isMutating: Bool {
        self == .click || self == .type
    }
}

public enum BotBrowserStepStatus: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case running
    case succeeded
    case failed
    case waitingApproval = "waiting_approval"
    case blockedWall = "blocked_wall"

    public var labelKo: String {
        switch self {
        case .running: return "진행 중"
        case .succeeded: return "완료"
        case .failed: return "실패"
        case .waitingApproval: return "확인 대기"
        case .blockedWall: return "확인 필요"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .running: return .running
        case .succeeded: return .done
        case .failed: return .failed
        case .waitingApproval, .blockedWall: return .needs
        }
    }
}

public enum BotBrowserWallKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case interstitial
    case captcha
    case signIn = "sign_in"
    case twoFactor = "two_factor"

    public var labelKo: String {
        switch self {
        case .interstitial: return "접속 확인"
        case .captcha: return "보안 문자"
        case .signIn: return "로그인"
        case .twoFactor: return "2단계 인증"
        }
    }
}

public struct BotBrowserStep: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let stepId: String
    public let botId: String
    public let runId: String?
    public let kind: BotBrowserStepKind
    public let url: String
    public let origin: String
    public let title: String?
    public let status: BotBrowserStepStatus
    public let summary: String?
    public let artifactId: String?
    public let wallKind: BotBrowserWallKind?
    public let at: String

    public var id: String { stepId }

    public init(
        stepId: String,
        botId: String,
        runId: String? = nil,
        kind: BotBrowserStepKind,
        url: String,
        origin: String,
        title: String? = nil,
        status: BotBrowserStepStatus,
        summary: String? = nil,
        artifactId: String? = nil,
        wallKind: BotBrowserWallKind? = nil,
        at: String = ""
    ) {
        self.stepId = stepId
        self.botId = botId
        self.runId = runId
        self.kind = kind
        self.url = url
        self.origin = origin
        self.title = title
        self.status = status
        self.summary = summary
        self.artifactId = artifactId
        self.wallKind = wallKind
        self.at = at
    }
}

public struct BotBrowserScreenshot: Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let runId: String?
    public let artifactId: String
    public let url: String
    public let origin: String
    public let width: Int
    public let height: Int
    public let redacted: Bool
    public let capturedAt: String

    public init(
        botId: String,
        runId: String? = nil,
        artifactId: String,
        url: String,
        origin: String,
        width: Int,
        height: Int,
        redacted: Bool = false,
        capturedAt: String = ""
    ) {
        self.botId = botId
        self.runId = runId
        self.artifactId = artifactId
        self.url = url
        self.origin = origin
        self.width = width
        self.height = height
        self.redacted = redacted
        self.capturedAt = capturedAt
    }
}

public struct BotBrowserWallAlert: Codable, Sendable, Equatable, Hashable {
    public static let canonicalTitleKo = "보안 확인이 필요해 브라우저 작업을 멈췄습니다"
    public static let guideKo = "봇은 비밀번호를 입력하거나 보안 확인을 건너뛰지 않아요. 로그인한 뒤 이 일을 이어서 하는 기능은 없어요. 작업 끝내기는 완료로, 그만두기는 취소로 남아요."

    public let botId: String
    public let runId: String?
    public let wallKind: BotBrowserWallKind
    public let url: String
    public let origin: String
    public let siteEtld1: String
    public let signal: String
    public let artifactId: String?
    public let message: String
    public let at: String

    public init(
        botId: String,
        runId: String? = nil,
        wallKind: BotBrowserWallKind,
        url: String,
        origin: String,
        siteEtld1: String,
        signal: String,
        artifactId: String? = nil,
        message: String,
        at: String = ""
    ) {
        self.botId = botId
        self.runId = runId
        self.wallKind = wallKind
        self.url = url
        self.origin = origin
        self.siteEtld1 = siteEtld1
        self.signal = signal
        self.artifactId = artifactId
        self.message = message
        self.at = at
    }
}

public struct BotBrowserWebExtract: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let origin: String
    public let url: String
    public let text: String
    public let at: String

    public init(id: String, origin: String, url: String, text: String, at: String = "") {
        self.id = id
        self.origin = origin
        self.url = url
        self.text = text
        self.at = at
    }
}

public struct BotBrowserCapabilities: Codable, Sendable, Equatable, Hashable {
    public let readEnabled: Bool
    public let interactEnabled: Bool

    public init(readEnabled: Bool = false, interactEnabled: Bool = false) {
        self.readEnabled = readEnabled
        self.interactEnabled = interactEnabled
    }

    public var statusLabelKo: String {
        if readEnabled && interactEnabled {
            return "내장 브라우저 · 조작 확인 필요"
        }
        if readEnabled {
            return "내장 브라우저 · 읽기 전용"
        }
        return "내장 브라우저 꺼짐"
    }
}

public struct BotBrowserActivityState: Sendable, Equatable, Hashable {
    public var capabilities: BotBrowserCapabilities
    public var steps: [BotBrowserStep]
    public var latestScreenshot: BotBrowserScreenshot?
    public var wallAlert: BotBrowserWallAlert?
    public var webExtracts: [BotBrowserWebExtract]

    public init(
        capabilities: BotBrowserCapabilities = BotBrowserCapabilities(),
        steps: [BotBrowserStep] = [],
        latestScreenshot: BotBrowserScreenshot? = nil,
        wallAlert: BotBrowserWallAlert? = nil,
        webExtracts: [BotBrowserWebExtract] = []
    ) {
        self.capabilities = capabilities
        self.steps = steps
        self.latestScreenshot = latestScreenshot
        self.wallAlert = wallAlert
        self.webExtracts = webExtracts
    }

    public var currentOrigin: String? {
        wallAlert?.origin ?? latestScreenshot?.origin ?? steps.last?.origin
    }

    public var currentUrl: String? {
        wallAlert?.url ?? latestScreenshot?.url ?? steps.last?.url
    }

    public var activeScreenshotArtifactId: String? {
        wallAlert?.artifactId ?? latestScreenshot?.artifactId ?? steps.last(where: { $0.artifactId != nil })?.artifactId
    }

    public var hasActivity: Bool {
        !steps.isEmpty || latestScreenshot != nil || wallAlert != nil || !webExtracts.isEmpty
    }

    public var isRunning: Bool {
        steps.last?.status == .running && wallAlert == nil
    }
}

// MARK: - WF-5: Routines & Workflows

public struct BotRoutineSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let routineId: String
    public let botId: String
    public let botName: String
    public let title: String?
    public let promptMd: String?
    public let triggerKind: String
    public let state: String
    public let watchDisabled: Bool
    public let cron: String?
    public let timeOfDay: String?
    public let timezone: String?
    public let timezoneRule: String?
    public let scheduleMode: String?
    public let scheduleSummary: String?
    public let daysOfWeek: [Int]
    public let dayOfMonth: Int?
    public let intervalMinutes: Int?
    public let intervalHours: Int?
    public let deepDrill: Bool
    public let nextRunAtMs: Int64?
    public let consecutiveErrors: Int
    public let needsYouCardId: String?

    public var id: String { routineId }

    public init(
        routineId: String,
        botId: String = "",
        botName: String = "",
        title: String? = nil,
        promptMd: String? = nil,
        triggerKind: String = "schedule",
        state: String = "paused",
        watchDisabled: Bool = true,
        cron: String? = nil,
        timeOfDay: String? = nil,
        timezone: String? = nil,
        timezoneRule: String? = nil,
        scheduleMode: String? = nil,
        scheduleSummary: String? = nil,
        daysOfWeek: [Int] = [],
        dayOfMonth: Int? = nil,
        intervalMinutes: Int? = nil,
        intervalHours: Int? = nil,
        deepDrill: Bool = false,
        nextRunAtMs: Int64? = nil,
        consecutiveErrors: Int = 0,
        needsYouCardId: String? = nil
    ) {
        self.routineId = routineId
        self.botId = botId
        self.botName = botName
        self.title = title
        self.promptMd = promptMd
        self.triggerKind = triggerKind
        self.state = state
        self.watchDisabled = watchDisabled
        self.cron = cron
        self.timeOfDay = timeOfDay
        self.timezone = timezone
        self.timezoneRule = timezoneRule
        self.scheduleMode = scheduleMode
        self.scheduleSummary = scheduleSummary
        self.daysOfWeek = daysOfWeek
        self.dayOfMonth = dayOfMonth
        self.intervalMinutes = intervalMinutes
        self.intervalHours = intervalHours
        self.deepDrill = deepDrill
        self.nextRunAtMs = nextRunAtMs
        self.consecutiveErrors = consecutiveErrors
        self.needsYouCardId = needsYouCardId
    }

    public var isExplicitLocalTimezoneRule: Bool {
        timezoneRule?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "local"
    }

    public var effectiveTimezoneRule: String {
        isExplicitLocalTimezoneRule ? "local" : "legacy"
    }

    public var timezoneRuleLabelKo: String {
        isExplicitLocalTimezoneRule ? "지역 시간대" : "기존 규칙"
    }

    public var isTimedSchedule: Bool {
        let mode = (scheduleMode ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return mode != "off" && mode != "first_chat"
    }

    public var isPaused: Bool {
        watchDisabled || state.lowercased() == "paused"
    }

    public var displayTitleKo: String {
        if let title, !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return title
        }
        return routineId
    }

    public var nextRunDate: Date? {
        guard let nextRunAtMs else { return nil }
        return Date(timeIntervalSince1970: Double(nextRunAtMs) / 1000.0)
    }

    public var statusLabelKo: String {
        if state.lowercased() == "needs_you" || needsYouCardId != nil {
            return UserFacingCopy.needsConfirmationLabel
        }
        return isPaused ? "멈춤" : "켜짐"
    }

    public var statusTone: StatusTone {
        if state.lowercased() == "needs_you" || needsYouCardId != nil {
            return .needs
        }
        return isPaused ? .failed : .done
    }

    public func withPaused(_ paused: Bool, state nextState: String? = nil) -> BotRoutineSummary {
        BotRoutineSummary(
            routineId: routineId,
            botId: botId,
            botName: botName,
            title: title,
            promptMd: promptMd,
            triggerKind: triggerKind,
            state: nextState ?? (paused ? "paused" : "enabled"),
            watchDisabled: paused,
            cron: cron,
            timeOfDay: timeOfDay,
            timezone: timezone,
            timezoneRule: timezoneRule,
            scheduleMode: scheduleMode,
            scheduleSummary: scheduleSummary,
            daysOfWeek: daysOfWeek,
            dayOfMonth: dayOfMonth,
            intervalMinutes: intervalMinutes,
            intervalHours: intervalHours,
            deepDrill: deepDrill,
            nextRunAtMs: nextRunAtMs,
            consecutiveErrors: consecutiveErrors,
            needsYouCardId: needsYouCardId
        )
    }
}

public struct ScheduleUpcomingItem: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let routineId: String
    public let botId: String
    public let botName: String
    public let title: String
    public let scheduledAtMs: Int64
    public let status: String
    public let scheduleSummary: String

    public var id: String { "\(botId):\(routineId):\(scheduledAtMs)" }
    public var isRunning: Bool { status.lowercased() == "running" }

    public init(
        routineId: String,
        botId: String,
        botName: String,
        title: String,
        scheduledAtMs: Int64,
        status: String,
        scheduleSummary: String
    ) {
        self.routineId = routineId
        self.botId = botId
        self.botName = botName
        self.title = title
        self.scheduledAtMs = scheduledAtMs
        self.status = status
        self.scheduleSummary = scheduleSummary
    }
}

public struct ScheduleCalendarSnapshot: Codable, Sendable, Equatable {
    public let timezone: String
    public let routines: [BotRoutineSummary]
    public let upcoming: [ScheduleUpcomingItem]
    public let calendarOccurrences: [ScheduleCalendarOccurrence]?

    private enum CodingKeys: String, CodingKey {
        case timezone, routines, upcoming
        case calendarOccurrences = "occurrences"
    }

    public var occurrences: [ScheduleCalendarOccurrence] { calendarOccurrences ?? [] }

    public var upcomingRows: [ScheduleUpcomingItem] {
        guard calendarOccurrences != nil else { return upcoming }
        return upcoming.filter(\.isRunning)
    }

    public var upcomingHeading: String {
        guard calendarOccurrences == nil else { return "실행 중" }
        guard upcoming.contains(where: \.isRunning) else { return "예정된 실행" }
        return upcoming.allSatisfy(\.isRunning) ? "실행 중" : "예정 및 실행 중"
    }

    public init(
        timezone: String = "Asia/Seoul",
        routines: [BotRoutineSummary] = [],
        upcoming: [ScheduleUpcomingItem] = [],
        occurrences: [ScheduleCalendarOccurrence]? = nil
    ) {
        self.timezone = timezone
        self.routines = routines
        self.upcoming = upcoming
        self.calendarOccurrences = occurrences
    }
}

public struct ParsedScheduleDraft: Codable, Sendable, Equatable {
    public let title: String
    public let promptMd: String
    public let scheduleMode: String
    public let timeOfDay: String?
    public let daysOfWeek: [Int]
    public let dayOfMonth: Int?
    public let cron: String?
    public let timezone: String?
    public let deepDrill: Bool
    public let scheduleSummary: String

    public init(
        title: String,
        promptMd: String,
        scheduleMode: String = "daily",
        timeOfDay: String? = nil,
        daysOfWeek: [Int] = [],
        dayOfMonth: Int? = nil,
        cron: String? = nil,
        timezone: String? = nil,
        deepDrill: Bool = false,
        scheduleSummary: String = ""
    ) {
        self.title = title
        self.promptMd = promptMd
        self.scheduleMode = scheduleMode
        self.timeOfDay = timeOfDay
        self.daysOfWeek = daysOfWeek
        self.dayOfMonth = dayOfMonth
        self.cron = cron
        self.timezone = timezone
        self.deepDrill = deepDrill
        self.scheduleSummary = scheduleSummary
    }
}

public struct RoutineWriteSpec: Sendable, Equatable {
    public let title: String
    public let promptMd: String
    public let scheduleMode: String
    public let timeOfDay: String?
    public let daysOfWeek: [Int]?
    public let dayOfMonth: Int?
    public let intervalMinutes: Int?
    public let intervalHours: Int?
    public let cron: String?
    public let timezone: String
    public let timezoneRule: String?
    public let deepDrill: Bool
    public let paused: Bool?
    public let omitScheduleFields: Bool
    public let omitTimezone: Bool
    public let omitTimezoneRule: Bool
    public let omitDeepDrill: Bool

    public init(
        title: String,
        promptMd: String,
        scheduleMode: String = "daily",
        timeOfDay: String? = "09:00",
        daysOfWeek: [Int]? = nil,
        dayOfMonth: Int? = nil,
        intervalMinutes: Int? = nil,
        intervalHours: Int? = nil,
        cron: String? = nil,
        timezone: String = "Asia/Seoul",
        timezoneRule: String? = nil,
        deepDrill: Bool = false,
        paused: Bool? = false,
        omitScheduleFields: Bool = false,
        omitTimezone: Bool = false,
        omitTimezoneRule: Bool = false,
        omitDeepDrill: Bool = false
    ) {
        self.title = title
        self.promptMd = promptMd
        self.scheduleMode = scheduleMode
        self.timeOfDay = timeOfDay
        self.daysOfWeek = daysOfWeek
        self.dayOfMonth = dayOfMonth
        self.intervalMinutes = intervalMinutes
        self.intervalHours = intervalHours
        self.cron = cron
        self.timezone = timezone
        self.timezoneRule = timezoneRule
        self.deepDrill = deepDrill
        self.paused = paused
        self.omitScheduleFields = omitScheduleFields
        self.omitTimezone = omitTimezone
        self.omitTimezoneRule = omitTimezoneRule
        self.omitDeepDrill = omitDeepDrill
    }
}

public enum WorkflowRunStatus: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case pending = "PENDING"
    case running = "RUNNING"
    case waitingHandoff = "WAITING_HANDOFF"
    case succeeded = "SUCCEEDED"
    case failed = "FAILED"
    case cancelled = "CANCELLED"
    case needsYou = "NEEDS_YOU"

    public var labelKo: String {
        switch self {
        case .pending: return "대기 중"
        case .running: return "실행 중"
        case .waitingHandoff, .needsYou: return UserFacingCopy.needsConfirmationLabel
        case .succeeded: return "완료"
        case .failed: return "실패"
        case .cancelled: return "취소됨"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .pending: return .idle
        case .running: return .running
        case .waitingHandoff, .needsYou: return .needs
        case .succeeded: return .done
        case .failed: return .failed
        case .cancelled: return .refusal
        }
    }

    public var requiresHandoffAttention: Bool {
        self == .waitingHandoff || self == .needsYou
    }
}

public struct WorkflowHandoffSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let handoffId: String
    public let workflowRunId: String
    public let stepIndex: Int
    public let generation: Int
    public let kind: String
    public let goalText: String?
    public let state: String
    public let escalationCardId: String?

    public var id: String { handoffId }

    public init(
        handoffId: String,
        workflowRunId: String,
        stepIndex: Int,
        generation: Int = 1,
        kind: String,
        goalText: String? = nil,
        state: String,
        escalationCardId: String? = nil
    ) {
        self.handoffId = handoffId
        self.workflowRunId = workflowRunId
        self.stepIndex = stepIndex
        self.generation = generation
        self.kind = kind
        self.goalText = goalText
        self.state = state
        self.escalationCardId = escalationCardId
    }

    public var isActionable: Bool {
        state == "queued" || state == "dispatched"
    }
}

public struct WorkflowDelegationProgress: Codable, Sendable, Equatable, Hashable {
    public let stepIndex: Int
    public let generation: Int
    public let delegationStatus: String
    public let afRunId: String?
    public let verificationPending: Bool
    public let reason: String?

    public init(
        stepIndex: Int,
        generation: Int,
        delegationStatus: String,
        afRunId: String? = nil,
        verificationPending: Bool = false,
        reason: String? = nil
    ) {
        self.stepIndex = stepIndex
        self.generation = generation
        self.delegationStatus = delegationStatus
        self.afRunId = afRunId
        self.verificationPending = verificationPending
        self.reason = reason
    }
}

public struct WorkflowRunSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let workflowRunId: String
    public let workflowId: String
    public let botId: String
    public let status: WorkflowRunStatus
    public let stepCount: Int
    public let completedSteps: Int
    public let currentStepIndex: Int
    public let taint: Int
    public let authorityCeiling: Int
    public let policyEpoch: Int
    public let createdAt: Int64
    public let updatedAt: Int64
    public let delegation: WorkflowDelegationProgress?
    public let verifiedStepIndexes: [Int]?

    public var id: String { workflowRunId }

    public init(
        workflowRunId: String,
        workflowId: String,
        botId: String,
        status: WorkflowRunStatus,
        stepCount: Int,
        completedSteps: Int,
        currentStepIndex: Int,
        taint: Int = 0,
        authorityCeiling: Int = 3,
        policyEpoch: Int = 1,
        createdAt: Int64 = 0,
        updatedAt: Int64 = 0,
        delegation: WorkflowDelegationProgress? = nil,
        verifiedStepIndexes: [Int]? = nil
    ) {
        self.workflowRunId = workflowRunId
        self.workflowId = workflowId
        self.botId = botId
        self.status = status
        self.stepCount = max(1, stepCount)
        self.completedSteps = max(0, completedSteps)
        self.currentStepIndex = max(0, currentStepIndex)
        self.taint = taint
        self.authorityCeiling = authorityCeiling
        self.policyEpoch = policyEpoch
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.delegation = delegation
        self.verifiedStepIndexes = verifiedStepIndexes
    }

    public var displayStepNumber: Int {
        if status == .succeeded {
            return stepCount
        }
        return min(stepCount, max(completedSteps, currentStepIndex) + 1)
    }

    public var stepProgressLabel: String {
        "\(displayStepNumber) / \(stepCount)단계"
    }
}

// MARK: - CH-6: Connector Health

public struct ConnectorHealthSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let kind: String
    public let label: String
    public let transportMode: String
    public let state: String
    public let hasCredentials: Bool
    public let accountLabel: String?
    public let scopes: [String]
    public let boundBotCount: Int
    public let lastInboundAt: String?
    public let lastOutboundAt: String?
    public let lastError: String?

    private enum CodingKeys: String, CodingKey {
        case id
        case kind
        case label
        case transportMode
        case state
        case hasCredentials
        case accountLabel
        case scopes
        case boundBotCount
        case lastInboundAt
        case lastOutboundAt
        case lastError
    }

    public init(
        id: String,
        kind: String,
        label: String,
        transportMode: String,
        state: String,
        hasCredentials: Bool = false,
        accountLabel: String? = nil,
        scopes: [String] = [],
        boundBotCount: Int = 0,
        lastInboundAt: String? = nil,
        lastOutboundAt: String? = nil,
        lastError: String? = nil
    ) {
        self.id = id
        self.kind = kind
        self.label = label
        self.transportMode = transportMode
        self.state = state
        self.hasCredentials = hasCredentials
        self.accountLabel = accountLabel
        self.scopes = scopes
        self.boundBotCount = boundBotCount
        self.lastInboundAt = lastInboundAt
        self.lastOutboundAt = lastOutboundAt
        self.lastError = lastError
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        kind = try container.decode(String.self, forKey: .kind)
        label = try container.decode(String.self, forKey: .label)
        transportMode = try container.decode(String.self, forKey: .transportMode)
        state = try container.decode(String.self, forKey: .state)
        hasCredentials = try container.decode(Bool.self, forKey: .hasCredentials)
        accountLabel = try container.decodeIfPresent(String.self, forKey: .accountLabel)
        scopes = try container.decodeIfPresent([String].self, forKey: .scopes) ?? []
        boundBotCount = try container.decode(Int.self, forKey: .boundBotCount)
        lastInboundAt = try container.decodeIfPresent(String.self, forKey: .lastInboundAt)
        lastOutboundAt = try container.decodeIfPresent(String.self, forKey: .lastOutboundAt)
        lastError = try container.decodeIfPresent(String.self, forKey: .lastError)
    }

    public var kindDisplayKo: String {
        UserFacingCopy.channelName(kind)
    }

    public var transportLabelKo: String {
        switch transportMode.lowercased() {
        case "socket": return "소켓 연결"
        case "polling": return "롱폴링"
        case "webhook": return "웹훅"
        case "oauth_polling": return "OAuth 동기화"
        case "imap_smtp": return "IMAP (읽기 전용)"
        case "oauth_rest": return "OAuth API"
        default: return transportMode
        }
    }

    public var stateLabelKo: String {
        switch state.lowercased() {
        case "connected": return "연결됨"
        case "reconnecting": return "다시 연결 중"
        case "paused": return "멈춤"
        case "disconnected": return "미연결"
        case "error": return "오류"
        default: return state
        }
    }

    public var stateTone: StatusTone {
        switch state.lowercased() {
        case "connected": return .done
        case "reconnecting": return .needs
        case "paused", "error": return .failed
        case "disconnected": return .idle
        default: return .idle
        }
    }
}

// MARK: - BP-5: Bot Templates Catalog

public struct BotTemplateCategoryInfo: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let labelKo: String

    public init(id: String, labelKo: String) {
        self.id = id
        self.labelKo = labelKo
    }
}

public struct BotTemplateIntegrationSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let slot: String
    public let displayName: String
    public let requirement: String
    public let state: String?

    public var id: String { slot }

    public init(slot: String, displayName: String, requirement: String, state: String? = nil) {
        self.slot = slot
        self.displayName = displayName
        self.requirement = requirement
        self.state = state
    }

    public var isConnected: Bool {
        state == "connected"
    }
}

public struct BotTemplateSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let templateId: String
    public let packId: String
    public let packVersion: Int
    public let galleryCategory: String
    public let titleKo: String
    public let summaryKo: String
    public let source: String
    public let firstStepsKo: [String]
    public let bundledSkillNamesKo: [String]
    public let defaultTriggerWhenKo: String?
    public let integrations: [BotTemplateIntegrationSummary]
    public let needsSetup: Bool
    public let executionMode: BotExecutionMode

    public var id: String { templateId }

    public init(
        templateId: String,
        packId: String,
        packVersion: Int = 1,
        galleryCategory: String,
        titleKo: String,
        summaryKo: String,
        source: String = "builtin",
        firstStepsKo: [String] = [],
        bundledSkillNamesKo: [String] = [],
        defaultTriggerWhenKo: String? = nil,
        integrations: [BotTemplateIntegrationSummary] = [],
        needsSetup: Bool = false,
        executionMode: BotExecutionMode = .singlePass
    ) {
        self.templateId = templateId
        self.packId = packId
        self.packVersion = packVersion
        self.galleryCategory = galleryCategory
        self.titleKo = titleKo
        self.summaryKo = summaryKo
        self.source = source
        self.firstStepsKo = firstStepsKo
        self.bundledSkillNamesKo = bundledSkillNamesKo
        self.defaultTriggerWhenKo = defaultTriggerWhenKo
        self.integrations = integrations
        self.needsSetup = needsSetup
        self.executionMode = executionMode
    }

    public var categoryLabelKo: String {
        switch galleryCategory {
        case "coding": return "개발·코드"
        case "releases_ci": return "릴리스·CI"
        case "support_triage": return "지원·분류"
        case "planning_docs": return "기획·문서"
        case "ops": return "운영·장애"
        case "personal_assistant": return "개인 비서·채널"
        default: return galleryCategory
        }
    }
}

public struct BotTemplatesCatalog: Sendable, Equatable, Hashable {
    public let categories: [BotTemplateCategoryInfo]
    public let templates: [BotTemplateSummary]

    public init(categories: [BotTemplateCategoryInfo] = [], templates: [BotTemplateSummary] = []) {
        self.categories = categories
        self.templates = templates
    }
}

public struct BotDetailSnapshot: Sendable, Equatable, Hashable {
    public let bot: BotSummary?
    public let model: String?
    public let deliverables: [DeliverableReceipt]
    public let routines: [BotRoutineSummary]
    public let browserCapabilities: BotBrowserCapabilities

    public init(
        bot: BotSummary? = nil,
        model: String? = nil,
        deliverables: [DeliverableReceipt] = [],
        routines: [BotRoutineSummary] = [],
        browserCapabilities: BotBrowserCapabilities = BotBrowserCapabilities()
    ) {
        self.bot = bot
        self.model = model
        self.deliverables = deliverables
        self.routines = routines
        self.browserCapabilities = browserCapabilities
    }
}

// MARK: - Mobile Action Gating

public enum MobileBotActionGate {
    public static func isHostBlocked(_ hostMode: HostMode?) -> Bool {
        guard let hostMode else { return false }
        return hostMode == .bootHold || hostMode == .quarantine || hostMode == .adopting
    }

    public static func allowsPrompt(state: BotCharacterState?, toggling: Bool) -> Bool {
        !toggling && state != .paused
    }

    public static func canToggleBotState(scope: MobileScope?, estopActive: Bool) -> Bool {
        scope == .standard && !estopActive
    }

    public static func canToggleBotRoutine(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        currentlyPaused: Bool
    ) -> Bool {
        guard scope == .standard, !estopActive else { return false }
        if currentlyPaused && isHostBlocked(hostMode) {
            return false
        }
        return true
    }

    public static func canManageBotRoutines(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?
    ) -> Bool {
        guard scope == .standard, !estopActive else { return false }
        if let hostMode, hostMode == .quarantine || hostMode == .adopting {
            return false
        }
        return true
    }

    public static func canRunBotRoutineNow(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?
    ) -> Bool {
        guard scope == .standard, !estopActive else { return false }
        if let hostMode, hostMode != .normal {
            return false
        }
        return true
    }

    public static func canResolveBrowserWall(scope: MobileScope?, estopActive: Bool) -> Bool {
        scope == .standard && !estopActive
    }

    public static func canResolveWorkflowHandoff(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?
    ) -> Bool {
        scope == .standard && !estopActive && !isHostBlocked(hostMode)
    }

    public static func canApproveOutboundSend(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?
    ) -> Bool {
        scope == .standard && !estopActive && !isHostBlocked(hostMode)
    }

    public static func canResumeRecovery(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?
    ) -> Bool {
        scope == .standard && !estopActive && !isHostBlocked(hostMode)
    }

    public static func canDeleteBot(scope: MobileScope?, estopActive: Bool) -> Bool {
        scope == .standard && !estopActive
    }

    public static func canMutateRoom(scope: MobileScope?, estopActive: Bool) -> Bool {
        scope == .standard && !estopActive
    }
}

/// Interrupted or stalled session that can be resumed after a Desk restart (`GET /api/sessions/resumable`, `O2`).
public struct ResumableSessionSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let projectId: String?
    public let title: String?
    public let role: String?
    public let status: String?
    public let provider: String?
    public let accountId: String?
    public let updatedAt: Date?
    public let reason: String?

    public init(
        id: String,
        projectId: String? = nil,
        title: String? = nil,
        role: String? = nil,
        status: String? = nil,
        provider: String? = nil,
        accountId: String? = nil,
        updatedAt: Date? = nil,
        reason: String? = nil
    ) {
        self.id = id
        self.projectId = projectId
        self.title = title
        self.role = role
        self.status = status
        self.provider = provider
        self.accountId = accountId
        self.updatedAt = updatedAt
        self.reason = reason
    }

    public var displayTitleKo: String {
        if let title, !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return title
        }
        return id
    }

    public var statusLabelKo: String {
        switch (status ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "interrupted": return "중단됨"
        case "stalled": return "멈춤"
        case "waiting": return "대기 중"
        case "": return "복구 가능"
        default: return status ?? "복구 가능"
        }
    }
}

/// Result of `POST /api/sessions/:id/resume-recovery` (`O2`).
public struct ResumeRecoveryOutcome: Codable, Sendable, Equatable, Hashable {
    public let ok: Bool
    public let sessionId: String
    public let alreadyQueued: Bool
    public let turnId: String?

    public init(ok: Bool, sessionId: String, alreadyQueued: Bool, turnId: String? = nil) {
        self.ok = ok
        self.sessionId = sessionId
        self.alreadyQueued = alreadyQueued
        self.turnId = turnId
    }
}

/// Connection readiness state returned by `GET /api/mcp/preview` (`O3`).
public enum McpPreviewStatus: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case connectOnSend = "connect_on_send"
    case ready = "ready"
    case error = "error"
    case unknown = "unknown"

    public init(rawOptional: String?) {
        guard let raw = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            self = .unknown
            return
        }
        self = McpPreviewStatus(rawValue: raw) ?? .unknown
    }

    public var labelKo: String {
        switch self {
        case .connectOnSend: return "전송 시 연결"
        case .ready: return "연결됨"
        case .error: return "연결 오류"
        case .unknown: return "확인 중"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .connectOnSend: return .needs
        case .ready: return .done
        case .error: return .failed
        case .unknown: return .idle
        }
    }
}

/// Pre-send MCP server preview item (`GET /api/mcp/preview?projectId=...&botId=...`, `O3`).
public struct McpPreviewServer: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let name: String
    public let transport: String
    public let status: McpPreviewStatus
    public let scope: String?

    public init(
        id: String,
        name: String,
        transport: String = "stdio",
        status: McpPreviewStatus,
        scope: String? = nil
    ) {
        self.id = id
        self.name = name
        self.transport = transport
        self.status = status
        self.scope = scope
    }
}

/// Bot integration entry combining OAuth connectors and header/key MCP servers (`GET /api/bots/:id/integrations`, `O4`).
public struct BotIntegrationItem: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let name: String
    public let kind: String
    public let transport: String?
    public let authKind: IntegrationAuthKind
    public let state: String
    public let headerNames: [String]

    public init(
        id: String,
        name: String,
        kind: String = "mcp",
        transport: String? = nil,
        authKind: IntegrationAuthKind,
        state: String = "connected",
        headerNames: [String] = []
    ) {
        self.id = id
        self.name = name
        self.kind = kind
        self.transport = transport
        self.authKind = authKind
        self.state = state
        self.headerNames = headerNames
    }

    public var isConnected: Bool {
        let lower = state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return lower == "connected" || lower == "ready" || lower == "enabled" || lower == "active"
    }

    public var stateLabelKo: String {
        switch state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "connected", "ready", "enabled", "active": return "연결됨"
        case "connect_on_send": return "전송 시 연결"
        case "error", "failed": return "오류"
        case "not_connected", "disconnected": return "미연결"
        case "paused", "disabled": return "꺼짐"
        default: return state
        }
    }

    public var stateTone: StatusTone {
        let lower = state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if isConnected { return .done }
        if lower == "connect_on_send" { return .needs }
        if matchesStoppedOrError(lower) { return .failed }
        return .idle
    }

    private func matchesStoppedOrError(_ lower: String) -> Bool {
        lower == "error"
            || lower == "failed"
            || lower == "paused"
            || lower == "disabled"
    }
}

/// Bot-scoped automation returned by `GET /api/automations?botId=...` (`O4`).
public struct BotAutomationSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let name: String
    public let description: String?
    public let enabled: Bool
    public let source: String?
    public let botId: String?

    public init(
        id: String,
        name: String,
        description: String? = nil,
        enabled: Bool,
        source: String? = nil,
        botId: String? = nil
    ) {
        self.id = id
        self.name = name
        self.description = description
        self.enabled = enabled
        self.source = source
        self.botId = botId
    }

    public var stateLabelKo: String {
        enabled ? "켜짐" : "멈춤"
    }

    public var stateTone: StatusTone {
        enabled ? .done : .failed
    }
}
