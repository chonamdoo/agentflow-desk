import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct RunDiffView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let runId: String
    private let title: String
    private let summary: AuthoritySummary
    private let diffFiles: [DiffFile]

    public init(
        runId: String,
        title: String,
        summary: AuthoritySummary,
        diffFiles: [DiffFile]
    ) {
        self.runId = runId
        self.title = title
        self.summary = summary
        self.diffFiles = diffFiles
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                AuthoritySummaryCard(summary: summary)

                if diffFiles.isEmpty {
                    Text("No diff hunks reported for run \(runId).")
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(AgentFlowSpace.u4)
                        .agentFlowCard()
                } else {
                    ForEach(diffFiles) { file in
                        diffCard(file, palette: palette)
                    }
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle(title)
    }

    private func diffCard(_ file: DiffFile, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(file.path)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                Text("+\(file.additions)")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.diffAdd)
                Text("-\(file.deletions)")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.diffDel)
            }
            .padding(AgentFlowSpace.u3)
            .background(palette.s2)

            Divider().overlay(palette.line2)

            VStack(alignment: .leading, spacing: 2) {
                ForEach(file.lines) { line in
                    Text(prefix(for: line.kind) + line.text)
                        .font(AgentFlowFont.mono)
                        .foregroundStyle(lineColor(for: line.kind, palette: palette))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .padding(.vertical, 2)
                        .background(lineBackground(for: line.kind, palette: palette))
                }
            }
            .padding(.vertical, AgentFlowSpace.u2)
        }
        .agentFlowCard()
    }

    private func prefix(for kind: DiffHunkLine.Kind) -> String {
        switch kind {
        case .context: return "  "
        case .addition: return "+ "
        case .deletion: return "- "
        }
    }

    private func lineColor(for kind: DiffHunkLine.Kind, palette: AgentFlowPalette) -> Color {
        switch kind {
        case .context: return palette.fg2
        case .addition: return palette.diffAdd
        case .deletion: return palette.diffDel
        }
    }

    private func lineBackground(for kind: DiffHunkLine.Kind, palette: AgentFlowPalette) -> Color {
        switch kind {
        case .context: return .clear
        case .addition: return palette.diffAdd.opacity(0.10)
        case .deletion: return palette.diffDel.opacity(0.10)
        }
    }
}

public struct ProjectsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: MviStore<ProjectsState, ProjectsIntent, ProjectsEffect>

    public init(store: MviStore<ProjectsState, ProjectsIntent, ProjectsEffect>) {
        self.store = store
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = store.state.errorMessage {
                    RefusalNoticeBanner(title: "Projects Unavailable", detail: error)
                }

                if store.state.projects.isEmpty && !store.state.isLoading {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("No Projects Synced")
                            .font(AgentFlowFont.h2)
                            .foregroundStyle(palette.fg)
                        Text("Pair with your AgentFlow Desk server to browse projects, runs, and issues.")
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg2)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u4)
                    .agentFlowCard()
                } else {
                    ForEach(store.state.projects) { project in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            HStack {
                                Text(project.name)
                                    .font(AgentFlowFont.title)
                                    .foregroundStyle(palette.fg)
                                Spacer(minLength: 0)
                                CardStateBadge(state: project.cardState)
                            }
                            Text(project.path)
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg3)
                        }
                        .padding(AgentFlowSpace.u3)
                        .agentFlowCard()
                    }
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle("Projects")
        .refreshable {
            store.send(.load)
        }
    }
}
