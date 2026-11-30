import AgentFlowDomain
import Foundation
import XCTest

final class PairingRedesignTests: XCTestCase {
    private let goldenHost = "https://macbookpro.tail64535c.ts.net"

    func testSasGoldenVectorMatchesDesktopFormula() {
        XCTAssertEqual(
            PairingSas.verificationCode(
                code: "afp_test_0123456789abcdef",
                host: goldenHost,
                environmentId: "env-test-1",
                scope: "mobile:standard"
            ),
            "9ED — CA4"
        )
    }

    func testSasNormalizesHostScopeAndWhitespace() {
        let expected = "9ED \u{2014} CA4"
        for host in [
            "https://macbookpro.tail64535c.ts.net/",
            "https://macbookpro.tail64535c.ts.net:443",
            "HTTPS://MacBookPro.Tail64535c.TS.NET",
            "  https://macbookpro.tail64535c.ts.net:443/  "
        ] {
            XCTAssertEqual(
                PairingSas.verificationCode(code: " afp_test_0123456789abcdef ", host: host, environmentId: " env-test-1 ", scope: "mobile:standard"),
                expected,
                host
            )
        }
        XCTAssertEqual(
            PairingSas.verificationCode(code: "afp_test_0123456789abcdef", host: goldenHost, environmentId: "env-test-1", scope: "anything-else"),
            expected,
            "an unknown scope hashes as mobile:standard"
        )
        XCTAssertNotEqual(
            PairingSas.verificationCode(code: "afp_test_0123456789abcdef", host: goldenHost, environmentId: "env-test-1", scope: "mobile:readonly"),
            expected
        )
        XCTAssertNotEqual(
            PairingSas.verificationCode(code: "afp_test_0123456789abcdef", host: "\(goldenHost):8443", environmentId: "env-test-1", scope: "mobile:standard"),
            expected,
            "a non-default port is part of the host"
        )
        XCTAssertEqual(PairingSas.normalizedHost("http://127.0.0.1:80/"), "http://127.0.0.1")
        XCTAssertEqual(PairingSas.normalizedHost("http://[::1]:4317"), "http://[::1]:4317")
        XCTAssertEqual(PairingSas.normalizedHost("https://macbookpro.tail64535c.ts.net./"), "https://macbookpro.tail64535c.ts.net.")
        XCTAssertEqual(
            PairingSas.verificationCode(code: "afp_test_0123456789abcdef", host: "https://macbookpro.tail64535c.ts.net.", environmentId: "env-test-1", scope: "mobile:standard"),
            "6CE \u{2014} 283"
        )
        XCTAssertNil(PairingSas.verificationCode(code: nil, host: goldenHost, environmentId: "env", scope: "mobile:standard"))
        XCTAssertNil(PairingSas.verificationCode(code: "   ", host: goldenHost, environmentId: "env", scope: "mobile:standard"))
    }

    func testSasForPayloadUsesQrValues() throws {
        let payload = try PairingUriParser.parse(
            "agentflow://pair?host=https://macbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&version=0.1.0&expiresAt=1893456000000"
        )
        XCTAssertEqual(PairingSas.verificationCode(for: payload), "9ED — CA4")
        let legacy = try PairingUriParser.parse(
            "afdesk-pair://v1?url=https://macbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&scope=mobile:standard"
        )
        XCTAssertEqual(PairingSas.verificationCode(for: legacy), "9ED — CA4")
    }

    func testParserReadsExpiresAtAsEpochMillisOrIso() throws {
        let millis = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&env=e&expiresAt=1893456000000")
        XCTAssertEqual(millis.expiresAt, Date(timeIntervalSince1970: 1_893_456_000))

        let iso = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&env=e&expiresAt=2030-01-01T00:00:00Z")
        XCTAssertEqual(iso.expiresAt, Date(timeIntervalSince1970: 1_893_456_000))

        let isoFractional = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&env=e&expiresAt=2030-01-01T00:00:00.500Z")
        XCTAssertEqual(isoFractional.expiresAt, Date(timeIntervalSince1970: 1_893_456_000.5))

        let garbage = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&env=e&expiresAt=soon")
        XCTAssertNil(garbage.expiresAt)

        let legacy = try PairingUriParser.parse("afdesk-pair://v1?url=https://desk.tail.ts.net&code=afp_1&env=e&scope=mobile:readonly")
        XCTAssertNil(legacy.expiresAt)
        XCTAssertEqual(legacy.scope, .readonly)
    }

