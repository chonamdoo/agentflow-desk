import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(LocalAuthentication)
import LocalAuthentication
#endif

#if DEBUG
struct SettingsBodyObserver: Sendable, Equatable {
    let id: UUID
    let onEvaluate: @Sendable (String) -> Void
    let onCaptureAction: (@Sendable (String, @escaping @MainActor () -> Void) -> Void)?

    init(
        id: UUID = UUID(),
        onEvaluate: @escaping @Sendable (String) -> Void,
        onCaptureAction: (@Sendable (String, @escaping @MainActor () -> Void) -> Void)? = nil
    ) {
        self.id = id
        self.onEvaluate = onEvaluate
        self.onCaptureAction = onCaptureAction
    }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.id == rhs.id
    }
}

private struct SettingsBodyObserverKey: EnvironmentKey {
    static let defaultValue: SettingsBodyObserver? = nil
}

extension EnvironmentValues {
    var settingsBodyObserver: SettingsBodyObserver? {
        get { self[SettingsBodyObserverKey.self] }
        set { self[SettingsBodyObserverKey.self] = newValue }
    }
}
#endif

public struct SettingsThisDeviceSlice: Sendable, Equatable {
    public let biometricKeyRegistered: Bool?

    public init(biometricKeyRegistered: Bool?) {
        self.biometricKeyRegistered = biometricKeyRegistered
    }

    public init(state: ConnectionState) {
        self.biometricKeyRegistered = state.currentDeviceBiometricKeyRegistered
    }
}

public struct SettingsConnectionSlice: Sendable, Equatable {
    public let isConnected: Bool
    public let profileLabel: String?
    public let scopeLabelKo: String?
    public let statusText: String
    public let isHealthy: Bool

    public init(
        isConnected: Bool,
        profileLabel: String?,
        scopeLabelKo: String?,
        statusText: String,
        isHealthy: Bool
    ) {
        self.isConnected = isConnected
        self.profileLabel = profileLabel
        self.scopeLabelKo = scopeLabelKo
        self.statusText = statusText
        self.isHealthy = isHealthy
    }

    public init(state: ConnectionState) {
        let profile = state.activeProfile
        self.isConnected = profile != nil
        self.profileLabel = profile?.label
        self.scopeLabelKo = profile?.scope.localizedLabelKo
        if state.isCheckingHealth {
            self.statusText = "확인 중"
        } else if state.health?.ok == true {
            self.statusText = "연결됨"
        } else {
            self.statusText = "연결 안 됨"
        }
        self.isHealthy = state.health?.ok == true
    }
}

public struct SettingsDiagnosticsSlice: Sendable, Equatable {
    public let scopeRawValue: String?
    public let transportDisplayLabel: String?

    public init(scopeRawValue: String?, transportDisplayLabel: String?) {
        self.scopeRawValue = scopeRawValue
        self.transportDisplayLabel = transportDisplayLabel
    }

    public init(state: ConnectionState) {
        let profile = state.activeProfile
        self.scopeRawValue = profile?.scope.rawValue
        self.transportDisplayLabel = profile?.transport.displayLabel
    }
}

public struct McpInstallRowModel: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let detail: String
    public let statusLabel: String

    public init(id: String, title: String, detail: String, statusLabel: String) {
        self.id = id
        self.title = title
        self.detail = detail
        self.statusLabel = statusLabel
    }

    public init(summary: McpInstallSummary) {
        self.id = summary.installId
        self.title = summary.titleKo
        self.detail = "\(summary.transport) · \(summary.pinnedVersion)"
        self.statusLabel = summary.enabled ? summary.healthLabelKo : "비활성"
    }
}

public struct SettingsMcpSlice: Sendable, Equatable {
    public let rows: [McpInstallRowModel]

    public init(rows: [McpInstallRowModel]) {
        self.rows = rows
    }

    public init(installs: [McpInstallSummary]) {
        self.rows = installs.map(McpInstallRowModel.init)
    }
}

public struct ConnectorRowModel: Identifiable, Sendable, Equatable {
    public let id: String
    public let label: String
    public let subtitle: String
    public let lastError: String?
    public let stateLabel: String
    public let stateTone: StatusTone

    public init(
        id: String,
        label: String,
        subtitle: String,
        lastError: String?,
        stateLabel: String,
        stateTone: StatusTone
    ) {
        self.id = id
        self.label = label
        self.subtitle = subtitle
        self.lastError = lastError
        self.stateLabel = stateLabel
        self.stateTone = stateTone
    }

    public init(summary: ConnectorHealthSummary) {
        let subtitleParts = [
            summary.kindDisplayKo,
            summary.transportLabelKo,
            summary.accountLabel,
            summary.boundBotCount > 0 ? "봇 \(summary.boundBotCount)" : nil
        ].compactMap { $0 }
        self.id = summary.id
        self.label = summary.label
        self.subtitle = subtitleParts.joined(separator: " · ")
        self.lastError = summary.lastError
        self.stateLabel = summary.stateLabelKo
        self.stateTone = summary.stateTone
    }
}

public struct SettingsConnectorsSlice: Sendable, Equatable {
    public let rows: [ConnectorRowModel]
    public let errorMessage: String?

    public init(rows: [ConnectorRowModel], errorMessage: String?) {
        self.rows = rows
        self.errorMessage = errorMessage
    }

    public init(connectors: [ConnectorHealthSummary], errorMessage: String?) {
        self.rows = connectors.map(ConnectorRowModel.init)
        self.errorMessage = errorMessage
    }
}

