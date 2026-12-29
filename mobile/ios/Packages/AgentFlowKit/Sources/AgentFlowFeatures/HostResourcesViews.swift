import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum HostResourcesScopeResolver {
    static func currentProjectId(
        selectedTab: AppTab,
        homePath: [AppRoute],
        confirmationsPath: [AppRoute],
        projectsPath: [AppRoute],
        botsPath: [AppRoute],
        projectDetailId: String?
    ) -> String? {
        let activePath: [AppRoute]
        switch selectedTab {
        case .home:
            activePath = homePath
        case .confirmations:
            activePath = confirmationsPath
        case .projects:
            activePath = projectsPath
        case .bots:
            activePath = botsPath
        }
        for route in activePath.reversed() {
            switch route {
            case .projectSession(let projectId, _, _, _),
                 .projectWork(let projectId),
                 .projectDiff(let projectId),
                 .newProjectSession(let projectId, _):
                return projectId.isEmpty ? nil : projectId
            default:
                continue
            }
        }
        if selectedTab == .projects, let projectDetailId, !projectDetailId.isEmpty {
            return projectDetailId
        }
        return nil
    }
}

public struct HostResourcesDeckCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let entry: HostResourcesDeckEntry?
    private let serverCount: Int
    private let onTap: () -> Void

    public init(
        entry: HostResourcesDeckEntry?,
        serverCount: Int = 0,
        onTap: @escaping () -> Void
    ) {
        self.entry = entry
        self.serverCount = serverCount
        self.onTap = onTap
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        Button(action: onTap) {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: entry != nil ? "exclamationmark.triangle" : "network")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                    .foregroundStyle(palette.fg3)
                    .frame(width: AgentFlowComponentSize.avatarSm, height: AgentFlowComponentSize.avatarSm)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(entry?.title ?? "실행 중인 서버 \(serverCount)")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                    if let metrics = entry?.metrics, !metrics.isEmpty {
                        Text(metrics)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                    } else if entry == nil {
                        Text("프로젝트 서버 상태 확인")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: AgentFlowSpace.u1)
                if entry?.isStale == true {
                    Text("이전 정보")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLegacySpace.v58, alignment: .leading)
            .background(shape.fill(palette.hov))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(entry != nil ? "host-resource-pressure-card" : "host-server-deck-card")
    }
}

public struct HostResourcesComposerCardSlot: View {
    private let store: HostResourcesStore
    private let currentProjectId: String?

    public init(
        store: HostResourcesStore,
        currentProjectId: String?
    ) {
        self.store = store
        self.currentProjectId = currentProjectId
    }

    public var body: some View {
        let state = store.state
        let entries = state.deckEntries()
        let visibleServers = state.visibleProjectServers(currentProjectId: currentProjectId)
        if !state.isOffline && (!entries.isEmpty || state.showServerEntry(currentProjectId: currentProjectId)) {
            HostResourcesDeckCardView(
                entry: entries.first,
                serverCount: visibleServers.count,
                onTap: { store.send(.openSheet) }
            )
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u1_5)
        }
    }
}

public enum HostIdentityLine {
    public static func text(profile: RemoteHostProfile?, hostName: String?) -> String? {
        guard let profile else { return nil }
        let name = [hostName, profile.label]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty } ?? "컴퓨터"
        return "\(profile.transport == .loopback ? "로컬" : "원격") · \(name)"
    }
}

