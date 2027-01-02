import Foundation

public enum ContextHandoffContract {
    public static let noticeCode = "context_handoff"
    public static let maxNoteCharacters = 4_000
}

public struct ContextHandoffHop: Codable, Sendable, Equatable, Hashable {
    public let provider: String
    public let model: String?
    public let accountId: String?
    public let accountDisplayName: String?
    public let switchedAt: String?

    public init(
        provider: String,
        model: String? = nil,
        accountId: String? = nil,
        accountDisplayName: String? = nil,
        switchedAt: String? = nil
    ) {
        self.provider = provider.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanModel = model?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.model = (cleanModel?.isEmpty == false) ? cleanModel : nil
        let cleanAccountId = accountId?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.accountId = (cleanAccountId?.isEmpty == false) ? cleanAccountId : nil
        let cleanDisplayName = accountDisplayName?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.accountDisplayName = (cleanDisplayName?.isEmpty == false) ? cleanDisplayName : nil
        let cleanSwitchedAt = switchedAt?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.switchedAt = (cleanSwitchedAt?.isEmpty == false) ? cleanSwitchedAt : nil
    }

    private enum CodingKeys: String, CodingKey {
        case provider, model, accountId, accountDisplayName, switchedAt
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            provider: try container.decode(String.self, forKey: .provider),
            model: try container.decodeIfPresent(String.self, forKey: .model),
            accountId: try container.decodeIfPresent(String.self, forKey: .accountId),
            accountDisplayName: try container.decodeIfPresent(String.self, forKey: .accountDisplayName),
            switchedAt: try container.decodeIfPresent(String.self, forKey: .switchedAt)
        )
    }

    public var safeDisplayAlias: String? {
        guard let raw = accountDisplayName?.trimmingCharacters(in: .whitespacesAndNewlines),
              !raw.isEmpty,
              AccountNameRules.isSafeDisplayName(raw) else {
            return nil
        }
        if let rawId = accountId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawId.isEmpty,
           raw.caseInsensitiveCompare(rawId) == .orderedSame {
            return nil
        }
        return raw
    }
}

public struct SessionContextHandoff: Codable, Sendable, Equatable, Hashable {
    public let seqIndex: Int
    public let sources: [ContextHandoffHop]
    public let target: ContextHandoffHop
    public let updatedAt: String?

    public init(
        seqIndex: Int,
        sources: [ContextHandoffHop],
        target: ContextHandoffHop,
        updatedAt: String? = nil
    ) {
        self.seqIndex = seqIndex
        self.sources = sources
        self.target = target
        let cleanUpdatedAt = updatedAt?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.updatedAt = (cleanUpdatedAt?.isEmpty == false) ? cleanUpdatedAt : nil
    }

    public var allHops: [ContextHandoffHop] {
        sources + [target]
    }

    public var hasChain: Bool {
        !sources.isEmpty && (!target.provider.isEmpty || !(target.model?.isEmpty ?? true))
    }

    public func toModelHandoffChain(providers: ProviderDirectory) -> ModelHandoffChain {
        let steps = allHops.enumerated().map { index, hop in
            let providerName = providers.name(for: hop.provider)
            let label: String = {
                if let model = hop.model, !model.isEmpty {
                    return model
                }
                return providerName.isEmpty ? "모델" : providerName
            }()
            let badge = hop.safeDisplayAlias.flatMap { displayName in
                ModelHandoffStep.badgeText(accountLabel: displayName, provider: nil)
            }
            return ModelHandoffStep(
                id: "\(seqIndex)-\(index)-\(hop.provider)-\(label)",
                provider: hop.provider,
                accountBadge: badge,
                label: label
            )
        }
        return ModelHandoffChain(steps: steps)
    }
}

public enum ContextHandoffAccountPatch: Sendable, Equatable, Hashable {
    case omit
    case explicitNull
    case account(String)
}

public struct ContextHandoffRequest: Encodable, Sendable, Equatable, Hashable {
    public let provider: String
    public let model: String?
    public let accountPatch: ContextHandoffAccountPatch
    public let effort: String?
    public let serviceTier: String?
    public let note: String?

    public init(
        provider: String,
        model: String? = nil,
        accountPatch: ContextHandoffAccountPatch = .omit,
        effort: String? = nil,
        serviceTier: String? = nil,
        note: String? = nil
    ) {
        self.provider = provider.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanModel = model?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.model = (cleanModel?.isEmpty == false) ? cleanModel : nil
        self.accountPatch = accountPatch
        let cleanEffort = effort?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.effort = (cleanEffort?.isEmpty == false) ? cleanEffort : nil
        let cleanServiceTier = serviceTier?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.serviceTier = (cleanServiceTier?.isEmpty == false) ? cleanServiceTier : nil
        let cleanNote = note?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.note = (cleanNote?.isEmpty == false) ? note : nil
    }