/// 설정. Only settings that exist as real behaviour are shown; desktop-only ones stay visible but locked.
public struct SettingsView: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let connection: ConnectionStore
    let bots: BotsStore?
    private let projects: ProjectsStore?
    private let accountFailover: AccountFailoverStore?
    private let estopActive: Bool
    private let hostMode: HostMode?
    private let reviewConfigClient: (any ReviewConfigClientProtocol)?
    private let recallClient: (any ConversationRecallClientProtocol)?
    let mcpInstalls: [McpInstallSummary]
    let connectors: [ConnectorHealthSummary]
    let connectorsError: String?
    private let onOpenQa: (() -> Void)?
    private let onOpenHealthStudio: (() -> Void)?
    private let onQuietHoursChanged: (() -> Void)?
    private let onOpenUsage: () -> Void
    private let onOpenIncidents: () -> Void
    private let onOpenCapabilities: () -> Void
    private let onOpenResultCodes: () -> Void
    private let onOpenDesignReference: (DesignReference) -> Void
    private let onPair: () -> Void
    @State private var actionRelay: SettingsActionRelay
    private var controls: PreferenceControls?

    func focused(
        on page: DeskPreference,
        router: AppRouter,
        images: ImagePreferences,
        isOnline: Bool = true,
        onSelectPage: ((DeskPreference) -> Void)? = nil
    ) -> Self {
        var detail = self
        detail.controls = PreferenceControls(
            page: page,
            connection: connection,
            failover: accountFailover,
            router: router,
            images: images,
            isOnline: isOnline,
            onSelectPage: onSelectPage
        )
        return detail
    }

    public init(
        connection: ConnectionStore,
        bots: BotsStore? = nil,
        projects: ProjectsStore? = nil,
        accountFailover: AccountFailoverStore? = nil,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        reviewConfigClient: (any ReviewConfigClientProtocol)? = nil,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        mcpInstalls: [McpInstallSummary] = [],
        connectors: [ConnectorHealthSummary] = [],
        connectorsError: String? = nil,
        onOpenQa: (() -> Void)? = nil,
        onOpenHealthStudio: (() -> Void)? = nil,
        onQuietHoursChanged: (() -> Void)? = nil,
        onOpenUsage: @escaping () -> Void,
        onOpenIncidents: @escaping () -> Void,
        onOpenCapabilities: @escaping () -> Void,
        onOpenResultCodes: @escaping () -> Void,
        onOpenDesignReference: @escaping (DesignReference) -> Void,
        onPair: @escaping () -> Void
    ) {
        self.connection = connection
        self.bots = bots
        self.projects = projects
        self.accountFailover = accountFailover
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.reviewConfigClient = reviewConfigClient
        self.recallClient = recallClient
        self.mcpInstalls = mcpInstalls
        self.connectors = connectors
        self.connectorsError = connectorsError
        self.onOpenQa = onOpenQa
        self.onOpenHealthStudio = onOpenHealthStudio
        self.onQuietHoursChanged = onQuietHoursChanged
        self.onOpenUsage = onOpenUsage
        self.onOpenIncidents = onOpenIncidents
        self.onOpenCapabilities = onOpenCapabilities
        self.onOpenResultCodes = onOpenResultCodes
        self.onOpenDesignReference = onOpenDesignReference
        self.onPair = onPair
        self._actionRelay = State(
            initialValue: SettingsActionRelay(
                onOpenQa: onOpenQa,
                onOpenHealthStudio: onOpenHealthStudio,
                onQuietHoursChanged: onQuietHoursChanged,
                onOpenUsage: onOpenUsage,
                onOpenIncidents: onOpenIncidents,
                onOpenCapabilities: onOpenCapabilities,
                onOpenResultCodes: onOpenResultCodes,
                onOpenDesignReference: onOpenDesignReference,
                onPair: onPair
            )
        )
    }

    /// 등록됨 only when the Desk itself reports this phone's key as registered.
    static func biometricKeyLabel(faceIdAvailable: Bool, registered: Bool?) -> String {
        guard faceIdAvailable else { return "사용 불가" }
        switch registered {
        case true?: return "등록됨"
        case false?: return "등록 안 됨"
        case nil: return "확인 중"
        }
    }

    public var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("settings-root")
        #endif
        let _ = {
            actionRelay.onOpenQa = onOpenQa
            actionRelay.onOpenHealthStudio = onOpenHealthStudio
            actionRelay.onQuietHoursChanged = onQuietHoursChanged
            actionRelay.onOpenUsage = onOpenUsage
            actionRelay.onOpenIncidents = onOpenIncidents
            actionRelay.onOpenCapabilities = onOpenCapabilities
            actionRelay.onOpenResultCodes = onOpenResultCodes
            actionRelay.onOpenDesignReference = onOpenDesignReference
            actionRelay.onPair = onPair
        }()
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                let page = controls?.page
                if let controls { controls }
                if page == .general, connection.state.canEditWorkspace, let client = connection.state.workspace {
                    ReplyStyleSettingsView(client: client).id(DirectoryScope(connection.state))
                }
                if page == .general {
                    IdleCompactionSettingsSectionView(connection: connection)
                        .id(DirectoryScope(connection.state))
                }
                if page == nil || page == .notifications {
                    SettingsThisDeviceContainer(connection: connection, actions: actionRelay)
                }
                if page == nil || page == .device {
                    SettingsConnectionSectionHeaderView().equatable().id("settings-connection-header")
                    SettingsConnectionStatusContainer(connection: connection, actions: actionRelay)
                    RegisteredHostsSection(connection: connection)
                    SettingsDeviceListGate(connection: connection)
                    if page == .device {
                        HostSetupStatusSectionView(
                            connection: connection,
                            capabilities: projects?.state.serverCapabilities,
                            hostMode: hostMode
                        ).id(DirectoryScope(connection.state))
                    }
                    SettingsSignOutGate(connection: connection)
                    SettingsDisconnectGate(connection: connection)
                }
                if let accountFailover, page == nil {
                    SettingsAccountFailoverGate(connection: connection, accountFailover: accountFailover)
                }
                if page == .codeReview {
                    SettingsCodeReviewGate(
                        connection: connection,
                        clientOverride: reviewConfigClient,
                        onOpenAccounts: controls?.onSelectPage.map { select in { select(.accounts) } }
                    )
                }
                if page == .approvedMemory {
                    SettingsApprovedMemoriesGate(
                        connection: connection,
                        projects: projects,
                        clientOverride: recallClient
                    )
                }
                if page == .personalDevice {
                    SettingsPersonalDeviceGate(connection: connection, estopActive: estopActive)
                }
                if page == .flow, let controls {
                    WorkflowDirectory(
                        connection: connection,
                        bots: bots?.state.bots ?? [],
                        projects: projects?.state.projects ?? [],
                        supportsWorkflowTrials: projects?.state.serverCapabilities.supportsWorkflowTrials == true,
                        router: controls.router
                    ) {
                        controls.onSelectPage?(.connectors)
                    }.id(DirectoryScope(connection.state))
                    HarnessProgressSectionView(connection: connection).id(DirectoryScope(connection.state))
                }
                if page == nil || page == .flow {
                    SettingsBrowseSectionView(
                        hasQa: onOpenQa != nil,
                        hasHealthStudio: onOpenHealthStudio != nil,
                        actions: actionRelay
                    )
                    .equatable()
                    .id("settings-browse")
                }
                if page == .connectors {
                    ConnectionDirectory(
                        connection: connection,
                        projects: projects?.state.projects ?? [],
                        bots: bots?.state.bots ?? [],
                        pair: onPair,
                        device: { controls?.onSelectPage?(.device) }
                    )
                    ChannelPairingsSectionView(connection: connection).id(DirectoryScope(connection.state))
                } else if page == nil {
                    SettingsMcpContainer(bots: bots, fallbackInstalls: mcpInstalls)
                    SettingsConnectorsContainer(
                        bots: bots,
                        fallbackConnectors: connectors,
                        fallbackError: connectorsError
                    )
                }
                if page == nil || page == .permissions {
                    SettingsDesktopOnlySectionView().equatable().id("settings-desktop-only")
                }
                if page == nil || page == .diagnostics {
                    SettingsDiagnosticsContainer(
                        connection: connection,
                        actions: actionRelay,
                        isStandalonePage: page == .diagnostics
                    )
                }
                if page == nil || page == .about {
                    SettingsAboutSectionView(
                        versionString: Self.versionString,
                        channelLabel: Self.installedIdentity.channel.displayName
                    )
                    .equatable()
                    .id("settings-about")
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, controls == nil ? AgentFlowLayout.scrollBottomClearance : AgentFlowSpace.u4)
        }
        .screenBackground(palette)
        .navigationTitle(controls?.title ?? "설정")
        #if os(iOS)
        .navigationBarTitleDisplayMode(controls == nil ? .large : .inline)
        #endif
    }

    private static var versionString: String {
        InstalledAppIdentity.current().version
    }

    private static var installedIdentity: InstalledAppIdentity {
        InstalledAppIdentity.current()
    }
}

