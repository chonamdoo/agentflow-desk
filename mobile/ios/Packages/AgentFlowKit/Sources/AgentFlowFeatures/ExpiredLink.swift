import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ExpiredLink: Sendable {
    let reconnect: @MainActor @Sendable () -> Void
}

private struct ExpiredLinkKey: EnvironmentKey {
    static let defaultValue: ExpiredLink? = nil
}

extension EnvironmentValues {
    var expiredLink: ExpiredLink? {
        get { self[ExpiredLinkKey.self] }
        set { self[ExpiredLinkKey.self] = newValue }
    }
}

extension View {
    func expiredLink(
        from state: ConnectionState,
        reconnect: @escaping @MainActor @Sendable () -> Void
    ) -> some View {
        environment(\.expiredLink, state.isLinkExpired ? ExpiredLink(reconnect: reconnect) : nil)
            .environment(\.hidesRefusalNotices, state.isLinkExpired)
            .environment(\.sheetDecoration, expiredLinkSheetDecoration)
    }

    func expiredLinkInSheet() -> some View {
        modifier(ExpiredLinkSheet())
    }
}

private let expiredLinkSheetDecoration = SheetDecoration { AnyView($0.expiredLinkInSheet()) }

private struct ExpiredLinkSheet: ViewModifier {
    @Environment(\.expiredLink) private var expiredLink
    @Environment(\.dismiss) private var dismiss

    func body(content: Content) -> some View {
        let close = dismiss
        content
            .modifier(ExpiredLinkTopInset())
            .environment(\.expiredLink, expiredLink.map { link in
                ExpiredLink {
                    close()
                    link.reconnect()
                }
            })
    }
}

struct PairingErrorCard {
    let title: String
    let detail: String

    init?(state: ConnectionState, failureTitle: String) {
        guard let error = state.errorMessage else { return nil }
        title = state.errorIsExpiredLink ? ExpiredLinkCopy.reconnectScreenTitle : failureTitle
        detail = state.errorIsExpiredLink ? ExpiredLinkCopy.reconnectScreenDetail : error
    }
}

extension AppRoute {
    var showsExpiredLinkAtTop: Bool {
        switch self {
        case .projectSession, .newProjectSession, .botThread, .roomDetail, .projectWork: false
        default: true
        }
    }
}

struct ExpiredLinkLine: View {
    var beforeReconnect: () -> Void = {}
    @Environment(\.expiredLink) private var expiredLink
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        if let expiredLink {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            let layout = dynamicTypeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(alignment: .trailing, spacing: AgentFlowSpace.u1))
                : AnyLayout(HStackLayout(spacing: AgentFlowSpace.u2))
            layout {
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "wifi.slash")
                        .foregroundStyle(palette.needs)
                        .accessibilityHidden(true)
                    Text(ExpiredLinkCopy.message)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("expired-link-message")
                }
                Button {
                    beforeReconnect()
                    expiredLink.reconnect()
                } label: {
                    Text(ExpiredLinkCopy.reconnect)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.ring)
                        .lineLimit(1)
                        .fixedSize()
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .environment(\.isEnabled, true)
                .accessibilityIdentifier("expired-link-reconnect")
            }
            .font(AgentFlowFont.ui)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: ComposerActionFramePreferenceKey.self,
                        value: ["expired-link-line": proxy.frame(in: .global)]
                    )
                }
            )
        }
    }
}

struct ExpiredLinkTopInset: ViewModifier {
    var isShown = true
    var beforeReconnect: () -> Void = {}
    @Environment(\.expiredLink) private var expiredLink
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        content.safeAreaInset(edge: .top, spacing: 0) {
            if isShown && expiredLink != nil {
                ExpiredLinkLine(beforeReconnect: beforeReconnect)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .background(AgentFlowPalette.resolved(for: colorScheme).bg)
            }
        }
    }
}