    func testParserPrefersTailscaleHostThenUrlThenHostThenLan() throws {
        let tailscaleFirst = try PairingUriParser.parse(
            "agentflow://pair?host=https://other.tail.ts.net&tailscaleHost=https://desk.tail.ts.net&lanHost=http://192.168.1.2:4317&code=afp_1"
        )
        XCTAssertEqual(tailscaleFirst.primaryURL.absoluteString, "https://desk.tail.ts.net")

        let urlBeforeHost = try PairingUriParser.parse(
            "afdesk-pair://v1?url=https://url.tail.ts.net&host=https://host.tail.ts.net&code=afp_1"
        )
        XCTAssertEqual(urlBeforeHost.primaryURL.absoluteString, "https://url.tail.ts.net")

        let lanLast = try PairingUriParser.parse("agentflow://pair?lanHost=http://192.168.1.2:4317&code=afp_1")
        XCTAssertEqual(lanLast.primaryURL.absoluteString, "http://192.168.1.2:4317")
    }

    func testExpiryCopyCountsDownFromServerExpiresAtAndOmitsSecondsWithoutIt() throws {
        let now = Date(timeIntervalSince1970: 1_893_455_955)
        let payload = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&expiresAt=1893456000000")
        XCTAssertEqual(payload.expiryLabelKo(now: now), "QR 유효 시간 45초 남음")
        XCTAssertEqual(payload.expiryLabelKo(now: now.addingTimeInterval(-90)), "QR 유효 시간 2분 15초 남음")
        XCTAssertEqual(payload.expiryLabelKo(now: now.addingTimeInterval(45)), "QR 유효 시간이 지났어요")
        XCTAssertFalse(payload.isExpired(at: now))
        XCTAssertTrue(payload.isExpired(at: now.addingTimeInterval(45)))

        let legacy = try PairingUriParser.parse("afdesk-pair://v1?url=https://desk.tail.ts.net&code=afp_1&env=e")
        XCTAssertEqual(legacy.expiryLabelKo(now: now), "1회용 QR")
        XCTAssertFalse(legacy.isExpired(at: now))
    }

    func testPermissionSummaryIsOneLinePerScope() {
        XCTAssertEqual(MobileScope.standard.permissionSummaryKo, "표준 접근 · 조회·승인")
        XCTAssertEqual(MobileScope.readonly.permissionSummaryKo, "읽기 전용")
    }

    func testClassifierKeepsEachFailureToOneReason() {
        XCTAssertEqual(
            PairingError.classify(DomainError.transportFailure(.hostNotFound, "A server with the specified hostname could not be found."), phase: .environmentProbe),
            PairingError(reason: .hostNotFound, exchangeSent: false)
        )
        XCTAssertEqual(
            PairingError.classify(DomainError.transportFailure(.hostNotFound, "dns"), phase: .exchange),
            PairingError(reason: .hostNotFound, exchangeSent: false)
        )
        XCTAssertEqual(
            PairingError.classify(DomainError.transportFailure(.timedOut, "timed out"), phase: .environmentProbe),
            PairingError(reason: .timedOut, exchangeSent: false)
        )
        XCTAssertEqual(
            PairingError.classify(DomainError.transportFailure(.timedOut, "timed out"), phase: .exchange),
            PairingError(reason: .responseLost, exchangeSent: true)
        )
        XCTAssertEqual(
            PairingError.classify(DomainError.transportFailure(.tlsFailed, "tls"), phase: .exchange),
            PairingError(reason: .tlsFailed, exchangeSent: false)
        )
        XCTAssertEqual(
            PairingError.classify(DomainError.serverRefused(code: "invalid_pair_code", message: "Invalid or expired pairing code."), phase: .exchange),
            PairingError(reason: .codeRejected, exchangeSent: true)
        )
        XCTAssertEqual(
            PairingError.classify(DomainError.serverRefused(code: "tailscale_unavailable", message: "Remote HTTPS Serve manager is unavailable."), phase: .exchange).reason,
            .serverRejected(code: "tailscale_unavailable", message: "Remote HTTPS Serve manager is unavailable.")
        )
        XCTAssertTrue(PairingError(reason: .hostNotFound, exchangeSent: false).canRetrySameQr)
        XCTAssertFalse(PairingError(reason: .hostNotFound, exchangeSent: true).canRetrySameQr)
        XCTAssertFalse(PairingError(reason: .responseLost, exchangeSent: true).canRetrySameQr)
        XCTAssertFalse(PairingError(reason: .codeRejected, exchangeSent: false).canRetrySameQr)
        XCTAssertFalse(PairingError(reason: .ticketExpired, exchangeSent: false).canRetrySameQr)
    }