@MainActor
private final class SettingsActionRelay {
    var onOpenQa: (() -> Void)?
    var onOpenHealthStudio: (() -> Void)?
    var onQuietHoursChanged: (() -> Void)?
    var onOpenUsage: () -> Void
    var onOpenIncidents: () -> Void
    var onOpenCapabilities: () -> Void
    var onOpenResultCodes: () -> Void
    var onOpenDesignReference: (DesignReference) -> Void
    var onPair: () -> Void

    init(
        onOpenQa: (() -> Void)?,
        onOpenHealthStudio: (() -> Void)?,
        onQuietHoursChanged: (() -> Void)? = nil,
        onOpenUsage: @escaping () -> Void,
        onOpenIncidents: @escaping () -> Void,
        onOpenCapabilities: @escaping () -> Void,
        onOpenResultCodes: @escaping () -> Void,
        onOpenDesignReference: @escaping (DesignReference) -> Void,
        onPair: @escaping () -> Void
    ) {
        self.onOpenQa = onOpenQa
        self.onOpenHealthStudio = onOpenHealthStudio
        self.onQuietHoursChanged = onQuietHoursChanged
        self.onOpenUsage = onOpenUsage
        self.onOpenIncidents = onOpenIncidents
        self.onOpenCapabilities = onOpenCapabilities
        self.onOpenResultCodes = onOpenResultCodes
        self.onOpenDesignReference = onOpenDesignReference
        self.onPair = onPair
    }
}

private struct SettingsThisDeviceContainer: View {
    let connection: ConnectionStore
    let actions: SettingsActionRelay

    var body: some View {
        SettingsThisDeviceSectionView(slice: SettingsThisDeviceSlice(state: connection.state), actions: actions)
            .equatable()
            .id("settings-this-device")
    }
}

private struct SettingsThisDeviceSectionView: View, Equatable {
    let slice: SettingsThisDeviceSlice
    let actions: SettingsActionRelay

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice && ObjectIdentifier(lhs.actions) == ObjectIdentifier(rhs.actions)
    }

    var body: some View {
        SettingsThisDeviceSectionContent(slice: slice, actions: actions)
    }
}

