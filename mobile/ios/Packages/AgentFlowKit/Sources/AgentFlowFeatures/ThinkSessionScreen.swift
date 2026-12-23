import AgentFlowData
import AgentFlowDomain
import SwiftUI

struct ThinkSessionScreen: View {
    let sessionId: String
    let stores: AppStores

    var body: some View {
        let state = stores.connection.state
        ProjectSessionView(
            sessionId: sessionId,
            projectName: "생각 정리",
            initialTitle: "생각 정리",
            store: stores.projectSession,
            modelRepository: stores.composerModelRepository,
            realtimeClient: stores.roomRealtimeClient,
            sessionScope: state.activeProfile?.scope,
            estopActive: stores.halt.state.estop.active,
            hostMode: stores.hostMode.state.status?.mode,
            hostId: state.activeProfile?.id,
            workItemsAuthContextKey: "\(state.activeProfile?.id ?? "offline"):\(state.pairedGeneration):\(state.activeProfile?.scope.rawValue ?? "none"):\(state.shouldPollInForeground ? "1" : "0")",
            workItemsRepository: state.workspace?.workItemsRepository(),
            projectsStore: stores.projects,
            connectionStore: stores.connection,
            recallClient: state.workspace?.conversationRecallClient()
        )
    }
}