    func testFailureBeforeExchangeRetriesTheSameQrWithoutRescan() throws {
        let reducer = ConnectionReducer()
        let uri = "agentflow://pair?host=https://desk.tail.ts.net&code=afp_retry_1&env=env-1&expiresAt=1893456000000"
        let connecting = try connectingState(uri: uri)

        let failed = reducer.reduce(state: connecting, intent: .pairingFailed(PairingError(reason: .hostNotFound, exchangeSent: false), attemptId: connecting.pairingAttemptId))
        XCTAssertEqual(failed.state.stage, .failed(.hostNotFound))
        XCTAssertEqual(failed.state.pairingRetry?.confirmation.rawURI, uri)
        XCTAssertNil(failed.state.pendingConfirmation)
        XCTAssertNil(failed.state.errorMessage, "the failure card is the only message on screen")

        let retried = reducer.reduce(state: failed.state, intent: .retryPairing(now: Date(timeIntervalSince1970: 1_893_455_900)))
        XCTAssertEqual(retried.state.stage, .connecting)
        XCTAssertTrue(retried.state.isPairing)
        XCTAssertEqual(retried.effects, [.pairURI(uri, attemptId: retried.state.pairingAttemptId)])
        XCTAssertNil(retried.state.pairingRetry)
    }

    func testFailureAfterExchangeNeverRepostsTheSpentCode() throws {
        let reducer = ConnectionReducer()
        let uri = "agentflow://pair?host=https://desk.tail.ts.net&code=afp_spent_1&env=env-1"
        let connecting = try connectingState(uri: uri)

        for failure in [
            PairingError(reason: .responseLost, exchangeSent: true),
            PairingError(reason: .codeRejected, exchangeSent: true),
            PairingError(reason: .serverRejected(code: "storage_write_failed", message: "disk"), exchangeSent: true)
        ] {
            let failed = reducer.reduce(state: connecting, intent: .pairingFailed(failure, attemptId: connecting.pairingAttemptId))
            XCTAssertEqual(failed.state.stage, .failed(failure.reason))
            XCTAssertNil(failed.state.pairingRetry)
            let retried = reducer.reduce(state: failed.state, intent: .retryPairing(now: Date()))
            XCTAssertTrue(retried.effects.isEmpty, "\(failure.reason) must not re-send the exchange")
            XCTAssertEqual(retried.state.stage, .failed(failure.reason))
        }
    }

    func testRetryAfterQrExpiryShowsTicketExpiredInsteadOfPosting() throws {
        let reducer = ConnectionReducer()
        let uri = "agentflow://pair?host=https://desk.tail.ts.net&code=afp_late_1&env=env-1&expiresAt=1893456000000"
        let connecting = try connectingState(uri: uri)
        let failed = reducer.reduce(
            state: connecting,
            intent: .pairingFailed(PairingError(reason: .timedOut, exchangeSent: false), attemptId: connecting.pairingAttemptId)
        )
        XCTAssertNotNil(failed.state.pairingRetry)
        let retried = reducer.reduce(state: failed.state, intent: .retryPairing(now: Date(timeIntervalSince1970: 1_893_456_001)))
        XCTAssertEqual(retried.state.stage, .failed(.ticketExpired))
        XCTAssertTrue(retried.effects.isEmpty)
        XCTAssertNil(retried.state.pairingRetry)
    }

