import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public enum ProviderCliUpdateDisplayState: Equatable, Sendable {
    case noHost
    case unauthorized
    case offline
    case loading
    case available([ProviderCliUpdateStatusSummary])
    case failed(String)
    case unsupportedCheckOnHost
}

public struct ProviderCliUpdateSummaryGate: Equatable, Sendable {
    public private(set) var generation: UInt64 = 0
    public private(set) var result: MobileCliUpdateSummaryResult?
    public private(set) var loadedHostId: String?
    public private(set) var isLoading = false

    public init() {}

    public static func isEffectiveOnline(
        isOnline: Bool,
        connectionState: ConnectionState,
        hostLinkPhase: HostLinkState.Phase = .connected
    ) -> Bool {
        guard isOnline,
              connectionState.activeProfile != nil,
              !connectionState.requiresRepair,
              hostLinkPhase == .connected else {
            return false
        }
        if let health = connectionState.health {
            return health.ok
        }
        if !connectionState.isCheckingHealth && connectionState.errorMessage != nil {
            return false
        }
        return true
    }

    public mutating func beginLoad(hostId: String) -> UInt64 {
        generation &+= 1
        if loadedHostId != hostId {
            result = nil
        }
        isLoading = true
        return generation
    }

    public mutating func invalidate(preserveUnauthorized: Bool = false) {
        generation &+= 1
        if !(preserveUnauthorized && result == .unauthorized) {
            result = nil
        }
        loadedHostId = nil
        isLoading = false
    }

    public func displayState(
        isOnline: Bool,
        connectionState: ConnectionState,
        hostLinkPhase: HostLinkState.Phase = .connected
    ) -> ProviderCliUpdateDisplayState {
        guard connectionState.activeProfile != nil else {
            return .noHost
        }
        if connectionState.requiresRepair {
            return .unauthorized
        }
        let online = Self.isEffectiveOnline(
            isOnline: isOnline,
            connectionState: connectionState,
            hostLinkPhase: hostLinkPhase
        )
        switch result {
        case .unauthorized:
            return .unauthorized
        case .available(let items):
            return online ? .available(items) : .offline
        case .failed(let message):
            return online ? .failed(message) : .offline
        case .unsupportedCheckOnHost:
            return online ? .unsupportedCheckOnHost : .offline
        case nil:
            if !online { return .offline }
            return isLoading ? .loading : .unsupportedCheckOnHost
        }
    }

    @discardableResult
    public mutating func finish(
        generation token: UInt64,
        hostId: String,
        pairedGeneration: UInt64,
        outcome: MobileCliUpdateSummaryResult,
        currentHostId: String?,
        currentPairedGeneration: UInt64,
        isOnline: Bool
    ) -> Bool {
        guard token == generation,
              isOnline,
              currentHostId == hostId,
              currentPairedGeneration == pairedGeneration else {
            return false
        }
        if case .unauthorized = outcome {
            generation &+= 1
            result = .unauthorized
            loadedHostId = nil
            isLoading = false
            return true
        }
        result = outcome
        loadedHostId = hostId
        isLoading = false
        return true
    }
}