public struct HostResourcesSheetView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let state: HostResourcesState
    private let currentProjectId: String?
    private let hostIdentity: String?
    private let onSnooze: (HostPressureSnoozeChoice) -> Void
    private let onShowAgain: () -> Void
    private let onSwitchHost: (() -> Void)?
    private let onOpenServer: ((HostLocalServer) -> Void)?
    private let onClose: () -> Void

    private let now: Date

    public init(
        state: HostResourcesState,
        currentProjectId: String?,
        hostIdentity: String? = nil,
        now: Date = Date(),
        onSnooze: @escaping (HostPressureSnoozeChoice) -> Void,
        onShowAgain: @escaping () -> Void,
        onSwitchHost: (() -> Void)? = nil,
        onOpenServer: ((HostLocalServer) -> Void)? = nil,
        onClose: @escaping () -> Void
    ) {
        self.state = state
        self.currentProjectId = currentProjectId
        self.hostIdentity = hostIdentity
        self.now = now
        self.onSnooze = onSnooze
        self.onShowAgain = onShowAgain
        self.onSwitchHost = onSwitchHost
        self.onOpenServer = onOpenServer
        self.onClose = onClose
    }

    public var body: some View {
        let visibleKind = state.visiblePressureKind(now: now)
        let alert = visibleKind.flatMap {
            HostResourcesFormatter.formatPressureAlert(state.hostResources, kind: $0, compact: false)
        }
        NaraSheet(title: "호스트 상태", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if let hostIdentity {
                    NaraRow(
                        title: hostIdentity,
                        trailingText: state.isOffline ? "연결 끊김" : (onSwitchHost != nil ? "전환" : nil),
                        action: onSwitchHost
                    ) {
                        Image(systemName: "laptopcomputer")
                            .font(.system(size: AgentFlowComponentSize.iconMd))
                            .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg3)
                            .accessibilityHidden(true)
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("host-identity-row")
                }
                if let alert {
                    let detail = [alert.reason, alert.metrics]
                        .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                        .filter { !$0.isEmpty }
                        .joined(separator: "\n")
                    NaraNote(
                        message: alert.title,
                        reason: detail.isEmpty ? nil : detail,
                        tone: .neutral
                    )
                    .accessibilityIdentifier("host-resource-detail-note")
                    if alert.kind != .disk {
                        snoozeSection
                    }
                } else if state.isPressureSnoozed(now: now) {
                    snoozeSection
                }
                HostServersSectionView(
                    servers: state.servers,
                    currentProjectId: currentProjectId,
                    onOpenServer: onOpenServer
                )
            }
            .padding(.top, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("host-resources-sheet")
        }
    }

    @ViewBuilder
    private var snoozeSection: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if state.isPressureSnoozed(now: now) {
            Button("숨긴 알림 다시 보기", action: onShowAgain)
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("host-pressure-snooze-clear")
        } else {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                Text("이 기기에서 이 알림 숨기기")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                HStack(spacing: AgentFlowSpace.u2) {
                    ForEach(HostPressureSnoozeChoice.allCases, id: \.self) { choice in
                        Button(choice.labelKo) { onSnooze(choice) }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .accessibilityIdentifier("host-pressure-snooze-\(choice.rawValue)")
                    }
                }
            }
        }
    }
}

