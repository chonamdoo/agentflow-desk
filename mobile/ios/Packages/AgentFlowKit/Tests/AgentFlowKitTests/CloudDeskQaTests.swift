import AgentFlowData
import AgentFlowDomain
import CryptoKit
import Foundation
import XCTest
@testable import AgentFlowFeatures

private final class MockQaURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?
    nonisolated(unsafe) private static var capturedRequests: [URLRequest] = []

    static func configure(_ block: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        handler = block
        capturedRequests = []
        lock.unlock()
    }

    static func recordedRequests() -> [URLRequest] {
        lock.lock()
        defer { lock.unlock() }
        return capturedRequests
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        Self.capturedRequests.append(request)
        let activeHandler = Self.handler
        Self.lock.unlock()

        guard let activeHandler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        do {
            let (response, data) = try activeHandler(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

private final class InMemoryQaTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        tokens[key] = token
        lock.unlock()
    }

    func loadToken(forKey key: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return tokens[key]
    }

    func deleteToken(forKey key: String) {
        lock.lock()
        tokens.removeValue(forKey: key)
        lock.unlock()
    }
}

final class CloudDeskQaTests: XCTestCase {
    private let validSha = String(repeating: "a", count: 64)
    private let validSha2 = String(repeating: "b", count: 64)

    private func makeAttempt(
        requestId: String = "req-1",
        platform: QaPlatform,
        attempt: Int = 1,
        state: QaJobState,
        cause: QaJobCause = .initial,
        cancelRequestedAt: Date? = nil,
        verdict: QaVerdict? = nil,
        code: String? = nil,
        failedStep: String? = nil,
        artifacts: [QaArtifact] = []
    ) -> QaAttempt {
        let result: QaJobResult? = verdict.map { v in
            QaJobResult(
                status: v,
                code: code,
                builtCommitSha: "7c1e4d9",
                artifactSha256: validSha,
                installedSha256: validSha,
                appQaRunId: "dq-\(requestId)-\(platform.rawValue)-\(attempt)",
                deviceId: platform == .android ? "pixel7_api34_afqa" : "iPhone16-afqa",
                deviceName: platform == .android ? "Pixel 7 AVD" : "iPhone 16 Sim",
                osVersion: platform == .android ? "Android 14" : "iOS 18.2",
                requiredTestIds: ["smoke.launch"],
                tests: [QaTestResult(id: "smoke.launch", status: v)],
                failedStep: failedStep,
                resultSha256: validSha2
            )
        }
        return QaAttempt(
            requestId: requestId,
            platform: platform,
            attempt: attempt,
            state: state,
            cause: cause,
            cancelRequestedAt: cancelRequestedAt,
            result: result,
            artifacts: artifacts
        )
    }

    private func makeRequest(
        requestId: String = "req-1",
        afRun: String = "run_91c4",
        requiredPlatforms: [QaPlatform] = [.android, .ios],
        state: QaRequestState = .approved,
        attempts: [QaAttempt] = []
    ) -> QaRequest {
        QaRequest(
            requestId: requestId,
            projectId: "proj-1",
            afRun: afRun,
            cardKey: "card:142",
            afRequestId: "afr-1",
            commitSha: "7c1e4d9",
            suiteId: "af-mobile-smoke",
            suiteVersion: "v4",
            requiredPlatforms: requiredPlatforms,
            payloadSha256: validSha,
            state: state,
            approvedBy: state == .draft ? nil : "mobile_owner",
            approvedAt: state == .draft ? nil : Date(timeIntervalSince1970: 1_764_115_200),
            attempts: attempts
        )
    }

    // MARK: - 1. Overall verdict aggregation (§8.8)

    func testQaOverallVerdictRequiresAllRequiredPlatformsLatestAttemptToPass() {
        let androidPass = makeAttempt(platform: .android, attempt: 1, state: .reported, verdict: .pass)
        let iosPass = makeAttempt(platform: .ios, attempt: 1, state: .reported, verdict: .pass)
        let iosBlocked = makeAttempt(platform: .ios, attempt: 1, state: .reported, verdict: .blocked, code: "device_unavailable")
        let iosFail = makeAttempt(platform: .ios, attempt: 1, state: .reported, verdict: .fail, failedStep: "pairing.reconnect")
        let iosUnknown = makeAttempt(platform: .ios, attempt: 1, state: .unknown, verdict: nil)
        let iosQueued = makeAttempt(platform: .ios, attempt: 1, state: .queued, verdict: nil)

        XCTAssertEqual(makeRequest(attempts: [androidPass, iosPass]).overallVerdict, .pass)
        XCTAssertEqual(makeRequest(attempts: [androidPass, iosBlocked]).overallVerdict, .blocked)
        XCTAssertEqual(makeRequest(attempts: [androidPass, iosUnknown]).overallVerdict, .unknown)
        XCTAssertEqual(makeRequest(attempts: [androidPass, iosQueued]).overallVerdict, .queued)
        XCTAssertEqual(makeRequest(attempts: [androidPass]).overallVerdict, .queued)
        XCTAssertEqual(makeRequest(attempts: [androidPass, iosFail]).overallVerdict, .fail)

        let androidBlocked = makeAttempt(platform: .android, attempt: 1, state: .reported, verdict: .blocked)
        XCTAssertEqual(makeRequest(attempts: [androidBlocked, iosFail]).overallVerdict, .fail)
        XCTAssertEqual(makeRequest(attempts: [androidBlocked, iosUnknown]).overallVerdict, .blocked)
        XCTAssertEqual(makeRequest(attempts: [iosQueued, makeAttempt(platform: .android, attempt: 1, state: .unknown)]).overallVerdict, .unknown)

        let androidFailOld = makeAttempt(platform: .android, attempt: 1, state: .reported, verdict: .fail)
        let androidPassNew = makeAttempt(platform: .android, attempt: 2, state: .reported, cause: .humanRerun, verdict: .pass)
        let rerunReq = makeRequest(attempts: [androidFailOld, androidPassNew, iosPass])
        XCTAssertEqual(rerunReq.overallVerdict, .pass)
        XCTAssertFalse(rerunReq.isAfRunDone)
        XCTAssertFalse(androidPassNew.isAfRunDone)
        XCTAssertEqual(androidPassNew.result?.isAfRunDone, false)
    }

    // MARK: - 2. Scope alignment, mobile:readonly vs mobile:standard, Host Mode

    func testQaScopeAlignmentNeverUsesMobileRwAndEnforcesReadonlyVisibility() {
        XCTAssertEqual(MobileScope.standard.rawValue, "mobile:standard")
        XCTAssertEqual(MobileScope.standard.designLabel, "mobile:standard")
        XCTAssertNotEqual(MobileScope.standard.designLabel, "mobile:rw")
        XCTAssertEqual(MobileScope.readonly.rawValue, "mobile:readonly")
        XCTAssertEqual(MobileScope.readonly.designLabel, "mobile:readonly")

        let draft = makeRequest(state: .draft)
        let running = makeAttempt(platform: .ios, attempt: 1, state: .running)
        let approved = makeRequest(state: .approved, attempts: [running])

        let readonlyQa = QaState(requests: [draft, approved], sessionScope: .readonly)
        XCTAssertFalse(readonlyQa.canMutate)
        XCTAssertFalse(readonlyQa.canApprove(draft))
        XCTAssertFalse(readonlyQa.canCancel(running))
        XCTAssertFalse(readonlyQa.canRerun(approved))

        let qaReducer = QaReducer()
        let deniedApprove = qaReducer.reduce(state: readonlyQa, intent: .approve(draft))
        XCTAssertTrue(deniedApprove.effects.isEmpty)
        XCTAssertEqual(deniedApprove.state.refusalCode, "mobile_scope_denied")

        let deniedCancel = qaReducer.reduce(state: readonlyQa, intent: .cancel(requestId: approved.requestId, platform: .ios, attempt: 1))
        XCTAssertTrue(deniedCancel.effects.isEmpty)
        XCTAssertEqual(deniedCancel.state.refusalCode, "mobile_scope_denied")

        let deniedRerun = qaReducer.reduce(state: readonlyQa, intent: .rerun(requestId: approved.requestId, platform: .ios))
        XCTAssertTrue(deniedRerun.effects.isEmpty)
        XCTAssertEqual(deniedRerun.state.refusalCode, "mobile_scope_denied")

        let standardQa = QaState(requests: [draft, approved], sessionScope: .standard)
        XCTAssertTrue(standardQa.canMutate)
        XCTAssertTrue(standardQa.canApprove(draft))
        XCTAssertTrue(standardQa.canCancel(running))
        XCTAssertTrue(standardQa.canRerun(approved))

        let approvedAction = qaReducer.reduce(state: standardQa, intent: .approve(draft))
        XCTAssertEqual(
            approvedAction.effects,
            [.approveQaRequest(requestId: draft.requestId, expectedPayloadSha256: draft.payloadSha256)]
        )
    }

    func testQaHostModeBootHoldResumeAndQuarantineNoticeRespectScope() {
        let hostReducer = HostModeReducer()
        let bootHold = HostStatus(mode: .bootHold, headlessHost: true, canResume: true, instanceId: "inst-1")
        let quarantine = HostStatus(mode: .quarantine, headlessHost: true, canResume: false, instanceId: "inst-2")

        let readonlyState = hostReducer.reduce(
            state: HostModeState(sessionScope: .readonly),
            intent: .statusLoaded(bootHold)
        ).state
        XCTAssertTrue(readonlyState.showsBootHoldBanner)
        XCTAssertFalse(readonlyState.canShowResumeButton)
        XCTAssertFalse(readonlyState.showsQuarantineNotice)
        let readonlyResume = hostReducer.reduce(state: readonlyState, intent: .resume)
        XCTAssertTrue(readonlyResume.effects.isEmpty)
        XCTAssertEqual(readonlyResume.state.refusalCode, "mobile_scope_denied")

        let ownerState = hostReducer.reduce(
            state: HostModeState(sessionScope: .standard),
            intent: .statusLoaded(bootHold)
        ).state
        XCTAssertTrue(ownerState.showsBootHoldBanner)
        XCTAssertTrue(ownerState.canShowResumeButton)
        let ownerResume = hostReducer.reduce(state: ownerState, intent: .resume)
        XCTAssertEqual(ownerResume.effects, [.resumeHost])
        XCTAssertTrue(ownerResume.state.isResuming)

        let quarantineState = hostReducer.reduce(
            state: HostModeState(sessionScope: .standard),
            intent: .statusLoaded(quarantine)
        ).state
        XCTAssertFalse(quarantineState.showsBootHoldBanner)
        XCTAssertFalse(quarantineState.canShowResumeButton)
        XCTAssertTrue(quarantineState.showsQuarantineNotice)
    }

    // MARK: - 3. Background/disconnect resume & qa.result push deep-link

    func testQaResumeRestoresExactRunRequestAndAttemptAfterBackgroundOrDisconnect() {
        let reducer = QaReducer()
        let selected = reducer.reduce(
            state: QaState(sessionScope: .standard),
            intent: .selectRequest(requestId: "req-42", afRun: "run_91c4", platform: .ios, attempt: 2)
        )
        let expectedAnchor = QaResumeAnchor(afRun: "run_91c4", requestId: "req-42", platform: .ios, attempt: 2)
        XCTAssertEqual(selected.state.resumeAnchor, expectedAnchor)
        XCTAssertEqual(selected.state.selectedAttemptByPlatform[.ios], 2)
        XCTAssertTrue(selected.effects.contains(.persistResumeAnchor(expectedAnchor)))

        let coldState = QaState(sessionScope: .standard)
        let restored = reducer.reduce(state: coldState, intent: .resumeAnchorRestored(expectedAnchor))
        XCTAssertEqual(restored.state.selectedRequestId, "req-42")
        XCTAssertEqual(restored.state.selectedPlatform, .ios)
        XCTAssertEqual(restored.state.selectedAttemptByPlatform[.ios], 2)
        XCTAssertEqual(restored.state.resumeAnchor, expectedAnchor)

        let resumed = reducer.reduce(state: restored.state, intent: .resumeFromBackgroundOrReconnect)
        XCTAssertEqual(
            resumed.effects,
            [
                .fetchQaRequest(requestId: "req-42"),
                .fetchQaRequests(projectId: nil, afRun: "run_91c4")
            ]
        )
    }

    @MainActor
    func testQaResultPushPayloadParsingAndDeepLinkRouting() {
        let userInfo: [AnyHashable: Any] = [
            "cardId": "qa:req-142:android:3",
            "data": [
                "kind": "qa.result",
                "afRun": "run_91c4",
                "requestId": "req-142",
                "platform": "android",
                "status": "FAIL",
                "failedStep": "pairing.reconnect",
                "evidencePath": "/api/qa/requests/req-142?platform=android&attempt=3"
            ]
        ]

        let payload = QaPushNotificationPayload.parse(userInfo: userInfo)
        XCTAssertEqual(payload?.afRun, "run_91c4")
        XCTAssertEqual(payload?.requestId, "req-142")
        XCTAssertEqual(payload?.platform, .android)
        XCTAssertEqual(payload?.attempt, 3)
        XCTAssertEqual(payload?.status, .fail)
        XCTAssertEqual(payload?.failedStep, "pairing.reconnect")
        XCTAssertEqual(payload?.evidencePath, "/api/qa/requests/req-142?platform=android&attempt=3")
        XCTAssertEqual(payload?.isNotifiable, true)
        XCTAssertEqual(
            payload?.resumeAnchor,
            QaResumeAnchor(afRun: "run_91c4", requestId: "req-142", platform: .android, attempt: 3)
        )

        let passPayload = QaPushNotificationPayload(
            afRun: "run_91c4",
            requestId: "req-142",
            platform: .android,
            attempt: 3,
            status: .pass,
            failedStep: nil,
            evidencePath: "/api/qa/requests/req-142?platform=android&attempt=3"
        )
        XCTAssertFalse(passPayload.isNotifiable)

        let router = AppRouter()
        if let payload {
            router.handleQaPushPayload(payload)
        }
        XCTAssertEqual(router.selectedTab, .projects)
        XCTAssertEqual(
            router.projectsPath.last,
            .qaDetail(afRun: "run_91c4", requestId: "req-142", platform: .android, attempt: 3)
        )
    }

    // MARK: - 4. Attempt artifact isolation & cancel-in-flight state

    func testQaAttemptArtifactsAreStrictlyIsolatedAndCancelInFlightShowsOfflineCopy() {
        let art1 = QaArtifact(artifactId: "shot-a1.png", kind: "screenshot", relPath: "requests/req-1/android/1/shot-a1.png", sha256: validSha, bytes: 1200)
        let art2 = QaArtifact(artifactId: "shot-a2.png", kind: "screenshot", relPath: "requests/req-1/android/2/shot-a2.png", sha256: validSha2, bytes: 1400)
        let iosArt = QaArtifact(artifactId: "shot-i1.png", kind: "screenshot", relPath: "requests/req-1/ios/1/shot-i1.png", sha256: validSha, bytes: 1100)

        let a1 = makeAttempt(platform: .android, attempt: 1, state: .reported, verdict: .fail, artifacts: [art1])
        let a2 = makeAttempt(
            platform: .android,
            attempt: 2,
            state: .running,
            cause: .humanRerun,
            cancelRequestedAt: Date(timeIntervalSince1970: 1_764_115_300),
            artifacts: [art2]
        )
        let i1 = makeAttempt(platform: .ios, attempt: 1, state: .reported, verdict: .pass, artifacts: [iosArt])
        let req = makeRequest(attempts: [a1, a2, i1])

        XCTAssertEqual(req.artifacts(for: .android, attempt: 1).map(\.artifactId), ["shot-a1.png"])
        XCTAssertEqual(req.artifacts(for: .android, attempt: 2).map(\.artifactId), ["shot-a2.png"])
        XCTAssertEqual(req.artifacts(for: .ios, attempt: 1).map(\.artifactId), ["shot-i1.png"])
        XCTAssertTrue(req.artifacts(for: .ios, attempt: 2).isEmpty)

        XCTAssertTrue(a2.isCancelInFlight)
        XCTAssertEqual(a2.cancelStatusLabelKo(nodeOnline: true), "취소 요청됨")
        XCTAssertEqual(a2.cancelStatusLabelKo(nodeOnline: false), "취소 요청됨 · 노드 오프라인")
        XCTAssertNotEqual(a2.state, .cancelled)
    }

    // MARK: - 5. Real-device manual check row never auto-passes from Simulator

    func testQaRealDeviceManualChecksNeverAutoPassFromSimulatorResults() {
        let androidPass = makeAttempt(platform: .android, attempt: 1, state: .reported, verdict: .pass)
        let iosPass = makeAttempt(platform: .ios, attempt: 1, state: .reported, verdict: .pass)

        let checks = RealDeviceManualCheck.evaluateFromSimulatorAttempts([androidPass, iosPass])
        XCTAssertEqual(checks.count, 3)
        XCTAssertEqual(RealDeviceManualCheck.manualRequiredBannerText, "실기기 확인 필요 (자동 판정 없음)")
        for check in checks {
            XCTAssertFalse(check.isAutoPassed)
            XCTAssertEqual(check.statusLabelKo, "실기기 확인 필요 (자동 판정 없음)")
        }
    }

    // MARK: - 6. Exit code 75 (remote_unreachable) handling

    func testQaExitCode75RemoteUnreachableMapsToUnknownAcceptanceNotFailure() {
        let code = AfExitCode(rawValue: 75)
        XCTAssertEqual(code, .remoteUnreachable)
        XCTAssertNotEqual(code?.tone, .done)
        XCTAssertNotEqual(code?.tone, .failed)
        XCTAssertTrue(code?.summaryKo.contains("접수 여부 미확인") == true)

        let handoff = RemoteStopHandoffCopy.banner(forExitCode: 75)
        XCTAssertTrue(handoff.title.contains("접수 여부 미확인"))
        XCTAssertFalse(handoff.title.contains("취소됨"))
        XCTAssertFalse(handoff.detail.contains("취소 완료"))
    }

    // MARK: - 7. Live HTTP Contract Tests (/api/qa/* & /api/host/*)

    private func makeLiveRepos(scope: MobileScope = .standard) async throws -> (LiveQaRepository, LiveHostModeRepository) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockQaURLProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profileStore = RemoteProfileStore(tokenStore: InMemoryQaTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://vm.tail8f2.ts.net",
            label: "afdesk-seoul",
            baseURL: try XCTUnwrap(URL(string: "https://vm.tail8f2.ts.net")),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_qa_token")
        _ = try await profileStore.selectProfile(id: profile.id)
        return (
            LiveQaRepository(apiClient: apiClient, profileStore: profileStore),
            LiveHostModeRepository(apiClient: apiClient, profileStore: profileStore)
        )
    }

    private func readBody(_ request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count > 0 { data.append(buffer, count: count) } else { break }
        }
        return data
    }

    func testQaLiveRepositoriesMatchServerWireContractAndVerifyArtifactSha256() async throws {
        let (qaRepo, hostRepo) = try await makeLiveRepos(scope: .standard)
        let pngBytes = Data("mock-png-screenshot-bytes".utf8)
        let pngSha = SHA256.hash(data: pngBytes).map { String(format: "%02x", $0) }.joined()

        MockQaURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            let makeResp: (Int, [String: String]) throws -> HTTPURLResponse = { status, headers in
                try XCTUnwrap(HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: headers))
            }

            switch (request.httpMethod, path) {
            case ("GET", "/api/host/status"):
                let json = #"{"mode":"boot-hold","headlessHost":true,"canResume":true,"instanceId":"inst-abc"}"#
                return (try makeResp(200, ["Content-Type": "application/json"]), Data(json.utf8))
            case ("POST", "/api/host/resume"):
                let json = #"{"ok":true,"mode":"normal","restarting":true}"#
                return (try makeResp(200, ["Content-Type": "application/json"]), Data(json.utf8))
            case ("GET", "/api/qa/requests"):
                let json = """
                {"requests":[{"requestId":"req-1","projectId":"proj-1","afRun":"run_91c4","cardKey":"card:142","afRequestId":null,"commitSha":"7c1e4d9","suiteId":"af-mobile-smoke","suiteVersion":"v4","requiredPlatforms":["android","ios"],"payloadSha256":"\(self.validSha)","state":"draft","approvedBy":null,"approvedAt":null,"attempts":[],"isAfRunDone":false}]}
                """
                return (try makeResp(200, ["Content-Type": "application/json"]), Data(json.utf8))
            case ("POST", "/api/qa/requests/req-1/approve"):
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["expectedPayloadSha256"] as? String, self.validSha)
                let json = """
                {"requestId":"req-1","projectId":"proj-1","afRun":"run_91c4","cardKey":"card:142","afRequestId":null,"commitSha":"7c1e4d9","suiteId":"af-mobile-smoke","suiteVersion":"v4","requiredPlatforms":["android","ios"],"payloadSha256":"\(self.validSha)","state":"approved","approvedBy":"mobile_owner","approvedAt":"2026-11-26T00:00:00.000Z","attempts":[],"isAfRunDone":false}
                """
                return (try makeResp(200, ["Content-Type": "application/json"]), Data(json.utf8))
            case ("POST", "/api/qa/requests/req-1/jobs/ios/1/cancel"):
                let json = #"{"requestId":"req-1","platform":"ios","attempt":1,"state":"running","cause":"initial","cancelRequestedAt":"2026-11-26T00:01:00.000Z","result":null,"artifacts":[],"isAfRunDone":false}"#
                return (try makeResp(200, ["Content-Type": "application/json"]), Data(json.utf8))
            case ("POST", "/api/qa/requests/req-1/jobs/ios/rerun"):
                let json = #"{"requestId":"req-1","platform":"ios","attempt":2,"state":"queued","cause":"human_rerun","cancelRequestedAt":null,"result":null,"artifacts":[],"isAfRunDone":false}"#
                return (try makeResp(200, ["Content-Type": "application/json"]), Data(json.utf8))
            case ("GET", "/api/qa/requests/req-1/jobs/ios/1/artifacts/shot-1.png"):
                XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer cds_qa_token")
                return (try makeResp(200, ["Content-Type": "image/png", "X-Content-SHA256": pngSha]), pngBytes)
            default:
                XCTFail("Unexpected request: \(request.httpMethod ?? "?") \(path)")
                throw URLError(.badURL)
            }
        }

        let status = try await hostRepo.fetchHostStatus()
        XCTAssertEqual(status.mode, .bootHold)
        XCTAssertTrue(status.canResume)

        let resumed = try await hostRepo.resumeHost()
        XCTAssertTrue(resumed.ok)
        XCTAssertEqual(resumed.mode, .normal)
        XCTAssertTrue(resumed.restarting)

        let requests = try await qaRepo.fetchQaRequests(projectId: "proj-1", afRun: "run_91c4")
        XCTAssertEqual(requests.count, 1)
        XCTAssertFalse(requests[0].isAfRunDone)

        let approved = try await qaRepo.approveQaRequest(requestId: "req-1", expectedPayloadSha256: validSha)
        XCTAssertEqual(approved.state, .approved)

        let cancelled = try await qaRepo.cancelQaAttempt(requestId: "req-1", platform: .ios, attempt: 1)
        XCTAssertTrue(cancelled.isCancelInFlight)
        XCTAssertEqual(cancelled.state, .running)

        let rerun = try await qaRepo.rerunQaPlatform(requestId: "req-1", platform: .ios)
        XCTAssertEqual(rerun.attempt, 2)
        XCTAssertEqual(rerun.cause, .humanRerun)

        let artifact = QaArtifact(artifactId: "shot-1.png", kind: "screenshot", relPath: "requests/req-1/ios/1/shot-1.png", sha256: pngSha, bytes: pngBytes.count)
        let downloaded = try await qaRepo.fetchQaArtifactData(requestId: "req-1", platform: .ios, attempt: 1, artifact: artifact)
        XCTAssertEqual(downloaded, pngBytes)
    }

    func testQaReadonlyServer403AndTamperedArtifactAreHandledCleanly() async throws {
        let (qaRepo, _) = try await makeLiveRepos(scope: .readonly)

        MockQaURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path.hasSuffix("/approve") {
                let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 403, httpVersion: nil, headerFields: ["Content-Type": "application/json"]))
                let json = #"{"error":{"code":"mobile_scope_denied","message":"Read-only mobile session cannot mutate QA requests or jobs"}}"#
                return (response, Data(json.utf8))
            }
            let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "image/png", "X-Content-SHA256": self.validSha]))
            return (response, Data("tampered-bytes".utf8))
        }

        do {
            _ = try await qaRepo.approveQaRequest(requestId: "req-1", expectedPayloadSha256: validSha)
            XCTFail("Expected 403 mobile_scope_denied")
        } catch let error as DomainError {
            XCTAssertEqual(
                error,
                .serverRefused(code: "mobile_scope_denied", message: "Read-only mobile session cannot mutate QA requests or jobs")
            )
        }

        let artifact = QaArtifact(artifactId: "shot-1.png", kind: "screenshot", relPath: "r/shot-1.png", sha256: validSha, bytes: 14)
        do {
            _ = try await qaRepo.fetchQaArtifactData(requestId: "req-1", platform: .ios, attempt: 1, artifact: artifact)
            XCTFail("Expected SHA-256 mismatch to reject tampered artifact")
        } catch let error as DomainError {
            XCTAssertEqual(error, .networkFailure("증거 해시가 기록과 달라 표시하지 않습니다."))
        }
    }
}
