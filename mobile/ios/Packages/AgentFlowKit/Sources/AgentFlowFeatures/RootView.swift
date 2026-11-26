import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// Four tabs (보드 · 브리핑 · 스레드 · 증거) over one navigation stack each. Settings, 알림함,
/// 사용량 and 장애 접수 are reached from the board header and 설정, never from the tab bar.
public struct RootView: View {
    @Environment(\.scenePhase) private var scenePhase
    @Bindable private var router: AppRouter
    /// The tab bar steps aside while the keyboard (and a form's 보내기 bar) is up.
    @State private var keyboardVisible = false
    private let stores: AppStores

    public init(router: AppRouter, stores: AppStores) {
        self.router = router
        self.stores = stores
    }

    public var body: some View {
        Group {
            switch router.selectedTab {
            case .board:
                NavigationStack(path: $router.boardPath) {
                    BoardView(
                        board: stores.board,
                        connection: stores.connection,
                        unreadCount: stores.notifications.state.unreadCount,
                        estopActive: stores.halt.state.estop.active,
                        onOpenCard: open,
                        onOpenNotifications: { router.boardPath.append(.notifications) },
                        onOpenHalt: { router.boardPath.append(.halt) },
                        onOpenSettings: { router.boardPath.append(.settings) },
                        onPair: { router.isPairingPresented = true }
                    )
                    .navigationDestination(for: AppRoute.self, destination: destination)
                }
            case .briefing:
                NavigationStack(path: $router.briefingPath) {
                    BriefingView(board: stores.board, orchestrator: stores.orchestrator, connection: stores.connection)
                        .navigationDestination(for: AppRoute.self, destination: destination)
                }
            case .threads:
                NavigationStack(path: $router.threadsPath) {
                    ThreadsView(
                        bots: stores.bots,
                        connection: stores.connection,
                        onOpenBot: { bot in
                            router.threadsPath.append(.botThread(botId: bot.id, botName: bot.displayName, runId: bot.activeRunId))
                        },
                        onPair: { router.isPairingPresented = true }
                    )
                    .navigationDestination(for: AppRoute.self, destination: destination)
                }
            case .evidence:
                NavigationStack(path: $router.evidencePath) {
                    EvidenceListView(
                        board: stores.board,
                        connection: stores.connection,
                        onOpen: open,
                        onPair: { router.isPairingPresented = true }
                    )
                    .navigationDestination(for: AppRoute.self, destination: destination)
                }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if !keyboardVisible {
                AgentFlowTabBar(selection: router.selectedTab) { router.selectedTab = $0 }
            }
        }
        #if canImport(UIKit)
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in keyboardVisible = true }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in keyboardVisible = false }
        #endif
        .sheet(isPresented: $router.isPairingPresented, onDismiss: { stores.connection.send(.cancelPendingPairing) }) {
            PairingFlowView(
                connection: stores.connection,
                onRegisterBiometrics: stores.registerBiometrics,
                onRequestNotifications: stores.requestNotificationPermission,
                onClose: {
                    router.isPairingPresented = false
                    stores.refreshAll()
                }
            )
        }
        .task {
            stores.refreshAll()
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(20))
                stores.refreshData()
            }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { stores.refreshData() }
        }
        .onChange(of: stores.bots.state.acceptedSubmissions) { _, _ in
            // A form went out; the approval card it raises should show up without waiting for the poll.
            stores.refreshData()
        }
        .onChange(of: stores.inbox.state.acceptedMessages) { _, _ in
            // The server accepted a decision; ask for the next snapshot instead of assuming it.
            stores.refreshData()
        }
    }

    private func open(_ card: BoardCard) {
        switch card.origin {
        case .approval(let approvalId):
            router.push(.approval(approvalId: approvalId))
        case .afRun:
            router.push(.runEvidence(cardId: card.id))
        }
    }

    @ViewBuilder
    private func destination(_ route: AppRoute) -> some View {
        switch route {
        case .approval(let id):
            ApprovalDetailView(approvalId: id, inbox: stores.inbox)
        case .runEvidence(let cardId):
            if let card = stores.board.state.cards.first(where: { $0.id == cardId }) {
                EvidenceDetailView(
                    evidence: stores.evidence,
                    card: card,
                    authenticate: { await stores.authenticate(reason: "\(card.title) Diff·증거를 엽니다") },
                    loadImage: { try await stores.loadEvidenceImage($0) }
                )
            } else {
                EmptyStateCard(title: "run을 찾을 수 없습니다", detail: "보드에서 사라진 run입니다.")
            }
        case .botThread(let botId, let botName, let runId):
            BotLiveRunView(
                botId: botId,
                botName: botName,
                runId: runId ?? stores.bots.state.queuedRunIds[botId],
                hasPendingApproval: stores.inbox.state.approvals.contains { $0.botId == botId },
                promptError: stores.bots.state.promptErrors[botId],
                acceptedSubmissions: stores.bots.state.acceptedSubmissions,
                failedSubmissions: stores.bots.state.failedSubmissions,
                pendingSubmissions: stores.bots.state.pendingSubmissions,
                onSendPrompt: { stores.bots.send(.sendPrompt(botId: botId, prompt: $0)) },
                onSubmitForm: { blockId, values in stores.bots.send(.submitGenUi(botId: botId, blockId: blockId, values: values)) },
                onOpenApproval: { router.push(.approval(approvalId: $0)) },
                onOpenApprovals: {
                    router.selectedTab = .board
                }
            )
        case .notifications:
            NotificationsView(store: stores.notifications) { _ in
                router.selectedTab = .board
                router.boardPath = []
            }
            .onAppear { stores.notifications.send(.load) }
        case .settings:
            SettingsView(
                connection: stores.connection,
                onOpenUsage: { router.boardPath.append(.usage) },
                onOpenIncidents: { router.boardPath.append(.incidents) },
                onOpenCapabilities: { router.boardPath.append(.capabilities) },
                onOpenResultCodes: { router.boardPath.append(.resultCodes) },
                onOpenDesignReference: { router.boardPath.append(.designReference($0)) },
                onPair: { router.isPairingPresented = true }
            )
        case .designReference(let reference):
            switch reference {
            case .statusBadges: StatusBadgesReferenceView()
            case .botCharacters: BotCharactersReferenceView()
            case .tabNavigation: TabNavigationReferenceView()
            case .tokens: TokensReferenceView()
            }
        case .usage:
            UsageView(store: stores.usage).onAppear { stores.usage.send(.load) }
        case .incidents:
            IncidentsView(store: stores.incidents).onAppear { stores.incidents.send(.load) }
        case .halt:
            GlobalHaltView(state: stores.halt.state) { stores.halt.send($0) }
                .onAppear { stores.halt.send(.refresh) }
        case .capabilities:
            CapabilitiesView()
        case .resultCodes:
            ResultCodesView()
        }
    }
}
