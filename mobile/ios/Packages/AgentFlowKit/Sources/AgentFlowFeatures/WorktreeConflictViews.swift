import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct WorktreeConflictSource {
    let scope: ProviderDirectoryScope
    let fetch: @MainActor (String) async throws -> [WorktreeConflictPair]?
}

private struct WorktreeConflictSourceKey: EnvironmentKey {
    static var defaultValue: WorktreeConflictSource? { nil }
}

extension EnvironmentValues {
    var worktreeConflictSource: WorktreeConflictSource? {
        get { self[WorktreeConflictSourceKey.self] }
        set { self[WorktreeConflictSourceKey.self] = newValue }
    }
}

struct WorktreeConflictKey: Hashable {
    let scope: ProviderDirectoryScope
    let projectId: String
    let sessionId: String
}

struct WorktreeConflictSnapshot: Equatable {
    let key: WorktreeConflictKey
    let conflicts: [WorktreeConflict]
}

enum WorktreeConflictPolling {
    static let interval = Duration.seconds(20)

    @MainActor
    static func run(
        key: WorktreeConflictKey,
        fetch: @MainActor (String) async throws -> [WorktreeConflictPair]?,
        pause: @MainActor () async throws -> Void = { try await Task.sleep(for: interval) },
        apply: @MainActor (WorktreeConflictSnapshot) -> Void
    ) async {
        while !Task.isCancelled {
            do {
                let pairs = try await fetch(key.projectId)
                guard !Task.isCancelled else { return }
                apply(WorktreeConflictSnapshot(
                    key: key,
                    conflicts: WorktreeConflictPair.conflicts(of: key.sessionId, in: pairs ?? [])
                ))
                if pairs == nil { return }
            } catch {
                if WorktreeConflictPair.isLostAccess(error) {
                    apply(WorktreeConflictSnapshot(key: key, conflicts: []))
                    return
                }
            }
            do { try await pause() } catch { return }
        }
    }
}

struct WorktreeConflictBanner: ViewModifier {
    @Environment(\.worktreeConflictSource) private var source
    @Environment(\.scenePhase) private var scenePhase
    let projectId: String?
    let sessionId: String?
    let isEnabled: Bool
    @Binding var snapshot: WorktreeConflictSnapshot?

    private struct Request: Equatable {
        let key: WorktreeConflictKey?
        let isActive: Bool
    }

    private var key: WorktreeConflictKey? {
        guard isEnabled, let source, let projectId, !projectId.isEmpty,
              let sessionId, !sessionId.isEmpty else { return nil }
        return WorktreeConflictKey(scope: source.scope, projectId: projectId, sessionId: sessionId)
    }

    func body(content: Content) -> some View {
        content.task(id: Request(key: key, isActive: scenePhase == .active)) {
            if snapshot?.key != key { snapshot = nil }
            guard let key, let source, scenePhase == .active else { return }
            await WorktreeConflictPolling.run(key: key, fetch: source.fetch) { snapshot = $0 }
        }
    }
}

struct WorktreeConflictNote: View {
    static let shownConflicts = 3
    static let shownPaths = 3

    let conflicts: [WorktreeConflict]

    var body: some View {
        if !conflicts.isEmpty {
            NaraNote(message: "다른 대화와 파일이 겹쳐요", reason: Self.detail(conflicts), tone: .neutral)
                .accessibilityIdentifier("worktree-conflict-banner")
        }
    }

    static func detail(_ conflicts: [WorktreeConflict]) -> String {
        var lines = conflicts.prefix(shownConflicts).flatMap { conflict in
            let paths = conflict.paths.prefix(shownPaths).map { "  \($0)" }
            let hidden = conflict.overlappingCount - paths.count
            return [conflict.summary] + paths + (hidden > 0 ? ["  외 \(hidden)개"] : [])
        }
        if conflicts.count > shownConflicts {
            lines.append("외 \(conflicts.count - shownConflicts)건")
        }
        return lines.joined(separator: "\n")
    }
}

extension View {
    func worktreeConflicts(
        projectId: String?,
        sessionId: String?,
        isEnabled: Bool = true,
        into snapshot: Binding<WorktreeConflictSnapshot?>
    ) -> some View {
        modifier(WorktreeConflictBanner(
            projectId: projectId, sessionId: sessionId, isEnabled: isEnabled, snapshot: snapshot
        ))
    }

    func worktreeConflictSource(from connection: ConnectionStore) -> some View {
        environment(\.worktreeConflictSource, connection.state.workspace.map { client in
            WorktreeConflictSource(scope: ProviderDirectoryScope(connection.state)) { projectId in
                try await client.worktreeConflicts(projectId: projectId)
            }
        })
    }
}
