import AgentFlowData
import AgentFlowDomain
import Factory
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures

final class ExpiredSheetDraftPreservationTests: XCTestCase {
    @MainActor
    func testHostDraftScopePreservesDraftOnExpirationAndResetsOnHostSwitchOrRepair() throws {
        let hostA = RemoteHostProfile(id: "host-a", label: "Host A", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4317")))
        let hostB = RemoteHostProfile(id: "host-b", label: "Host B", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4318")))
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }

        connection.send(.pairingSucceeded(hostA, attemptId: 0))
        let activeScope = HostDraftScope(connection.state)
        let activeDirectory = DirectoryScope(connection.state)

        connection.send(.sessionUnauthorized)
        let expiredScope = HostDraftScope(connection.state)
        let expiredDirectory = DirectoryScope(connection.state)

        XCTAssertTrue(connection.state.requiresRepair)
        XCTAssertTrue(HostDraftScope.preservesDraft(from: activeScope, to: expiredScope))
        XCTAssertNotEqual(activeDirectory, expiredDirectory)

        connection.send(.pairingSucceeded(hostA, attemptId: connection.state.pairingAttemptId))
        let repairedScope = HostDraftScope(connection.state)
        XCTAssertFalse(HostDraftScope.preservesDraft(from: expiredScope, to: repairedScope))

        connection.send(.pairingSucceeded(hostB, attemptId: connection.state.pairingAttemptId))
        let switchedScope = HostDraftScope(connection.state)
        XCTAssertFalse(HostDraftScope.preservesDraft(from: repairedScope, to: switchedScope))

        let disconnected = HostDraftScope(ConnectionState())
        XCTAssertFalse(HostDraftScope.preservesDraft(from: switchedScope, to: disconnected))
    }

    @MainActor
    func testProjectNotesSurviveSessionExpirationAndBlockSaveUntilRecovered() throws {
        let host = RemoteHostProfile(id: "host-a", label: "Host A", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4317")))
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(host, attemptId: 0))

        let notes = ProjectNotes()
        let activeScope = HostDraftScope(connection.state)
        notes.select(activeScope)
        notes.save("보존할 메모", for: "proj-1", in: activeScope)
        let activeEditor = notes.editor(for: "proj-1", in: activeScope)

        connection.send(.sessionUnauthorized)
        let expiredScope = HostDraftScope(connection.state)
        notes.select(expiredScope)

        XCTAssertEqual(notes.value(for: "proj-1", in: expiredScope), "보존할 메모")
        XCTAssertEqual(notes.editor(for: "proj-1", in: expiredScope), activeEditor)

        let otherHost = RemoteHostProfile(id: "host-b", label: "Host B", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4318")))
        connection.send(.pairingSucceeded(otherHost, attemptId: connection.state.pairingAttemptId))
        let switchedScope = HostDraftScope(connection.state)
        notes.select(switchedScope)

        XCTAssertEqual(notes.value(for: "proj-1", in: switchedScope), "")
        XCTAssertNotEqual(notes.editor(for: "proj-1", in: switchedScope), activeEditor)
    }

    @MainActor
    func testWorkItemSheetSubmitGuardBlocksWhenExpiredOrReadonly() {
        XCTAssertTrue(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: true,
                isExpired: false,
                isMutating: false,
                hasRequiredText: true
            )
        )
        XCTAssertFalse(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: true,
                isExpired: true,
                isMutating: false,
                hasRequiredText: true
            )
        )
        XCTAssertFalse(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: false,
                isExpired: false,
                isMutating: false,
                hasRequiredText: true
            )
        )
        XCTAssertFalse(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: true,
                isExpired: false,
                isMutating: true,
                hasRequiredText: true
            )
        )
        XCTAssertFalse(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: true,
                isExpired: false,
                isMutating: false,
                hasRequiredText: false
            )
        )
    }

    @MainActor
    func testTranscriptSearchQueryGuardStopsQueriesWhenExpired() {
        XCTAssertTrue(TranscriptSearch.canRunQuery(requiresRepair: false))
        XCTAssertFalse(TranscriptSearch.canRunQuery(requiresRepair: true))
    }

    @MainActor
    func testWorkItemDefaultSheetScopeKeyStaysStableWithoutAuthContextFlags() {
        let keyA = SessionWorkItemsSectionView.defaultSheetScopeKey(sessionId: "sess-1", hostId: "host-a")
        let keyB = SessionWorkItemsSectionView.defaultSheetScopeKey(sessionId: "sess-1", hostId: "host-a")
        let keyOtherHost = SessionWorkItemsSectionView.defaultSheetScopeKey(sessionId: "sess-1", hostId: "host-b")
        let keyOtherSession = SessionWorkItemsSectionView.defaultSheetScopeKey(sessionId: "sess-2", hostId: "host-a")

        XCTAssertEqual(keyA, keyB)
        XCTAssertNotEqual(keyA, keyOtherHost)
        XCTAssertNotEqual(keyA, keyOtherSession)
    }

    #if os(macOS)
    @MainActor
    func testHostedRootViewPreservesHomeAndProjectsAcrossSessionExpirationAndResetsOnHostSwitch() async throws {
        struct NoopRealtimeClient: RoomRealtimeClient {
            func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
            func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> { AsyncStream { $0.finish() } }
        }

        QaResumeAnchorStore().clear()
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
        let desk = try await ScreenActionDesk()
        let other = try ScreenActionDesk.host("studio")
        try await desk.profiles.saveProfile(other, bearerToken: "studio-token")
        _ = try await desk.profiles.selectProfile(id: desk.profile.id)
        for route in ["GET /api/health", "GET /api/mobile/devices", "GET /api/bots/status", "GET /api/host/status", "GET /api/bots/rooms", "GET /api/sessions/resumable", "GET /api/inbox", "GET /api/projects"] {
            desk.server.reply(route, #"{"ok":true,"devices":[],"rooms":[],"sessions":[],"projects":[]}"#)
        }
        desk.server.reply("POST /api/mobile/push-token", #"{"ok":true,"registered":true}"#)

        Container.shared.manager.reset()
        Scope.singleton.reset()
        defer {
            Container.shared.manager.reset()
            Scope.singleton.reset()
        }
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { NoopRealtimeClient() }

        let stores = AppStores(receivesSystemNotifications: false)
        let router = AppRouter()
        stores.connection.send(.pairingSucceeded(desk.profile, attemptId: 0))
        router.selectedTab = .home
        router.push(.settings)
        let screen = HostedScreen(RootView(router: router, stores: stores), width: 320)
        let initialScope = HostDraftScope(stores.connection.state)
        let initialDirectory = DirectoryScope(stores.connection.state)

        stores.connection.send(.sessionUnauthorized)
        await waitForScreen("만료 배너 표시") {
            stores.connection.state.requiresRepair
        }
        try await Task.sleep(for: .milliseconds(150))

        screen.settle()
        XCTAssertEqual(HostDraftScope(stores.connection.state), initialScope)
        XCTAssertNotEqual(DirectoryScope(stores.connection.state), initialDirectory)
        XCTAssertEqual(router.selectedTab, .home)
        XCTAssertTrue(router.homePath.contains(.settings))
        XCTAssertNotNil(screen.element("connection-expired-reconnect"))

        router.selectedTab = .projects
        try await Task.sleep(for: .milliseconds(100))
        screen.settle()
        XCTAssertEqual(HostDraftScope(stores.connection.state), initialScope)
        XCTAssertNotNil(screen.element("connection-expired-reconnect"))

        stores.connection.send(.pairingSucceeded(other, attemptId: stores.connection.state.pairingAttemptId))
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertNotEqual(HostDraftScope(stores.connection.state), initialScope)
        XCTAssertNil(router.projectDetailId)
        screen.close()
    }

    @MainActor
    func testWorkItemsViewModelPreservesItemsAndEvidenceDraftsOnAuthExpiryAndClearsOnHostSwitch() async {
        struct StaticWorkItemsRepo: SessionWorkItemsRepository {
            let items: [SessionWorkItem]
            func fetchWorkItems(sessionId: String) async throws -> SessionWorkItemsSnapshot {
                SessionWorkItemsSnapshot(
                    sessionId: sessionId,
                    workItems: items,
                    completionAuthority: "run.done",
                    isRunDoneTruth: false
                )
            }
            func createWorkItem(sessionId: String, input: SessionWorkItemCreateInput) async throws -> SessionWorkItemMutationResult {
                throw DomainError.unauthorized
            }
            func transitionWorkItem(
                sessionId: String,
                workItemId: String,
                input: SessionWorkItemTransitionInput
            ) async throws -> SessionWorkItemMutationResult {
                throw DomainError.unauthorized
            }
            func fetchHistory(sessionId: String, workItemId: String?) async throws -> SessionWorkItemsHistorySnapshot {
                SessionWorkItemsHistorySnapshot(
                    sessionId: sessionId,
                    workItemId: workItemId,
                    workItem: nil,
                    history: [],
                    completionAuthority: "run.done",
                    isRunDoneTruth: false
                )
            }
        }
        let item = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "배포 점검",
            assignee: "ops",
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-26T00:00:00Z",
            updatedAt: "2026-12-26T00:00:00Z"
        )
        let vm = SessionWorkItemsViewModel()
        await vm.load(
            sessionId: "sess-1",
            hostId: "h1",
            authContextKey: "h1:1:standard:1",
            preserveDrafts: false,
            repository: StaticWorkItemsRepo(items: [item])
        )
        XCTAssertEqual(vm.items.count, 1)
        vm.setEvidenceDraft("실측 로그 초안", forItemId: "wi-1")

        await vm.load(sessionId: "sess-1", hostId: "h1", authContextKey: "h1:1:standard:0", preserveDrafts: true, repository: nil)
        XCTAssertEqual(vm.items.count, 1)
        XCTAssertEqual(vm.evidenceDraft(for: item), "실측 로그 초안")

        await vm.load(sessionId: "sess-1", hostId: "h2", authContextKey: "h2:2:standard:1", preserveDrafts: true, repository: nil)
        XCTAssertTrue(vm.items.isEmpty)
        XCTAssertEqual(vm.evidenceDraft(for: item), "")
    }
    #endif
}