    public init(
        provider: String,
        model: String? = nil,
        accountId: String?,
        clearAccount: Bool = false,
        effort: String? = nil,
        serviceTier: String? = nil,
        note: String? = nil
    ) {
        let cleanAccount = accountId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let patch: ContextHandoffAccountPatch
        if let cleanAccount, !cleanAccount.isEmpty {
            patch = .account(cleanAccount)
        } else if clearAccount {
            patch = .explicitNull
        } else {
            patch = .omit
        }
        self.init(
            provider: provider,
            model: model,
            accountPatch: patch,
            effort: effort,
            serviceTier: serviceTier,
            note: note
        )
    }

    private enum CodingKeys: String, CodingKey {
        case provider, model, accountId, effort, serviceTier, note
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(provider, forKey: .provider)
        try container.encodeIfPresent(model, forKey: .model)
        switch accountPatch {
        case .omit:
            break
        case .explicitNull:
            try container.encodeNil(forKey: .accountId)
        case .account(let id):
            try container.encode(id, forKey: .accountId)
        }
        try container.encodeIfPresent(effort, forKey: .effort)
        try container.encodeIfPresent(serviceTier, forKey: .serviceTier)
        try container.encodeIfPresent(note, forKey: .note)
    }
}

public struct SessionContextHandoffResult: Sendable, Equatable {
    public let session: ProjectSessionSummary
    public let contextHandoff: SessionContextHandoff
    public let noticeMessage: ProjectSessionMessage?

    public init(
        session: ProjectSessionSummary,
        contextHandoff: SessionContextHandoff,
        noticeMessage: ProjectSessionMessage? = nil
    ) {
        self.session = session
        self.contextHandoff = contextHandoff
        self.noticeMessage = noticeMessage
    }
}

public struct ContextHandoffEligibility: Sendable, Equatable {
    public let allowed: Bool
    public let blockedCode: String?
    public let blockedReasonKo: String?

    public init(
        allowed: Bool,
        blockedCode: String? = nil,
        blockedReasonKo: String? = nil
    ) {
        self.allowed = allowed
        self.blockedCode = blockedCode
        self.blockedReasonKo = blockedReasonKo
    }
}

public struct ContextHandoffGuardToken: Sendable, Equatable {
    public let sessionId: String
    public let hostId: String?
    public let connectionGeneration: UInt64
    public let authContextKey: String?
    public let handoffGeneration: UInt64

    public init(
        sessionId: String,
        hostId: String?,
        connectionGeneration: UInt64,
        authContextKey: String?,
        handoffGeneration: UInt64
    ) {
        self.sessionId = sessionId
        self.hostId = hostId
        self.connectionGeneration = connectionGeneration
        self.authContextKey = authContextKey
        self.handoffGeneration = handoffGeneration
    }

    public func matches(
        sessionId: String,
        hostId: String?,
        connectionGeneration: UInt64,
        authContextKey: String?,
        handoffGeneration: UInt64
    ) -> Bool {
        self.sessionId == sessionId
            && self.hostId == hostId
            && self.connectionGeneration == connectionGeneration
            && self.authContextKey == authContextKey
            && self.handoffGeneration == handoffGeneration
    }
}

public enum ContextHandoffAccountResolution: Sendable, Equatable {
    case patch(ContextHandoffAccountPatch)
    case hostDefaultRevertUnavailable
}

public struct ContextHandoffFailureState: Sendable, Equatable {
    public let targetLabel: String
    public let detail: String
    public let request: ContextHandoffRequest
    public let retryModel: ComposerModel?

    public init(
        targetLabel: String,
        detail: String,
        request: ContextHandoffRequest,
        retryModel: ComposerModel? = nil
    ) {
        self.targetLabel = targetLabel
        self.detail = detail
        self.request = request
        self.retryModel = retryModel
    }
}

