@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import CryptoKit
import Foundation
import SwiftUI
import XCTest

private final class WaveBMockURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?
    nonisolated(unsafe) private static var recorded: [URLRequest] = []

    static func configure(_ block: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        handler = block
        recorded = []
        lock.unlock()
    }

    static func requests() -> [URLRequest] {
        lock.lock()
        defer { lock.unlock() }
        return recorded
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        Self.recorded.append(request)
        let active = Self.handler
        Self.lock.unlock()

        guard let active else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        do {
            let (response, data) = try active(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

private final class WaveBTokenStore: SecureTokenStore, @unchecked Sendable {
    private var tokens: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws { tokens[key] = token }
    func loadToken(forKey key: String) -> String? { tokens[key] }
    func deleteToken(forKey key: String) { tokens.removeValue(forKey: key) }
}

private final class WaveBStubSigner: BiometricSigner, @unchecked Sendable {
    func existingPublicKey() -> String? { "pub" }
    func createKeyIfNeeded() throws -> String { "pub" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

final class MobileWaveBTests: XCTestCase {
    private static func makeRepos(
        scope: MobileScope = .standard,
        maxConcurrentAssets: Int = 4
    ) async throws -> (LiveAgentFlowRepository, LiveQaRepository, LiveSurfaceRepository) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [WaveBMockURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let profileStore = RemoteProfileStore(tokenStore: WaveBTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_waveb_token")
        _ = try await profileStore.selectProfile(id: profile.id)
        let signer = WaveBStubSigner()
        let gate = BoundedConcurrencyGate(maxConcurrent: maxConcurrentAssets)
        let botRepo = LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: signer, assetGate: gate)
        let qaRepo = LiveQaRepository(apiClient: apiClient, profileStore: profileStore, artifactGate: gate)
        let surfaceRepo = LiveSurfaceRepository(apiClient: apiClient, profileStore: profileStore, approvals: botRepo, imageGate: gate)
        return (botRepo, qaRepo, surfaceRepo)
    }

    func testO2ResumableSessionsDefensiveDecodingResumeRecoveryAndBanner() async throws {
        let (botRepo, _, _) = try await Self.makeRepos(scope: .standard)

        WaveBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            switch (request.httpMethod, url.path) {
            case ("GET", "/api/sessions/resumable"):
                let json = """
                {
                  "sessions": [
                    {
                      "id": "sess-1",
                      "projectId": "proj-1",
                      "title": "결제 버그 분석",
                      "role": "coding",
                      "status": "interrupted",
                      "provider": "codex",
                      "accountId": "acc-1",
                      "updatedAt": "2026-11-29T01:00:00.000Z",
                      "reason": "server_restart"
                    },
                    {
                      "id": "sess-2"
                    }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            case ("POST", "/api/sessions/sess-1/resume-recovery"):
                let json = #"{"ok":true,"sessionId":"sess-1","alreadyQueued":false,"turnId":"turn-42"}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            default:
                throw URLError(.badURL)
            }
        }

        let sessions = try await botRepo.fetchResumableSessions()
        XCTAssertEqual(sessions.count, 2)
        XCTAssertEqual(sessions[0].displayTitleKo, "결제 버그 분석")
        XCTAssertEqual(sessions[0].statusLabelKo, "중단됨")
        XCTAssertEqual(sessions[1].id, "sess-2")
        XCTAssertEqual(sessions[1].displayTitleKo, "sess-2")
        XCTAssertEqual(sessions[1].statusLabelKo, "복구 가능")

        let emptyDecoded = try JSONDecoder().decode(ResumableSessionsResponseDTO.self, from: Data("{}".utf8))
        XCTAssertNil(emptyDecoded.sessions)

        let outcome = try await botRepo.resumeSessionRecovery(sessionId: "sess-1")
        XCTAssertTrue(outcome.ok)
        XCTAssertEqual(outcome.sessionId, "sess-1")
        XCTAssertFalse(outcome.alreadyQueued)
        XCTAssertEqual(outcome.turnId, "turn-42")

        let reducer = BotsReducer()
        let loaded = reducer.reduce(state: BotsState(), intent: .resumableSessionsLoaded(sessions))
        XCTAssertEqual(loaded.state.resumableSessions.count, 2)

        let resuming = reducer.reduce(state: loaded.state, intent: .resumeSessionRecovery(sessionId: "sess-1"))
        XCTAssertTrue(resuming.state.resumableBusySessionIds.contains("sess-1"))
        XCTAssertEqual(resuming.effects, [.postResumeRecovery(sessionId: "sess-1")])

        let resumed = reducer.reduce(state: resuming.state, intent: .sessionRecoveryResumed(outcome))
        XCTAssertFalse(resumed.state.resumableBusySessionIds.contains("sess-1"))
        XCTAssertEqual(resumed.state.resumableSessions.map(\.id), ["sess-2"])
        XCTAssertNotNil(resumed.state.resumableNotice)
        XCTAssertEqual(resumed.effects, [.fetchResumableSessions])

        let (readonlyRepo, _, _) = try await Self.makeRepos(scope: .readonly)
        do {
            _ = try await readonlyRepo.resumeSessionRecovery(sessionId: "sess-1")
            XCTFail("Expected mobile_readonly refusal")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
    }

    @MainActor
    func testResumeRecoveryOutcomeFailsClosedOnMissingNullFalseAndSessionMismatch() async throws {
        let cases: [(String, Bool, String, Bool)] = [
            ("{}", false, "sess-1", false),
            (#"{"ok":null}"#, false, "sess-1", false),
            (#"{"ok":false,"sessionId":"sess-1"}"#, false, "sess-1", false),
            (#"{"ok":true}"#, true, "sess-1", false),
            (#"{"ok":true,"alreadyQueued":true}"#, true, "sess-1", true),
            (#"{"ok":true,"sessionId":"sess-other"}"#, true, "sess-other", false)
        ]

        for (raw, expectedOk, expectedSessionId, expectedQueued) in cases {
            let dto = try JSONDecoder().decode(ResumeRecoveryResponseDTO.self, from: Data(raw.utf8))
            let mapped = DtoMapper.mapResumeRecoveryOutcome(dto, fallbackSessionId: "sess-1")
            XCTAssertEqual(mapped.ok, expectedOk, raw)
            XCTAssertEqual(mapped.sessionId, expectedSessionId, raw)
            XCTAssertEqual(mapped.alreadyQueued, expectedQueued, raw)
        }

        let sessionSummary = ResumableSessionSummary(id: "sess-1", title: "중단된 대화", status: "interrupted")
        let reducer = BotsReducer()
        let loaded = reducer.reduce(state: BotsState(), intent: .resumableSessionsLoaded([sessionSummary])).state
        let resuming = reducer.reduce(state: loaded, intent: .resumeSessionRecovery(sessionId: "sess-1")).state
        let failedOutcome = ResumeRecoveryOutcome(ok: false, sessionId: "sess-1", alreadyQueued: false, turnId: nil)
        let reducedFailure = reducer.reduce(state: resuming, intent: .sessionRecoveryResumed(failedOutcome))
        XCTAssertEqual(reducedFailure.state.resumableSessions.map(\.id), ["sess-1"])
        XCTAssertFalse(reducedFailure.state.resumableBusySessionIds.contains("sess-1"))
        XCTAssertNil(reducedFailure.state.resumableNotice)
        XCTAssertNotNil(reducedFailure.state.resumableError)
        XCTAssertTrue(reducedFailure.effects.isEmpty)

        let (botRepo, _, _) = try await Self.makeRepos(scope: .standard)
        for payload in ["{}", #"{"ok":null}"#, #"{"ok":false,"sessionId":"sess-1"}"#, #"{"ok":true,"sessionId":"sess-other"}"#] {
            WaveBMockURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!
                return (response, Data(payload.utf8))
            }
            var dispatched: [BotsIntent] = []
            await AppStores.handlePostResumeRecoveryEffect(
                sessionId: "sess-1",
                botRepo: botRepo,
                notifyIfUnauthorized: { _ in },
                dispatch: { dispatched.append($0) }
            )
            guard dispatched.count == 1,
                  case .sessionRecoveryFailed(let failedId, _) = dispatched[0] else {
                return XCTFail("Expected sessionRecoveryFailed for \(payload), got \(dispatched)")
            }
            XCTAssertEqual(failedId, "sess-1")
        }

        WaveBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!
            return (response, Data(#"{"ok":true,"alreadyQueued":true}"#.utf8))
        }
        var okDispatched: [BotsIntent] = []
        await AppStores.handlePostResumeRecoveryEffect(
            sessionId: "sess-1",
            botRepo: botRepo,
            notifyIfUnauthorized: { _ in },
            dispatch: { okDispatched.append($0) }
        )
        XCTAssertEqual(
            okDispatched,
            [.sessionRecoveryResumed(ResumeRecoveryOutcome(ok: true, sessionId: "sess-1", alreadyQueued: true, turnId: nil))]
        )

        var readonlyDispatched: [BotsIntent] = []
        WaveBMockURLProtocol.configure { _ in throw URLError(.badURL) }
        await AppStores.handlePostResumeRecoveryEffect(
            sessionId: "sess-1",
            scope: .readonly,
            botRepo: botRepo,
            notifyIfUnauthorized: { _ in },
            dispatch: { readonlyDispatched.append($0) }
        )
        XCTAssertTrue(WaveBMockURLProtocol.requests().isEmpty)
        guard readonlyDispatched.count == 1,
              case .sessionRecoveryFailed(let roSessionId, _) = readonlyDispatched[0] else {
            return XCTFail("Expected sessionRecoveryFailed for readonly scope, got \(readonlyDispatched)")
        }
        XCTAssertEqual(roSessionId, "sess-1")

        var recoveryChecks = 0
        var midFlightDispatched: [BotsIntent] = []
        WaveBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!
            return (response, Data(#"{"ok":true,"sessionId":"sess-1"}"#.utf8))
        }
        await AppStores.handlePostResumeRecoveryEffect(
            sessionId: "sess-1",
            scope: .standard,
            botRepo: botRepo,
            isCurrent: {
                recoveryChecks += 1
                return recoveryChecks == 1
            },
            notifyIfUnauthorized: { _ in },
            dispatch: { midFlightDispatched.append($0) }
        )
        XCTAssertTrue(midFlightDispatched.isEmpty)
    }
}