    func testDnsFailureDuringHostCheckStopsEarlyAndRetryRechecksTheHost() throws {
        let reducer = ConnectionReducer()
        let uri = "agentflow://pair?host=https://desk.tail.ts.net&code=afp_dns_1&env=env-1"
        let payload = try PairingUriParser.parse(uri)
        let scanned = ConnectionState(
            pendingConfirmation: PendingPairingConfirmation(rawURI: uri, payload: payload, existingProfile: nil),
            stage: .scanned
        )
        let hostCheck = reducer.reduce(state: scanned, intent: .confirmPendingPairing).state

        let failed = reducer.reduce(
            state: hostCheck,
            intent: .hostEnvironmentFailed(PairingError(reason: .hostNotFound, exchangeSent: false), attemptId: hostCheck.pairingAttemptId)
        )
        XCTAssertEqual(failed.state.stage, .failed(.hostNotFound))
        XCTAssertEqual(failed.state.pairingRetry, .recheckHost(PendingPairingConfirmation(rawURI: uri, payload: payload, existingProfile: nil)))

        let retried = reducer.reduce(state: failed.state, intent: .retryPairing(now: Date()))
        XCTAssertEqual(retried.state.stage, .hostCheck)
        XCTAssertEqual(retried.state.hostEnvironment, .loading)
        XCTAssertEqual(retried.effects, [.fetchHostEnvironment(payload.primaryURL, attemptId: retried.state.pairingAttemptId)])

        let oldServer = reducer.reduce(
            state: hostCheck,
            intent: .hostEnvironmentFailed(PairingError(reason: .serverRejected(code: "http_404", message: "not found"), exchangeSent: false), attemptId: hostCheck.pairingAttemptId)
        )
        XCTAssertEqual(oldServer.state.stage, .hostCheck, "a host that answered keeps the flow going")
        XCTAssertNil(oldServer.state.pairingRetry)
    }

