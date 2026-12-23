import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum ChatStatusMenuAction: CaseIterable {
    case updates
    case pair
    case settings
    case connections

    @MainActor
    func open(_ router: AppRouter) {
        switch self {
        case .updates: router.push(.appUpdates)
        case .pair: router.isPairingPresented = true
        case .settings: router.push(.deviceSettings)
        case .connections: router.push(.connectionSettings)
        }
    }
}

struct ChatStatusMenu: ViewModifier {
    @Binding var isPresented: Bool
    let router: AppRouter
    let connection: ConnectionStore
    let appUpdates: AppUpdateStore
    @State private var pending: ChatStatusMenuAction?

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $isPresented, onDismiss: openPending) {
                DeviceUpdateMenuSheet(
                    installed: appUpdates.state.installed,
                    availableVersion: appUpdates.state.availableSnapshot?.latestVersion,
                    activeHostLabel: connection.state.activeProfile?.label,
                    isConnected: connection.state.activeProfile != nil,
                    needsAttention: connection.state.isUnreachable || connection.state.requiresRepair,
                    onOpenUpdates: { close(.updates) },
                    onOpenPair: { close(.pair) },
                    onOpenSettings: { close(.settings) },
                    onOpenConnections: { close(.connections) },
                    onClose: { close(nil) }
                )
                .presentationDetents([.medium])
                .presentationDragIndicator(.hidden)
                .presentationCornerRadius(AgentFlowRadius.xl2)
            }
            .onChange(of: DirectoryScope(connection.state)) { _, _ in
                pending = nil
                isPresented = false
            }
    }

    private func close(_ action: ChatStatusMenuAction?) {
        pending = action
        isPresented = false
    }

    private func openPending() {
        pending?.open(router)
        pending = nil
    }
}
