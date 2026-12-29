import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public enum UnifiedConnectionsTab: String, CaseIterable, Identifiable, Hashable, Sendable {
    case tools
    case channels
    case externalBots

    public var id: String { rawValue }

    public var labelKo: String {
        switch self {
        case .tools: return "도구"
        case .channels: return "채널"
        case .externalBots: return "외부 봇"
        }
    }

    public var accessibilityIdentifier: String {
        switch self {
        case .tools: return "connections-tab-tools"
        case .channels: return "connections-tab-channels"
        case .externalBots: return "connections-tab-external-bots"
        }
    }
}

public enum UnifiedConnectionsCopy {
    public static let screenTitle = "연결"
    public static let desktopOnlyNotice = "새 연결과 자격 증명 설정은 Mac에서 할 수 있어요"
    public static let desktopOnlyBadge = "Mac에서 설정"
    public static let toolAllAllowedBots = "모든 허용된 봇"
    public static let toolSelectedBotsPrefix = "선택한 봇만"
    public static let gmailCapability = "읽기 · 검색 · 승인 후 답장 발송"
    public static let imapCapability = "읽기 전용 · SMTP 발송 미지원"
    public static let threadsCapability = "초안 전용"
    public static let expiredLoginLabel = "다시 로그인 필요"
    public static let expiredSettingsPreservedNote = "기존 봇·대화방 설정은 그대로 유지돼요"
    public static let externalBotPermissionBadge = "읽기 전용 · 도구 실행 꺼짐"
    public static let externalBotDesktopCheckTitle = "데스크톱에서 확인"
    public static let externalBotReadOnlyNotice = "외부 봇 연결·해제는 데스크톱(웹·Mac)에서 할 수 있어요."
    public static let externalBotDesktopManagedLabel = "Mac에서 관리"
    public static let externalBotStatusTitle = "외부 봇 상태 요약"
    public static let externalBotCatalogTitle = "연동 예정 외부 봇"
    public static let externalBotMobileListUnavailableNote = "연결된 외부 봇 목록과 연결·해제는 데스크톱(웹·Mac)에서 확인할 수 있어요."
    public static let externalBotPairingEnabledLabel = "연결 지원 켜짐"
    public static let externalBotPairingDisabledLabel = "연결 지원 꺼짐"
    public static let externalBotDefaultOffLabel = "기본값 꺼짐"
    public static let externalBotDefaultOnLabel = "기본값 켜짐"
    public static let externalBotOneClickRevokeLabel = "한 번에 연결 해제 지원"
    public static let externalBotDesktopRevokeLabel = "데스크톱에서 연결 해제"
    public static let capabilityUnknownSummary = "권한 정보 확인 필요"
    public static let gmailCatalogCapability = "읽기 · 검색 · 발송 권한 허용 시 승인 후 발송"
    public static let threadsCatalogCapability = "읽기 · 게시 권한 허용 시 승인 후 발송"
    public static let capabilitiesIdleTitle = "연결 권한 정보를 확인해야 해요"
    public static let capabilitiesMissingChannelTitle = "일부 채널의 권한 정보를 확인하지 못했어요"
    public static let capabilitiesLoadingLabel = "연결 권한 정보를 불러오는 중이에요"
    public static let capabilitiesLoadErrorTitle = "연결 권한 정보를 불러오지 못했어요"
    public static let capabilitiesRetryLabel = "다시 시도"
    public static let mcpPolicyTitle = "도구 권한 정책"
    public static let mcpDesktopOnlyInstallNote = "도구 설치는 데스크톱(웹·Mac)에서만 할 수 있어요."
    public static let toolEmptyTitle = "설치된 도구가 없어요"
    public static let toolEmptyDetail = "새 연결과 자격 증명 설정은 Mac에서 할 수 있어요."
    public static let toolLoadErrorTitle = "도구 목록을 불러오지 못했어요"
    public static let toolLoadErrorFallbackDetail = "연결 상태를 확인한 뒤 다시 시도해 주세요."
    public static let channelEmptyTitle = "연결된 채널이 없어요"
    public static let channelEmptyDetail = "새 연결과 자격 증명 설정은 Mac에서 할 수 있어요."
    public static let sendApprovalRequiredNote = "보내기 전 승인 필요"
    public static let openApprovalInboxLabel = "승인함에서 확인"
    public static let channelTicketsEntryTitle = "승인 티켓"
    public static let channelTicketsEntryDetail = "발급된 채널 작업 승인 티켓 조회"
    public static let channelInboundEntryTitle = "외부 수신"
    public static let channelInboundEntryDetail = "웹훅 안내와 수신 메시지 미리보기"
    public static let approvalInboxEntryTitle = "승인함"
    public static let approvalInboxEntryDetail = "보내기 전 대기 중인 승인 요청 확인"
    public static let revokeActionLabel = "연결 해제"
    public static let revokingActionLabel = "해제 중..."
    public static let revokedBadge = "해제됨"
    public static let forbiddenJargonTokens: [String] = ["쿨다운", "바인딩", "executed=false"]
}

public enum MobileConnectionAction: Equatable, Sendable {
    case viewStatus
    case approveOutboundSend
    case holdOutboundSend
    case revokeExternalBot
    case installMcpTool
    case editCredentials
    case connectChannelAccount
    case issueExternalBotKey
}

public enum UnifiedConnectionsPolicy {
    public static let desktopOnlyNotice = UnifiedConnectionsCopy.desktopOnlyNotice

    public static func isPermittedOnMobile(_ action: MobileConnectionAction) -> Bool {
        switch action {
        case .viewStatus, .approveOutboundSend, .holdOutboundSend, .revokeExternalBot:
            return true
        case .installMcpTool, .editCredentials, .connectChannelAccount, .issueExternalBotKey:
            return false
        }
    }

    public static var canInstallOrEditCredentialsOnMobile: Bool {
        isPermittedOnMobile(.installMcpTool) || isPermittedOnMobile(.editCredentials)
    }
}

public enum McpBotScope: Equatable, Sendable {
    case allAllowedBots
    case selectedBots(count: Int)

    public static func resolve(targetBotIds: [String]) -> McpBotScope {
        let count = targetBotIds.filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.count
        return count == 0 ? .allAllowedBots : .selectedBots(count: count)
    }

    public var labelKo: String {
        switch self {
        case .allAllowedBots:
            return UnifiedConnectionsCopy.toolAllAllowedBots
        case .selectedBots(let count):
            return "\(UnifiedConnectionsCopy.toolSelectedBotsPrefix) · \(count)개"
        }
    }
}

public struct ChannelCapability: Equatable, Sendable {
    public let canRead: Bool
    public let canSearch: Bool
    public let canDraft: Bool
    public let canSend: Bool
    public let requiresApprovalForSend: Bool
    public let isDraftOnly: Bool
    public let supportsSmtp: Bool
    public let readOnlyMode: Bool
    public let requiresDesktopSetup: Bool
    public let supportsAutoIngest: Bool
    public let summaryKo: String

