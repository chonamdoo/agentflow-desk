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
}