private struct SettingsThisDeviceSectionContent: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let slice: SettingsThisDeviceSlice
    let actions: SettingsActionRelay
    @State private var notificationsAuthorized: Bool?
    @State private var faceIdAvailable = false
    @AppStorage(DevicePreferences.readAloudKey) private var readAloud = false
    @AppStorage(DevicePreferences.quietEnabledKey) private var quietEnabled = true
    @AppStorage(DevicePreferences.quietStartKey) private var quietStart = QuietHours.defaultStartMinute
    @AppStorage(DevicePreferences.quietEndKey) private var quietEnd = QuietHours.defaultEndMinute
    @State private var editingQuietHours = false
    @State private var quietHoursDirtyInSheet = false

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("this-device")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "이 기기")
            VStack(spacing: 0) {
                SettingsValueRow(
                    title: "알림",
                    detail: "결정이 기다릴 때만 보냅니다",
                    value: notificationsAuthorized.map { $0 ? "허용됨" : "꺼짐" } ?? "확인 중",
                    tone: notificationsAuthorized == true ? .done : nil
                )
                .padding(.horizontal, AgentFlowSpace.u3)
                Rectangle().fill(palette.line).frame(height: 1)
                SettingsValueRow(
                    title: "Face ID",
                    detail: "결제·영구 삭제 승인과 정지 해제에 필요합니다",
                    value: SettingsView.biometricKeyLabel(
                        faceIdAvailable: faceIdAvailable,
                        registered: slice.biometricKeyRegistered
                    ),
                    tone: (faceIdAvailable && slice.biometricKeyRegistered == true) ? .done : nil
                )
                .padding(.horizontal, AgentFlowSpace.u3)
                Rectangle().fill(palette.line).frame(height: 1)
                Toggle(isOn: $readAloud) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text("읽어 주기").font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                        Text("턴이 끝나면 마지막 메시지를 읽습니다").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    }
                }
                .tint(palette.fg2)
                .frame(minHeight: AgentFlowComponentSize.controlLg)
                .accessibilityIdentifier("read-aloud-toggle")
                .padding(.horizontal, AgentFlowSpace.u3)
                if readAloud { ReadAloudScopeSetting() }
                Rectangle().fill(palette.line).frame(height: 1)
                HStack {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text("조용한 시간").font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                        Button {
                            if NaraSheetSlotHelper.acquire(id: "settings-quiet-hours", coordinator: sheetCoordinator) {
                                editingQuietHours = true
                            }
                        } label: {
                            Text(QuietHours(startMinute: quietStart, endMinute: quietEnd).summary)
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg3)
                                .frame(minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("조용한 시간 범위 바꾸기")
                        .accessibilityIdentifier("quiet-hours-row")
                    }
                    Spacer(minLength: 0)
                    Toggle("조용한 시간", isOn: $quietEnabled)
                        .labelsHidden()
                        .tint(palette.fg2)
                }
                .frame(minHeight: AgentFlowComponentSize.controlLg)
                .padding(.horizontal, AgentFlowSpace.u3)
            }
            .agentFlowCard()
        }
        .sheet(
            isPresented: $editingQuietHours,
            onDismiss: { NaraSheetSlotHelper.release(id: "settings-quiet-hours", coordinator: sheetCoordinator) }
        ) { quietHoursSheet }
        .onDisappear {
            NaraSheetSlotHelper.release(id: "settings-quiet-hours", coordinator: sheetCoordinator)
        }
        .onChange(of: quietEnabled) { _, _ in
            actions.onQuietHoursChanged?()
        }
        .onChange(of: quietStart) { _, _ in
            if editingQuietHours {
                quietHoursDirtyInSheet = true
            } else {
                actions.onQuietHoursChanged?()
            }
        }
        .onChange(of: quietEnd) { _, _ in
            if editingQuietHours {
                quietHoursDirtyInSheet = true
            } else {
                actions.onQuietHoursChanged?()
            }
        }
        .onChange(of: editingQuietHours) { wasEditing, isEditing in
            if wasEditing, !isEditing, quietHoursDirtyInSheet {
                quietHoursDirtyInSheet = false
                actions.onQuietHoursChanged?()
            }
        }
        .task {
            if Bundle.main.bundleURL.pathExtension == "app" {
                notificationsAuthorized = await NotificationPermission.isAuthorized()
            } else {
                notificationsAuthorized = false
            }
            #if canImport(LocalAuthentication)
            var error: NSError?
            faceIdAvailable = LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
            #endif
        }
    }

    private func timeBinding(_ minutes: Binding<Int>) -> Binding<Date> {
        Binding(
            get: {
                Calendar.current.date(bySettingHour: minutes.wrappedValue / 60, minute: minutes.wrappedValue % 60, second: 0, of: Date()) ?? Date()
            },
            set: { date in
                let parts = Calendar.current.dateComponents([.hour, .minute], from: date)
                minutes.wrappedValue = (parts.hour ?? 0) * 60 + (parts.minute ?? 0)
            }
        )
    }

    private var quietHoursSheet: some View {
        NaraSheet(
            title: "조용한 시간",
            onClose: {
                NaraSheetSlotHelper.release(id: "settings-quiet-hours", coordinator: sheetCoordinator)
                editingQuietHours = false
            },
            footerTitle: "완료",
            onFooterAction: {
                NaraSheetSlotHelper.release(id: "settings-quiet-hours", coordinator: sheetCoordinator)
                editingQuietHours = false
            }
        ) {
            NaraForm(
                summaryLine: "이 시간에 생긴 승인 요청은 알림을 울리지 않고 대기함에만 쌓입니다.",
                saveTitle: nil
            ) {
                NaraFormRow(label: "조용한 시간 사용") {
                    Toggle("조용한 시간 사용", isOn: $quietEnabled)
                        .labelsHidden()
                }
                NaraFormRow(label: "시작") {
                    DatePicker("시작", selection: timeBinding($quietStart), displayedComponents: .hourAndMinute)
                        .labelsHidden()
                        .disabled(!quietEnabled)
                }
                NaraFormRow(label: "끝") {
                    DatePicker("끝", selection: timeBinding($quietEnd), displayedComponents: .hourAndMinute)
                        .labelsHidden()
                        .disabled(!quietEnabled)
                }
            }
        }
        .presentationDetents([.medium])
    }
}