    public init(
        canRead: Bool,
        canSearch: Bool,
        canDraft: Bool = false,
        canSend: Bool,
        requiresApprovalForSend: Bool,
        isDraftOnly: Bool,
        supportsSmtp: Bool = false,
        readOnlyMode: Bool = false,
        requiresDesktopSetup: Bool = true,
        supportsAutoIngest: Bool = false,
        summaryKo: String
    ) {
        self.canRead = canRead
        self.canSearch = canSearch
        self.canDraft = canDraft
        self.canSend = canSend
        self.requiresApprovalForSend = requiresApprovalForSend
        self.isDraftOnly = isDraftOnly
        self.supportsSmtp = supportsSmtp
        self.readOnlyMode = readOnlyMode
        self.requiresDesktopSetup = requiresDesktopSetup
        self.supportsAutoIngest = supportsAutoIngest
        self.summaryKo = summaryKo
    }

    public static let gmailSendScopes: Set<String> = [
        "https://mail.google.com/",
        "https://mail.google.com",
        "https://www.googleapis.com/auth/gmail.send",
        "https://www.googleapis.com/auth/gmail.compose",
        "https://www.googleapis.com/auth/gmail.modify"
    ]

    public static let threadsPublishScopes: Set<String> = [
        "threads_content_publish"
    ]

    public static func isScopeGatedSendChannel(kind: String) -> Bool {
        let normalized = ServerChannelCapability.normalizeChannelId(kind)
        return normalized == "gmail" || normalized == "threads"
    }

    public static func hasSendScope(kind: String, accountScopes: [String]) -> Bool {
        let normalizedKind = ServerChannelCapability.normalizeChannelId(kind)
        let normalizedScopes = Set(
            accountScopes
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
                .filter { !$0.isEmpty }
        )
        switch normalizedKind {
        case "gmail":
            return !normalizedScopes.isDisjoint(with: gmailSendScopes)
        case "threads":
            return !normalizedScopes.isDisjoint(with: threadsPublishScopes)
        default:
            return true
        }
    }

    public static func unavailable(
        summaryKo: String = UnifiedConnectionsCopy.capabilityUnknownSummary
    ) -> ChannelCapability {
        ChannelCapability(
            canRead: false,
            canSearch: false,
            canDraft: false,
            canSend: false,
            requiresApprovalForSend: false,
            isDraftOnly: false,
            supportsSmtp: false,
            readOnlyMode: true,
            requiresDesktopSetup: true,
            supportsAutoIngest: false,
            summaryKo: summaryKo
        )
    }

    public func applyingAccountScopes(kind: String, accountScopes: [String]) -> ChannelCapability {
        guard canSend, !Self.hasSendScope(kind: kind, accountScopes: accountScopes) else {
            return self
        }
        return ChannelCapability(
            canRead: canRead,
            canSearch: canSearch,
            canDraft: false,
            canSend: false,
            requiresApprovalForSend: false,
            isDraftOnly: false,
            supportsSmtp: supportsSmtp,
            readOnlyMode: true,
            requiresDesktopSetup: requiresDesktopSetup,
            supportsAutoIngest: supportsAutoIngest,
            summaryKo: canRead ? "읽기 전용" : "사용 불가"
        )
    }

    public func forUnconnectedCatalog(kind: String) -> ChannelCapability {
        let normalized = ServerChannelCapability.normalizeChannelId(kind)
        guard canSend, Self.isScopeGatedSendChannel(kind: normalized) else {
            return self
        }
        return ChannelCapability(
            canRead: canRead,
            canSearch: canSearch,
            canDraft: false,
            canSend: false,
            requiresApprovalForSend: false,
            isDraftOnly: false,
            supportsSmtp: supportsSmtp,
            readOnlyMode: readOnlyMode,
            requiresDesktopSetup: requiresDesktopSetup,
            supportsAutoIngest: supportsAutoIngest,
            summaryKo: normalized == "gmail"
                ? UnifiedConnectionsCopy.gmailCatalogCapability
                : UnifiedConnectionsCopy.threadsCatalogCapability
        )
    }

    public static func resolve(
        kind: String,
        serverCapabilities: ConnectionsCapabilities?
    ) -> ChannelCapability {
        if let entry = serverCapabilities?.channel(for: kind) {
            return fromServer(entry)
        }
        return unavailable()
    }

    public static func fromServer(_ entry: ServerChannelCapability) -> ChannelCapability {
        let normalized = ServerChannelCapability.normalizeChannelId(entry.id)
        let isReadOnly = entry.readOnlyMode || (entry.canReceive && !entry.canDraft && !entry.canSendAfterApproval)
        let canSend = !isReadOnly && entry.canSendAfterApproval
        let canDraft = !isReadOnly && entry.canDraft
        let isDraftOnly = canDraft && !canSend
        let summaryKo = serverSummaryKo(
            normalizedKind: normalized,
            entry: entry,
            isReadOnly: isReadOnly,
            isDraftOnly: isDraftOnly
        )
        return ChannelCapability(
            canRead: entry.canReceive,
            canSearch: normalized == "gmail" && entry.canReceive,
            canDraft: canDraft,
            canSend: canSend,
            requiresApprovalForSend: canSend,
            isDraftOnly: isDraftOnly,
            supportsSmtp: entry.supportsSmtp,
            readOnlyMode: isReadOnly,
            requiresDesktopSetup: entry.requiresDesktopSetup,
            supportsAutoIngest: entry.supportsAutoIngest,
            summaryKo: summaryKo
        )
    }

    private static func serverSummaryKo(
        normalizedKind: String,
        entry: ServerChannelCapability,
        isReadOnly: Bool,
        isDraftOnly: Bool
    ) -> String {
        if isReadOnly {
            if normalizedKind == "imap" {
                return entry.supportsSmtp ? "읽기 전용 · SMTP 지원" : UnifiedConnectionsCopy.imapCapability
            }
            if normalizedKind == "webhook" {
                return "수신 전용"
            }
            return "읽기 전용"
        }
        if !entry.canReceive && entry.canSendAfterApproval {
            return entry.canDraft ? "수신 미지원 · 초안 · 승인 후 발송" : "수신 미지원 · 승인 후 발송"
        }
        if isDraftOnly {
            return entry.canReceive ? UnifiedConnectionsCopy.threadsCapability : "수신 미지원 · 초안 전용"
        }
        if entry.canReceive && entry.canDraft && entry.canSendAfterApproval {
            if normalizedKind == "gmail" {
                return UnifiedConnectionsCopy.gmailCapability
            }
            return "수신 · 초안 · 승인 후 발송"
        }
        if entry.canReceive && entry.canSendAfterApproval {
            var base = entry.supportsAutoIngest ? "자동 수신 · 승인 후 발송" : "수신 · 승인 후 발송"
            if normalizedKind == "imap" && entry.supportsSmtp {
                base += " · SMTP 지원"
            }
            return base
        }
        return "사용 불가"
    }

