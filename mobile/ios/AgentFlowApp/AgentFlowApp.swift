import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import Factory
import SwiftUI

@main
struct AgentFlowApp: App {
    @State private var router = AppRouter()
    @State private var orchestratorStore: MviStore<OrchestratorState, OrchestratorIntent, OrchestratorEffect>
    @State private var inboxStore: MviStore<InboxState, InboxIntent, InboxEffect>
    @State private var botsStore: MviStore<BotsState, BotsIntent, BotsEffect>
    @State private var projectsStore: MviStore<ProjectsState, ProjectsIntent, ProjectsEffect>
    @State private var connectionStore: MviStore<ConnectionState, ConnectionIntent, ConnectionEffect>
    @State private var haltStore: MviStore<GlobalHaltState, GlobalHaltIntent, GlobalHaltEffect>

    init() {
        let projectRepo = Container.shared.projectRepository()
        let inboxRepo = Container.shared.inboxRepository()
        let botRepo = Container.shared.botRepository()
        let connectionRepo = Container.shared.connectionRepository()
        let estopRepo = Container.shared.estopRepository()
        let biometrics = Container.shared.biometricAuthenticator()

        let loadApprovals = LoadPendingApprovalsUseCase(repository: inboxRepo)
        let resolveApproval = ResolveApprovalUseCase(repository: inboxRepo, biometrics: biometrics)
        let pairRemoteHost = PairRemoteHostUseCase(repository: connectionRepo)
        let haltUseCase = GlobalHaltUseCase(repository: estopRepo, biometrics: biometrics)

        _orchestratorStore = State(
            initialValue: MviStore(
                initialState: OrchestratorState(),
                reducer: OrchestratorReducer(),
                effectHandler: { effect, dispatch in
                    Task {
                        switch effect {
                        case .sendPrompt(let prompt):
                            do {
                                let reply = try await projectRepo.sendOrchestratorPrompt(prompt)
                                dispatch(.responseReceived(reply))
                            } catch {
                                dispatch(.sendFailed(error.localizedDescription))
                            }
                        }
                    }
                }
            )
        )

        _inboxStore = State(
            initialValue: MviStore(
                initialState: InboxState(),
                reducer: InboxReducer(),
                effectHandler: { effect, dispatch in
                    Task {
                        switch effect {
                        case .fetchApprovals:
                            do {
                                let items = try await loadApprovals.execute()
                                dispatch(.loaded(items))
                            } catch {
                                dispatch(.loadFailed(error.localizedDescription))
                            }
                        case .executeDecision(let approval, let decision):
                            do {
                                let outcome = try await resolveApproval.execute(
                                    approval: approval,
                                    decision: decision
                                )
                                dispatch(.decisionSubmitted(outcome))
                            } catch {
                                dispatch(.decisionFailed(approvalId: approval.id, message: error.localizedDescription))
                            }
                        }
                    }
                }
            )
        )

        _botsStore = State(
            initialValue: MviStore(
                initialState: BotsState(),
                reducer: BotsReducer(),
                effectHandler: { effect, dispatch in
                    Task {
                        switch effect {
                        case .fetchBots:
                            do {
                                let bots = try await botRepo.fetchBots()
                                dispatch(.loaded(bots))
                            } catch {
                                dispatch(.loadFailed(error.localizedDescription))
                            }
                        case .fetchDeliverables(let botId):
                            if let receipts = try? await botRepo.fetchDeliverables(botId: botId) {
                                dispatch(.deliverablesLoaded(receipts))
                            }
                        case .fetchRunDiff(let runId):
                            if let diff = try? await botRepo.fetchRunDiff(runId: runId) {
                                dispatch(.diffLoaded(diff))
                            }
                        case .dispatchPrompt(let botId, let prompt):
                            if let runId = try? await botRepo.sendBotPrompt(botId: botId, prompt: prompt) {
                                dispatch(.promptQueued(botId: botId, runId: runId))
                            }
                        }
                    }
                }
            )
        )

        _projectsStore = State(
            initialValue: MviStore(
                initialState: ProjectsState(),
                reducer: ProjectsReducer(),
                effectHandler: { effect, dispatch in
                    Task {
                        switch effect {
                        case .fetchProjects:
                            do {
                                let projects = try await projectRepo.fetchProjects()
                                dispatch(.loaded(projects))
                            } catch {
                                dispatch(.loadFailed(error.localizedDescription))
                            }
                        case .fetchIssues(let projectId):
                            if let issues = try? await projectRepo.fetchIssues(projectId: projectId) {
                                dispatch(.issuesLoaded(issues))
                            }
                        }
                    }
                }
            )
        )

        _connectionStore = State(
            initialValue: MviStore(
                initialState: ConnectionState(),
                reducer: ConnectionReducer(),
                effectHandler: { effect, dispatch in
                    Task {
                        switch effect {
                        case .loadConnectionState:
                            let profiles = await connectionRepo.loadProfiles()
                            let active = await connectionRepo.activeProfile()
                            let vpn = await connectionRepo.currentVpnStatus()
                            dispatch(.loaded(profiles: profiles, activeId: active?.id, vpn: vpn))
                        case .pairURI(let uri):
                            do {
                                let profile = try await pairRemoteHost.execute(rawURI: uri, deviceLabel: "iOS Client")
                                dispatch(.pairingSucceeded(profile))
                            } catch {
                                dispatch(.pairingFailed(error.localizedDescription))
                            }
                        case .activateProfile(let id):
                            if let profile = try? await connectionRepo.selectProfile(id: id) {
                                do {
                                    let health = try await connectionRepo.checkHealth(profile: profile)
                                    dispatch(.healthChecked(health))
                                } catch {
                                    dispatch(.healthFailed(error.localizedDescription))
                                }
                            }
                        case .removeProfile(let id):
                            try? await connectionRepo.deleteProfile(id: id)
                        case .probeHealth(let profile):
                            do {
                                let health = try await connectionRepo.checkHealth(profile: profile)
                                dispatch(.healthChecked(health))
                            } catch {
                                dispatch(.healthFailed(error.localizedDescription))
                            }
                        }
                    }
                }
            )
        )

        _haltStore = State(
            initialValue: MviStore(
                initialState: GlobalHaltState(),
                reducer: GlobalHaltReducer(),
                effectHandler: { effect, dispatch in
                    Task {
                        switch effect {
                        case .fetchEstop:
                            if let estop = try? await estopRepo.fetchEstopState() {
                                dispatch(.updated(estop))
                            }
                        case .engageEstop(let reason):
                            do {
                                let estop = try await haltUseCase.engage(reason: reason)
                                dispatch(.updated(estop))
                            } catch {
                                dispatch(.failed(error.localizedDescription))
                            }
                        case .releaseEstop(let confirmationToken):
                            do {
                                let estop = try await haltUseCase.release(confirmationToken: confirmationToken)
                                dispatch(.updated(estop))
                            } catch {
                                dispatch(.failed(error.localizedDescription))
                            }
                        }
                    }
                }
            )
        )
    }

    var body: some Scene {
        WindowGroup {
            RootTabView(
                router: router,
                orchestratorStore: orchestratorStore,
                inboxStore: inboxStore,
                botsStore: botsStore,
                projectsStore: projectsStore,
                connectionStore: connectionStore,
                haltStore: haltStore
            )
            .onOpenURL { url in
                router.handleDeepLink(url)
                if let pending = router.pendingDeepLinkURI {
                    connectionStore.send(.updatePairingInput(pending))
                    connectionStore.send(.submitPairingURI(pending))
                    router.pendingDeepLinkURI = nil
                }
            }
            .task {
                connectionStore.send(.load)
                inboxStore.send(.load)
                botsStore.send(.load)
                projectsStore.send(.load)
                haltStore.send(.refresh)
            }
        }
    }
}
