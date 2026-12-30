import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class FirstRunPairingTests: XCTestCase {
    private func makeDefaults() -> (UserDefaults, String) {
        let suiteName = "FirstRunPairingTests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        return (defaults, suiteName)
    }

    func testPolicyTableMatchesFirstRunConditions() {
        let cases: [(Bool, Bool, Bool, Bool, Bool, Bool, Bool, Bool, Bool)] = [
            (true, true, false, false, false, false, false, false, true),
            (false, true, false, false, false, false, false, false, false),
            (true, false, false, false, false, false, false, false, false),
            (true, true, true, false, false, false, false, false, false),
            (true, true, false, true, false, false, false, false, false),
            (true, true, false, false, true, false, false, false, false),
            (true, true, false, false, false, true, false, false, false),
            (true, true, false, false, false, false, true, false, false),
            (true, true, false, false, false, false, false, true, false),
        ]
        for (loaded, empty, active, registered, skipped, evaluated, deepLink, presented, expected) in cases {
            XCTAssertEqual(
                FirstRunPairingPolicy.shouldAutoPresent(
                    hasLoadedProfiles: loaded,
                    profilesIsEmpty: empty,
                    hasActiveProfile: active,
                    hasEverRegistered: registered,
                    hasSkippedFirstRun: skipped,
                    hasEvaluatedThisLaunch: evaluated,
                    hasPendingDeepLink: deepLink,
                    isPairingPresented: presented
                ),
                expected
            )
        }
    }

    @MainActor
    func testRouterPersistsSkipAndRegisteredAndHandlesInterruptions() throws {
        let (defaults, suiteName) = makeDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        var unloaded = ConnectionState()
        unloaded.hasLoadedProfiles = false
        let router = AppRouter(lastSessionDefaults: defaults)
        XCTAssertFalse(router.evaluateFirstRunPairing(connection: unloaded))

        var emptyLoaded = ConnectionState()
        emptyLoaded.hasLoadedProfiles = true
        XCTAssertTrue(router.evaluateFirstRunPairing(connection: emptyLoaded))
        XCTAssertTrue(router.isPairingPresented)
        XCTAssertTrue(router.isFirstRunPairingActive)

        router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://pair?bad")))
        XCTAssertTrue(router.isFirstRunPairingActive)

        router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://unknown")))
        XCTAssertFalse(router.isPairingPresented)
        XCTAssertFalse(router.isFirstRunPairingActive)
        XCTAssertTrue(router.hasSkippedFirstRunPairing)
        XCTAssertEqual(router.linkNotice, "링크 주소가 올바르지 않아 화면을 열지 않았습니다.")

        let relaunched = AppRouter(lastSessionDefaults: defaults)
        XCTAssertFalse(relaunched.evaluateFirstRunPairing(connection: emptyLoaded))
        relaunched.isPairingPresented = true
        XCTAssertFalse(relaunched.isFirstRunPairingActive)
    }

    @MainActor
    func testExistingRegisteredUserAndQaAndSheetRefusalDoNotTriggerFirstRun() throws {
        let (registeredDefaults, registeredSuite) = makeDefaults()
        defer { registeredDefaults.removePersistentDomain(forName: registeredSuite) }

        let profile = RemoteHostProfile(
            id: "mac-1",
            label: "Studio Mac",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        var registered = ConnectionState(profiles: [profile], activeProfileId: profile.id)
        registered.hasLoadedProfiles = true
        let regRouter = AppRouter(lastSessionDefaults: registeredDefaults)
        XCTAssertFalse(regRouter.evaluateFirstRunPairing(connection: registered))
        XCTAssertTrue(regRouter.hasEverRegisteredMac)

        var emptyLoaded = ConnectionState()
        emptyLoaded.hasLoadedProfiles = true
        XCTAssertFalse(AppRouter(lastSessionDefaults: registeredDefaults).evaluateFirstRunPairing(connection: emptyLoaded))

        let (qaDefaults, qaSuite) = makeDefaults()
        defer { qaDefaults.removePersistentDomain(forName: qaSuite) }
        let qaRouter = AppRouter(lastSessionDefaults: qaDefaults)
        qaRouter.openQaAnchor(QaResumeAnchor(afRun: "run-1", requestId: "req-1"))
        XCTAssertFalse(qaRouter.evaluateFirstRunPairing(connection: emptyLoaded))
        XCTAssertFalse(qaRouter.isPairingPresented)

        let (blockedDefaults, blockedSuite) = makeDefaults()
        defer { blockedDefaults.removePersistentDomain(forName: blockedSuite) }
        let blockedRouter = AppRouter(lastSessionDefaults: blockedDefaults)
        XCTAssertTrue(blockedRouter.sheetCoordinator.presentSheet(id: "other-sheet"))
        XCTAssertFalse(blockedRouter.evaluateFirstRunPairing(connection: emptyLoaded))
        XCTAssertFalse(blockedRouter.isPairingPresented)
        XCTAssertFalse(blockedRouter.isFirstRunPairingActive)
    }

    func testInvalidDeepLinkFromHostCheckResetsStageAndCameraStatusOnlyDoesNotRequest() async {
        let reducer = ConnectionReducer()
        let payload = try! PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_123")
        let pending = PendingPairingConfirmation(rawURI: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_123", payload: payload, existingProfile: nil)
        let inHostCheck = ConnectionState(pendingConfirmation: pending, stage: .hostCheck, hostEnvironment: .loading)

        let failed = reducer.reduce(state: inHostCheck, intent: .receiveDeepLinkURI("bad://link")).state
        XCTAssertEqual(failed.stage, .idle)
        XCTAssertNil(failed.pendingConfirmation)
        XCTAssertEqual(failed.hostEnvironment, .idle)
        XCTAssertEqual(failed.pairingInput, "bad://link")
        XCTAssertEqual(failed.errorMessage, "지원하지 않는 연결 주소 방식입니다: bad.")

        let cleared = reducer.reduce(state: failed, intent: .clearPairingError).state
        XCTAssertNil(cleared.errorMessage)
        XCTAssertEqual(cleared.pairingInput, "bad://link")

        let status = await MainActor.run {
            PairingCameraAccess.resolveStatusOnly(status: .notDetermined, hasCamera: { true })
        }
        XCTAssertEqual(status, .notDetermined)
    }

    func testPairingParseErrorExactKoreanCopy() {
        XCTAssertEqual(PairingParseError.invalidURI.errorDescription, "연결 주소 형식이 올바르지 않습니다.")
        XCTAssertEqual(PairingParseError.missingHost.errorDescription, "연결 주소에 호스트가 없습니다.")
        XCTAssertEqual(PairingParseError.missingCredential.errorDescription, "연결 코드 또는 세션 토큰이 없습니다.")
    }

    @MainActor
    func testInvalidNonPairingDeepLinkPreservesInFlightPairingAndPairingLinkResetsSheet() throws {
        let (defaults, suiteName) = makeDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let router = AppRouter(lastSessionDefaults: defaults)
        router.isPairingPresented = true
        router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://unknown")), currentPairingStage: .permissions)
        XCTAssertTrue(router.isPairingPresented)
        XCTAssertNotNil(router.linkNotice)

        let (resetDefaults, resetSuite) = makeDefaults()
        defer { resetDefaults.removePersistentDomain(forName: resetSuite) }
        let resetRouter = AppRouter(lastSessionDefaults: resetDefaults)
        resetRouter.isUsagePresented = true
        XCTAssertTrue(resetRouter.isUsagePresented)
        let beforeEpoch = resetRouter.linkNavigationEpoch
        let pairURL = try XCTUnwrap(URL(string: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_1"))
        resetRouter.handleDeepLink(pairURL)
        XCTAssertFalse(resetRouter.isUsagePresented)
        XCTAssertEqual(resetRouter.sheetCoordinator.activeSheetId, "pairing")
        XCTAssertEqual(resetRouter.linkNavigationEpoch, beforeEpoch + 1)
        XCTAssertTrue(resetRouter.isPairingPresented)
        XCTAssertEqual(resetRouter.pendingDeepLinkURI, pairURL.absoluteString)

        for stage in [PairingStage.hostCheck, .permissions, .connecting] {
            let (inFlightDefaults, inFlightSuite) = makeDefaults()
            defer { inFlightDefaults.removePersistentDomain(forName: inFlightSuite) }
            let inFlightRouter = AppRouter(lastSessionDefaults: inFlightDefaults)
            var inFlight = ConnectionState(stage: stage)
            inFlight.hasLoadedProfiles = true
            XCTAssertTrue(inFlightRouter.evaluateFirstRunPairing(connection: inFlight))
            inFlightRouter.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://bot?botId=x")), currentPairingStage: stage)
            inFlightRouter.openPendingAppLink(connection: inFlight, bots: [], projects: [])
            XCTAssertTrue(inFlightRouter.isPairingPresented)
            XCTAssertTrue(inFlightRouter.isFirstRunPairingActive)
            XCTAssertFalse(inFlightRouter.hasSkippedFirstRunPairing)
            XCTAssertNotNil(inFlightRouter.pendingAppLink)
            XCTAssertNil(inFlightRouter.linkNotice)

            let profile = RemoteHostProfile(
                id: "mac-1",
                label: "Studio Mac",
                baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
            )
            let registered = ConnectionState(profiles: [profile], activeProfileId: profile.id, stage: .connected)
            inFlightRouter.openPendingAppLink(connection: registered, bots: [], projects: [])
            XCTAssertTrue(inFlightRouter.isPairingPresented)
            XCTAssertNotNil(inFlightRouter.pendingAppLink)
            inFlightRouter.isPairingPresented = false
            inFlightRouter.openPendingAppLink(connection: registered, bots: [], projects: [])
            XCTAssertNil(inFlightRouter.pendingAppLink)
            XCTAssertEqual(inFlightRouter.homePath.last, .botThread(botId: "x", botName: "봇 대화", runId: nil))
        }

        let (unregDefaults, unregSuite) = makeDefaults()
        defer { unregDefaults.removePersistentDomain(forName: unregSuite) }
        let unregRouter = AppRouter(lastSessionDefaults: unregDefaults)
        var emptyLoaded = ConnectionState()
        emptyLoaded.hasLoadedProfiles = true
        XCTAssertTrue(unregRouter.evaluateFirstRunPairing(connection: emptyLoaded))
        unregRouter.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://bot?botId=x")))
        unregRouter.openPendingAppLink(connection: emptyLoaded, bots: [], projects: [])
        XCTAssertFalse(unregRouter.isPairingPresented)
        XCTAssertTrue(unregRouter.hasSkippedFirstRunPairing)
        XCTAssertEqual(unregRouter.linkNotice, "연결된 컴퓨터가 없습니다. 컴퓨터를 연결하면 이 링크를 엽니다.")
    }

    #if os(macOS)
    @MainActor
    func testConsecutiveInvalidDeepLinksKeepErrorAndCancelledLinkDoesNotHijackManualError() {
        let store = MviStore<ConnectionState, ConnectionIntent, ConnectionEffect>(
            initialState: ConnectionState(),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let screen = RenderedScreen(
            PairingFlowView(
                connection: store,
                onRegisterBiometrics: {},
                onRequestNotifications: {},
                onClose: {}
            )
        )
        defer { screen.close() }

        store.send(.receiveDeepLinkURI("bad1://x"))
        screen.settle()
        XCTAssertTrue(screen.shows("지원하지 않는 연결 주소 방식입니다: bad1."))
        XCTAssertTrue(screen.shows("bad1://x"))

        store.send(.receiveDeepLinkURI("bad2://y"))
        screen.settle()
        XCTAssertTrue(screen.shows("지원하지 않는 연결 주소 방식입니다: bad2."))
        XCTAssertTrue(screen.shows("bad2://y"))
        XCTAssertEqual(store.state.deepLinkRevision, 2)

        store.send(.cancelPendingPairing)
        XCTAssertEqual(store.state.pairingInput, "")
        let beforeManualErrorRev = store.state.deepLinkRevision
        store.send(.startManualPairing(host: "https://evil.example", credential: "afp_1"))
        screen.settle()
        XCTAssertTrue(screen.shows("외부 공개 주소로는 연결할 수 없습니다: evil.example."))
        XCTAssertEqual(store.state.deepLinkRevision, beforeManualErrorRev)
    }
    #endif
}