public enum SessionContextHandoffPolicy {
    public static func normalizeAccountId(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return nil
        }
        let lower = trimmed.lowercased()
        if lower == "default" || lower.hasPrefix("default:") || lower.hasPrefix("host:") {
            return nil
        }
        return trimmed
    }

    public static func requestsHostDefaultAccount(_ raw: String?) -> Bool {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return false
        }
        let lower = trimmed.lowercased()
        return lower == "default" || lower.hasPrefix("default:") || lower.hasPrefix("host:")
    }

    public static func isTurnBlockingStatus(_ rawStatus: String?) -> Bool {
        guard let normalized = rawStatus?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !normalized.isEmpty else {
            return false
        }
        return normalized == "queued"
            || normalized == "starting"
            || normalized == "running"
            || normalized == "waiting"
    }

    public static func isReadOnlySession(_ session: ProjectSessionSummary) -> Bool {
        session.isSideChat
            || session.role.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "review"
            || session.forkKind?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "review"
    }

    public static func canRevertToHostDefault(
        multiAccountLoginAvailable: Bool,
        activeRegisteredAccountCountForTargetProvider: Int
    ) -> Bool {
        !multiAccountLoginAvailable || activeRegisteredAccountCountForTargetProvider <= 0
    }

    public static func resolveAccountPatch(
        targetRawAccountId: String?,
        currentAccountId: String?,
        sameProvider: Bool,
        multiAccountLoginAvailable: Bool,
        activeRegisteredAccountCountForTargetProvider: Int
    ) -> ContextHandoffAccountResolution {
        if let cleanTarget = normalizeAccountId(targetRawAccountId) {
            return .patch(.account(cleanTarget))
        }
        let hasCurrentRegistered = normalizeAccountId(currentAccountId) != nil
        if requestsHostDefaultAccount(targetRawAccountId) {
            if canRevertToHostDefault(
                multiAccountLoginAvailable: multiAccountLoginAvailable,
                activeRegisteredAccountCountForTargetProvider: activeRegisteredAccountCountForTargetProvider
            ) {
                return hasCurrentRegistered || !sameProvider
                    ? .patch(.explicitNull)
                    : .patch(.omit)
            }
            if sameProvider && hasCurrentRegistered {
                return .hostDefaultRevertUnavailable
            }
            return .patch(.omit)
        }
        return .patch(.omit)
    }

    public static func isNoChange(
        targetProvider: String,
        targetModel: String?,
        accountPatch: ContextHandoffAccountPatch,
        session: ProjectSessionSummary
    ) -> Bool {
        let currentProvider = session.provider?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let cleanTargetProvider = targetProvider.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !currentProvider.isEmpty,
              currentProvider.caseInsensitiveCompare(cleanTargetProvider) == .orderedSame else {
            return false
        }
        let currentModel = session.model?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let cleanTargetModel = targetModel?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let resolvedTargetModel = cleanTargetModel.isEmpty ? currentModel : cleanTargetModel
        guard currentModel == resolvedTargetModel else {
            return false
        }
        let currentAccount = normalizeAccountId(session.accountId)
        switch accountPatch {
        case .omit:
            return true
        case .explicitNull:
            return currentAccount == nil
        case .account(let targetAccount):
            return currentAccount == targetAccount
        }
    }

    public static func evaluate(
        sessionsHandoffAvailable: Bool,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        session: ProjectSessionSummary?,
        projectArchived: Bool = false,
        isSessionDeleted: Bool = false,
        isAccessUnavailable: Bool = false,
        isPmPastAttemptReadOnly: Bool = false,
        isTurnInFlight: Bool = false,
        isInFlight: Bool = false
    ) -> ContextHandoffEligibility {
        if !sessionsHandoffAvailable {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "capability_unavailable",
                blockedReasonKo: "이 서버에서는 같은 대화 컨텍스트 인계를 지원하지 않아요."
            )
        }
        if requiresRepair {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "unauthorized",
                blockedReasonKo: "기기 인증이 만료됐어요. 다시 연결한 뒤 시도해 주세요."
            )
        }
        if !isConnected {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "offline",
                blockedReasonKo: "연결이 끊겨 지금은 컨텍스트를 인계할 수 없어요."
            )
        }
        if estopActive {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "estop",
                blockedReasonKo: "전체 정지 중에는 컨텍스트를 인계할 수 없어요."
            )
        }
        if hostMode == .quarantine || hostMode == .adopting {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "host_mode_blocked",
                blockedReasonKo: "호스트 점검 중에는 컨텍스트를 인계할 수 없어요."
            )
        }
        if scope != .standard {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "readonly_forbidden",
                blockedReasonKo: "읽기 전용 연결에서는 컨텍스트 인계를 할 수 없어요."
            )
        }
        guard let session, !isSessionDeleted, !isAccessUnavailable else {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "session_not_found",
                blockedReasonKo: "대화를 찾지 못했어요. 목록을 새로 고쳐 주세요."
            )
        }
        if projectArchived {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "project_archived",
                blockedReasonKo: "보관된 프로젝트의 대화는 컨텍스트 인계를 할 수 없어요."
            )
        }
        if session.isArchived {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "session_archived",
                blockedReasonKo: "보관된 대화는 컨텍스트 인계를 할 수 없어요."
            )
        }
        if isPmPastAttemptReadOnly {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "pm_past_attempt_readonly",
                blockedReasonKo: "이전 시도의 작업 대화에서는 컨텍스트 인계를 할 수 없어요."
            )
        }
        if isReadOnlySession(session) {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "session_read_only",
                blockedReasonKo: "읽기 전용 대화에서는 컨텍스트 인계를 할 수 없어요."
            )
        }
        if session.afRun?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "af_session_unsupported",
                blockedReasonKo: "자동 개발 실행 대화는 컨텍스트 인계를 지원하지 않아요."
            )
        }
        if isTurnInFlight || isTurnBlockingStatus(session.status) {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "turn_running",
                blockedReasonKo: "진행 중인 응답이나 대기 작업이 끝난 뒤 다시 시도해 주세요."
            )
        }
        if isInFlight {
            return ContextHandoffEligibility(
                allowed: false,
                blockedCode: "in_flight",
                blockedReasonKo: "컨텍스트 인계를 진행하고 있어요."
            )
        }
        return ContextHandoffEligibility(allowed: true)
    }
}

