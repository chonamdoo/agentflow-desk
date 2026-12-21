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

private actor ConcurrencyTracker {
    private var inFlight = 0
    private var peak = 0

    func enter() -> Int {
        inFlight += 1
        if inFlight > peak {
            peak = inFlight
        }
        return peak
    }

    func exit() {
        inFlight = max(0, inFlight - 1)
    }

    func maxObserved() -> Int {
        peak
    }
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

    @MainActor
    func testO2AndO3ViewsConstructCleanly() {
        let banner = ResumableSessionsBanner(
            sessions: [ResumableSessionSummary(id: "sess-1", title: "중단된 대화", status: "interrupted")],
            canResume: true,
            onResume: { _ in }
        )
        let preview = PreSendMcpPreviewCard(
            servers: [
                McpPreviewServer(id: "gh", name: "GitHub", transport: "streamable-http", status: .connectOnSend),
                McpPreviewServer(id: "pg", name: "Postgres", transport: "stdio", status: .ready)
            ]
        )
        XCTAssertNotNil(banner.body)
        XCTAssertNotNil(preview.body)
    }

    func testO3McpPreviewQueryAndConnectOnSendLabel() async throws {
        let (botRepo, _, _) = try await Self.makeRepos()

        WaveBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/mcp/preview")
            let components = URLComponents(url: url, resolvingAgainstBaseURL: false)
            let query = Dictionary(uniqueKeysWithValues: (components?.queryItems ?? []).map { ($0.name, $0.value ?? "") })
            XCTAssertEqual(query["projectId"], "proj-7")
            XCTAssertEqual(query["botId"], "bot-9")
            let json = """
            {
              "servers": [
                { "id": "notion", "name": "Notion", "transport": "streamable-http", "status": "connect_on_send", "scope": "bot" },
                { "id": "fs", "name": "Filesystem", "transport": "stdio", "status": "ready", "scope": "global" },
                { "id": "broken", "name": "Broken", "transport": "stdio", "status": "error", "scope": "bot" }
              ]
            }
            """
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
        }

        let servers = try await botRepo.fetchMcpPreview(projectId: "proj-7", botId: "bot-9")
        XCTAssertEqual(servers.count, 3)
        XCTAssertEqual(servers[0].status, .connectOnSend)
        XCTAssertEqual(servers[0].status.labelKo, "전송 시 연결")
        XCTAssertEqual(servers[1].status, .ready)
        XCTAssertEqual(servers[1].status.labelKo, "연결됨")
        XCTAssertEqual(servers[2].status, .error)
        XCTAssertEqual(servers[2].status.labelKo, "연결 오류")

        let reducer = BotsReducer()
        let loadStep = reducer.reduce(state: BotsState(), intent: .loadMcpPreview(projectId: "proj-7", botId: "bot-9"))
        XCTAssertEqual(loadStep.effects, [.fetchMcpPreview(projectId: "proj-7", botId: "bot-9")])
        let loaded = reducer.reduce(state: loadStep.state, intent: .mcpPreviewLoaded(botId: "bot-9", servers: servers))
        XCTAssertEqual(loaded.state.mcpPreviewByBotId["bot-9"]?.count, 3)
    }

    func testO4BotIntegrationsHeaderOrKeyMcpAndAutomationsBotFilter() async throws {
        let (botRepo, _, _) = try await Self.makeRepos()

        WaveBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/bots/bot-1/integrations" {
                let json = """
                {
                  "integrations": [
                    {
                      "id": "mcp-linear",
                      "name": "Linear MCP",
                      "kind": "mcp",
                      "transport": "streamable-http",
                      "authKind": "header_or_key",
                      "state": "connected",
                      "headerNames": ["Authorization"]
                    },
                    {
                      "id": "conn-slack",
                      "name": "Slack",
                      "kind": "slack",
                      "transport": "oauth_rest",
                      "authKind": "oauth",
                      "state": "connected"
                    }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if url.path == "/api/automations" {
                let components = URLComponents(url: url, resolvingAgainstBaseURL: false)
                let query = Dictionary(uniqueKeysWithValues: (components?.queryItems ?? []).map { ($0.name, $0.value ?? "") })
                XCTAssertEqual(query["botId"], "bot-1")
                XCTAssertEqual(query["limit"], "100")
                let json = """
                [
                  {
                    "id": "auto-1",
                    "name": "매일 릴리스 점검",
                    "description": "PR 상태를 요약합니다.",
                    "enabled": true,
                    "source": "bot",
                    "target": { "botId": "bot-1" }
                  }
                ]
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let integrations = try await botRepo.fetchBotIntegrations(botId: "bot-1")
        XCTAssertEqual(integrations.count, 2)
        XCTAssertEqual(integrations[0].authKind, .headerOrKey)
        XCTAssertEqual(integrations[0].authKind.labelKo, "헤더/키 인증")
        XCTAssertEqual(integrations[0].headerNames, ["Authorization"])
        XCTAssertEqual(integrations[1].authKind, .oauth)
        XCTAssertEqual(integrations[1].authKind.labelKo, "OAuth")

        let automations = try await botRepo.fetchBotAutomations(botId: "bot-1", limit: 500)
        XCTAssertEqual(automations.count, 1)
        XCTAssertEqual(automations[0].id, "auto-1")
        XCTAssertEqual(automations[0].botId, "bot-1")
        XCTAssertEqual(automations[0].stateLabelKo, "켜짐")

        let wrappedAutomations = try JSONDecoder().decode(
            AutomationsListResponseDTO.self,
            from: Data(#"{"automations":[{"id":"auto-2","name":"주간 보고","enabled":false,"botId":"bot-1"}]}"#.utf8)
        )
        XCTAssertEqual(wrappedAutomations.automations.count, 1)
        XCTAssertEqual(wrappedAutomations.automations[0].id, "auto-2")

        let reducer = BotsReducer()
        let loadInt = reducer.reduce(state: BotsState(), intent: .loadBotIntegrations(botId: "bot-1"))
        XCTAssertEqual(loadInt.effects, [.fetchBotIntegrations(botId: "bot-1")])
        let loadedInt = reducer.reduce(state: loadInt.state, intent: .botIntegrationsLoaded(botId: "bot-1", items: integrations))
        XCTAssertEqual(loadedInt.state.botIntegrationsByBotId["bot-1"]?.count, 2)

        let loadAuto = reducer.reduce(state: loadedInt.state, intent: .loadBotAutomations(botId: "bot-1"))
        XCTAssertEqual(loadAuto.effects, [.fetchBotAutomations(botId: "bot-1")])
        let loadedAuto = reducer.reduce(state: loadAuto.state, intent: .botAutomationsLoaded(botId: "bot-1", items: automations))
        XCTAssertEqual(loadedAuto.state.automationsByBotId["bot-1"]?.count, 1)
    }

    func testO4BotIntegrationsDeduplicatesOverlappingKeysAndSingleArray() throws {
        let overlappingJson = """
        {
          "integrations": [
            { "id": "filesystem-mcp", "name": "filesystem-mcp", "kind": "mcp", "transport": "stdio", "authKind": "header_or_key", "state": "connected" }
          ],
          "items": [
            { "id": "filesystem-mcp", "name": "filesystem-mcp", "kind": "mcp", "transport": "stdio", "authKind": "header_or_key", "state": "connected" },
            { "connectorId": "slack-main", "name": "Slack", "kind": "slack", "authKind": "oauth", "state": "connected" }
          ],
          "mcpServers": [
            { "installId": "filesystem-mcp", "name": "filesystem-mcp", "transport": "stdio", "authKind": "header_or_key", "state": "connected" },
            { "installId": "linear-mcp", "name": "Linear MCP", "transport": "streamable-http", "authKind": "header_or_key", "state": "connected" }
          ],
          "connectors": [
            { "id": "slack-main", "name": "Slack", "kind": "slack", "authKind": "oauth", "state": "connected" }
          ]
        }
        """
        let decoded = try JSONDecoder().decode(BotIntegrationsResponseDTO.self, from: Data(overlappingJson.utf8))
        let mapped = decoded.integrations.enumerated().map { index, item in
            DtoMapper.mapBotIntegration(item, fallbackIndex: index)
        }
        XCTAssertEqual(mapped.map(\.id), ["filesystem-mcp", "slack-main", "linear-mcp"])

        let singleArrayJson = """
        [
          { "id": "filesystem-mcp", "name": "filesystem-mcp", "authKind": "header_or_key" },
          { "installId": "filesystem-mcp", "name": "filesystem-mcp", "authKind": "header_or_key" },
          { "name": "Unnamed Custom" },
          { "name": "Unnamed Custom" }
        ]
        """
        let decodedArray = try JSONDecoder().decode(BotIntegrationsResponseDTO.self, from: Data(singleArrayJson.utf8))
        let mappedArray = decodedArray.integrations.enumerated().map { index, item in
            DtoMapper.mapBotIntegration(item, fallbackIndex: index)
        }
        XCTAssertEqual(mappedArray.count, 2)
        XCTAssertEqual(mappedArray.map(\.name), ["filesystem-mcp", "Unnamed Custom"])
    }

    @MainActor
    func testO7QaNodesSimulatorsDecodingReducerAndSummaryCard() async throws {
        let (_, qaRepo, _) = try await Self.makeRepos()

        WaveBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/qa/nodes")
            let json = """
            {
              "nodes": [
                {
                  "nodeId": "node-mac-1",
                  "sessionId": "sess-node-1",
                  "label": "Mac mini QA",
                  "platforms": ["ios", "android"],
                  "projectIds": ["proj-1"],
                  "state": "active",
                  "online": true,
                  "simulators": [
                    { "name": "iPhone 16 Pro", "platform": "ios", "udidOrAvd": "19AF7BC2-8C14", "state": "Booted" },
                    { "name": "Medium_Phone", "platform": "android", "udidOrAvd": "emulator-5554", "state": "ready" }
                  ]
                }
              ],
              "anyOnline": true
            }
            """
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
        }

        let snapshot = try await qaRepo.fetchQaNodes()
        XCTAssertTrue(snapshot.anyOnline)
        XCTAssertEqual(snapshot.nodes.count, 1)
        XCTAssertEqual(snapshot.nodes[0].label, "Mac mini QA")
        XCTAssertEqual(snapshot.nodes[0].simulators.count, 2)
        XCTAssertEqual(snapshot.nodes[0].simulators[0].name, "iPhone 16 Pro")
        XCTAssertEqual(snapshot.nodes[0].simulators[0].platformDisplayName, "iOS")
        XCTAssertEqual(snapshot.nodes[0].simulators[0].stateLabelKo, "실행 중")
        XCTAssertEqual(snapshot.nodes[0].simulators[1].stateLabelKo, "준비됨")

        let reducer = QaReducer()
        let loadStep = reducer.reduce(state: QaState(), intent: .loadNodes)
        XCTAssertEqual(loadStep.effects, [.fetchQaNodes])
        let loaded = reducer.reduce(state: loadStep.state, intent: .nodesLoaded(snapshot))
        XCTAssertEqual(loaded.state.nodes.count, 1)
        XCTAssertTrue(loaded.state.nodeOnline)

        let card = QaNodesSummaryCard(nodes: snapshot.nodes)
        XCTAssertNotNil(card.body)
    }

    @MainActor
    func testO8UnicodeSafeTruncationAndTranscriptIndentationFidelity() {
        let korean = "가나다라마바사아자차카타파하"
        let truncatedBytes = UnicodeSafeText.truncateUTF8Bytes(korean, maxBytes: 10)
        XCTAssertLessThanOrEqual(truncatedBytes.utf8.count, 10)
        XCTAssertEqual(truncatedBytes, "가나다")

        let familyEmoji = "안녕👨‍👩‍👧‍👦세상🚀!"
        let truncatedChars = UnicodeSafeText.truncateCharacters(familyEmoji, maxCharacters: 4, suffix: "…")
        XCTAssertEqual(truncatedChars, "안녕👨‍👩‍👧‍👦…")
        XCTAssertEqual(UnicodeSafeText.truncateUTF8Bytes("🚀한글", maxBytes: 3), "")
        XCTAssertEqual(UnicodeSafeText.truncateUTF8Bytes("a🚀한", maxBytes: 5), "a🚀")

        let rawMultibyte = Data("가나다라마바사아자차".utf8)
        let preview = UnicodeSafeText.decodeUTF8Preview(rawMultibyte, maxBytes: 10)
        XCTAssertEqual(preview, "가나다")

        let indentedBlock = "    func greet() {\n\tprint(\"hi\")\n    }\n"
        XCTAssertEqual(UnicodeSafeText.preserveTranscriptBlock(indentedBlock), indentedBlock)

        let proseCard = BotProseCard(agentName: "봇", text: indentedBlock)
        XCTAssertNotNil(proseCard.body)
        let workingCard = WorkingCardView(
            model: WorkingCardModel(
                id: "w-1",
                stage: .writing,
                state: .running,
                elapsedSeconds: 2,
                streamingText: indentedBlock,
                details: WorkingDetailPayload(fullCommand: "  echo hi\n")
            )
        )
        XCTAssertNotNil(workingCard.body)
    }

    func testO9CalendarDateTimeValidatorInvalidDatetimeAndBoundedPagingAndConcurrency() async throws {
        XCTAssertFalse(CalendarDateTimeValidator.isLeapYear(2025))
        XCTAssertTrue(CalendarDateTimeValidator.isLeapYear(2024))
        XCTAssertFalse(CalendarDateTimeValidator.isLeapYear(2100))
        XCTAssertTrue(CalendarDateTimeValidator.isLeapYear(2000))

        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODate("2026-02-30"),
            .failure(.impossibleDate(year: 2026, month: 2, day: 30))
        )
        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODate("2025-02-29"),
            .failure(.impossibleDate(year: 2025, month: 2, day: 29))
        )
        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODate("2026-13-01"),
            .failure(.impossibleDate(year: 2026, month: 13, day: 1))
        )
        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODate("2026-04-31"),
            .failure(.impossibleDate(year: 2026, month: 4, day: 31))
        )
        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODate("2026-01-00"),
            .failure(.impossibleDate(year: 2026, month: 1, day: 0))
        )
        if case .success(let leapComponents) = CalendarDateTimeValidator.validateISODate("2024-02-29") {
            XCTAssertEqual(leapComponents.month, 2)
            XCTAssertEqual(leapComponents.day, 29)
        } else {
            XCTFail("2024-02-29 should be valid")
        }

        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODateTime("2026-11-29T25:00:00Z"),
            .failure(.impossibleTime(hour: 25, minute: 0, second: 0))
        )
        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODateTime("2026-11-29T24:00:00Z"),
            .failure(.impossibleTime(hour: 24, minute: 0, second: 0))
        )
        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODateTime("2026-11-29T12:60:00Z"),
            .failure(.impossibleTime(hour: 12, minute: 60, second: 0))
        )
        XCTAssertEqual(
            CalendarDateTimeValidator.validateISODateTime("2026-11-29T12:30:00+25:00"),
            .failure(.impossibleTimezoneOffset(hour: 25, minute: 0))
        )
        if case .success(let validDt) = CalendarDateTimeValidator.validateISODateTime("2026-11-29T23:59:59+09:00") {
            XCTAssertEqual(validDt.hour, 23)
            XCTAssertEqual(validDt.minute, 59)
            XCTAssertEqual(validDt.second, 59)
        } else {
            XCTFail("2026-11-29T23:59:59+09:00 should be valid")
        }

        let mappedRefusal = UserFacingCopy.refusalMessageKo(code: "invalid_datetime", fallback: "bad date")
        XCTAssertTrue(mappedRefusal.contains("날짜") && mappedRefusal.contains("시간"))
        let domainErr = DomainError.serverRefused(code: "invalid_datetime", message: "Feb 30")
        XCTAssertEqual(domainErr.userFacingMessageKo, mappedRefusal)
        XCTAssertEqual(domainErr.errorDescription, mappedRefusal)

        XCTAssertEqual(BoundedPaging.maxPageLimit, 100)
        XCTAssertEqual(BoundedPaging.defaultMessagePageLimit, 100)
        XCTAssertEqual(BoundedPaging.clampLimit(nil), 50)
        XCTAssertEqual(BoundedPaging.clampLimit(0), 1)
        XCTAssertEqual(BoundedPaging.clampLimit(-5), 1)
        XCTAssertEqual(BoundedPaging.clampLimit(40), 40)
        XCTAssertEqual(BoundedPaging.clampLimit(120), 100)
        XCTAssertEqual(BoundedPaging.clampLimit(999), 100)
        XCTAssertEqual(BoundedPaging.slice(Array(0..<10), limit: 3, offset: 4), [4, 5, 6])

        let tracker = ConcurrencyTracker()
        let (_, _, surfaceRepo) = try await Self.makeRepos(maxConcurrentAssets: 3)
        let imgData = Data("img".utf8)
        let imgSha = SHA256.hash(data: imgData).map { String(format: "%02x", $0) }.joined()

        WaveBMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["X-Content-SHA256": imgSha])!, imgData)
        }

        let gate = BoundedConcurrencyGate(maxConcurrent: 3)
        await withTaskGroup(of: Void.self) { group in
            for _ in 0..<12 {
                group.addTask {
                    try? await gate.withPermit {
                        _ = await tracker.enter()
                        try await Task.sleep(for: .milliseconds(15))
                        await tracker.exit()
                    }
                }
            }
        }
        let maxInFlight = await tracker.maxObserved()
        XCTAssertGreaterThanOrEqual(maxInFlight, 1)
        XCTAssertLessThanOrEqual(maxInFlight, 3)

        let item = VisualEvidenceItem(
            id: "shot-1.png",
            kind: "screenshot",
            mimeType: "image/png",
            sha256: imgSha,
            capturedAt: "2026-11-29T00:00:00Z",
            evidenceId: "ev-1"
        )
        let loadedBytes = try await surfaceRepo.fetchEvidenceImage(item)
        XCTAssertEqual(loadedBytes, imgData)
    }
}