    public static func resolve(kind: String) -> ChannelCapability {
        switch ServerChannelCapability.normalizeChannelId(kind) {
        case "gmail":
            return ChannelCapability(
                canRead: true,
                canSearch: true,
                canDraft: true,
                canSend: true,
                requiresApprovalForSend: true,
                isDraftOnly: false,
                summaryKo: UnifiedConnectionsCopy.gmailCapability
            )
        case "imap":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canDraft: false,
                canSend: false,
                requiresApprovalForSend: false,
                isDraftOnly: false,
                supportsSmtp: false,
                readOnlyMode: true,
                summaryKo: UnifiedConnectionsCopy.imapCapability
            )
        case "threads":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canDraft: true,
                canSend: false,
                requiresApprovalForSend: false,
                isDraftOnly: true,
                summaryKo: UnifiedConnectionsCopy.threadsCapability
            )
        case "telegram":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canDraft: false,
                canSend: true,
                requiresApprovalForSend: true,
                isDraftOnly: false,
                supportsAutoIngest: true,
                summaryKo: "자동 수신 · 승인 후 발송"
            )
        case "slack", "discord", "whatsapp":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canDraft: false,
                canSend: true,
                requiresApprovalForSend: true,
                isDraftOnly: false,
                summaryKo: "수신 · 승인 후 발송"
            )
        case "x", "linkedin":
            return ChannelCapability(
                canRead: false,
                canSearch: false,
                canDraft: false,
                canSend: true,
                requiresApprovalForSend: true,
                isDraftOnly: false,
                summaryKo: "수신 미지원 · 승인 후 발송"
            )
        default:
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canDraft: false,
                canSend: false,
                requiresApprovalForSend: false,
                isDraftOnly: false,
                summaryKo: "상태 조회"
            )
        }
    }
}

public enum UnifiedConnectionsCapabilitiesState: Equatable, Sendable {
    case idle
    case loading
    case loaded(ConnectionsCapabilities)
    case failed(String)

    public var loadedValue: ConnectionsCapabilities? {
        if case .loaded(let value) = self { return value }
        return nil
    }

    public var isLoading: Bool {
        if case .loading = self { return true }
        return false
    }

    public var errorMessage: String? {
        if case .failed(let message) = self { return message }
        return nil
    }

    public static func isCancellation(_ error: Error) -> Bool {
        if error is CancellationError {
            return true
        }
        if let urlError = error as? URLError, urlError.code == .cancelled {
            return true
        }
        return false
    }

    public func stateForLoadStart() -> UnifiedConnectionsCapabilitiesState {
        loadedValue == nil ? .loading : self
    }

    public func stateAfterCancellation() -> UnifiedConnectionsCapabilitiesState {
        if case .loading = self {
            return .idle
        }
        return self
    }

    public static func resolveAfterLoad(
        previous: UnifiedConnectionsCapabilitiesState,
        result: Result<ConnectionsCapabilities, Error>,
        isCurrent: Bool,
        isTaskCancelled: Bool,
        errorMessage: (Error) -> String = { UserFacingCopy.errorMessageKo($0) }
    ) -> UnifiedConnectionsCapabilitiesState? {
        guard isCurrent else {
            return nil
        }
        switch result {
        case .success(let value):
            return isTaskCancelled ? previous.stateAfterCancellation() : .loaded(value)
        case .failure(let error):
            if isTaskCancelled || isCancellation(error) {
                return previous.stateAfterCancellation()
            }
            return .failed(errorMessage(error))
        }
    }
}

public struct ExternalBotCatalogRowModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let displayName: String
    public let statusLabelKo: String
    public let isPlanned: Bool

    public init(entry: ExternalBotCatalogEntry) {
        self.id = entry.id
        self.displayName = Self.displayNameKo(entry.id)
        let normalizedStatus = entry.status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.isPlanned = normalizedStatus == "planned"
        self.statusLabelKo = Self.statusLabel(normalizedStatus)
    }

    private static func displayNameKo(_ id: String) -> String {
        switch id.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "muse_ai": return "Muse AI"
        case "pickle": return "Pickle"
        default: return ExternalBotFaultKind.sanitizeCopy(id)
        }
    }

    private static func statusLabel(_ status: String) -> String {
        switch status {
        case "planned": return "준비 중"
        case "enabled", "active", "available": return "사용 가능"
        case "disabled", "off": return "꺼짐"
        case "beta": return "시험 운영"
        default: return "확인 필요"
        }
    }
}

public struct ConnectionsCapabilitiesSummaryModel: Equatable, Sendable {
    public let mcpScopeSummaryKo: String?
    public let mcpDesktopOnlyInstall: Bool
    public let externalBotPairingLabelKo: String
    public let externalBotDefaultLabelKo: String
    public let externalBotRevokeLabelKo: String
    public let externalBotSecurityLocksLabelKo: String
    public let externalBotCatalogRows: [ExternalBotCatalogRowModel]

    public init(capabilities: ConnectionsCapabilities) {
        let scopeLabels = capabilities.mcp.scopeModes.compactMap(Self.mcpScopeLabel)
        self.mcpScopeSummaryKo = scopeLabels.isEmpty ? nil : scopeLabels.joined(separator: " · ")
        self.mcpDesktopOnlyInstall = capabilities.mcp.desktopOnlyInstall
        self.externalBotPairingLabelKo = capabilities.externalBots.pairingSupported
            ? UnifiedConnectionsCopy.externalBotPairingEnabledLabel
            : UnifiedConnectionsCopy.externalBotPairingDisabledLabel
        self.externalBotDefaultLabelKo = capabilities.externalBots.optInDefaultOff
            ? UnifiedConnectionsCopy.externalBotDefaultOffLabel
            : UnifiedConnectionsCopy.externalBotDefaultOnLabel
        self.externalBotRevokeLabelKo = capabilities.externalBots.oneClickRevoke
            ? UnifiedConnectionsCopy.externalBotOneClickRevokeLabel
            : UnifiedConnectionsCopy.externalBotDesktopRevokeLabel
        let lockLabels = capabilities.externalBots.fixedSecurityLocks.compactMap(Self.securityLockLabel)
        self.externalBotSecurityLocksLabelKo = lockLabels.isEmpty
            ? UnifiedConnectionsCopy.externalBotPermissionBadge
            : lockLabels.joined(separator: " · ")
        self.externalBotCatalogRows = capabilities.externalBots.catalog.map(ExternalBotCatalogRowModel.init)
    }

    private static func mcpScopeLabel(_ raw: String) -> String? {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "all_allowed_bots": return UnifiedConnectionsCopy.toolAllAllowedBots
        case "selected_bots_only": return UnifiedConnectionsCopy.toolSelectedBotsPrefix
        default: return nil
        }
    }

    private static func securityLockLabel(_ raw: String) -> String? {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "read_only": return "읽기 전용"
        case "no_tools": return "도구 실행 꺼짐"
        case "no_host_access": return "기기 접근 차단"
        default: return nil
        }
    }
}

