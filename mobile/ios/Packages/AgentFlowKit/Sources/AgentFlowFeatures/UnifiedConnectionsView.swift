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
    public static let externalBotEmptyTitle = "연결된 외부 봇이 없어요"
    public static let externalBotEmptyDetail = "외부 봇 연결과 해제는 Mac에서 관리해요. 모바일에서는 아직 목록 조회와 연결 해제를 지원하지 않아요."
    public static let externalBotDesktopManagedLabel = "Mac에서 관리"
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
    public let canSend: Bool
    public let requiresApprovalForSend: Bool
    public let isDraftOnly: Bool
    public let summaryKo: String

    public init(
        canRead: Bool,
        canSearch: Bool,
        canSend: Bool,
        requiresApprovalForSend: Bool,
        isDraftOnly: Bool,
        summaryKo: String
    ) {
        self.canRead = canRead
        self.canSearch = canSearch
        self.canSend = canSend
        self.requiresApprovalForSend = requiresApprovalForSend
        self.isDraftOnly = isDraftOnly
        self.summaryKo = summaryKo
    }

    public static func resolve(kind: String) -> ChannelCapability {
        switch kind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "gmail":
            return ChannelCapability(
                canRead: true,
                canSearch: true,
                canSend: true,
                requiresApprovalForSend: true,
                isDraftOnly: false,
                summaryKo: UnifiedConnectionsCopy.gmailCapability
            )
        case "imap", "imap_smtp", "imap / smtp", "smtp":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canSend: false,
                requiresApprovalForSend: false,
                isDraftOnly: false,
                summaryKo: UnifiedConnectionsCopy.imapCapability
            )
        case "threads":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canSend: false,
                requiresApprovalForSend: false,
                isDraftOnly: true,
                summaryKo: UnifiedConnectionsCopy.threadsCapability
            )
        case "telegram":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canSend: true,
                requiresApprovalForSend: true,
                isDraftOnly: false,
                summaryKo: "자동 수신 · 승인 후 발송"
            )
        case "slack", "discord", "whatsapp":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canSend: true,
                requiresApprovalForSend: true,
                isDraftOnly: false,
                summaryKo: "수신 · 승인 후 발송"
            )
        case "x", "linkedin":
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canSend: true,
                requiresApprovalForSend: true,
                isDraftOnly: false,
                summaryKo: "초안 · 승인 후 게시"
            )
        default:
            return ChannelCapability(
                canRead: true,
                canSearch: false,
                canSend: false,
                requiresApprovalForSend: false,
                isDraftOnly: false,
                summaryKo: "상태 조회"
            )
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

    public var requiresSendApprovalNote: Bool {
        !isCatalogPlaceholder && isConnected && !isExpired && capability.canSend && capability.requiresApprovalForSend
    }

    public init(summary: ConnectorHealthSummary) {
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
        self.capability = ChannelCapability.resolve(kind: summary.kind)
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

    public init(catalogKind: String, title: String) {
        self.id = "catalog-\(catalogKind.lowercased())"
        self.kind = catalogKind
        self.title = title
        self.accountSubtitle = nil
        self.capability = ChannelCapability.resolve(kind: catalogKind)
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

    public static func mergeChannels(_ accounts: [ConnectorHealthSummary]) -> [UnifiedChannelRowModel] {
        var rows = accounts.map(UnifiedChannelRowModel.init)
        let presentKinds = Set(accounts.map { normalizedKind($0.kind) })
        for entry in supportedChannels where !presentKinds.contains(normalizedKind(entry.kind)) {
            rows.append(UnifiedChannelRowModel(catalogKind: entry.kind, title: entry.title))
        }
        return rows
    }

    private static func normalizedKind(_ raw: String) -> String {
        let lower = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower == "imap_smtp" || lower == "imap / smtp" || lower == "smtp" {
            return "imap"
        }
        return lower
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
        let channelRows = UnifiedConnectionsCatalog.mergeChannels(snapshot.connectors)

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
                        toolsSection(toolRows, snapshot: snapshot, palette: palette)
                    case .channels:
                        channelsSection(
                            channelRows,
                            connectors: snapshot.connectors,
                            error: snapshot.connectorsError,
                            palette: palette
                        )
                    case .externalBots:
                        externalBotsSection(palette: palette)
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowSpace.u6)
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
            activeChannelSheet = nil
            viewState.resetTransientRevokeState()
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
            await loadCatalogIfAvailable()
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
        palette: AgentFlowPalette
    ) -> some View {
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
    private func externalBotsSection(palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        HStack(spacing: AgentFlowSpace.u2) {
            Image(systemName: "lock")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                .foregroundStyle(palette.fg3)
                .accessibilityHidden(true)
            Text(UnifiedConnectionsCopy.externalBotPermissionBadge)
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.fg2)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2_5)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("connections-external-bot-permission-note")

        if let revokeError = viewState.revokeErrorMessage, !revokeError.isEmpty {
            Text(ExternalBotFaultKind.sanitizeCopy(revokeError))
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .accessibilityIdentifier("connections-external-bot-revoke-error")
        }

        if externalBots.isEmpty {
            monochromeEmptyCard(
                title: UnifiedConnectionsCopy.externalBotEmptyTitle,
                detail: UnifiedConnectionsCopy.externalBotEmptyDetail,
                palette: palette
            )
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

    @MainActor
    private func loadCatalogIfAvailable() async {
        let scope = DirectoryScope(connection.state)
        guard scope.profile != nil, let client = connection.state.workspace else {
            catalogTools = []
            catalogError = nil
            return
        }
        let request = WorkspaceRequest(connection.state)
        do {
            let catalog = try await client.toolCatalog()
            guard scope == DirectoryScope(connection.state), request.accepts(connection) else { return }
            var ids = Set<String>()
            catalogTools = catalog.entries.filter { ids.insert($0.id).inserted }
            catalogError = nil
        } catch {
            guard scope == DirectoryScope(connection.state), request.accepts(connection, error: error) else { return }
            catalogError = "추가 가능한 도구 목록을 불러오지 못했어요."
        }
    }
}
