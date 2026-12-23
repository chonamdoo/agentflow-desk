import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ChatOpeningView: View {
    @Environment(\.colorScheme) private var colorScheme
    let state: ProjectsState
    let onRetry: () -> Void
    let onOpenProjects: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            Group {
                if state.isLoading || !state.projects.isEmpty {
                    HomeConversationLoadingView()
                } else if let message = state.errorMessage {
                    EmptyStateCard(title: "프로젝트를 불러오지 못했어요", detail: message, actionTitle: "다시 불러오기", action: onRetry)
                } else {
                    EmptyStateCard(
                        title: "아직 프로젝트가 없어요",
                        detail: "프로젝트를 추가하면 대화를 시작할 수 있어요.",
                        actionTitle: "프로젝트 추가하러 가기",
                        action: onOpenProjects
                    )
                    .accessibilityIdentifier("chat-without-projects")
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .screenBackground(palette, surface: palette.homeCanvas, regions: .all)
    }
}
