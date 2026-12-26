#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

@MainActor
final class RegisteredHostsTests: XCTestCase {
    private func connect(_ desk: ScreenActionDesk) async throws -> (ConnectionStore, RemoteHostProfile) {
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
        let studio = try ScreenActionDesk.host("studio")
        try await desk.profiles.saveProfile(studio, bearerToken: "studio-token")
        _ = try await desk.profiles.selectProfile(id: desk.profile.id)
        for route in ["GET /api/health", "GET /api/mobile/devices"] { desk.server.reply(route, #"{"ok":true,"devices":[]}"#) }
        let surfaces = LiveSurfaceRepository(apiClient: desk.api, profileStore: desk.profiles, approvals: desk.repository)
        let store = AppStores.makeConnectionStore(
            connectionRepo: desk.profiles,
            deviceRepo: surfaces,
            pushRepo: surfaces,
            signer: ScreenActionSigner(),
            pairRemoteHost: PairRemoteHostUseCase(repository: desk.profiles)
        )
        store.send(.load)
        await waitForScreen("등록된 컴퓨터 두 대") { store.state.profiles.count == 2 && !store.state.isCheckingHealth }
        XCTAssertEqual(store.state.activeProfile?.id, desk.profile.id)
        return (store, studio)
    }

    func testSwitchPressedInSettingsMovesRequestsToThatComputer() async throws {
        let desk = try await ScreenActionDesk()
        let (store, studio) = try await connect(desk)
        let screen = HostedScreen(RegisteredHostsSection(connection: store))
        defer { screen.close() }
        XCTAssertNil(screen.element("registered-host-select-\(desk.profile.id)"))

        XCTAssertTrue(screen.press("registered-host-select-\(studio.id)"))
        XCTAssertFalse(screen.press("registered-host-select-\(studio.id)"))
        await waitForScreen("전환") { store.state.activeProfile?.id == studio.id && store.state.profileAction == nil }

        let stored = await desk.profiles.activeProfile()
        XCTAssertEqual(stored?.id, studio.id)
        await waitForScreen("새 컴퓨터 상태 확인") {
            desk.server.requests("GET /api/health").contains { $0.host == "studio.tail.ts.net" }
        }
        await waitForScreen("새 컴퓨터에 푸시 등록") {
            desk.server.requests("POST /api/mobile/push-token").map(\.host) == ["desk.tail.ts.net", "studio.tail.ts.net"]
        }
    }

    func testDeleteRemovesOnlyThatComputerFromThisPhone() async throws {
        let desk = try await ScreenActionDesk()
        let (store, studio) = try await connect(desk)
        store.send(.deleteProfile(studio.id))
        await waitForScreen("삭제") { store.state.profiles.map(\.id) == [desk.profile.id] }
        XCTAssertEqual(store.state.activeProfile?.id, desk.profile.id)
        let stored = await desk.profiles.loadProfiles()
        XCTAssertEqual(stored.map(\.id), [desk.profile.id])

        store.send(.deleteProfile(desk.profile.id))
        await waitForScreen("마지막 컴퓨터 삭제") { store.state.profiles.isEmpty }
        XCTAssertNil(store.state.activeProfile)
    }

    func testDeleteButtonAsksBeforeAnythingIsRemoved() async throws {
        let desk = try await ScreenActionDesk()
        let (store, studio) = try await connect(desk)
        let screen = HostedScreen(RegisteredHostsSection(connection: store))
        defer { screen.close() }
        XCTAssertTrue(screen.press("registered-host-delete-\(studio.id)"))
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertNil(store.state.profileAction)
        XCTAssertEqual(store.state.profiles.count, 2)
    }

    func testOnlyOneChangeRunsAndAFailureKeepsTheCurrentComputer() throws {
        let desk = try ScreenActionDesk.host("desk")
        let studio = try ScreenActionDesk.host("studio")
        let reducer = ConnectionReducer()
        let start = ConnectionState(profiles: [desk, studio], activeProfileId: desk.id)

        XCTAssertEqual(reducer.reduce(state: start, intent: .selectProfile(desk.id)).effects, [])
        XCTAssertEqual(reducer.reduce(state: start, intent: .selectProfile("없음")).effects, [])
        XCTAssertEqual(reducer.reduce(state: start, intent: .deleteProfile("없음")).effects, [])

        let switching = reducer.reduce(state: start, intent: .selectProfile(studio.id))
        XCTAssertEqual(switching.effects, [.activateProfile(studio.id)])
        XCTAssertEqual(switching.state.activeProfile?.id, desk.id)
        XCTAssertEqual(reducer.reduce(state: switching.state, intent: .deleteProfile(desk.id)).effects, [])
        XCTAssertEqual(reducer.reduce(state: switching.state, intent: .signOutThisDevice).effects, [])
        XCTAssertEqual(
            reducer.reduce(state: start, intent: .profileSelected(studio.id)).state.activeProfile?.id,
            desk.id
        )

        let failed = reducer.reduce(state: switching.state, intent: .profileActionFailed("저장소 오류")).state
        XCTAssertEqual(failed.activeProfile?.id, desk.id)
        XCTAssertEqual(failed.profileActionError, "저장소 오류")
        XCTAssertEqual(
            reducer.reduce(state: failed, intent: .selectProfile(studio.id)).effects,
            [.activateProfile(studio.id)]
        )
        let leaving = reducer.reduce(state: start, intent: .signOutThisDevice).state
        XCTAssertEqual(reducer.reduce(state: leaving, intent: .selectProfile(studio.id)).effects, [])
    }

    func testChangingComputersForgetsTheOldHaltState() {
        let old = GlobalHaltState(estop: EstopState(active: true, estopEpoch: 1), releaseStep: .step2Biometric, statusKnown: true)
        let result = GlobalHaltReducer().reduce(state: old, intent: .resetForConnectionChange)
        XCTAssertEqual(result.state, GlobalHaltState())
    }

    func testAbandonedPairingLeavesTheComputerListUsable() throws {
        let desk = try ScreenActionDesk.host("desk")
        let studio = try ScreenActionDesk.host("studio")
        let reducer = ConnectionReducer()
        var pairing = ConnectionState(profiles: [desk, studio], activeProfileId: desk.id)
        pairing = reducer.reduce(
            state: pairing, intent: .startManualPairing(host: "https://new.tail.ts.net", credential: "cds_\(String(repeating: "a", count: 40))")
        ).state
        XCTAssertTrue(pairing.isPairing, "\(pairing.stage) \(pairing.errorMessage ?? "")")
        XCTAssertEqual(reducer.reduce(state: pairing, intent: .selectProfile(studio.id)).effects, [])
        let attempt = pairing.pairingAttemptId

        for abandon in [
            .cancelPendingPairing, .dismissPairingResult, .submitPairingURI(""), .receiveDeepLinkURI(""),
            .startManualPairing(host: "", credential: "")
        ] as [ConnectionIntent] {
            let left = reducer.reduce(state: pairing, intent: abandon).state
            XCTAssertTrue(left.canChangeProfiles, "\(abandon)")
            XCTAssertEqual(reducer.reduce(state: left, intent: .selectProfile(studio.id)).effects, [.activateProfile(studio.id)], "\(abandon)")
            XCTAssertEqual(reducer.reduce(state: left, intent: .disconnectThisDevice).effects, [.disconnectCurrent(profileId: desk.id)], "\(abandon)")
            let late = reducer.reduce(state: left, intent: .pairingSucceeded(studio, attemptId: attempt))
            XCTAssertEqual(late.state, left)
            XCTAssertEqual(late.effects, [])
        }
    }

    func testDisconnectBlocksOtherChangesAndMovesToTheNextComputer() async throws {
        let desk = try await ScreenActionDesk()
        let (store, studio) = try await connect(desk)
        let revoke = "desk.tail.ts.net DELETE /api/mobile/devices/current"
        desk.server.reply("DELETE /api/mobile/devices/current", status: 500, #"{"error":{"code":"internal","message":"오류"}}"#)
        store.send(.disconnectThisDevice)
        await waitForScreen("연결 해제 실패") { store.state.disconnectError != nil }
        XCTAssertNil(store.state.devicesError)
        XCTAssertTrue(store.state.canChangeProfiles)
        XCTAssertEqual(store.state.activeProfile?.id, desk.profile.id)

        desk.server.reply("DELETE /api/mobile/devices/current", #"{"ok":true}"#)
        desk.server.hold(revoke)
        store.send(.disconnectThisDevice)
        await waitForScreen("연결 해제 요청") { desk.server.waiting(revoke) == 1 }
        store.send(.selectProfile(studio.id))
        store.send(.deleteProfile(studio.id))
        store.send(.signOutThisDevice)
        XCTAssertEqual(store.state.profileAction, .disconnect(desk.profile.id))
        XCTAssertFalse(store.state.isSigningOut)
        desk.server.release(revoke)
        await waitForScreen("다음 컴퓨터 사용") {
            store.state.activeProfile?.id == studio.id && store.state.profileAction == nil && !store.state.isCheckingHealth
        }
        XCTAssertTrue(store.state.canChangeProfiles)
        let stored = await desk.profiles.loadProfiles()
        XCTAssertEqual(stored.map(\.id), [studio.id])
        XCTAssertTrue(desk.server.requests("GET /api/health").contains { $0.host == "studio.tail.ts.net" })
    }

    func testDisconnectAndSignOutDeleteLocalProfileOnUnauthorizedAndKeepItOnServerError() async throws {
        Container.shared.manager.reset()
        defer { Container.shared.manager.reset() }
        let desk = try await ScreenActionDesk()
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }

        let (store, studio) = try await connect(desk)
        desk.server.reply(
            "DELETE /api/mobile/devices/current",
            status: 401,
            #"{"error":{"code":"unauthorized","message":"만료"}}"#
        )
        store.send(.disconnectThisDevice)
        await waitForScreen("401 연결 해제 로컬 삭제") {
            store.state.activeProfile?.id == studio.id && store.state.profileAction == nil
        }
        XCTAssertNil(store.state.disconnectError)
        let afterDisconnect = await desk.profiles.loadProfiles()
        XCTAssertEqual(afterDisconnect.map(\.id), [studio.id])

        try await desk.profiles.saveProfile(desk.profile, bearerToken: "revoked-token")
        _ = try await desk.profiles.selectProfile(id: desk.profile.id)
        store.send(.load)
        await waitForScreen("프로필 재적재") { store.state.activeProfile?.id == desk.profile.id && !store.state.isCheckingHealth }

        desk.server.reply(
            "POST /api/auth/sign-out",
            status: 500,
            #"{"error":{"code":"internal","message":"오류"}}"#
        )
        store.send(.signOutThisDevice)
        await waitForScreen("로그아웃 500 유지") { store.state.disconnectError != nil && !store.state.isSigningOut }
        XCTAssertEqual(store.state.activeProfile?.id, desk.profile.id)

        desk.server.reply(
            "POST /api/auth/sign-out",
            status: 401,
            #"{"error":{"code":"unauthorized","message":"만료"}}"#
        )
        store.send(.signOutThisDevice)
        await waitForScreen("401 로그아웃 로컬 삭제") {
            store.state.activeProfile?.id == studio.id && !store.state.isSigningOut
        }
        XCTAssertNil(store.state.disconnectError)
        let afterSignOut = await desk.profiles.loadProfiles()
        XCTAssertEqual(afterSignOut.map(\.id), [studio.id])

        store.send(.sessionUnauthorized)
        XCTAssertTrue(store.state.requiresRepair)
        store.send(.signOutThisDevice)
        await waitForScreen("requiresRepair 상태에서 로그아웃 로컬 삭제") {
            store.state.profiles.isEmpty && !store.state.isSigningOut
        }
        XCTAssertNil(store.state.disconnectError)
    }

    func testLateAnswersFromTheOldComputerAreIgnored() async throws {
        for switches in [false, true] {
            let desk = try await ScreenActionDesk()
            let (store, studio) = try await connect(desk)
            var unauthorized = 0
            let halt = AppStores.makeHaltStore(
                estopRepo: desk.repository,
                haltUseCase: GlobalHaltUseCase(repository: desk.repository, signer: ScreenActionSigner()),
                currentHost: { store.state.activeProfile?.id },
                notifyIfUnauthorized: { _ in unauthorized += 1 }
            )
            let sessions = AppStores.makeProjectSessionStore(
                projectRepo: desk.repository,
                currentHost: { store.state.activeProfile?.id },
                notifyIfUnauthorized: { _ in unauthorized += 1 }
            )
            let refused = #"{"error":{"code":"unauthorized","message":"만료"}}"#
            let held = ["GET /api/health", "GET /api/mobile/devices", "GET /api/bots/status", "GET /api/sessions/s1", "POST /api/bots/estop"]
                .map { "desk.tail.ts.net \($0)" }
            for route in held { desk.server.reply(route, status: 401, refused) }
            desk.server.reply(held[4], #"{"active":true,"estopEpoch":4}"#)
            held.forEach(desk.server.hold)
            store.send(.checkHealth)
            store.send(.loadDevices)
            halt.send(.refresh)
            halt.send(.engage(reason: "첫 컴퓨터"))
            sessions.send(.open(sessionId: "s1", projectName: "앱", cachedSession: nil))
            await waitForScreen("보낸 요청") { held.allSatisfy { desk.server.waiting($0) == 1 } }
            if switches {
                store.send(.selectProfile(studio.id))
                await waitForScreen("전환") { store.state.activeProfile?.id == studio.id && store.state.hasCheckedDevices }
                halt.send(.resetForConnectionChange)
                sessions.send(.resetForConnectionChange)
            }
            held.forEach(desk.server.release)
            if switches {
                try await Task.sleep(for: .milliseconds(300))
                XCTAssertFalse(store.state.requiresRepair)
                XCTAssertNil(store.state.devicesError)
                XCTAssertFalse(store.state.isCheckingHealth)
                XCTAssertEqual(halt.state, GlobalHaltState())
                XCTAssertEqual(unauthorized, 0)
            } else {
                await waitForScreen("같은 컴퓨터의 답") {
                    store.state.requiresRepair && unauthorized == 2 && halt.state.statusKnown
                }
            }
        }
    }

    func testLateHostModeFromTheOldComputerIsIgnored() async throws {
        let desk = try await ScreenActionDesk()
        var host = desk.profile.id
        var unauthorized = 0
        let repository = LiveHostModeRepository(apiClient: desk.api, profileStore: desk.profiles)
        let store = AppStores.makeHostModeStore(
            hostModeRepo: repository, currentHost: { host }, notifyIfUnauthorized: { _ in unauthorized += 1 }
        )
        let route = "desk.tail.ts.net GET /api/host/status"
        desk.server.reply(route, #"{"mode":"boot-hold","headlessHost":true,"canResume":true,"instanceId":"i1"}"#)
        store.send(.load)
        await waitForScreen("호스트 상태") { store.state.status?.mode == .bootHold }

        desk.server.reply(route, status: 401, #"{"error":{"code":"unauthorized","message":"만료"}}"#)
        desk.server.hold(route)
        store.send(.load)
        await waitForScreen("보낸 요청") { desk.server.waiting(route) == 1 }
        host = "studio"
        store.send(.resetForConnectionChange)
        desk.server.release(route)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(store.state, HostModeState())
        XCTAssertEqual(unauthorized, 0)
    }

    @MainActor private struct ComputerStores {
        let halt = HaltStore(
            initialState: GlobalHaltState(estop: EstopState(active: true, estopEpoch: 1), statusKnown: true), reducer: GlobalHaltReducer()
        ) { _, _ in }
        let hostMode = HostModeStore(
            initialState: HostModeState(
                status: HostStatus(mode: .quarantine, headlessHost: true, canResume: false, instanceId: "i"), sessionScope: .standard
            ),
            reducer: HostModeReducer()
        ) { _, _ in }
        let qa: QaStore
        let board = BoardStore(
            initialState: BoardState(cards: [
                BoardCard(id: "run", title: "실행", cardState: .idle, waitingKind: .none, origin: .afRun(project: "p", run: "r"), characterSeed: "r")
            ]),
            reducer: BoardReducer()
        ) { _, _ in }
        let notifications = NotificationsStore(
            initialState: NotificationsState(items: [NotificationItem(id: "n", title: "알림", kind: .info, isError: false, createdAt: nil)]),
            reducer: NotificationsReducer()
        ) { _, _ in }
        let usage = UsageStore(initialState: UsageState(isLoading: true, errorMessage: "오류"), reducer: UsageReducer()) { _, _ in }
        let incidents = IncidentsStore(initialState: IncidentsState(isLoading: true, errorMessage: "오류"), reducer: IncidentsReducer()) { _, _ in }
        let evidence = EvidenceStore(initialState: EvidenceState(isLoading: true, errorMessage: "오류"), reducer: EvidenceReducer()) { _, _ in }
        let qaEffects: Recorded

        final class Recorded { var effects: [QaEffect] = [] }

        init() {
            let recorded = Recorded()
            qaEffects = recorded
            qa = QaStore(
                initialState: QaState(resumeAnchor: QaResumeAnchor(afRun: "r", requestId: "q", platform: nil, attempt: nil), sessionScope: .standard),
                reducer: QaReducer()
            ) { effect, _ in recorded.effects.append(effect) }
        }

        func change(from: String?, to: String?) {
            AppStores.changeComputer(
                from: ConnectionBoundaryTracker(lastProfileId: from), to: ConnectionBoundaryTracker(lastProfileId: to),
                halt: halt, hostMode: hostMode, qa: qa, board: board, notifications: notifications,
                usage: usage, incidents: incidents, evidence: evidence
            )
        }
    }

    func testLeavingAComputerForgetsItsStateEvenWhenItWasTheLast() {
        for next in ["studio", nil] {
            let stores = ComputerStores()
            stores.change(from: "desk", to: next)
            XCTAssertEqual(stores.halt.state, GlobalHaltState())
            XCTAssertNil(stores.hostMode.state.status)
            XCTAssertEqual(stores.hostMode.state.sessionScope, .standard)
            XCTAssertNil(stores.qa.state.resumeAnchor)
            XCTAssertEqual(stores.qa.state.sessionScope, .standard)
            XCTAssertEqual(stores.board.state.cards, [])
            XCTAssertEqual(stores.notifications.state.items, [])
            XCTAssertEqual(stores.usage.state, UsageState())
            XCTAssertEqual(stores.incidents.state, IncidentsState())
            XCTAssertEqual(stores.evidence.state, EvidenceState(generation: 1))
            XCTAssertEqual(
                stores.qaEffects.effects,
                next == nil ? [.clearResumeAnchor] : [.clearResumeAnchor, .fetchQaRequests(projectId: nil, afRun: nil), .fetchQaNodes]
            )
            XCTAssertEqual(stores.hostMode.state.isLoading, next != nil)
        }
    }

    func testFirstConnectionAndSameComputerKeepTheState() {
        let first = ComputerStores()
        first.change(from: nil, to: "desk")
        XCTAssertEqual(first.qa.state.resumeAnchor?.requestId, "q")
        XCTAssertFalse(first.qaEffects.effects.contains(.clearResumeAnchor))
        XCTAssertTrue(first.hostMode.state.isLoading)
        XCTAssertEqual(first.usage.state, UsageState())
        XCTAssertEqual(first.incidents.state, IncidentsState())
        XCTAssertEqual(first.evidence.state, EvidenceState(generation: 1))
        let same = ComputerStores()
        same.change(from: "desk", to: "desk")
        XCTAssertTrue(same.halt.state.estop.active)
        XCTAssertEqual(same.board.state.cards.count, 1)
        XCTAssertEqual(same.qaEffects.effects, [])
    }

    func testFaceIdFailureIsShownWhilePairingAndNotAsAComputerChange() async throws {
        let store = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        await AppStores.registerBiometrics(signer: ScreenActionSigner(failure: .networkFailure("Face ID 실패")), connection: store)
        XCTAssertFalse(store.state.biometricRegistered)
        XCTAssertEqual(store.state.errorMessage, DomainError.networkFailure("Face ID 실패").localizedDescription)
        XCTAssertNil(store.state.profileActionError)
        await AppStores.registerBiometrics(signer: ScreenActionSigner(), connection: store)
        XCTAssertTrue(store.state.biometricRegistered)
        XCTAssertNil(store.state.errorMessage)
    }

    func testDeleteQuestionClosesWhenTheComputerIsGoneOrBusy() throws {
        let desk = try ScreenActionDesk.host("desk")
        let studio = try ScreenActionDesk.host("studio")
        let state = ConnectionState(profiles: [desk, studio], activeProfileId: desk.id)
        XCTAssertTrue(RegisteredHostsSection.canStillDelete(studio, in: state))
        XCTAssertFalse(RegisteredHostsSection.canStillDelete(nil, in: state))
        XCTAssertFalse(RegisteredHostsSection.canStillDelete(studio, in: ConnectionState(profiles: [desk])))
        XCTAssertFalse(RegisteredHostsSection.canStillDelete(
            studio, in: ConnectionState(profiles: [desk, studio], profileAction: .select(studio.id))
        ))
    }

    func testButtonsMoveToTheNextLineWhenTheyDoNotFit() throws {
        let desk = try ScreenActionDesk.host("desk")
        let studio = try ScreenActionDesk.host("studio")
        let store = ConnectionStore(
            initialState: ConnectionState(profiles: [desk, studio], activeProfileId: desk.id), reducer: ConnectionReducer()
        ) { _, _ in }
        for (width, wraps) in [(CGFloat(390), false), (170, true)] {
            let screen = HostedScreen(RegisteredHostsSection(connection: store).frame(width: width))
            defer { screen.close() }
            let select = try XCTUnwrap(screen.frame("registered-host-select-\(studio.id)"))
            let delete = try XCTUnwrap(screen.frame("registered-host-delete-\(studio.id)"))
            XCTAssertEqual(abs(select.midY - delete.midY) > 20, wraps, "\(width) \(select) \(delete)")
            XCTAssertLessThanOrEqual(select.width, width)
        }
    }

    func testLongComputerNameFitsThePhoneInBothThemes() throws {
        let long = RemoteHostProfile(
            id: "long",
            label: String(repeating: "긴 컴퓨터 이름 ", count: 20),
            baseURL: try XCTUnwrap(URL(string: "https://\(String(repeating: "a", count: 60)).tail.ts.net"))
        )
        let state = ConnectionState(profiles: [try ScreenActionDesk.host("desk"), long], profileActionError: "실패")
        let store = ConnectionStore(initialState: state, reducer: ConnectionReducer()) { _, _ in }
        for scheme in [ColorScheme.light, .dark] {
            let host = NSHostingView(
                rootView: RegisteredHostsSection(connection: store).environment(\.colorScheme, scheme).frame(width: 320)
            )
            XCTAssertEqual(host.fittingSize.width, 320, accuracy: 0.5)
        }
    }
}
#endif