private struct SettingsConnectionSectionHeaderView: View, Equatable {
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool { true }

    var body: some View {
        SectionHeading(text: "연결")
    }
}

private struct SettingsConnectionStatusContainer: View {
    let connection: ConnectionStore
    let actions: SettingsActionRelay

    var body: some View {
        SettingsConnectionStatusView(slice: SettingsConnectionSlice(state: connection.state), actions: actions)
            .equatable()
            .id("settings-connection-status")
    }
}

private struct SettingsConnectionStatusView: View, Equatable {
    let slice: SettingsConnectionSlice
    let actions: SettingsActionRelay

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice && ObjectIdentifier(lhs.actions) == ObjectIdentifier(rhs.actions)
    }

    var body: some View {
        SettingsConnectionStatusContent(slice: slice, actions: actions)
    }
}

private struct SettingsConnectionStatusContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let slice: SettingsConnectionSlice
    let actions: SettingsActionRelay

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("connection")
        let _ = bodyObserver?.onCaptureAction?("pair") { actions.onPair() }
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if slice.isConnected, let profileLabel = slice.profileLabel, let scopeLabelKo = slice.scopeLabelKo {
            VStack(spacing: 0) {
                SettingsValueRow(
                    title: "호스트",
                    detail: profileLabel,
                    value: slice.statusText,
                    tone: slice.isHealthy ? .done : nil
                )
                .padding(.horizontal, AgentFlowSpace.u3)
                Rectangle().fill(palette.line).frame(height: 1)
                SettingsValueRow(
                    title: "권한 범위",
                    detail: nil,
                    value: scopeLabelKo,
                    tone: nil
                )
                .padding(.horizontal, AgentFlowSpace.u3)
            }
            .agentFlowCard()
        } else {
            EmptyStateCard(
                title: "연결된 Nara가 없습니다",
                detail: "기기를 연결하면 호스트와 권한이 여기에 나옵니다.",
                actionTitle: "기기 연결",
                action: { actions.onPair() }
            )
        }
    }
}

struct SettingsDeviceListGate: View {
    let connection: ConnectionStore

    var body: some View {
        if connection.state.activeProfile != nil {
            SettingsDeviceListGateView(connection: connection)
                .equatable()
                .id("settings-device-list-gate")
        }
    }
}

private struct SettingsDeviceListGateView: View, Equatable {
    let connection: ConnectionStore

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        ObjectIdentifier(lhs.connection) == ObjectIdentifier(rhs.connection)
    }

    var body: some View {
        DeviceListSection(connection: connection)
    }
}

struct SettingsDisconnectGate: View {
    let connection: ConnectionStore

    var body: some View {
        let state = connection.state
        if state.activeProfile != nil {
            SettingsDisconnectGateView(
                connection: connection,
                isDisconnecting: state.isDisconnecting,
                canDisconnect: state.canChangeProfiles,
                disconnectError: state.disconnectError
            )
                .equatable()
                .id("settings-disconnect-gate")
        }
    }
}

private struct SettingsDisconnectGateView: View, Equatable {
    let connection: ConnectionStore
    let isDisconnecting: Bool
    let canDisconnect: Bool
    let disconnectError: String?

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        ObjectIdentifier(lhs.connection) == ObjectIdentifier(rhs.connection)
            && lhs.isDisconnecting == rhs.isDisconnecting
            && lhs.canDisconnect == rhs.canDisconnect
            && lhs.disconnectError == rhs.disconnectError
    }

    var body: some View {
        SettingsDisconnectContent(
            isDisconnecting: isDisconnecting,
            canDisconnect: canDisconnect,
            disconnectError: disconnectError,
            onDisconnect: { connection.send(.disconnectThisDevice) }
        )
    }
}

private struct SettingsDisconnectContent: View {
    @Environment(\.colorScheme) private var colorScheme
    let isDisconnecting: Bool
    let canDisconnect: Bool
    let disconnectError: String?
    let onDisconnect: () -> Void
    @State private var confirmingDisconnect = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if let disconnectError {
                RefusalNoticeBanner(title: "연결을 해제하지 못했습니다", detail: disconnectError)
                    .accessibilityIdentifier("settings-disconnect-error")
            }
            Button {
                confirmingDisconnect = true
            } label: {
                HStack(spacing: AgentFlowSpace.u2) {
                    if isDisconnecting { ProgressView() }
                    Text(isDisconnecting ? "연결 해제 중…" : "연결 해제")
                }
            }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(!canDisconnect || isDisconnecting)
                .accessibilityIdentifier("settings-disconnect-button")
            Text("이 모바일 기기의 연결만 해제합니다. 호스트 CLI 로그인과 계정은 유지됩니다.")
                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
        }
        .naraManagedAlert(
            model: confirmingDisconnect ? NaraAlertModel(
                id: "settings-disconnect-confirm",
                title: "이 기기를 연결 해제할까요?",
                message: "이 모바일 기기의 연결만 해제합니다. 호스트 CLI 로그인과 계정은 유지됩니다.",
                primaryLabel: "연결 해제",
                secondaryLabel: "취소"
            ) : nil,
            onPrimary: {
                confirmingDisconnect = false
                onDisconnect()
            },
            onSecondary: {
                confirmingDisconnect = false
            }
        )
    }
}

struct SettingsAccountFailoverGate: View {
    let connection: ConnectionStore
    let accountFailover: AccountFailoverStore

