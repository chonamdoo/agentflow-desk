import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import SwiftUI

struct RootTabView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Bindable var router: AppRouter
    let orchestratorStore: MviStore<OrchestratorState, OrchestratorIntent, OrchestratorEffect>
    let inboxStore: MviStore<InboxState, InboxIntent, InboxEffect>
    let botsStore: MviStore<BotsState, BotsIntent, BotsEffect>
    let projectsStore: MviStore<ProjectsState, ProjectsIntent, ProjectsEffect>
    let connectionStore: MviStore<ConnectionState, ConnectionIntent, ConnectionEffect>
    let haltStore: MviStore<GlobalHaltState, GlobalHaltIntent, GlobalHaltEffect>

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        TabView(selection: $router.selectedTab) {
            NavigationStack(path: $router.path) {
                OrchestratorView(
                    store: orchestratorStore,
                    needsYouCount: inboxStore.state.approvals.count,
                    activeBotCount: botsStore.state.bots.filter { $0.cardState == .working }.count,
                    isTailscaleConnected: connectionStore.state.vpnStatus.isConnected,
                    estopActive: haltStore.state.estop.active,
                    onOpenInbox: { router.selectedTab = .inbox },
                    onOpenHalt: { router.isGlobalHaltPresented = true }
                )
                .navigationDestination(for: AppRoute.self) { route in
                    destinationView(for: route)
                }
            }
            .tabItem {
                Label(AppTab.home.title, systemImage: AppTab.home.symbolName)
            }
            .tag(AppTab.home)

            NavigationStack {
                DecisionInboxView(store: inboxStore)
            }
            .tabItem {
                Label(AppTab.inbox.title, systemImage: AppTab.inbox.symbolName)
            }
            .badge(inboxStore.state.approvals.count)
            .tag(AppTab.inbox)

            NavigationStack(path: $router.path) {
                BotsListView(store: botsStore) { bot in
                    router.push(.botLiveRun(botId: bot.id, botName: bot.displayName, runId: bot.activeRunId))
                }
                .navigationDestination(for: AppRoute.self) { route in
                    destinationView(for: route)
                }
            }
            .tabItem {
                Label(AppTab.bots.title, systemImage: AppTab.bots.symbolName)
            }
            .tag(AppTab.bots)

            NavigationStack {
                ProjectsView(store: projectsStore)
            }
            .tabItem {
                Label(AppTab.projects.title, systemImage: AppTab.projects.symbolName)
            }
            .tag(AppTab.projects)

            NavigationStack {
                ConnectionSettingsView(store: connectionStore)
            }
            .tabItem {
                Label(AppTab.settings.title, systemImage: AppTab.settings.symbolName)
            }
            .tag(AppTab.settings)
        }
        .tint(palette.fg)
        .sheet(isPresented: $router.isGlobalHaltPresented) {
            GlobalHaltSheet(
                state: haltStore.state,
                onIntent: { haltStore.send($0) },
                onClose: { router.isGlobalHaltPresented = false }
            )
        }
    }

    @ViewBuilder
    private func destinationView(for route: AppRoute) -> some View {
        switch route {
        case .botLiveRun(let botId, let botName, let runId):
            BotLiveRunView(botId: botId, botName: botName, runId: runId) { activeRunId in
                router.push(.runDiff(runId: activeRunId, title: "\(botName) Diff"))
            }
        case .runDiff(let runId, let title):
            RunDiffView(
                runId: runId,
                title: title,
                summary: AuthoritySummary(
                    title: title,
                    runId: runId,
                    cardState: .readyToMerge,
                    sha256: "pending-ledger-receipt",
                    facts: [
                        AuthorityFact(label: "Run", value: runId),
                        AuthorityFact(label: "Source", value: "Desk Server")
                    ]
                ),
                diffFiles: botsStore.state.diffFiles
            )
        case .projectDetail(_, let projectName):
            ProjectsView(store: projectsStore)
                .navigationTitle(projectName)
        }
    }
}