public struct UnifiedChannelRowModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let kind: String
    public let title: String
    public let accountSubtitle: String?
    public let capability: ChannelCapability
    public let isConnected: Bool
    public let isExpired: Bool
    public let statusLabelKo: String
    public let preservedSettingsNoteKo: String?
    public let faultLabelKo: String?
    public let boundBotCount: Int
    public let isCatalogPlaceholder: Bool
    public let isCapabilityConfirmed: Bool

    public var requiresSendApprovalNote: Bool {
        !isCatalogPlaceholder && isCapabilityConfirmed && isConnected && !isExpired && capability.canSend && capability.requiresApprovalForSend
    }

    public init(
        summary: ConnectorHealthSummary,
        serverCapabilities: ConnectionsCapabilities? = nil
    ) {
        let lowerState = summary.state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let lowerError = (summary.lastError ?? "").lowercased()
        let expired = lowerState == "expired"
            || lowerState == "auth_expired"
            || lowerState == "reauth_required"
            || lowerState == "unauthorized"
            || lowerError.contains("expired")
            || lowerError.contains("401")
            || lowerError.contains("만료")
            || lowerError.contains("다시 로그인")
        self.id = summary.id
        self.kind = summary.kind
        self.title = summary.label.isEmpty ? summary.kindDisplayKo : summary.label
        let parts = [summary.kindDisplayKo, summary.accountLabel].compactMap { value -> String? in
            guard let value, !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
            return value
        }
        self.accountSubtitle = parts.isEmpty ? nil : parts.joined(separator: " · ")
        let confirmed = serverCapabilities?.channel(for: summary.kind) != nil
        self.isCapabilityConfirmed = confirmed
        self.capability = ChannelCapability.resolve(
            kind: summary.kind,
            serverCapabilities: serverCapabilities
        )
        .applyingAccountScopes(kind: summary.kind, accountScopes: summary.scopes)
        self.isConnected = lowerState == "connected" && !expired
        self.isExpired = expired
        if expired {
            self.statusLabelKo = UnifiedConnectionsCopy.expiredLoginLabel
            self.preservedSettingsNoteKo = UnifiedConnectionsCopy.expiredSettingsPreservedNote
        } else {
            self.statusLabelKo = Self.naturalStateLabel(lowerState)
            self.preservedSettingsNoteKo = nil
        }
        self.faultLabelKo = summary.lastError.flatMap { raw in
            let cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            return cleaned.isEmpty ? nil : ExternalBotFaultKind.sanitizeCopy(cleaned)
        }
        self.boundBotCount = summary.boundBotCount
        self.isCatalogPlaceholder = false
    }

    public init(
        catalogKind: String,
        title: String,
        serverCapabilities: ConnectionsCapabilities? = nil
    ) {
        self.id = "catalog-\(catalogKind.lowercased())"
        self.kind = catalogKind
        self.title = title
        self.accountSubtitle = nil
        let confirmed = serverCapabilities?.channel(for: catalogKind) != nil
        self.isCapabilityConfirmed = confirmed
        self.capability = ChannelCapability.resolve(
            kind: catalogKind,
            serverCapabilities: serverCapabilities
        )
        .forUnconnectedCatalog(kind: catalogKind)
        self.isConnected = false
        self.isExpired = false
        self.statusLabelKo = "미연결"
        self.preservedSettingsNoteKo = nil
        self.faultLabelKo = nil
        self.boundBotCount = 0
        self.isCatalogPlaceholder = true
    }

    private static func naturalStateLabel(_ lowerState: String) -> String {
        switch lowerState {
        case "connected": return "연결됨"
        case "reconnecting": return "다시 연결 중"
        case "paused": return "일시 중지"
        case "disconnected": return "미연결"
        case "error": return "연결 오류"
        default: return "확인 필요"
        }
    }
}

public struct UnifiedToolRowModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let detail: String
    public let botScope: McpBotScope
    public let statusLabelKo: String
    public let isEnabled: Bool
    public let hasIssue: Bool

    public init(summary: McpInstallSummary) {
        self.id = summary.installId
        self.title = summary.titleKo
        let version = summary.pinnedVersion.isEmpty ? "버전 미확인" : summary.pinnedVersion
        self.detail = "\(summary.transport) · \(version)"
        self.botScope = McpBotScope.resolve(targetBotIds: summary.targetBotIds)
        self.isEnabled = summary.enabled
        self.hasIssue = summary.enabled && summary.lastTestOk == false
        if !summary.enabled {
            self.statusLabelKo = "꺼짐"
        } else if summary.lastTestOk == true {
            self.statusLabelKo = "정상"
        } else if summary.lastTestOk == false {
            self.statusLabelKo = "점검 필요"
        } else {
            self.statusLabelKo = "미점검"
        }
    }
}

public enum ExternalBotFaultKind: String, CaseIterable, Equatable, Sendable {
    case none
    case authExpired
    case rateLimited
    case subscriptionPaused
    case temporarilyUnavailable
    case disconnected

    public var labelKo: String {
        switch self {
        case .none: return "연결됨"
        case .authExpired: return UnifiedConnectionsCopy.expiredLoginLabel
        case .rateLimited: return "잠시 쉬는 중"
        case .subscriptionPaused: return "구독 중지"
        case .temporarilyUnavailable: return "잠시 응답 없음"
        case .disconnected: return "연결 끊김"
        }
    }

    public static func parse(_ raw: String?) -> ExternalBotFaultKind {
        guard let raw else { return .none }
        let normalized = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch normalized {
        case "", "ok", "healthy", "connected", "none":
            return .none
        case "auth_expired", "expired", "unauthorized", "reauth_required":
            return .authExpired
        case "rate_limited", "rate_limit", "cooldown", "throttled", "quota_exceeded":
            return .rateLimited
        case "subscription_paused", "paused", "billing_paused":
            return .subscriptionPaused
        case "unavailable", "timeout", "degraded":
            return .temporarilyUnavailable
        case "disconnected", "revoked", "offline":
            return .disconnected
        default:
            return .temporarilyUnavailable
        }
    }

    public static func sanitizeCopy(_ raw: String) -> String {
        var result = raw
        result = result.replacingOccurrences(of: "쿨다운", with: "잠시 쉬는 중")
        result = result.replacingOccurrences(of: "바인딩", with: "연결")
        result = result.replacingOccurrences(of: "executed=false", with: "실행되지 않음")
        return result
    }
}

public struct ExternalBotRowModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let displayName: String
    public let roomCount: Int
    public let fault: ExternalBotFaultKind
    public let canRevoke: Bool

    public init(
        id: String,
        displayName: String,
        roomCount: Int = 0,
        fault: ExternalBotFaultKind = .none,
        canRevoke: Bool = true
    ) {
        self.id = id
        self.displayName = displayName
        self.roomCount = max(0, roomCount)
        self.fault = fault
        self.canRevoke = canRevoke
    }

    public var permissionLabelKo: String {
        UnifiedConnectionsCopy.externalBotPermissionBadge
    }

    public var scopeSummaryKo: String {
        roomCount > 0 ? "1:1 대화 · 허용된 대화방 \(roomCount)곳" : "1:1 대화 전용"
    }
}

public struct UnifiedConnectionsSnapshot: Equatable, Sendable {
    public let installs: [McpInstallSummary]
    public let connectors: [ConnectorHealthSummary]
    public let connectorsError: String?
    public let mcpError: String?
    public let mcpErrorSource: McpFailureSource?

    public init(
        installs: [McpInstallSummary],
        connectors: [ConnectorHealthSummary],
        connectorsError: String?,
        mcpError: String? = nil,
        mcpErrorSource: McpFailureSource? = nil
    ) {
        self.installs = installs
        self.connectors = connectors
        self.connectorsError = connectorsError
        self.mcpError = mcpError
        self.mcpErrorSource = mcpErrorSource
    }

    @MainActor
    public static func resolve(
        bots: BotsStore?,
        fallbackInstalls: [McpInstallSummary],
        fallbackConnectors: [ConnectorHealthSummary],
        fallbackError: String?
    ) -> UnifiedConnectionsSnapshot {
        if let bots {
            return UnifiedConnectionsSnapshot(
                installs: bots.state.mcpInstalls,
                connectors: bots.state.connectors,
                connectorsError: bots.state.connectorsError,
                mcpError: bots.state.mcpError,
                mcpErrorSource: bots.state.mcpErrorSource
            )
        }
        return UnifiedConnectionsSnapshot(
            installs: fallbackInstalls,
            connectors: fallbackConnectors,
            connectorsError: fallbackError,
            mcpError: nil,
            mcpErrorSource: nil
        )
    }

