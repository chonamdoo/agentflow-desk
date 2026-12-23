import AgentFlowData
import AgentFlowDomain
import SwiftUI

private struct ProviderDirectoryKey: EnvironmentKey { static let defaultValue = ProviderDirectory() }

extension EnvironmentValues {
    var providerDirectory: ProviderDirectory {
        get { self[ProviderDirectoryKey.self] }
        set { self[ProviderDirectoryKey.self] = newValue }
    }
}

private struct ProviderDirectoryLoader: ViewModifier {
    let connection: ConnectionStore
    @Environment(\.scenePhase) private var scenePhase
    @State private var directory = ProviderDirectory()
    @State private var loadedBoundary: String?

    func body(content: Content) -> some View {
        let boundary = "\(connection.state.activeProfile?.id ?? "none")|\(connection.state.pairedGeneration)"
        content
            .environment(\.providerDirectory, loadedBoundary == boundary ? directory : ProviderDirectory())
            .task(id: "\(boundary)|\(connection.state.workspace != nil)|\(scenePhase == .active)") {
                guard let client = connection.state.workspace,
                      let loaded = try? await client.providerDirectory(),
                      !Task.isCancelled else { return }
                directory = loaded
                loadedBoundary = boundary
            }
    }
}

extension View {
    func providerDirectory(from connection: ConnectionStore) -> some View {
        modifier(ProviderDirectoryLoader(connection: connection))
    }
}