public struct HostServersSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.openURL) private var openURL
    private let servers: [HostLocalServer]
    private let currentProjectId: String?
    private let onOpenServer: ((HostLocalServer) -> Void)?
    private let onOpenLiveSurface: (() -> Void)?
    @State private var userExpanded: Bool?
    @State private var showAll = false
    @State private var loopbackNoticeServer: HostLocalServer?

    public init(
        servers: [HostLocalServer],
        currentProjectId: String?,
        onOpenServer: ((HostLocalServer) -> Void)? = nil,
        onOpenLiveSurface: (() -> Void)? = nil
    ) {
        self.servers = servers
        self.currentProjectId = currentProjectId
        self.onOpenServer = onOpenServer
        self.onOpenLiveSurface = onOpenLiveSurface
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let visibleServers = HostResourcesFormatter.sortAndFilterServers(
            servers,
            currentProjectId: currentProjectId,
            mobileOnly: true
        )
        let hasCurrentProjectServer = visibleServers.contains {
            HostResourcesFormatter.isCurrentProjectServer($0, currentProjectId: currentProjectId)
        }
        let expanded = userExpanded ?? hasCurrentProjectServer

        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
            if visibleServers.isEmpty {
                NaraRow(
                    title: "실행 중인 서버",
                    trailingText: "없음"
                ) {
                    Image(systemName: "network")
                        .font(.system(size: AgentFlowComponentSize.iconMd))
                        .foregroundStyle(palette.fg3)
                        .accessibilityHidden(true)
                }
                .accessibilityIdentifier("host-servers-empty")
            } else {
                let initialCount = HostResourcesFormatter.initialServerCount
                let hiddenCount = max(0, visibleServers.count - initialCount)
                let initialSlice = Array(visibleServers.prefix(initialCount))
                let overflowSlice = showAll ? Array(visibleServers.dropFirst(initialCount)) : []

                NaraRow(
                    title: "실행 중인 서버",
                    trailingText: "\(visibleServers.count)",
                    action: { userExpanded = !expanded }
                ) {
                    Image(systemName: "network")
                        .font(.system(size: AgentFlowComponentSize.iconMd))
                        .foregroundStyle(palette.fg3)
                        .accessibilityHidden(true)
                }
                .accessibilityIdentifier("host-servers-toggle")

                if expanded {
                    ForEach(initialSlice) { server in
                        serverRow(server, palette: palette)
                    }
                    if hiddenCount > 0 {
                        NaraRow(
                            title: showAll ? "접기" : "더 보기 \(hiddenCount)",
                            action: { showAll.toggle() }
                        ) {
                            Image(systemName: showAll ? "chevron.up" : "chevron.down")
                                .font(.system(size: AgentFlowComponentSize.iconMd))
                                .foregroundStyle(palette.fg3)
                                .accessibilityHidden(true)
                        }
                        .accessibilityIdentifier("host-servers-more")
                    }
                    ForEach(overflowSlice) { server in
                        serverRow(server, palette: palette)
                    }
                    if let loopbackNoticeServer {
                        NaraNote(
                            message: "휴대폰에서는 로컬 주소를 바로 열 수 없어요",
                            reason: "\(HostResourcesFormatter.formatServerAddress(loopbackNoticeServer)) 서버는 실행 중인 컴퓨터나 실행 화면에서 열어 주세요.",
                            tone: .neutral,
                            actionTitle: NaraCopy.closeAction,
                            actionIdentifier: "host-server-loopback-note-close",
                            onAction: { self.loopbackNoticeServer = nil }
                        )
                        .accessibilityIdentifier("host-server-loopback-note")
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityIdentifier("host-servers-section")
    }

    @ViewBuilder
    private func serverRow(_ server: HostLocalServer, palette: AgentFlowPalette) -> some View {
        let hasCurrentProjectContext = !(currentProjectId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        let isCurrent = HostResourcesFormatter.isCurrentProjectServer(server, currentProjectId: currentProjectId)
        let otherProjectTrailing = hasCurrentProjectContext && !isCurrent ? "다른 프로젝트" : nil
        let targetURL = HostResourcesFormatter.serverOpenURL(server)
        let remoteURL = HostResourcesFormatter.remoteOpenURL(server)
        let isLoopback = targetURL.map(HostResourcesFormatter.isLoopbackURL) ?? HostResourcesFormatter.isLoopbackHost(server.host)
        let rowAction: (() -> Void)? = {
            if let onOpenServer {
                return { onOpenServer(server) }
            }
            if let remoteURL {
                return { openURL(remoteURL) }
            }
            if isLoopback {
                if let onOpenLiveSurface {
                    return {
                        loopbackNoticeServer = nil
                        onOpenLiveSurface()
                    }
                }
                return { loopbackNoticeServer = server }
            }
            return nil
        }()

        NaraRow(
            title: HostResourcesFormatter.formatServerAddress(server),
            subtitle: HostResourcesFormatter.formatServerSubtitle(server),
            trailingText: otherProjectTrailing,
            action: rowAction
        ) {
            Image(systemName: "folder")
                .font(.system(size: AgentFlowComponentSize.iconMd))
                .foregroundStyle(palette.fg3)
                .accessibilityHidden(true)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("host-server-row-\(server.port)")
    }
}

public struct HostResourcesSheetHostView: View {
    public static let sheetId = "host-resources-sheet"

    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let store: HostResourcesStore
    private let currentProjectId: String?
    private let hostIdentity: String?
    private let onSwitchHost: (() -> Void)?
    private let onOpenServer: ((HostLocalServer) -> Void)?
    @State private var presentsSheet = false
    @State private var pendingSwitchHost = false

    public init(
        store: HostResourcesStore,
        currentProjectId: String?,
        hostIdentity: String? = nil,
        onSwitchHost: (() -> Void)? = nil,
        onOpenServer: ((HostLocalServer) -> Void)? = nil
    ) {
        self.store = store
        self.currentProjectId = currentProjectId
        self.hostIdentity = hostIdentity
        self.onSwitchHost = onSwitchHost
        self.onOpenServer = onOpenServer
    }

    public var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
            .onChange(of: store.state.isSheetOpen, initial: true) { _, isOpen in
                if isOpen {
                    if let sheetCoordinator {
                        if sheetCoordinator.activeSheetId == Self.sheetId || sheetCoordinator.presentSheet(id: Self.sheetId) {
                            presentsSheet = true
                        } else {
                            presentsSheet = false
                        }
                    } else {
                        presentsSheet = true
                    }
                } else {
                    presentsSheet = false
                    sheetCoordinator?.dismissSheet(id: Self.sheetId)
                }
            }
            .onChange(of: sheetCoordinator?.activeSheetId) { _, activeId in
                guard store.state.isSheetOpen, !presentsSheet, activeId == nil else { return }
                if let sheetCoordinator, sheetCoordinator.presentSheet(id: Self.sheetId) {
                    presentsSheet = true
                }
            }
            .sheet(isPresented: $presentsSheet, onDismiss: {
                sheetCoordinator?.dismissSheet(id: Self.sheetId)
                if store.state.isSheetOpen {
                    store.send(.closeSheet)
                }
                if pendingSwitchHost {
                    pendingSwitchHost = false
                    onSwitchHost?()
                }
            }) {
                HostResourcesSheetView(
                    state: store.state,
                    currentProjectId: currentProjectId,
                    hostIdentity: hostIdentity,
                    onSnooze: { store.send(.snoozePressure($0)) },
                    onShowAgain: { store.send(.showPressureAgain) },
                    onSwitchHost: onSwitchHost == nil ? nil : {
                        pendingSwitchHost = true
                        presentsSheet = false
                        sheetCoordinator?.dismissSheet(id: Self.sheetId)
                        store.send(.closeSheet)
                    },
                    onOpenServer: onOpenServer,
                    onClose: {
                        pendingSwitchHost = false
                        presentsSheet = false
                        sheetCoordinator?.dismissSheet(id: Self.sheetId)
                        store.send(.closeSheet)
                    }
                )
            }
    }
}