    public var isMcpLoadError: Bool {
        mcpErrorSource == .load
    }

    public var mcpLoadErrorMessage: String? {
        guard isMcpLoadError else { return nil }
        let trimmed = mcpError?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? UnifiedConnectionsCopy.toolLoadErrorFallbackDetail : trimmed
    }
}

public struct UnifiedConnectionsState: Equatable, Sendable {
    public var selectedTab: UnifiedConnectionsTab
    public var revokedExternalBotIds: Set<String>
    public var revokingExternalBotIds: Set<String>
    public var revokeErrorMessage: String?

    public init(
        selectedTab: UnifiedConnectionsTab = .tools,
        revokedExternalBotIds: Set<String> = [],
        revokingExternalBotIds: Set<String> = [],
        revokeErrorMessage: String? = nil
    ) {
        self.selectedTab = selectedTab
        self.revokedExternalBotIds = revokedExternalBotIds
        self.revokingExternalBotIds = revokingExternalBotIds
        self.revokeErrorMessage = revokeErrorMessage
    }

    public mutating func selectTab(_ tab: UnifiedConnectionsTab) {
        selectedTab = tab
    }

    public static func canShowRevokeButton(
        for bot: ExternalBotRowModel,
        hasServerCallback: Bool,
        isRevoked: Bool
    ) -> Bool {
        bot.canRevoke && hasServerCallback && !isRevoked
    }

    @discardableResult
    public mutating func beginRevokeExternalBot(id: String) -> Bool {
        guard UnifiedConnectionsPolicy.isPermittedOnMobile(.revokeExternalBot),
              !revokingExternalBotIds.contains(id),
              !revokedExternalBotIds.contains(id) else {
            return false
        }
        revokingExternalBotIds.insert(id)
        revokeErrorMessage = nil
        return true
    }

    public mutating func completeRevokeExternalBot(id: String) {
        revokingExternalBotIds.remove(id)
        revokedExternalBotIds.insert(id)
        revokeErrorMessage = nil
    }

    public mutating func failRevokeExternalBot(id: String, errorMessage: String) {
        revokingExternalBotIds.remove(id)
        revokeErrorMessage = errorMessage
    }

    public mutating func resetTransientRevokeState() {
        revokingExternalBotIds.removeAll()
        revokeErrorMessage = nil
    }

    public mutating func performExternalBotRevoke(
        id: String,
        callback: ((String) async throws -> Void)?
    ) async -> Bool {
        guard let callback, beginRevokeExternalBot(id: id) else { return false }
        do {
            try await callback(id)
            completeRevokeExternalBot(id: id)
            return true
        } catch {
            failRevokeExternalBot(id: id, errorMessage: UserFacingCopy.errorMessageKo(error))
            return false
        }
    }
}

public struct UnifiedConnectionsCatalog {
    public static let supportedChannels: [(kind: String, title: String)] = [
        ("gmail", "Gmail"),
        ("imap", "IMAP"),
        ("threads", "Threads"),
        ("slack", "Slack"),
        ("discord", "Discord"),
        ("telegram", "Telegram"),
        ("whatsapp", "WhatsApp"),
        ("linkedin", "LinkedIn"),
        ("x", "X")
    ]

    public static func mergeChannels(
        _ accounts: [ConnectorHealthSummary],
        serverCapabilities: ConnectionsCapabilities? = nil
    ) -> [UnifiedChannelRowModel] {
        var rows = accounts.map {
            UnifiedChannelRowModel(summary: $0, serverCapabilities: serverCapabilities)
        }
        let presentKinds = Set(accounts.map { normalizedKind($0.kind) })
        for entry in supportedChannels where !presentKinds.contains(normalizedKind(entry.kind)) {
            rows.append(
                UnifiedChannelRowModel(
                    catalogKind: entry.kind,
                    title: entry.title,
                    serverCapabilities: serverCapabilities
                )
            )
        }
        return rows
    }

    private static func normalizedKind(_ raw: String) -> String {
        ServerChannelCapability.normalizeChannelId(raw)
    }
}