    func testManualAfpSkipsSasConfirmationWhileFullQrKeepsIt() throws {
        let reducer = ConnectionReducer()
        let manualUri = try PairingUriParser.buildManualPairingURI(host: goldenHost, credential: "afp_manual_1")
        let manualPayload = try PairingUriParser.parse(manualUri)
        XCTAssertNil(PairingVerification.comparison(for: manualPayload))

        let started = reducer.reduce(state: ConnectionState(), intent: .startManualPairing(host: goldenHost, credential: "afp_manual_1"))
        XCTAssertEqual(started.state.stage, .hostCheck)
        XCTAssertEqual(started.state.hostEnvironment, .loading)
        XCTAssertEqual(started.effects, [.fetchHostEnvironment(manualPayload.primaryURL, attemptId: started.state.pairingAttemptId)])
        let stagedPayload = try XCTUnwrap(started.state.pendingConfirmation?.payload)
        XCTAssertNil(PairingVerification.comparison(for: stagedPayload))

        let envLoaded = reducer.reduce(
            state: started.state,
            intent: .hostEnvironmentLoaded(HostEnvironment(environmentId: "env-real", serverVersion: "0.7.10", afVersion: "1.97.0"), attemptId: started.state.pairingAttemptId)
        )
        XCTAssertEqual(envLoaded.state.stage, .hostCheck)

        let hostConfirmed = reducer.reduce(state: envLoaded.state, intent: .hostCodeMatches)
        XCTAssertEqual(hostConfirmed.state.stage, .qrSummary)
        let summaryConfirmed = reducer.reduce(state: hostConfirmed.state, intent: .qrSummaryConfirmed)
        XCTAssertEqual(summaryConfirmed.state.stage, .scope)
        let scopeAccepted = reducer.reduce(state: summaryConfirmed.state, intent: .scopeAccepted)
        XCTAssertEqual(scopeAccepted.state.stage, .permissions)

        let biometricDone = reducer.reduce(state: scopeAccepted.state, intent: .biometricRegistration(true))
        XCTAssertTrue(biometricDone.state.biometricRegistered)
        let finished = reducer.reduce(state: biometricDone.state, intent: .finishPairing)
        XCTAssertEqual(finished.state.stage, .connecting)
        XCTAssertTrue(finished.state.isPairing)
        XCTAssertEqual(finished.effects, [.pairURI(manualUri, attemptId: finished.state.pairingAttemptId)])

        let failed = reducer.reduce(state: finished.state, intent: .pairingFailed(PairingError(reason: .hostNotFound, exchangeSent: false), attemptId: finished.state.pairingAttemptId))
        XCTAssertNotNil(failed.state.pairingRetry)
        let retried = reducer.reduce(state: failed.state, intent: .retryPairing(now: Date()))
        XCTAssertEqual(retried.state.stage, .connecting)
        XCTAssertEqual(retried.effects, [.pairURI(manualUri, attemptId: retried.state.pairingAttemptId)])

        let fullUri = "agentflow://pair?host=\(goldenHost)&code=afp_test_0123456789abcdef&env=env-test-1&scope=mobile:standard"
        let scanned = reducer.reduce(state: ConnectionState(), intent: .submitPairingURI(fullUri))
        let hostCheck = reducer.reduce(state: scanned.state, intent: .confirmPendingPairing)
        XCTAssertEqual(hostCheck.state.stage, .hostCheck)
        let pending = try XCTUnwrap(hostCheck.state.pendingConfirmation)
        XCTAssertEqual(PairingVerification.comparison(for: pending.payload), "9ED \u{2014} CA4")
    }

    func testManualCdsTokenConnectsDirectlyWithoutHostCheckOrFaceId() throws {
        let reducer = ConnectionReducer()
        let cdsUri = try PairingUriParser.buildManualPairingURI(host: goldenHost, credential: "cds_direct_1")
        let started = reducer.reduce(state: ConnectionState(), intent: .startManualPairing(host: goldenHost, credential: "cds_direct_1"))
        XCTAssertEqual(started.state.stage, .connecting)
        XCTAssertTrue(started.state.isPairing)
        XCTAssertEqual(started.effects, [.pairURI(cdsUri, attemptId: started.state.pairingAttemptId)])
    }

    func testHostCheckBlocksAdvanceWhileLoadingAndStalePairingSucceededCannotOverwriteMismatch() throws {
        let reducer = ConnectionReducer()
        let fullUri = "agentflow://pair?host=\(goldenHost)&code=afp_qr_1&env=env-qr"
        let scanned = reducer.reduce(state: ConnectionState(), intent: .submitPairingURI(fullUri)).state
        let hostCheck = reducer.reduce(state: scanned, intent: .confirmPendingPairing).state
        let initialAttempt = hostCheck.pairingAttemptId
        XCTAssertEqual(hostCheck.hostEnvironment, .loading)

        let blocked = reducer.reduce(state: hostCheck, intent: .hostCodeMatches)
        XCTAssertEqual(blocked.state.stage, .hostCheck, "payload with environmentId must wait for probe before advancing")
        XCTAssertTrue(blocked.effects.isEmpty)

        let mismatched = reducer.reduce(
            state: hostCheck,
            intent: .hostEnvironmentLoaded(HostEnvironment(environmentId: "env-other-mac", serverVersion: "0.7.10", afVersion: nil), attemptId: initialAttempt)
        )
        XCTAssertEqual(mismatched.state.stage, .failed(.environmentMismatch))
        XCTAssertNil(mismatched.state.pendingConfirmation)
        XCTAssertNil(mismatched.state.pairingRetry)
        XCTAssertTrue(mismatched.effects.isEmpty)

        let staleProfile = RemoteHostProfile(id: goldenHost, label: "Desk", baseURL: try XCTUnwrap(URL(string: goldenHost)))
        let staleSuccess = reducer.reduce(state: mismatched.state, intent: .pairingSucceeded(staleProfile, attemptId: initialAttempt))
        XCTAssertEqual(staleSuccess.state.stage, .failed(.environmentMismatch))
        XCTAssertTrue(staleSuccess.state.profiles.isEmpty)

        let staleFailure = reducer.reduce(
            state: mismatched.state,
            intent: .pairingFailed(PairingError(reason: .timedOut, exchangeSent: false), attemptId: initialAttempt)
        )
        XCTAssertEqual(staleFailure.state.stage, .failed(.environmentMismatch))

        let cannotProceed = reducer.reduce(state: mismatched.state, intent: .hostCodeMatches)
        XCTAssertEqual(cannotProceed.state.stage, .failed(.environmentMismatch))
        XCTAssertTrue(cannotProceed.effects.isEmpty)
    }

