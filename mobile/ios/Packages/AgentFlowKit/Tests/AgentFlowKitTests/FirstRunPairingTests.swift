import AgentFlowDomain
import AgentFlowFeatures
import Foundation
import XCTest

final class FirstRunPairingTests: XCTestCase {
    private func makeDefaults() -> (UserDefaults, String) {
        let suiteName = "FirstRunPairingTests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        return (defaults, suiteName)
    }

    func testPolicyAutoPresentsOnlyForLoadedUnregisteredUnskippedDeviceWithoutDeepLink() {
        XCTAssertTrue(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles: true,
                profilesIsEmpty: true,
                hasActiveProfile: false,
                hasEverRegistered: false,
                hasSkippedFirstRun: false,
                hasEvaluatedThisLaunch: false,
                hasPendingDeepLink: false,
                isPairingPresented: false
            )
        )
        XCTAssertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles: false,
                profilesIsEmpty: true,
                hasActiveProfile: false,
                hasEverRegistered: false,
                hasSkippedFirstRun: false,
                hasEvaluatedThisLaunch: false,
                hasPendingDeepLink: false,
                isPairingPresented: false
            )
        )
        XCTAssertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles: true,
                profilesIsEmpty: false,
                hasActiveProfile: false,
                hasEverRegistered: false,
                hasSkippedFirstRun: false,
                hasEvaluatedThisLaunch: false,
                hasPendingDeepLink: false,
                isPairingPresented: false
            )
        )
        XCTAssertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles: true,
                profilesIsEmpty: true,
                hasActiveProfile: false,
                hasEverRegistered: true,
                hasSkippedFirstRun: false,
                hasEvaluatedThisLaunch: false,
                hasPendingDeepLink: false,
                isPairingPresented: false
            )
        )
        XCTAssertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles: true,
                profilesIsEmpty: true,
                hasActiveProfile: false,
                hasEverRegistered: false,
                hasSkippedFirstRun: true,
                hasEvaluatedThisLaunch: false,
                hasPendingDeepLink: false,
                isPairingPresented: false
            )
        )
        XCTAssertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles: true,
                profilesIsEmpty: true,
                hasActiveProfile: false,
                hasEverRegistered: false,
                hasSkippedFirstRun: false,
                hasEvaluatedThisLaunch: true,
                hasPendingDeepLink: false,
                isPairingPresented: false
            )
        )
        XCTAssertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles: true,
                profilesIsEmpty: true,
                hasActiveProfile: false,
                hasEverRegistered: false,
                hasSkippedFirstRun: false,
                hasEvaluatedThisLaunch: false,
                hasPendingDeepLink: true,
                isPairingPresented: false
            )
        )
        XCTAssertFalse(
            FirstRunPairingPolicy.shouldAutoPresent(
                hasLoadedProfiles: true,
                profilesIsEmpty: true,
                hasActiveProfile: false,
                hasEverRegistered: false,
                hasSkippedFirstRun: false,
                hasEvaluatedThisLaunch: false,
                hasPendingDeepLink: false,
                isPairingPresented: true
            )
        )
    }

    @MainActor
    func testRouterPersistsSkipAndRegisteredAcrossRelaunches() {
        let (defaults, suiteName) = makeDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        var unloaded = ConnectionState()
        unloaded.hasLoadedProfiles = false
        let firstRouter = AppRouter(lastSessionDefaults: defaults)
        XCTAssertFalse(firstRouter.evaluateFirstRunPairing(connection: unloaded))
        XCTAssertFalse(firstRouter.isPairingPresented)

        var emptyLoaded = ConnectionState()
        emptyLoaded.hasLoadedProfiles = true
        XCTAssertTrue(firstRouter.evaluateFirstRunPairing(connection: emptyLoaded))
        XCTAssertTrue(firstRouter.isPairingPresented)
        XCTAssertTrue(firstRouter.isFirstRunPairingActive)

        firstRouter.skipFirstRunPairing()
        XCTAssertFalse(firstRouter.isPairingPresented)
        XCTAssertFalse(firstRouter.isFirstRunPairingActive)
        XCTAssertTrue(firstRouter.hasSkippedFirstRunPairing)

        let secondRouter = AppRouter(lastSessionDefaults: defaults)
        XCTAssertFalse(secondRouter.evaluateFirstRunPairing(connection: emptyLoaded))
        XCTAssertFalse(secondRouter.isPairingPresented)

        secondRouter.isPairingPresented = true
        XCTAssertTrue(secondRouter.isPairingPresented)
        XCTAssertFalse(secondRouter.isFirstRunPairingActive)
    }

    @MainActor
    func testExistingRegisteredUserEvenWhenDisconnectedNeverTriggersFirstRun() throws {
        let (defaults, suiteName) = makeDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let profile = RemoteHostProfile(
            id: "mac-1",
            label: "Studio Mac",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        var registered = ConnectionState(profiles: [profile], activeProfileId: profile.id)
        registered.hasLoadedProfiles = true
        let router = AppRouter(lastSessionDefaults: defaults)
        XCTAssertFalse(router.evaluateFirstRunPairing(connection: registered))
        XCTAssertTrue(router.hasEverRegisteredMac)

        var disconnectedEmpty = ConnectionState()
        disconnectedEmpty.hasLoadedProfiles = true
        let relaunched = AppRouter(lastSessionDefaults: defaults)
        XCTAssertFalse(relaunched.evaluateFirstRunPairing(connection: disconnectedEmpty))
        XCTAssertFalse(relaunched.isPairingPresented)
    }

    @MainActor
    func testDeepLinkSuppressesAutoFirstRunPairing() throws {
        let (defaults, suiteName) = makeDefaults()
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let router = AppRouter(lastSessionDefaults: defaults)
        router.handleDeepLink(try XCTUnwrap(URL(string: "agentflow://approval?approvalId=apr-1")))
        var emptyLoaded = ConnectionState()
        emptyLoaded.hasLoadedProfiles = true
        XCTAssertFalse(router.evaluateFirstRunPairing(connection: emptyLoaded))
        XCTAssertFalse(router.isPairingPresented)
    }

    func testPairingParseErrorDescriptionsAreLocalizedInKorean() {
        let cases: [PairingParseError] = [
            .invalidURI,
            .unsupportedScheme("https"),
            .missingHost,
            .invalidHostURL("bad"),
            .externalHostNotAllowed("example.com"),
            .insecureSchemeRequiredHTTPS("http://desk.tail.ts.net"),
            .invalidEndpointComponents("https://user@desk.tail.ts.net"),
            .invalidAgUiTemplate("/bad"),
            .missingCredential
        ]
        for error in cases {
            let message = error.errorDescription ?? ""
            XCTAssertFalse(message.isEmpty)
            XCTAssertTrue(
                message.unicodeScalars.contains { (0xAC00...0xD7A3).contains($0.value) },
                "expected Korean error message for \(error), got: \(message)"
            )
        }
    }

    func testClearPairingErrorPreservesTypedInput() {
        let reducer = ConnectionReducer()
        let failed = reducer.reduce(
            state: ConnectionState(pairingInput: "agentflow://pair?bad"),
            intent: .submitPairingURI("not-a-uri")
        ).state
        XCTAssertNotNil(failed.errorMessage)
        XCTAssertEqual(failed.pairingInput, "agentflow://pair?bad")

        let cleared = reducer.reduce(state: failed, intent: .clearPairingError).state
        XCTAssertNil(cleared.errorMessage)
        XCTAssertEqual(cleared.pairingInput, "agentflow://pair?bad")

        let edited = reducer.reduce(state: failed, intent: .updatePairingInput("agentflow://pair?host=127.0.0.1")).state
        XCTAssertNil(edited.errorMessage)
        XCTAssertEqual(edited.pairingInput, "agentflow://pair?host=127.0.0.1")
    }
}