public struct UnifiedConnectionsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let connection: ConnectionStore
    private let bots: BotsStore?
    private let fallbackInstalls: [McpInstallSummary]
    private let fallbackConnectors: [ConnectorHealthSummary]
    private let fallbackError: String?
    private let externalBots: [ExternalBotRowModel]
    private let onBack: () -> Void
    private let onOpenDevices: (() -> Void)?
    private let onOpenApprovals: (() -> Void)?
    private let onRevokeExternalBot: ((String) async throws -> Void)?
    @State private var viewState: UnifiedConnectionsState
    @State private var catalogTools: [WorkspaceClient.ToolCatalog.Entry] = []
    @State private var catalogError: String?
    @State private var capabilitiesState: UnifiedConnectionsCapabilitiesState = .idle
    @State private var loadGeneration: Int = 0
    @State private var activeChannelSheet: UnifiedChannelSheet?

    private enum UnifiedChannelSheet: String, Identifiable {
        case tickets
        case inbound

        var id: String { rawValue }
    }

    public init(
        connection: ConnectionStore,
        bots: BotsStore? = nil,
        fallbackInstalls: [McpInstallSummary] = [],
        fallbackConnectors: [ConnectorHealthSummary] = [],
        fallbackError: String? = nil,
        externalBots: [ExternalBotRowModel] = [],
        initialTab: UnifiedConnectionsTab = .tools,
        onBack: @escaping () -> Void,
        onOpenDevices: (() -> Void)? = nil,
        onOpenApprovals: (() -> Void)? = nil,
        onRevokeExternalBot: ((String) async throws -> Void)? = nil
    ) {
        self.connection = connection
        self.bots = bots
        self.fallbackInstalls = fallbackInstalls
        self.fallbackConnectors = fallbackConnectors
        self.fallbackError = fallbackError
        self.externalBots = externalBots
        self.onBack = onBack
        self.onOpenDevices = onOpenDevices
        self.onOpenApprovals = onOpenApprovals
        self.onRevokeExternalBot = onRevokeExternalBot
        _viewState = State(initialValue: UnifiedConnectionsState(selectedTab: initialTab))
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let scope = DirectoryScope(connection.state)
        let snapshot = UnifiedConnectionsSnapshot.resolve(
            bots: bots,
            fallbackInstalls: fallbackInstalls,
            fallbackConnectors: fallbackConnectors,
            fallbackError: fallbackError
        )
        let toolRows = snapshot.installs.map(UnifiedToolRowModel.init)
        let capabilities = capabilitiesState.loadedValue
        let capabilitiesSummary = capabilities.map(ConnectionsCapabilitiesSummaryModel.init)
        let channelRows = UnifiedConnectionsCatalog.mergeChannels(
            snapshot.connectors,
            serverCapabilities: capabilities
        )

        VStack(spacing: 0) {
            header(palette: palette)
            VStack(spacing: AgentFlowSpace.u3) {
                AgentFlowSegmentedTabs(
                    UnifiedConnectionsTab.allCases,
                    selected: viewState.selectedTab,
                    label: \.labelKo,
                    identifier: \.accessibilityIdentifier,
                    select: { viewState.selectTab($0) }
                )
                .accessibilityIdentifier("connections-3tab-bar")
                desktopOnlyBanner(palette: palette)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u2)
            .padding(.bottom, AgentFlowSpace.u2)

            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    switch viewState.selectedTab {
                    case .tools:
                        toolsSection(
                            toolRows,
                            snapshot: snapshot,
                            capabilitiesSummary: capabilitiesSummary,
                            palette: palette
                        )
                    case .channels:
                        channelsSection(
                            channelRows,
                            connectors: snapshot.connectors,
                            error: snapshot.connectorsError,
                            palette: palette
                        )
                    case .externalBots:
                        externalBotsSection(
                            capabilitiesSummary: capabilitiesSummary,
                            palette: palette
                        )
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowSpace.u6)
            }
            .refreshable {
                await loadConnections(scope: DirectoryScope(connection.state), refreshBots: true)
            }
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationBarBackButtonHidden()
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("unified-connections-screen")
        .onChange(of: scope) { _, _ in
            loadGeneration &+= 1
            activeChannelSheet = nil
            viewState.resetTransientRevokeState()
            catalogTools = []
            catalogError = nil
            capabilitiesState = .idle
        }
        .sheet(item: $activeChannelSheet) { sheet in
            NavigationStack {
                ScrollView {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        switch sheet {
                        case .tickets:
                            ChannelTicketsSectionView(connection: connection, scope: scope)
                                .id(scope)
                        case .inbound:
                            InboundPreview(
                                scope: scope,
                                channels: inboundEntries(from: snapshot.connectors),
                                find: { _ in activeChannelSheet = nil }
                            )
                            .id(scope)
                        }
                    }
                    .padding(AgentFlowSpace.u4)
                }
                .screenBackground(palette)
                .navigationTitle(sheet == .tickets ? UnifiedConnectionsCopy.channelTicketsEntryTitle : UnifiedConnectionsCopy.channelInboundEntryTitle)
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("닫기") { activeChannelSheet = nil }
                    }
                }
            }
        }
        .task(id: scope) {
            await loadConnections(scope: scope, refreshBots: true)
        }
    }

    private func header(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Button(action: onBack) {
                Image(systemName: "chevron.backward")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                    .foregroundStyle(palette.fg)
                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(.cancelAction)
            .accessibilityLabel("뒤로")
            .accessibilityIdentifier("connections-back")
            Text(UnifiedConnectionsCopy.screenTitle)
                .font(AgentFlowFont.title.weight(.semibold))
                .foregroundStyle(palette.fg)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("connections-header-title")
            if let onOpenDevices {
                Button(action: onOpenDevices) {
                    Image(systemName: "desktopcomputer")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                        .foregroundStyle(palette.fg3)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("기기와 업데이트")
                .accessibilityIdentifier("connections-open-devices")
            }
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
    }

    private func desktopOnlyBanner(palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        return HStack(spacing: AgentFlowSpace.u2_5) {
            Image(systemName: "desktopcomputer")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                .foregroundStyle(palette.fg3)
                .accessibilityHidden(true)
            Text(UnifiedConnectionsPolicy.desktopOnlyNotice)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2_5)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("connections-desktop-only-notice")
    }

    @ViewBuilder
    private func toolsSection(
        _ rows: [UnifiedToolRowModel],
        snapshot: UnifiedConnectionsSnapshot,
        capabilitiesSummary: ConnectionsCapabilitiesSummaryModel?,
        palette: AgentFlowPalette
    ) -> some View {
        capabilitiesFeedbackBanner(palette: palette)
        if let capabilitiesSummary {
            mcpPolicyCard(capabilitiesSummary, palette: palette)
        }
        if let loadError = snapshot.mcpLoadErrorMessage {
            monochromeEmptyCard(
                title: UnifiedConnectionsCopy.toolLoadErrorTitle,
                detail: ExternalBotFaultKind.sanitizeCopy(loadError),
                palette: palette
            )
            .accessibilityIdentifier("connections-tools-load-error")
        }
        if rows.isEmpty {
            if !snapshot.isMcpLoadError {
                monochromeEmptyCard(
                    title: UnifiedConnectionsCopy.toolEmptyTitle,
                    detail: UnifiedConnectionsCopy.toolEmptyDetail,
                    palette: palette
                )
            }
        } else {
            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                    toolRow(row, palette: palette)
                    if index < rows.count - 1 {
                        Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                    }
                }
            }
            .agentFlowCard()
        }
        if let catalogError {
            Text(catalogError)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        } else if !catalogTools.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text("추가할 수 있는 도구")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                    .padding(.top, AgentFlowSpace.u2)
                VStack(spacing: 0) {
                    ForEach(Array(catalogTools.enumerated()), id: \.element.id) { index, item in
                        catalogToolRow(item, palette: palette)
                        if index < catalogTools.count - 1 {
                            Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                        }
                    }
                }
                .agentFlowCard()
            }
        }
    }

    private func toolRow(_ row: UnifiedToolRowModel, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(row.title)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Spacer(minLength: AgentFlowSpace.u2)
                monochromeStateLabel(row.statusLabelKo, emphasized: row.hasIssue, palette: palette)
            }
            Text("\(row.botScope.labelKo) · \(row.detail)")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .fixedSize(horizontal: false, vertical: true)
            Text(UnifiedConnectionsCopy.desktopOnlyBadge)
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg4)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
        .accessibilityIdentifier("connections-tool-row-\(row.id)")
    }

    private func catalogToolRow(_ item: WorkspaceClient.ToolCatalog.Entry, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(item.titleKo)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Text(item.summaryKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(2)
            }
            Spacer(minLength: AgentFlowSpace.u2)
            Text(UnifiedConnectionsCopy.desktopOnlyBadge)
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg4)
                .fixedSize()
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
    }

    @ViewBuilder
    private func channelsSection(
        _ rows: [UnifiedChannelRowModel],
        connectors: [ConnectorHealthSummary],
        error: String?,
        palette: AgentFlowPalette
    ) -> some View {
        capabilitiesFeedbackBanner(
            palette: palette,
            hasUnconfirmedChannels: rows.contains(where: { !$0.isCapabilityConfirmed })
        )
        if let error, !error.isEmpty {
            Text(ExternalBotFaultKind.sanitizeCopy(error))
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        }
        let connected = rows.filter { !$0.isCatalogPlaceholder }
        let available = rows.filter(\.isCatalogPlaceholder)
        if connected.isEmpty {
            monochromeEmptyCard(
                title: UnifiedConnectionsCopy.channelEmptyTitle,
                detail: UnifiedConnectionsCopy.channelEmptyDetail,
                palette: palette
            )
        } else {
            VStack(spacing: 0) {
                ForEach(Array(connected.enumerated()), id: \.element.id) { index, row in
                    channelRow(row, palette: palette)
                    if index < connected.count - 1 {
                        Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                    }
                }
            }
            .agentFlowCard()
        }
        if !available.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text("더 연결하기")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                    .padding(.top, AgentFlowSpace.u2)
                VStack(spacing: 0) {
                    ForEach(Array(available.enumerated()), id: \.element.id) { index, row in
                        channelRow(row, palette: palette)
                        if index < available.count - 1 {
                            Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                        }
                    }
                }
                .agentFlowCard()
            }
        }
        VStack(spacing: 0) {
            channelEntryRow(
                title: UnifiedConnectionsCopy.channelTicketsEntryTitle,
                detail: UnifiedConnectionsCopy.channelTicketsEntryDetail,
                identifier: "connections-channel-tickets-link",
                palette: palette
            ) {
                activeChannelSheet = .tickets
            }
            Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
            channelEntryRow(
                title: UnifiedConnectionsCopy.channelInboundEntryTitle,
                detail: UnifiedConnectionsCopy.channelInboundEntryDetail,
                identifier: "connections-channel-inbound-link",
                palette: palette
            ) {
                activeChannelSheet = .inbound
            }
            if let onOpenApprovals {
                Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                channelEntryRow(
                    title: UnifiedConnectionsCopy.approvalInboxEntryTitle,
                    detail: UnifiedConnectionsCopy.approvalInboxEntryDetail,
                    identifier: "connections-open-approvals-link",
                    palette: palette,
                    action: onOpenApprovals
                )
            }
        }
        .agentFlowCard()
        .padding(.top, AgentFlowSpace.u1)
        ChannelPairingsSectionView(connection: connection)
            .id(DirectoryScope(connection.state))
            .padding(.top, AgentFlowSpace.u2)
    }

    private func channelEntryRow(
        title: String,
        detail: String,
        identifier: String,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(title)
                        .font(AgentFlowFont.ui.weight(.medium))
                        .foregroundStyle(palette.fg)
                    Text(detail)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: AgentFlowSpace.u2)
                Image(systemName: "chevron.right")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    .foregroundStyle(palette.fg4)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
    }

    private func inboundEntries(from accounts: [ConnectorHealthSummary]) -> [ChannelIndex.Entry] {
        var entries = accounts.map(ChannelIndex.Entry.channel)
        let presentKinds = Set(accounts.map { $0.kindDisplayKo })
        for item in UnifiedConnectionsCatalog.supportedChannels where !presentKinds.contains(item.title) {
            entries.append(.service(item.title))
        }
        return entries
    }

    private func channelRow(_ row: UnifiedChannelRowModel, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(row.title)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Spacer(minLength: AgentFlowSpace.u2)
                monochromeStateLabel(row.statusLabelKo, emphasized: row.isExpired, palette: palette)
            }
            Text(row.capability.summaryKo)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
            if let subtitle = row.accountSubtitle {
                Text(subtitle)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
            }
            if let preservedNote = row.preservedSettingsNoteKo {
                Text(preservedNote)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let fault = row.faultLabelKo {
                Text(fault)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(2)
            }
            if row.requiresSendApprovalNote {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text(UnifiedConnectionsCopy.sendApprovalRequiredNote)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .accessibilityIdentifier("connections-send-approval-note-\(row.id)")
                    Spacer(minLength: AgentFlowSpace.u2)
                    if let onOpenApprovals {
                        monochromeActionButton(
                            UnifiedConnectionsCopy.openApprovalInboxLabel,
                            palette: palette,
                            action: onOpenApprovals
                        )
                        .accessibilityIdentifier("connections-open-approvals-\(row.id)")
                    }
                }
                .padding(.top, AgentFlowSpace.u0_5)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
        .accessibilityIdentifier("connections-channel-row-\(row.id)")
    }

    @ViewBuilder
    private func externalBotsSection(
        capabilitiesSummary: ConnectionsCapabilitiesSummaryModel?,
        palette: AgentFlowPalette
    ) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        HStack(spacing: AgentFlowSpace.u2_5) {
            Image(systemName: "desktopcomputer")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                .foregroundStyle(palette.fg3)
                .accessibilityHidden(true)
            Text(UnifiedConnectionsCopy.externalBotReadOnlyNotice)
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2_5)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("connections-external-bot-readonly-banner")

        HStack(spacing: AgentFlowSpace.u2) {
            Image(systemName: "lock")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                .foregroundStyle(palette.fg3)
                .accessibilityHidden(true)
            Text(capabilitiesSummary?.externalBotSecurityLocksLabelKo ?? UnifiedConnectionsCopy.externalBotPermissionBadge)
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2_5)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("connections-external-bot-permission-note")

        capabilitiesFeedbackBanner(palette: palette)

        if let capabilitiesSummary {
            externalBotSummaryCard(capabilitiesSummary, palette: palette)
        }

        if let revokeError = viewState.revokeErrorMessage, !revokeError.isEmpty {
            Text(ExternalBotFaultKind.sanitizeCopy(revokeError))
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .accessibilityIdentifier("connections-external-bot-revoke-error")
        }

        if externalBots.isEmpty {
            if capabilitiesSummary == nil {
                monochromeEmptyCard(
                    title: UnifiedConnectionsCopy.externalBotDesktopCheckTitle,
                    detail: UnifiedConnectionsCopy.externalBotMobileListUnavailableNote,
                    palette: palette
                )
                .accessibilityIdentifier("connections-external-bot-desktop-check")
            }
        } else {
            VStack(spacing: 0) {
                ForEach(Array(externalBots.enumerated()), id: \.element.id) { index, bot in
                    externalBotRow(bot, palette: palette)
                    if index < externalBots.count - 1 {
                        Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                    }
                }
            }
            .agentFlowCard()
        }
    }

    private func externalBotRow(_ bot: ExternalBotRowModel, palette: AgentFlowPalette) -> some View {
        let isRevoked = viewState.revokedExternalBotIds.contains(bot.id)
        let isRevoking = viewState.revokingExternalBotIds.contains(bot.id)
        let canTriggerRevoke = UnifiedConnectionsState.canShowRevokeButton(
            for: bot,
            hasServerCallback: onRevokeExternalBot != nil,
            isRevoked: isRevoked
        )
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(bot.displayName)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                Spacer(minLength: AgentFlowSpace.u2)
                monochromeStateLabel(
                    isRevoked ? UnifiedConnectionsCopy.revokedBadge : bot.fault.labelKo,
                    emphasized: !isRevoked && bot.fault == .authExpired,
                    palette: palette
                )
            }
            Text("\(bot.permissionLabelKo) · \(bot.scopeSummaryKo)")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .fixedSize(horizontal: false, vertical: true)
            if canTriggerRevoke {
                HStack {
                    monochromeActionButton(
                        isRevoking ? UnifiedConnectionsCopy.revokingActionLabel : UnifiedConnectionsCopy.revokeActionLabel,
                        palette: palette
                    ) {
                        requestExternalBotRevoke(id: bot.id)
                    }
                    .disabled(isRevoking)
                    .accessibilityIdentifier("connections-external-bot-revoke-\(bot.id)")
                    Spacer(minLength: 0)
                }
                .padding(.top, AgentFlowSpace.u1)
            } else if bot.canRevoke && !isRevoked {
                Text(UnifiedConnectionsCopy.externalBotDesktopManagedLabel)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg4)
                    .accessibilityIdentifier("connections-external-bot-desktop-managed-\(bot.id)")
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
        .accessibilityIdentifier("connections-external-bot-row-\(bot.id)")
    }

    private func requestExternalBotRevoke(id: String) {
        guard let onRevokeExternalBot,
              viewState.beginRevokeExternalBot(id: id) else { return }
        let scope = DirectoryScope(connection.state)
        Task { @MainActor in
            do {
                try await onRevokeExternalBot(id)
                guard scope == DirectoryScope(connection.state) else { return }
                viewState.completeRevokeExternalBot(id: id)
            } catch {
                guard scope == DirectoryScope(connection.state) else { return }
                viewState.failRevokeExternalBot(
                    id: id,
                    errorMessage: UserFacingCopy.errorMessageKo(error)
                )
            }
        }
    }

    private func monochromeStateLabel(_ text: String, emphasized: Bool, palette: AgentFlowPalette) -> some View {
        Text(text)
            .font(AgentFlowFont.xxxs.weight(emphasized ? .semibold : .medium))
            .foregroundStyle(emphasized ? palette.fg : palette.fg3)
            .lineLimit(1)
            .fixedSize()
    }

    private func monochromeActionButton(
        _ title: String,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.fg)
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(minHeight: AgentFlowComponentSize.composerButton)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .fill(palette.s2)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                )
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func monochromeEmptyCard(title: String, detail: String, palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Text(title)
                .font(AgentFlowFont.ui.weight(.medium))
                .foregroundStyle(palette.fg)
            Text(detail)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }

    @ViewBuilder
    private func capabilitiesFeedbackBanner(
        palette: AgentFlowPalette,
        hasUnconfirmedChannels: Bool = false
    ) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        switch capabilitiesState {
        case .loaded:
            if hasUnconfirmedChannels {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text(UnifiedConnectionsCopy.capabilitiesMissingChannelTitle)
                        .font(AgentFlowFont.ui.weight(.medium))
                        .foregroundStyle(palette.fg)
                    monochromeActionButton(UnifiedConnectionsCopy.capabilitiesRetryLabel, palette: palette) {
                        Task { @MainActor in
                            await loadConnections(scope: DirectoryScope(connection.state), refreshBots: false)
                        }
                    }
                    .accessibilityIdentifier("connections-capabilities-retry")
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(shape.fill(palette.s1))
                .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                .accessibilityIdentifier("connections-capabilities-incomplete")
            }
        case .idle:
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text(UnifiedConnectionsCopy.capabilitiesIdleTitle)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                monochromeActionButton(UnifiedConnectionsCopy.capabilitiesRetryLabel, palette: palette) {
                    Task { @MainActor in
                        await loadConnections(scope: DirectoryScope(connection.state), refreshBots: false)
                    }
                }
                .accessibilityIdentifier("connections-capabilities-retry")
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .accessibilityIdentifier("connections-capabilities-idle")
        case .loading:
            HStack(spacing: AgentFlowSpace.u2) {
                ProgressView()
                    .controlSize(.small)
                    .tint(palette.fg3)
                Text(UnifiedConnectionsCopy.capabilitiesLoadingLabel)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2_5)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .accessibilityIdentifier("connections-capabilities-loading")
        case .failed(let message):
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text(UnifiedConnectionsCopy.capabilitiesLoadErrorTitle)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                Text(ExternalBotFaultKind.sanitizeCopy(message))
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                monochromeActionButton(UnifiedConnectionsCopy.capabilitiesRetryLabel, palette: palette) {
                    Task { @MainActor in
                        await loadConnections(scope: DirectoryScope(connection.state), refreshBots: false)
                    }
                }
                .accessibilityIdentifier("connections-capabilities-retry")
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .accessibilityIdentifier("connections-capabilities-error")
        }
    }

    private func mcpPolicyCard(
        _ summary: ConnectionsCapabilitiesSummaryModel,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(UnifiedConnectionsCopy.mcpPolicyTitle)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
            if let scopeSummary = summary.mcpScopeSummaryKo {
                Text(scopeSummary)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if summary.mcpDesktopOnlyInstall {
                Text(UnifiedConnectionsCopy.mcpDesktopOnlyInstallNote)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("connections-mcp-policy-card")
    }

    private func externalBotSummaryCard(
        _ summary: ConnectionsCapabilitiesSummaryModel,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                Text(UnifiedConnectionsCopy.externalBotStatusTitle)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                Text("\(summary.externalBotPairingLabelKo) · \(summary.externalBotDefaultLabelKo)")
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                Text(summary.externalBotRevokeLabelKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                Text(UnifiedConnectionsCopy.externalBotMobileListUnavailableNote)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
            .agentFlowCard()
            .accessibilityIdentifier("connections-external-bot-summary-card")

            if !summary.externalBotCatalogRows.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text(UnifiedConnectionsCopy.externalBotCatalogTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .padding(.top, AgentFlowSpace.u1)
                    VStack(spacing: 0) {
                        ForEach(Array(summary.externalBotCatalogRows.enumerated()), id: \.element.id) { index, row in
                            HStack(spacing: AgentFlowSpace.u2) {
                                Text(row.displayName)
                                    .font(AgentFlowFont.ui.weight(.medium))
                                    .foregroundStyle(palette.fg)
                                    .lineLimit(1)
                                Spacer(minLength: AgentFlowSpace.u2)
                                monochromeStateLabel(row.statusLabelKo, emphasized: false, palette: palette)
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .padding(.vertical, AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
                            .accessibilityIdentifier("connections-external-bot-catalog-\(row.id)")
                            if index < summary.externalBotCatalogRows.count - 1 {
                                Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                            }
                        }
                    }
                    .agentFlowCard()
                }
            }
        }
    }

    @MainActor
    private func loadConnections(scope: DirectoryScope, refreshBots: Bool) async {
        guard scope == DirectoryScope(connection.state) else {
            return
        }
        loadGeneration &+= 1
        let generation = loadGeneration
        guard scope.profile != nil, let client = connection.state.workspace else {
            catalogTools = []
            catalogError = nil
            capabilitiesState = .idle
            return
        }
        if refreshBots, let bots {
            bots.send(.loadConnectors)
            bots.send(.loadMcpInstalls)
        }
        let request = WorkspaceRequest(connection.state)
        let previousCapabilitiesState = capabilitiesState
        capabilitiesState = previousCapabilitiesState.stateForLoadStart()
        async let capabilitiesResult: Result<ConnectionsCapabilities, Error> = {
            do {
                return .success(try await client.connectionsCapabilities())
            } catch {
                return .failure(error)
            }
        }()
        async let catalogResult: Result<WorkspaceClient.ToolCatalog, Error> = {
            do {
                return .success(try await client.toolCatalog())
            } catch {
                return .failure(error)
            }
        }()

        let resolvedCapabilities = await capabilitiesResult
        let isCurrent = generation == loadGeneration
            && scope == DirectoryScope(connection.state)
            && request == WorkspaceRequest(connection.state)
        if isCurrent {
            let cancelled = Task.isCancelled
            if case .failure(let error) = resolvedCapabilities,
               !cancelled,
               !UnifiedConnectionsCapabilitiesState.isCancellation(error) {
                guard request.accepts(connection, error: error) else {
                    if Task.isCancelled {
                        capabilitiesState = previousCapabilitiesState.stateAfterCancellation()
                    }
                    return
                }
            }
            if let nextCapabilitiesState = UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                previous: previousCapabilitiesState,
                result: resolvedCapabilities,
                isCurrent: isCurrent,
                isTaskCancelled: cancelled
            ) {
                capabilitiesState = nextCapabilitiesState
            }
        }

        let resolvedCatalog = await catalogResult
        switch resolvedCatalog {
        case .success(let catalog):
            if generation == loadGeneration, scope == DirectoryScope(connection.state), request.accepts(connection) {
                var ids = Set<String>()
                catalogTools = catalog.entries.filter { ids.insert($0.id).inserted }
                catalogError = nil
            }
        case .failure(let error):
            if !UnifiedConnectionsCapabilitiesState.isCancellation(error),
               generation == loadGeneration,
               scope == DirectoryScope(connection.state),
               request.accepts(connection, error: error) {
                catalogError = "추가 가능한 도구 목록을 불러오지 못했어요."
            }
        }
    }
}
