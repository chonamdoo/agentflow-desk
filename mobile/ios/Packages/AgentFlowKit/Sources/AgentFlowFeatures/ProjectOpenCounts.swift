import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ProjectOpenCountsRequest: Equatable {
    let scope: DirectoryScope
    let projectID: String
    let hasRepository: Bool
    let active: Bool
    var refresh = 0
}

struct ProjectOpenCountsState {
    private var current: ProjectOpenCountsRequest?
    private var counts: [ProjectOpenKind: ProjectOpenCount] = [:]

    mutating func begin(_ request: ProjectOpenCountsRequest) {
        current = request
        counts = [:]
    }

    mutating func finish(_ count: ProjectOpenCount, of kind: ProjectOpenKind, for request: ProjectOpenCountsRequest) {
        guard current == request else { return }
        counts[kind] = count
    }

    func visible(_ kind: ProjectOpenKind, for request: ProjectOpenCountsRequest) -> ProjectOpenCount {
        guard request.active, request.scope.profile != nil else { return .failed }
        guard current == request else { return .loading }
        return counts[kind] ?? .loading
    }
}

enum ProjectOpenCountReader {
    static func read(
        _ kind: ProjectOpenKind,
        request: ProjectOpenCountsRequest,
        client: WorkspaceClient?
    ) async -> (count: ProjectOpenCount, unauthorized: Bool) {
        guard request.hasRepository else { return (.noGitHub, false) }
        guard let client else { return (.failed, false) }
        do {
            return (try await client.openCount(request.projectID, kind: kind), false)
        } catch {
            if case DomainError.unauthorized = error { return (.failed, true) }
            return (.failed, false)
        }
    }
}

struct ProjectOpenCounts: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    let openList: () -> Void
    var refresh = 0
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var state = ProjectOpenCountsState()

    var body: some View {
        let request = ProjectOpenCountsRequest(
            scope: DirectoryScope(connection.state),
            projectID: project.id,
            hasRepository: project.githubRepository != nil,
            active: connection.state.health?.ok != false,
            refresh: refresh
        )
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(spacing: AgentFlowSpace.u3))
            : AnyLayout(HStackLayout(alignment: .top, spacing: AgentFlowSpace.u3))
        layout {
            ForEach(ProjectOpenKind.allCases, id: \.self) { kind in
                card(kind, state.visible(kind, for: request))
            }
        }
        .task(id: request) {
            state.begin(request)
            guard request.active, request.scope == DirectoryScope(connection.state) else { return }
            let client = connection.state.workspace
            async let issues = ProjectOpenCountReader.read(.issues, request: request, client: client)
            async let prs = ProjectOpenCountReader.read(.prs, request: request, client: client)
            apply(await issues, of: .issues, for: request)
            apply(await prs, of: .prs, for: request)
        }
    }

    private func apply(
        _ result: (count: ProjectOpenCount, unauthorized: Bool),
        of kind: ProjectOpenKind,
        for request: ProjectOpenCountsRequest
    ) {
        guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
        state.finish(result.count, of: kind, for: request)
        if result.unauthorized { connection.send(.sessionUnauthorized) }
    }

    private func card(_ kind: ProjectOpenKind, _ count: ProjectOpenCount) -> some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let age = count.age(now: Date())
        return Button(action: openList) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text(kind.title).font(AgentFlowFont.ui).foregroundStyle(palette.fg3)
                Text(count.valueText).font(AgentFlowFont.display).foregroundStyle(palette.fg)
                if let note = count.noteText {
                    Text(note).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                if let age {
                    Text(age).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
            }
            .multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
            .padding(AgentFlowSpace.u4)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
            .agentFlowCard()
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityLabel(kind.title)
        .accessibilityValue([count.spokenText, age].compactMap { $0 }.joined(separator: ", "))
        .accessibilityHint("이슈 · PR 화면 열기")
        .accessibilityIdentifier("project-open-\(kind.rawValue)")
    }
}