public enum ContextHandoffErrorCopy {
    public static let hostDefaultRevertUnavailableKo =
        "이 제공자에 활성 등록 계정이 있어 호스트 기본 로그인으로 되돌릴 수 없어요."

    public static func messageKo(_ error: Error) -> String {
        if case DomainError.unauthorized = error {
            return "기기 인증이 만료됐어요. 다시 연결한 뒤 시도해 주세요."
        }
        if case DomainError.actionForbiddenOnMobile = error {
            return "읽기 전용 연결에서는 컨텍스트 인계를 할 수 없어요."
        }
        guard case let DomainError.serverRefused(rawCode, message) = error else {
            return UserFacingCopy.errorMessageKo(error)
        }
        let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch code {
        case "handoff_no_change":
            return "이미 같은 모델과 계정을 사용 중이에요."
        case "secret_detected":
            return "인계 메모에 민감한 정보가 포함돼 있어 전달할 수 없어요."
        case "account_provider_mismatch":
            return "선택한 계정이 해당 프로바이더와 맞지 않아요."
        case "mobile_account_switch_forbidden":
            return "이 기기에서는 대화 계정이나 프로바이더 전환이 허용되지 않아요."
        case "readonly_forbidden", "mobile_readonly", "mobile_scope_denied":
            return "읽기 전용 연결에서는 컨텍스트 인계를 할 수 없어요."
        case "forbidden":
            return "이 대화에서 컨텍스트 인계를 실행할 권한이 없어요."
        case "unauthorized", "sign_in_required":
            return "기기 인증이 만료됐어요. 다시 연결한 뒤 시도해 주세요."
        case "session_not_found":
            return "대화를 찾지 못했어요. 목록을 새로 고쳐 주세요."
        case "session_archived":
            return "보관된 대화는 컨텍스트 인계를 할 수 없어요."
        case "project_archived":
            return "보관된 프로젝트의 대화는 컨텍스트 인계를 할 수 없어요."
        case "turn_running", "account_switch_blocked":
            return "진행 중인 응답이나 대기 작업이 끝난 뒤 다시 시도해 주세요."
        case "session_read_only":
            return "읽기 전용 대화에서는 컨텍스트 인계를 할 수 없어요."
        case "af_session_unsupported":
            return "자동 개발 실행 대화는 컨텍스트 인계를 지원하지 않아요."
        case "provider_disabled":
            return "비활성화된 프로바이더로 전환할 수 없어요."
        case "provider_update_in_progress":
            return "선택한 프로바이더가 업데이트 중이에요. 잠시 뒤 다시 시도해 주세요."
        case "unknown_provider":
            return "지원하지 않는 프로바이더예요."
        case "provider_account_not_found", "account_unavailable":
            return "선택한 계정을 사용할 수 없어요."
        case "account_selection_required":
            return "사용할 계정을 먼저 선택해 주세요."
        case "account_identity_unverified", "account_login_required":
            return "대상 계정의 로그인 확인이 필요해요."
        case "account_multi_login_unsupported":
            return "이 프로바이더에서는 다중 계정 전환을 지원하지 않아요."
        case "model_not_allowed", "provider_not_allowed", "policy_denied":
            return "정책상 허용되지 않은 모델이나 프로바이더예요."
        case "capability_unavailable":
            return "이 서버에서는 같은 대화 컨텍스트 인계를 지원하지 않아요."
        default:
            return UserFacingCopy.refusalMessageKo(code: code, fallback: message)
        }
    }
}
