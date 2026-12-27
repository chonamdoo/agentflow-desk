import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

@MainActor
@Observable
public final class HostLinkMonitor {
    public private(set) var state = HostLinkState()
    public private(set) var phase = HostLinkState.Phase.connected
    public private(set) var isRealtimeOpen = false
    @ObservationIgnored private var pendingChange: Task<Void, Never>?

    public init() {}

    public var pausedAt: Date? {
        phase == .connected ? nil : state.lostAt
    }

    func confirm() { update { $0.confirm(at: $1) } }

    func lose() { update { $0.lose(at: $1) } }

    func retry() { update { $0.retry(at: $1) } }

    func resume() { update { $0.resume(at: $1) } }

    func networkChanged(isOnline: Bool) {
        if !isOnline {
            isRealtimeOpen = false
        }
        update { $0.networkChanged(isOnline: isOnline, at: $1) }
    }

    func reset(isOnline: Bool) {
        isRealtimeOpen = false
        update {
            $0 = HostLinkState()
            $0.networkChanged(isOnline: isOnline, at: $1)
        }
    }

    func loadFailed(_ error: Error) {
        if case DomainError.transportFailure = error {
            isRealtimeOpen = false
            lose()
        }
    }

    func receive(_ event: HostResourcesRealtimeEvent) {
        switch event {
        case .changed, .reconnected:
            isRealtimeOpen = true
            confirm()
        case .disconnected:
            isRealtimeOpen = false
            lose()
        }
    }

    private func update(_ change: (inout HostLinkState, Date) -> Void) {
        let now = Date()
        change(&state, now)
        refresh(at: now)
    }

    private func refresh(at now: Date) {
        let next = state.phase(at: now)
        if phase != next { phase = next }
        pendingChange?.cancel()
        pendingChange = nil
        guard let change = state.nextChange(after: now) else { return }
        pendingChange = Task { [weak self] in
            try? await Task.sleep(for: .seconds(max(0, change.timeIntervalSinceNow)))
            guard !Task.isCancelled else { return }
            self?.refresh(at: max(Date(), change))
        }
    }
}

struct HostLinkTracking: ViewModifier {
    @Environment(\.scenePhase) private var scenePhase
    let stores: AppStores

    private var connectionKey: String {
        "\(stores.connection.state.activeProfile?.id ?? ""):\(stores.connection.state.pairedGeneration)"
    }

    func body(content: Content) -> some View {
        content
            .onChange(of: connectionKey) { _, _ in
                stores.hostLink.reset(isOnline: stores.networkReachability.isOnline)
            }
            .onChange(of: stores.networkReachability.isOnline, initial: true) { wasOnline, isOnline in
                stores.hostLink.networkChanged(isOnline: isOnline)
                if isOnline, !wasOnline, stores.shouldPoll {
                    stores.probeRealtimeConnection()
                    stores.projects.send(.load)
                }
            }
            .onChange(of: scenePhase) { _, phase in
                if phase == .active {
                    stores.hostLink.resume()
                    stores.probeRealtimeConnection()
                }
            }
    }
}

struct HostLinkLine: View {
    @Environment(\.colorScheme) private var colorScheme
    let hostName: String
    let phase: HostLinkState.Phase
    let lastConfirmedAt: Date?
    let onRetry: () -> Void

    private var message: String {
        phase == .failed ? "연결이 끊겼어요" : "\(hostName)에 다시 연결하는 중"
    }

    private var lastConfirmedLabel: String? {
        lastConfirmedAt.map { "\(BoardCard.clock($0))까지 받음" }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u2) {
            Group {
                if phase == .failed {
                    Image(systemName: "icloud.slash")
                        .font(.system(size: AgentFlowComponentSize.iconMd))
                } else {
                    ProgressView()
                        .controlSize(.small)
                        .tint(palette.fg3)
                }
            }
            .frame(width: AgentFlowComponentSize.iconMd, height: AgentFlowComponentSize.iconMd)
            .accessibilityHidden(true)
            Text(verbatim: message)
                .lineLimit(1)
                .truncationMode(.middle)
                .accessibilityIdentifier("connection-offline-message")
            if let lastConfirmedLabel {
                Text(verbatim: lastConfirmedLabel)
                    .lineLimit(1)
                    .fixedSize()
                    .accessibilityIdentifier("connection-offline-last-confirmed")
            }
            Spacer(minLength: 0)
            if phase == .failed {
                Button(action: onRetry) {
                    Text(NaraCopy.reconnect)
                        .fontWeight(.semibold)
                        .foregroundStyle(palette.fg)
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .frame(minHeight: AgentFlowLayout.controlMinHeight)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("connection-offline-retry")
            }
        }
        .font(AgentFlowFont.xxs)
        .foregroundStyle(palette.fg3)
        .padding(.horizontal, AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u7, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connection-offline-note")
    }
}