    func testStaleProbeCompletionFromPreviousAttemptIsIgnored() throws {
        let reducer = ConnectionReducer()
        let uri1 = "agentflow://pair?host=https://one.tail.ts.net&code=afp_1&env=env-1"
        let uri2 = "agentflow://pair?host=https://two.tail.ts.net&code=afp_2&env=env-2"

        let scan1 = reducer.reduce(state: ConnectionState(), intent: .submitPairingURI(uri1)).state
        let check1 = reducer.reduce(state: scan1, intent: .confirmPendingPairing).state
        let attempt1 = check1.pairingAttemptId

        let scan2 = reducer.reduce(state: check1, intent: .submitPairingURI(uri2)).state
        let check2 = reducer.reduce(state: scan2, intent: .confirmPendingPairing).state
        let attempt2 = check2.pairingAttemptId
        XCTAssertNotEqual(attempt1, attempt2)

        let staleFailure = reducer.reduce(
            state: check2,
            intent: .hostEnvironmentFailed(PairingError(reason: .hostNotFound, exchangeSent: false), attemptId: attempt1)
        )
        XCTAssertEqual(staleFailure.state.stage, .hostCheck)
        XCTAssertEqual(staleFailure.state.hostEnvironment, .loading)
        XCTAssertEqual(staleFailure.state.pendingConfirmation?.rawURI, uri2)

        let staleLoaded = reducer.reduce(
            state: staleFailure.state,
            intent: .hostEnvironmentLoaded(HostEnvironment(environmentId: "env-1", serverVersion: nil, afVersion: nil), attemptId: attempt1)
        )
        XCTAssertEqual(staleLoaded.state.hostEnvironment, .loading)

        let freshEnv = HostEnvironment(environmentId: "env-2", serverVersion: "0.7.10", afVersion: "1.97.0")
        let freshLoaded = reducer.reduce(
            state: staleLoaded.state,
            intent: .hostEnvironmentLoaded(freshEnv, attemptId: attempt2)
        )
        XCTAssertEqual(freshLoaded.state.hostEnvironment, .loaded(freshEnv))
    }

    func testCodeMismatchIsTerminalAndOffersNoRetry() throws {
        let reducer = ConnectionReducer()
        let uri = "agentflow://pair?host=https://desk.tail.ts.net&code=afp_mm_1&env=env-1"
        let payload = try PairingUriParser.parse(uri)
        let hostCheck = ConnectionState(
            pendingConfirmation: PendingPairingConfirmation(rawURI: uri, payload: payload, existingProfile: nil),
            stage: .hostCheck
        )
        let mismatch = reducer.reduce(state: hostCheck, intent: .hostCodeMismatch)
        XCTAssertEqual(mismatch.state.stage, .failed(.codeMismatch))
        XCTAssertNil(mismatch.state.pairingRetry)
    }

    private func connectingState(uri: String) throws -> ConnectionState {
        let payload = try PairingUriParser.parse(uri)
        return ConnectionState(
            isPairing: true,
            pendingConfirmation: PendingPairingConfirmation(rawURI: uri, payload: payload, existingProfile: nil),
            stage: .connecting
        )
    }
}
