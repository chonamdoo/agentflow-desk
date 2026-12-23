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
        guard request.active, request.scope.profile != nil else { return .failed(ProjectOpenCountReader.offline) }
        guard current == request else { return .loading }
        return counts[kind] ?? .loading
    }
}

enum ProjectOpenCountReader {
    static let offline = "연결이 끊겼습니다. 다시 불러오세요."

    static func reason(_ error: Error, _ kind: ProjectOpenKind) -> String {
        let unreadable = "서버 응답 형식을 확인할 수 없습니다. 다시 불러오세요."
        switch error as? DomainError {
        case .transportFailure?:
            return offline
        case .networkFailure(let message)?:
            guard message.hasPrefix("HTTP ") else { return unreadable }
            return "\(kind == .issues ? "이슈를" : "PR을") 읽지 못했습니다 (\(message))"
        case let failure?:
            return failure.userFacingMessageKo
        case nil:
            return unreadable
        }
    }

    static func read(
        _ kind: ProjectOpenKind,
        request: ProjectOpenCountsRequest,
        client: WorkspaceClient?
    ) async -> (count: ProjectOpenCount, unauthorized: Bool) {
        guard let client else { return (.failed(offline), false) }
        do {
            let count = try await client.openCount(request.projectID, kind: kind, repositoryKnown: request.hasRepository)
            return (count, false)
        } catch {
            if case DomainError.unauthorized = error { return (.failed(reason(error, kind)), true) }
            return (.failed(reason(error, kind)), false)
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

    @ViewBuilder private func card(_ kind: ProjectOpenKind, _ count: ProjectOpenCount) -> some View {
        let now = Date()
        if kind == .issues {
            Button(action: openList) { face(kind, count, now: now) }
                .buttonStyle(TactileCardButtonStyle())
                .accessibilityLabel(kind.title)
                .accessibilityValue(count.spokenText(now: now))
                .accessibilityHint("이슈 · PR 화면 열기")
                .accessibilityIdentifier("project-open-\(kind.rawValue)")
        } else {
            face(kind, count, now: now)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(kind.title)
                .accessibilityValue(count.spokenText(now: now))
                .accessibilityIdentifier("project-open-\(kind.rawValue)")
        }
    }

    private func face(_ kind: ProjectOpenKind, _ count: ProjectOpenCount, now: Date) -> some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(kind.title).font(AgentFlowFont.ui).foregroundStyle(palette.fg3)
            Text(count.valueText).font(AgentFlowFont.display).foregroundStyle(palette.fg)
            if let note = count.noteText(now: now) {
                Text(note).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
        }
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
        .agentFlowCard()
    }
}
