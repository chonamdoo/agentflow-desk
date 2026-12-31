import AgentFlowData
import AgentFlowDomain
import Observation
import SwiftUI

private struct ProviderDirectoryKey: EnvironmentKey { static let defaultValue = ProviderDirectory() }
private struct ProviderDirectoryScopeKey: EnvironmentKey { static let defaultValue: ProviderDirectoryScope? = nil }
private struct ComposerAccountDirectoryKey: EnvironmentKey { static let defaultValue = ComposerAccountDirectory.unloaded }

extension EnvironmentValues {
    var providerDirectory: ProviderDirectory {
        get { self[ProviderDirectoryKey.self] }
        set { self[ProviderDirectoryKey.self] = newValue }
    }

    var providerDirectoryScope: ProviderDirectoryScope? {
        get { self[ProviderDirectoryScopeKey.self] }
        set { self[ProviderDirectoryScopeKey.self] = newValue }
    }

    var composerAccountDirectory: ComposerAccountDirectory {
        get { self[ComposerAccountDirectoryKey.self] }
        set { self[ComposerAccountDirectoryKey.self] = newValue }
    }
}

struct ProviderDirectoryScope: Hashable {
    let profile: String?
    let host: URL?
    let environment: String?
    let generation: UInt64
    let requiresRepair: Bool

    init(_ state: ConnectionState) {
        profile = state.activeProfile?.id
        host = state.activeProfile?.baseURL
        environment = state.activeProfile?.environmentId
        generation = state.pairedGeneration
        requiresRepair = state.requiresRepair
    }
}

@MainActor
@Observable
final class ProviderDirectoryModel {
    private var loaded = ProviderDirectory()
    private var loadedScope: ProviderDirectoryScope?

    func directory(for scope: ProviderDirectoryScope) -> ProviderDirectory {
        loadedScope == scope ? loaded : ProviderDirectory()
    }

    func load(
        _ connection: ConnectionStore,
        isActive: Bool,
        fetch: @MainActor () async throws -> ProviderDirectory,
        pause: @MainActor () async throws -> Void = { try await Task.sleep(for: .seconds(20)) }
    ) async {
        guard isActive else { return }
        let scope = ProviderDirectoryScope(connection.state)
        let request = WorkspaceRequest(connection.state)
        while !Task.isCancelled {
            do {
                let next = try await fetch()
                guard ProviderDirectoryScope(connection.state) == scope, request.accepts(connection) else { return }
                loaded = next
                loadedScope = scope
                return
            } catch {
                guard ProviderDirectoryScope(connection.state) == scope, request.accepts(connection, error: error) else { return }
                if case DomainError.unauthorized = error { return }
            }
            do { try await pause() } catch { return }
        }
    }
}

private struct ProviderDirectoryModifier: ViewModifier {
    let connection: ConnectionStore
    @Environment(\.scenePhase) private var scenePhase
    @State private var model = ProviderDirectoryModel()

    private struct Request: Equatable {
        let scope: ProviderDirectoryScope
        let isActive: Bool
        let isReady: Bool
    }

    func body(content: Content) -> some View {
        let scope = ProviderDirectoryScope(connection.state)
        let request = Request(scope: scope, isActive: scenePhase == .active, isReady: connection.state.workspace != nil)
        content
            .environment(\.providerDirectory, model.directory(for: scope))
            .environment(\.providerDirectoryScope, scope)
            .task(id: request) {
                guard let client = connection.state.workspace else { return }
                await model.load(connection, isActive: request.isActive) { try await client.providerDirectory() }
            }
    }
}

extension View {
    func providerDirectory(from connection: ConnectionStore) -> some View {
        modifier(ProviderDirectoryModifier(connection: connection))
    }
}