public struct ProviderCliUpdateReadOnlySection: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    let connection: ConnectionStore
    let isOnline: Bool
    @State private var summaryGate = ProviderCliUpdateSummaryGate()
    @State private var refreshNonce = 0

    public init(connection: ConnectionStore, isOnline: Bool = true) {
        self.connection = connection
        self.isOnline = isOnline
    }

    private var effectiveOnline: Bool {
        ProviderCliUpdateSummaryGate.isEffectiveOnline(
            isOnline: isOnline,
            connectionState: connection.state
        )
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let online = effectiveOnline
        let displayState = summaryGate.displayState(
            isOnline: isOnline,
            connectionState: connection.state
        )
        let canRefresh = online && displayState != .unauthorized && !summaryGate.isLoading
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2) {
                SectionHeading(text: "제공자 CLI 업데이트 (읽기 전용)")
                Spacer(minLength: 0)
                if connection.state.activeProfile != nil {
                    Button {
                        guard effectiveOnline, displayState != .unauthorized else { return }
                        refreshNonce &+= 1
                    } label: {
                        if summaryGate.isLoading {
                            ProgressView()
                                .controlSize(.small)
                                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        } else {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                                .foregroundStyle(canRefresh ? palette.fg2 : palette.fg4)
                                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        }
                    }
                    .buttonStyle(.plain)
                    .disabled(!canRefresh)
                    .accessibilityLabel("CLI 버전 새로고침")
                    .accessibilityIdentifier("ios-cli-update-refresh")
                }
            }
            if case .available = displayState {
                NaraNote(
                    message: "컴퓨터에서 관리합니다",
                    reason: ProviderCliUpdateCopy.readOnlyNoticeKo,
                    tone: .neutral
                )
                .accessibilityIdentifier("ios-cli-update-readonly-notice")
            }

            switch displayState {
            case .noHost:
                NaraNote(
                    message: "컴퓨터에서 확인",
                    reason: "연결된 컴퓨터가 없습니다. 데스크톱 호스트를 연결하면 저장된 CLI 버전 요약을 확인할 수 있습니다.",
                    tone: .neutral
                )
                .accessibilityIdentifier("ios-cli-update-check-on-host")
            case .unauthorized:
                NaraNote(
                    message: "세션 인증이 만료되었어요",
                    reason: "세션 인증이 만료되었거나 해제되었습니다. 기기를 다시 연결해 주세요.",
                    tone: .offline
                )
                .accessibilityIdentifier("ios-cli-update-unauthorized")
            case .offline:
                NaraNote(
                    message: "연결이 끊겨 버전 상태를 확인할 수 없어요",
                    reason: "연결이 복구되면 다시 확인할 수 있습니다. 확인 실패나 단절 상태를 최신으로 표시하지 않습니다.",
                    tone: .offline
                )
                .accessibilityIdentifier("ios-cli-update-offline")
            case .loading:
                ProgressView("CLI 업데이트 요약 읽는 중")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
            case .available(let items):
                if items.isEmpty {
                    EmptyStateCard(title: "컴퓨터에서 확인", detail: ProviderCliUpdateCopy.emptySummaryKo)
                        .accessibilityIdentifier("ios-cli-update-empty")
                }
                ForEach(items) { item in
                    ProviderCliUpdateReadOnlyCard(item: item)
                }
            case .failed(let message):
                NaraNote(
                    message: "컴퓨터에서 확인",
                    reason: message,
                    tone: .failed
                )
                .accessibilityIdentifier("ios-cli-update-check-on-host")
            case .unsupportedCheckOnHost:
                NaraNote(
                    message: "컴퓨터에서 확인",
                    reason: "이 서버에서는 모바일용 CLI 업데이트 요약을 아직 제공하지 않습니다. 연결된 컴퓨터의 설정 → 프로바이더와 계정 → CLI 업데이트에서 확인하세요.",
                    tone: .neutral
                )
                .accessibilityIdentifier("ios-cli-update-check-on-host")
            }
        }
        .task(
            id: SummaryRequest(
                hostId: connection.state.activeProfile?.id,
                pairedGeneration: connection.state.pairedGeneration,
                providers: providers,
                isOnline: online,
                refreshNonce: refreshNonce
            )
        ) {
            await loadSummary()
        }
        .onChange(of: online) { _, nextOnline in
            if !nextOnline {
                summaryGate.invalidate(preserveUnauthorized: connection.state.requiresRepair)
            }
        }
        .onChange(of: connection.state.activeProfile?.id) { previousId, nextId in
            if previousId != nextId || nextId != summaryGate.loadedHostId {
                summaryGate.invalidate()
            }
        }
        .onChange(of: connection.state.pairedGeneration) { _, _ in
            summaryGate.invalidate()
        }
        .foregroundStyle(palette.fg)
    }

    private struct SummaryRequest: Equatable {
        let hostId: String?
        let pairedGeneration: UInt64
        let providers: ProviderDirectory
        let isOnline: Bool
        let refreshNonce: Int
    }

    @MainActor
    private func loadSummary() async {
        guard effectiveOnline,
              let activeId = connection.state.activeProfile?.id,
              let client = connection.state.workspace else {
            summaryGate.invalidate(preserveUnauthorized: connection.state.requiresRepair)
            return
        }
        let pairedGeneration = connection.state.pairedGeneration
        let token = summaryGate.beginLoad(hostId: activeId)
        let fetched = await client.cachedCliUpdateSummary(providers: providers)
        guard !Task.isCancelled else {
            return
        }
        let accepted = summaryGate.finish(
            generation: token,
            hostId: activeId,
            pairedGeneration: pairedGeneration,
            outcome: fetched,
            currentHostId: connection.state.activeProfile?.id,
            currentPairedGeneration: connection.state.pairedGeneration,
            isOnline: effectiveOnline
        )
        if accepted, case .unauthorized = fetched {
            connection.send(.sessionUnauthorized)
        }
    }
}

public struct ProviderCliUpdateReadOnlyCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let item: ProviderCliUpdateStatusSummary

    public init(item: ProviderCliUpdateStatusSummary) {
        self.item = item
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(item.displayName)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                if item.phase == .updating {
                    StatusPill(text: "업데이트 중", tone: .needs)
                } else {
                    StatusPill(text: item.checkStatus.labelKo, tone: item.checkStatus.tone)
                }
            }

            if let reason = item.loadError {
                Text(reason)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                KeyValueCard(rows: statusRows)
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("ios-cli-update-card-\(item.provider)")
    }

    private var statusRows: [(String, String)] {
        var rows: [(String, String)] = [
            ("현재 버전", item.currentVersion ?? "컴퓨터에서 확인"),
            ("공식 최신 버전", item.latestVersion ?? "새 판 확인 불가")
        ]
        if let checked = item.checkedAt, !checked.isEmpty {
            rows.append(("확인 시각", checked))
        }
        return rows
    }
}