    var body: some View {
        if let active = connection.state.activeProfile {
            SettingsAccountFailoverGateView(
                store: accountFailover,
                host: active,
                canEditWorkspace: connection.state.canEditWorkspace
            )
            .equatable()
            .id("settings-failover-gate")
        }
    }
}

private struct SettingsAccountFailoverGateView: View, Equatable {
    let store: AccountFailoverStore
    let host: RemoteHostProfile
    let canEditWorkspace: Bool

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        ObjectIdentifier(lhs.store) == ObjectIdentifier(rhs.store)
            && lhs.host == rhs.host
            && lhs.canEditWorkspace == rhs.canEditWorkspace
    }

    var body: some View {
        AccountFailoverSettingsContainer(
            store: store,
            hostName: host.label,
            canEditWorkspace: canEditWorkspace,
            managementHost: host
        )
    }
}

private struct SettingsBrowseSectionView: View, Equatable {
    let hasQa: Bool
    let hasHealthStudio: Bool
    let actions: SettingsActionRelay

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.hasQa == rhs.hasQa
            && lhs.hasHealthStudio == rhs.hasHealthStudio
            && ObjectIdentifier(lhs.actions) == ObjectIdentifier(rhs.actions)
    }

    var body: some View {
        SettingsBrowseSectionContent(
            hasQa: hasQa,
            hasHealthStudio: hasHealthStudio,
            actions: actions
        )
    }
}

private struct SettingsBrowseSectionContent: View {
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let hasQa: Bool
    let hasHealthStudio: Bool
    let actions: SettingsActionRelay

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("browse")
        let _ = bodyObserver?.onCaptureAction?("usage") { actions.onOpenUsage() }
        #endif
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "보기")
            if hasQa {
                SettingsNavRow(title: "모바일 QA", subtitle: "요청 조회·승인·플랫폼별 결과") {
                    actions.onOpenQa?()
                }
            }
            if hasHealthStudio {
                SettingsNavRow(title: "봇·스킬 운영 점검", subtitle: "실행 상태, 문제 재현, 스킬 자동 개선") {
                    actions.onOpenHealthStudio?()
                }
                .accessibilityIdentifier("settings-open-health-studio")
            }
            SettingsNavRow(title: "사용량", subtitle: "읽기 전용") {
                actions.onOpenUsage()
            }
            SettingsNavRow(title: "장애 접수", subtitle: "초안 읽기") {
                actions.onOpenIncidents()
            }
            SettingsNavRow(title: "모바일 능력 경계", subtitle: "Face ID가 붙으면 열리는 것과 막힌 것") {
                actions.onOpenCapabilities()
            }
        }
    }
}

struct SettingsMcpContainer: View {
    let bots: BotsStore?
    let fallbackInstalls: [McpInstallSummary]

    var body: some View {
        let installs = if let bots { bots.state.mcpInstalls } else { fallbackInstalls }
        if !installs.isEmpty {
            SettingsMcpSectionView(slice: SettingsMcpSlice(installs: installs))
                .equatable()
                .id("settings-mcp")
        }
    }
}

private struct SettingsMcpSectionView: View, Equatable {
    let slice: SettingsMcpSlice

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
    }

    var body: some View {
        SettingsMcpSectionContent(slice: slice)
    }
}

private struct SettingsMcpSectionContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let slice: SettingsMcpSlice

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("mcp-section")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if !slice.rows.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                SectionHeading(text: "연결된 MCP 서버 (읽기 전용)")
                VStack(spacing: 0) {
                    ForEach(slice.rows) { row in
                        McpInstallRowView(row: row, showsDivider: row.id != slice.rows.last?.id)
                            .equatable()
                    }
                }
                .agentFlowCard()
                Text("새 MCP 설치와 자격 증명 관리는 데스크톱에서만 가능합니다.")
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
        }
    }
}

private struct McpInstallRowView: View, Equatable {
    let row: McpInstallRowModel
    let showsDivider: Bool

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.row == rhs.row && lhs.showsDivider == rhs.showsDivider
    }

    var body: some View {
        McpInstallRowContent(row: row, showsDivider: showsDivider)
    }
}

private struct McpInstallRowContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let row: McpInstallRowModel
    let showsDivider: Bool

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("mcp-row:\(row.id)")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            SettingsValueRow(title: row.title, detail: row.detail, value: row.statusLabel, tone: nil)
                .padding(.horizontal, AgentFlowSpace.u3)
            if showsDivider {
                Rectangle().fill(palette.line).frame(height: 1)
            }
        }
    }
}

struct SettingsConnectorsContainer: View {
    let bots: BotsStore?
    let fallbackConnectors: [ConnectorHealthSummary]
    let fallbackError: String?

    static func resolveSlice(
        bots: BotsStore?,
        fallbackConnectors: [ConnectorHealthSummary],
        fallbackError: String?
    ) -> SettingsConnectorsSlice {
        if let bots {
            return SettingsConnectorsSlice(
                connectors: bots.state.connectors,
                errorMessage: bots.state.connectorsError
            )
        }
        return SettingsConnectorsSlice(
            connectors: fallbackConnectors,
            errorMessage: fallbackError
        )
    }

    var body: some View {
        SettingsConnectorsSectionView(
            slice: Self.resolveSlice(
                bots: bots,
                fallbackConnectors: fallbackConnectors,
                fallbackError: fallbackError
            )
        )
        .equatable()
        .id("settings-connectors")
    }
}

private struct SettingsConnectorsSectionView: View, Equatable {
    let slice: SettingsConnectorsSlice

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
    }

    var body: some View {
        SettingsConnectorsSectionContent(slice: slice)
    }
}

private struct SettingsConnectorsSectionContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let slice: SettingsConnectorsSlice

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("connectors-section")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: UserFacingCopy.connectorHealthTitle)
            if !slice.rows.isEmpty {
                VStack(spacing: 0) {
                    ForEach(slice.rows) { row in
                        ConnectorHealthRowView(row: row, showsDivider: row.id != slice.rows.last?.id)
                            .equatable()
                    }
                }
                .agentFlowCard()
            } else if let errorMessage = slice.errorMessage, !errorMessage.isEmpty {
                InlineNotice(
                    tone: .idle,
                    icon: "desktopcomputer",
                    title: UserFacingCopy.connectorDesktopOnlyNotice,
                    detail: errorMessage
                )
            } else {
                EmptyStateCard(
                    title: "연결된 외부 채널이 없습니다",
                    detail: "Slack·Telegram·Discord·Gmail·소셜 계정을 데스크톱에서 연결하면 상태가 여기에 표시됩니다."
                )
            }
            Text(UserFacingCopy.connectorDesktopOnlyNotice)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .accessibilityIdentifier("settings-connectors-desktop-only-notice")
        }
    }
}

private struct ConnectorHealthRowView: View, Equatable {
    let row: ConnectorRowModel
    let showsDivider: Bool

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.row == rhs.row && lhs.showsDivider == rhs.showsDivider
    }

    var body: some View {
        ConnectorHealthRowContent(row: row, showsDivider: showsDivider)
    }
}

private struct ConnectorHealthRowContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let row: ConnectorRowModel
    let showsDivider: Bool

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("connector-row:\(row.id)")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tint = palette.color(for: row.stateTone)
        let textColor = palette.badgeTextColor(for: row.stateTone, isDark: colorScheme == .dark)
        VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(row.label)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg)
                    Text(row.subtitle)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                    if let error = row.lastError, !error.isEmpty {
                        Text(error)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.failed)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
                Text(row.stateLabel)
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(textColor)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowLegacySpace.v3)
                    .background(Capsule(style: .continuous).fill(tint.opacity(0.15)))
                    .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.30), lineWidth: AgentFlowBorder.hairline))
            }
            .frame(minHeight: 52)
            .padding(.horizontal, AgentFlowSpace.u3)
            if showsDivider {
                Rectangle().fill(palette.line).frame(height: 1)
            }
        }
    }
}

private struct DesktopOnlySettingRow: Identifiable, Sendable, Equatable {
    let id: String
    let name: String
    let icon: String
}

private struct SettingsDesktopOnlySectionView: View, Equatable {
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool { true }

    var body: some View {
        SettingsDesktopOnlySectionContent()
    }
}

private struct SettingsDesktopOnlySectionContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif

    private static let items: [DesktopOnlySettingRow] = [
        DesktopOnlySettingRow(id: "providers", name: "프로바이더와 모델", icon: "bubble.left.and.bubble.right"),
        DesktopOnlySettingRow(id: "approval-defaults", name: "확인 기준 기본값", icon: "shield"),
        DesktopOnlySettingRow(id: "image-gen", name: "이미지 생성", icon: "paintbrush"),
        DesktopOnlySettingRow(id: "network-access", name: "네트워크 접근", icon: "qrcode"),
        DesktopOnlySettingRow(id: "dev-settings", name: "개발 설정", icon: "gearshape"),
        DesktopOnlySettingRow(id: "shortcuts", name: "단축키", icon: "keyboard")
    ]

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("desktop-only")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "데스크톱에서만")
            VStack(spacing: 0) {
                ForEach(Self.items) { item in
                    VStack(spacing: 0) {
                        HStack(spacing: AgentFlowSpace.u3) {
                            Image(systemName: item.icon)
                                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .medium))
                                .foregroundStyle(palette.fg4)
                                .frame(width: 18)
                            Text(item.name).font(AgentFlowFont.ui).foregroundStyle(palette.fg4)
                            Spacer(minLength: 0)
                            Image(systemName: "lock").font(.system(size: AgentFlowTypeSize.xxs)).foregroundStyle(palette.fg4)
                        }
                        .frame(minHeight: 44)
                        .accessibilityLabel("\(item.name), 데스크톱에서만 바꿀 수 있습니다")
                        .padding(.horizontal, AgentFlowSpace.u3)
                        if item.id != Self.items.last?.id {
                            Rectangle().fill(palette.line).frame(height: 1)
                        }
                    }
                }
            }
            .agentFlowCard()
            Text("기기를 바꾸는 설정이라 모바일에서는 잠가 둡니다.")
                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
        }
    }
}

private struct SettingsDiagnosticsContainer: View {
    let connection: ConnectionStore
    let actions: SettingsActionRelay
    let isStandalonePage: Bool

    var body: some View {
        SettingsDiagnosticsSectionView(
            slice: SettingsDiagnosticsSlice(state: connection.state),
            actions: actions,
            isStandalonePage: isStandalonePage
        )
        .equatable()
        .id("settings-diagnostics")
    }
}

private struct SettingsDiagnosticsSectionView: View, Equatable {
    let slice: SettingsDiagnosticsSlice
    let actions: SettingsActionRelay
    let isStandalonePage: Bool

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
            && lhs.isStandalonePage == rhs.isStandalonePage
            && ObjectIdentifier(lhs.actions) == ObjectIdentifier(rhs.actions)
    }

    var body: some View {
        SettingsDiagnosticsSectionContent(
            slice: slice,
            actions: actions,
            isStandalonePage: isStandalonePage
        )
    }
}

private struct SettingsDiagnosticsSectionContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let slice: SettingsDiagnosticsSlice
    let actions: SettingsActionRelay
    let isStandalonePage: Bool
    @State private var diagnosticsExpanded = false

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("diagnostics")
        let _ = bodyObserver?.onCaptureAction?("result-codes") { actions.onOpenResultCodes() }
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Group {
            if isStandalonePage {
                diagnosticsRows
            } else {
                DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                    diagnosticsRows
                        .padding(.top, AgentFlowSpace.u2)
                } label: {
                    Text(UserFacingCopy.diagnosticsSectionTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                }
                .tint(palette.fg3)
            }
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
    }

    private var diagnosticsRows: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let scopeRawValue = slice.scopeRawValue, let transportDisplayLabel = slice.transportDisplayLabel {
                KeyValueCard(rows: [
                    ("권한 원문", scopeRawValue),
                    ("전송 경로", transportDisplayLabel)
                ])
            }
            SettingsNavRow(title: "결과 코드", subtitle: "종료 코드 0·1·2·3·4·75·78 안내") {
                actions.onOpenResultCodes()
            }
            ForEach([DesignReference.statusBadges, .botCharacters, .workingCard, .tabNavigation, .tokens], id: \.self) { reference in
                SettingsNavRow(title: reference.title, subtitle: "화면에 쓰는 실제 컴포넌트") {
                    actions.onOpenDesignReference(reference)
                }
            }
        }
    }
}

private struct SettingsAboutSectionView: View, Equatable {
    let versionString: String
    let channelLabel: String

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.versionString == rhs.versionString && lhs.channelLabel == rhs.channelLabel
    }

    var body: some View {
        SettingsAboutSectionContent(versionString: versionString, channelLabel: channelLabel)
    }
}

private struct SettingsAboutSectionContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let versionString: String
    let channelLabel: String

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("about")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "정보")
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                HStack {
                    Text("Nara")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Spacer(minLength: 0)
                    Text("v\(versionString) · \(channelLabel)")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg4)
                }
                Text("계정도 원격 수집도 없습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            .padding(AgentFlowLegacySpace.v15)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
        }
    }
}

private struct SettingsValueRow: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let detail: String?
    let value: String
    let tone: StatusTone?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(title).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                if let detail { Text(detail).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3) }
            }
            .padding(.vertical, AgentFlowSpace.u1_5)
            Spacer(minLength: 0)
            if let tone {
                let tint = palette.color(for: tone)
                let textColor = palette.badgeTextColor(for: tone, isDark: colorScheme == .dark)
                Text(value)
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(textColor)
                    .padding(.horizontal, AgentFlowLegacySpace.v9)
                    .padding(.vertical, AgentFlowLegacySpace.v3)
                    .background(Capsule(style: .continuous).fill(tint.opacity(0.13)))
                    .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.26), lineWidth: AgentFlowBorder.hairline))
            } else {
                Text(value).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
            }
        }
        .frame(minHeight: 52)
    }
}

private struct SettingsNavRow: View {
    let title: String
    let subtitle: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            NavRowLabel(title: title, subtitle: subtitle)
                .agentFlowCard()
        }
        .buttonStyle(TactileCardButtonStyle())
    }
}

/// 모바일 능력 경계: what opens with Face ID, what needs none, what is never allowed.
public struct CapabilitiesView: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("모바일은 데스크톱을 그대로 옮긴 것이 아니라 승인과 검토만 하는 원격 화면입니다.")
                    .font(AgentFlowFont.body).foregroundStyle(palette.fg2)
                section("Face ID가 붙으면 열림", allowed: true, [
                    ("결제 승인", "Face ID"), ("영구 삭제 승인", "Face ID"), ("전체 봇 멈춤 해제", "Face ID"), ("Diff·증거 열람", "Face ID")
                ], palette: palette)
                section("Face ID 없이도 됨", allowed: true, [
                    ("외부 전송 · 범위 밖에 쓰기", "승인"), ("산출물 검수 서명", "승인"), ("작업 조회 · 머지/승인 실행", "허용")
                ], palette: palette)
                section("영구 금지", allowed: false, [
                    ("인계 받기", "데스크톱 전용"), ("비밀 키 원문 보기", "차단"), ("원시 백업 내보내기", "차단"),
                    ("확인 기준 · 안전 규칙 편집", "금지"), ("음성 승인", "금지")
                ], palette: palette)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle("모바일 능력 경계")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
    }

    private func section(_ title: String, allowed: Bool, _ rows: [(String, String)], palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: title)
            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                    HStack(spacing: AgentFlowSpace.u3) {
                        Image(systemName: allowed ? "checkmark" : "xmark")
                            .font(.system(size: AgentFlowTypeSize.xxxs, weight: .bold))
                            .foregroundStyle(allowed ? palette.done : palette.failed)
                            .accessibilityHidden(true)
                        Text(row.0).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        KindTag(row.1)
                    }
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: 48)
                    if index < rows.count - 1 { Divider().overlay(palette.line2) }
                }
            }
            .agentFlowCard()
        }
    }
}

/// 결과 코드: button states and the `af` exit-code legend.
public struct ResultCodesView: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                InlineNotice(
                    tone: .needs,
                    icon: "network",
                    title: "낙관적 표시 금지",
                    detail: "모바일은 네트워크 왕복이 끼므로 이 상태가 데스크톱보다 자주 보입니다. 서버가 답하기 전에는 완료로 표시하지 않습니다."
                )
                SectionHeading(text: "버튼 상태")
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    ResultButton(title: "승인", phase: .idle) {}
                    ResultButton(title: "승인", phase: .accepted) {}
                    ResultButton(title: "승인", phase: .awaitingSnapshot) {}
                    ResultButton(title: "승인", phase: .refused(code: "busy · 나중에 다시")) {}
                }
                .allowsHitTesting(false)
                SectionHeading(text: "종료 코드")
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    ForEach(AfExitCode.allCases, id: \.self) { code in
                        ExitCodeBadge(exitCode: code)
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle("결과 코드")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }
}
