import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class ParityMockURLProtocol: URLProtocol, @unchecked Sendable {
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

private final class ParityInMemoryTokenStore: SecureTokenStore, @unchecked Sendable {
    private var tokens: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws { tokens[key] = token }
    func loadToken(forKey key: String) -> String? { tokens[key] }
    func deleteToken(forKey key: String) { tokens.removeValue(forKey: key) }
}

private final class ParityStubSigner: BiometricSigner, @unchecked Sendable {
    func existingPublicKey() -> String? { "pub" }
    func createKeyIfNeeded() throws -> String { "pub" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

final class BotParityTests: XCTestCase {
    func testLegacyCalendarPreservesUpcomingAndDistinguishesEmptyWindow() throws {
        let payload = """
        {"upcoming":[
          {"routineId":"scheduled","botId":"a","status":"upcoming","scheduledAtMs":1000},
          {"routineId":"running","botId":"b","status":"running","scheduledAtMs":2000}
        ]}
        """
        func mapped(_ json: String) throws -> ScheduleCalendarSnapshot {
            let dto = try JSONDecoder().decode(ScheduleCalendarResponseDTO.self, from: Data(json.utf8))
            return DtoMapper.mapScheduleCalendar(dto)
        }
        let legacy = try mapped(payload)
        XCTAssertNil(legacy.calendarOccurrences)
        XCTAssertEqual(legacy.upcomingRows.map(\.routineId), ["scheduled", "running"])
        XCTAssertEqual(legacy.upcomingHeading, "예정 및 실행 중")
        XCTAssertEqual(ScheduleCalendarSnapshot(upcoming: [try XCTUnwrap(legacy.upcoming.first)]).upcomingHeading, "예정된 실행")
        XCTAssertEqual(ScheduleCalendarSnapshot(upcoming: [try XCTUnwrap(legacy.upcoming.last)]).upcomingHeading, "실행 중")
        let empty = try mapped(payload.replacingOccurrences(of: "{\"upcoming\":", with: "{\"occurrences\":[],\"upcoming\":"))
        XCTAssertEqual(empty.calendarOccurrences, [])
        XCTAssertEqual(empty.upcomingRows.map(\.routineId), ["running"])
        XCTAssertEqual(empty.upcomingHeading, "실행 중")
        XCTAssertEqual(ScheduleCalendarSnapshot(upcoming: legacy.upcoming).upcomingRows, legacy.upcoming)
    }

    private func makeRepo(scope: MobileScope = .standard) async throws -> LiveAgentFlowRepository {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ParityMockURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let profileStore = RemoteProfileStore(tokenStore: ParityInMemoryTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok_test")
        _ = try await profileStore.selectProfile(id: profile.id)
        return LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: ParityStubSigner())
    }

    private func readBody(_ request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let n = stream.read(&buffer, maxLength: buffer.count)
            if n > 0 { data.append(buffer, count: n) } else { break }
        }
        return data
    }

    // MARK: - BB-6: Browser Events, Screenshots, Capabilities & Wall Banner

    func testAgUiDecodesDirectAndActivitySnapshotBrowserEvents() throws {
        let directStep = #"{"type":"bot.browser.step","botId":"bot-1","runId":"run-1","stepId":"step-1","kind":"open","url":"https://example.com/docs","origin":"https://example.com","title":"Docs","status":"succeeded","at":"2026-11-27T00:00:00Z","timestamp":10}"#
        let activityExtract = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"browser-step:step-2","activityType":"BOT_BROWSER_STEP","content":{"botId":"bot-1","runId":"run-1","stepId":"step-2","kind":"extract","url":"https://example.com/docs","origin":"https://example.com","status":"succeeded","summary":"Extracted untrusted text","at":"2026-11-27T00:00:01Z"},"replace":true,"timestamp":11}"#
        let activityShot = #"{"type":"ACTIVITY_SNAPSHOT","messageId":"browser-shot:art-1","activityType":"BOT_BROWSER_SCREENSHOT","content":{"botId":"bot-1","runId":"run-1","artifactId":"art-1","url":"https://example.com/docs","origin":"https://example.com","width":1280,"height":800,"redacted":false,"capturedAt":"2026-11-27T00:00:02Z"},"replace":true,"timestamp":12}"#
        let directWall = #"{"type":"bot.browser.wall","payload":{"botId":"bot-1","runId":"run-1","wallKind":"captcha","url":"https://example.com/challenge","origin":"https://example.com","siteEtld1":"example.com","signal":"turnstile","artifactId":"art-2","message":"사람 확인이 필요합니다.","at":"2026-11-27T00:00:03Z"},"timestamp":13}"#

        var state = AgUiSessionState(
            browserActivity: BotBrowserActivityState(
                capabilities: BotBrowserCapabilities(readEnabled: true, interactEnabled: false)
            )
        )
        for raw in [directStep, activityExtract, activityShot, directWall] {
            let event = try SseLineParser.decodeAgUiEvent(from: SseFrame(data: raw))
            state = AgUiStateReducer.apply(event, to: state)
        }

        XCTAssertEqual(state.browserActivity.steps.count, 2)
        XCTAssertEqual(state.browserActivity.steps[0].kind, .open)
        XCTAssertEqual(state.browserActivity.steps[0].kind.labelKo, "열기")
        XCTAssertEqual(state.browserActivity.steps[1].kind, .extract)
        XCTAssertEqual(state.browserActivity.webExtracts.count, 1)
        XCTAssertEqual(state.browserActivity.webExtracts[0].text, "Extracted untrusted text")
        XCTAssertEqual(state.browserActivity.latestScreenshot?.artifactId, "art-1")
        XCTAssertEqual(state.browserActivity.wallAlert?.wallKind, .captcha)
        XCTAssertEqual(state.browserActivity.wallAlert?.url, "https://example.com/challenge")
        XCTAssertEqual(state.browserActivity.activeScreenshotArtifactId, "art-2")
        XCTAssertEqual(BotBrowserWallAlert.canonicalTitleKo, "보안 확인이 필요해 브라우저 작업을 멈췄습니다")
        XCTAssertEqual(state.browserActivity.capabilities.statusLabelKo, "내장 브라우저 · 읽기 전용")

        // Reconnect snapshot clears transient steps/wall while keeping capabilities
        let snapshotEvent = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"STATE_SNAPSHOT","snapshot":{},"timestamp":20}"#)
        )
        state = AgUiStateReducer.apply(snapshotEvent, to: state)
        XCTAssertTrue(state.browserActivity.steps.isEmpty)
        XCTAssertNil(state.browserActivity.wallAlert)
        XCTAssertTrue(state.browserActivity.capabilities.readEnabled)
    }

    func testFetchBotDetailScreenshotAndResolveWallEndpoints() async throws {
        let repo = try await makeRepo()
        let pngStub = Data([0x89, 0x50, 0x4E, 0x47])

        ParityMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            if path == "/api/bots/bot-1" {
                let json = """
                {
                  "bot": { "botId": "bot-1", "slug": "scout", "displayName": "스카우트", "role": "research", "state": "active", "autonomyLevel": 0, "policyEpoch": 2 },
                  "capabilities": [
                    { "botId": "bot-1", "capability": "browser.read", "scopeJson": "{}" },
                    { "botId": "bot-1", "capability": "browser.interact", "scopeJson": "{}" }
                  ],
                  "routines": [
                    { "routineId": "rt-1", "title": "아침 뉴스 점검", "triggerKind": "schedule", "state": "paused", "watchDisabled": true, "cron": "0 9 * * 1-5", "timezone": "Asia/Seoul", "nextRunAtMs": 1764201600000, "consecutiveErrors": 0, "needsYouCardId": null }
                  ],
                  "deliverables": []
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            } else if path == "/api/bots/bot-1/browser/screenshots/art-9" {
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "image/png"])!, pngStub)
            } else if path == "/api/bots/bot-1/browser/wall/resolve" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["action"] as? String, "abort")
                XCTAssertEqual(body["runId"] as? String, "run-1")
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(#"{"ok":true,"botId":"bot-1","action":"abort","runId":"run-1","runState":"CANCELLED"}"#.utf8))
            }
            throw URLError(.badURL)
        }

        let detail = try await repo.fetchBotDetail(botId: "bot-1")
        XCTAssertTrue(detail.browserCapabilities.readEnabled)
        XCTAssertTrue(detail.browserCapabilities.interactEnabled)
        XCTAssertEqual(detail.browserCapabilities.statusLabelKo, "내장 브라우저 · 조작 확인 필요")
        XCTAssertEqual(detail.routines.count, 1)
        XCTAssertEqual(detail.routines[0].displayTitleKo, "아침 뉴스 점검")
        XCTAssertTrue(detail.routines[0].isPaused)

        let bytes = try await repo.fetchBrowserScreenshot(botId: "bot-1", artifactId: "art-9")
        XCTAssertEqual(bytes, pngStub)

        try await repo.resolveBrowserWall(botId: "bot-1", action: "abort", runId: "run-1")
        let paths = ParityMockURLProtocol.requests().compactMap { $0.url?.path }
        XCTAssertEqual(paths, ["/api/bots/bot-1", "/api/bots/bot-1/browser/screenshots/art-9", "/api/bots/bot-1/browser/wall/resolve"])
    }

    // MARK: - WF-5: Routines, Workflows & Handoff Routing

    func testWorkflowRunsHandoffsAndRoutineToggleContracts() async throws {
        let repo = try await makeRepo()

        ParityMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            if path == "/api/bots/workflows" {
                let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
                let queryMap = Dictionary(uniqueKeysWithValues: (components.queryItems ?? []).map { ($0.name, $0.value ?? "") })
                XCTAssertEqual(queryMap["includeDelegation"], "1")
                let json = """
                {
                  "workflows": [
                    {
                      "workflowRunId": "wfr_1",
                      "workflowId": "wf_daily",
                      "botId": "bot-1",
                      "status": "WAITING_HANDOFF",
                      "stepCount": 4,
                      "completedSteps": 1,
                      "currentStepIndex": 1,
                      "taint": 0,
                      "authorityCeiling": 2,
                      "policyEpoch": 1,
                      "createdAt": 1000,
                      "updatedAt": 2000
                    }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            } else if path == "/api/bots/workflows/wfr_1/steps" {
                let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
                let queryMap = Dictionary(uniqueKeysWithValues: (components.queryItems ?? []).map { ($0.name, $0.value ?? "") })
                XCTAssertEqual(queryMap["includeDelegation"], "1")
                let json = """
                {
                  "handoffs": [
                    {
                      "handoffId": "ho_1",
                      "workflowRunId": "wfr_1",
                      "stepIndex": 1,
                      "generation": 1,
                      "kind": "ask_owner",
                      "goalJson": "{\\"question\\":\\"초안을 발송할까요?\\"}",
                      "state": "dispatched",
                      "escalationCardId": null
                    }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            } else if path == "/api/bots/workflows/wfr_1/handoffs/ho_1/complete" {
                let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
                let queryMap = Dictionary(uniqueKeysWithValues: (components.queryItems ?? []).map { ($0.name, $0.value ?? "") })
                XCTAssertEqual(queryMap["includeDelegation"], "1")
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                let output = try XCTUnwrap(body["output"] as? [String: Any])
                XCTAssertEqual(output["decision"] as? String, "approve")
                XCTAssertEqual(output["approved"] as? Bool, true)
                let json = """
                {
                  "workflowRun": {
                    "workflowRunId": "wfr_1",
                    "workflowId": "wf_daily",
                    "botId": "bot-1",
                    "status": "RUNNING",
                    "stepCount": 4,
                    "completedSteps": 1,
                    "currentStepIndex": 1,
                    "delegation": {
                      "stepIndex": 1,
                      "generation": 1,
                      "delegationStatus": "PENDING",
                      "verificationPending": false
                    },
                    "verifiedStepIndexes": [0]
                  }
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            } else if path == "/api/bots/bot-1/routines/rt-1" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["paused"] as? Bool, false)
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(#"{"routineId":"rt-1","state":"active","paused":false}"#.utf8))
            }
            throw URLError(.badURL)
        }

        let runs = try await repo.fetchWorkflowRuns(botId: "bot-1")
        XCTAssertEqual(runs.count, 1)
        XCTAssertEqual(runs[0].status, .waitingHandoff)
        XCTAssertEqual(runs[0].stepProgressLabel, "2 / 4단계")
        XCTAssertTrue(runs[0].status.requiresHandoffAttention)

        let handoffs = try await repo.fetchWorkflowHandoffs(runId: "wfr_1")
        XCTAssertEqual(handoffs.count, 1)
        XCTAssertEqual(handoffs[0].goalText, "초안을 발송할까요?")
        XCTAssertTrue(handoffs[0].isActionable)

        let completed = try await repo.completeWorkflowHandoff(runId: "wfr_1", handoffId: "ho_1", decision: .approve, reason: nil)
        XCTAssertEqual(completed.status, .running)
        XCTAssertEqual(completed.stepProgressLabel, "2 / 4단계")
        XCTAssertEqual(completed.completedSteps, 1)
        XCTAssertEqual(completed.delegation?.delegationStatus, "PENDING")
        XCTAssertEqual(completed.delegation?.verificationPending, false)
        XCTAssertEqual(completed.verifiedStepIndexes, [0])

        let routine = try await repo.toggleBotRoutine(botId: "bot-1", routineId: "rt-1", paused: false)
        XCTAssertFalse(routine.isPaused)
        XCTAssertEqual(routine.state, "active")
    }

    // MARK: - CH-6: Connectors Health & OutboundSendPreview

    func testConnectorsDecodingAndOutboundSendPreviewFormatting() async throws {
        let repo = try await makeRepo()

        ParityMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/connectors" {
                let json = """
                {
                  "connectors": [
                    {
                      "id": "conn_slack",
                      "kind": "slack",
                      "label": "사내 Slack",
                      "transportMode": "socket",
                      "state": "connected",
                      "hasCredentials": true,
                      "accountLabel": "team-workspace",
                      "boundBotCount": 2,
                      "lastInboundAt": "2026-11-27T00:00:00Z",
                      "lastOutboundAt": null,
                      "lastError": null
                    },
                    {
                      "id": "conn_gmail",
                      "kind": "gmail",
                      "label": "업무 Gmail",
                      "transportMode": "oauth_polling",
                      "state": "paused",
                      "hasCredentials": true,
                      "accountLabel": "owner@example.com",
                      "boundBotCount": 1,
                      "lastInboundAt": null,
                      "lastOutboundAt": null,
                      "lastError": null
                    }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            } else if url.path == "/api/bots/approvals" {
                let json = """
                {
                  "approvals": [
                    {
                      "approvalId": "apr_send_1",
                      "cardId": "card_send_1",
                      "botId": "bot-1",
                      "botName": "비서 봇",
                      "runId": "run_send_1",
                      "actionId": "gmail.send",
                      "actionClass": "send",
                      "title": "메일 보내기",
                      "reversible": false,
                      "tainted": true,
                      "policyEpoch": 3,
                      "payloadSha256": "\(String(repeating: "a", count: 64))",
                      "sendPreview": {
                        "connectorId": "conn_gmail",
                        "kind": "gmail",
                        "accountLabel": "owner@example.com",
                        "recipientsOrTarget": ["partner@corp.com", "pm@corp.com"],
                        "subject": "주간 보고서 전달",
                        "bodyPreview": "안녕하세요, 이번 주 진행 상황입니다.",
                        "attachmentCount": 1,
                        "attachmentSha256s": ["0123456789abcdef"],
                        "threadId": "thr_1",
                        "payloadSha256": "\(String(repeating: "a", count: 64))"
                      }
                    }
                  ],
                  "cards": []
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            } else if url.path == "/api/tool-approvals" {
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(#"{"approvals":[]}"#.utf8))
            } else if url.path == "/api/inbox" {
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data("[]".utf8))
            }
            throw URLError(.badURL)
        }

        let connectors = try await repo.fetchConnectors()
        XCTAssertEqual(connectors.count, 2)
        XCTAssertEqual(connectors[0].kindDisplayKo, "Slack")
        XCTAssertEqual(connectors[0].stateLabelKo, "연결됨")
        XCTAssertEqual(connectors[0].transportLabelKo, "소켓 연결")
        XCTAssertEqual(connectors[1].kindDisplayKo, "Gmail")
        XCTAssertEqual(connectors[1].stateLabelKo, "멈춤")

        let approvals = try await repo.fetchPendingApprovals()
        XCTAssertEqual(approvals.count, 1)
        let preview = try XCTUnwrap(approvals[0].sendPreview)
        XCTAssertEqual(preview.formattedRecipientsTarget, "[Gmail] partner@corp.com, pm@corp.com")
        XCTAssertEqual(preview.subject, "주간 보고서 전달")
        XCTAssertEqual(preview.bodyPreview, "안녕하세요, 이번 주 진행 상황입니다.")
        XCTAssertEqual(preview.formattedAttachmentsKo, "1건 (01234567)")
    }

    // MARK: - BP-5: Bot Templates Gallery & Installed Bot Pause/Resume

    func testBotTemplatesCatalogAndBotPauseResumeEndpoints() async throws {
        let repo = try await makeRepo()

        ParityMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/bots/templates" {
                let json = """
                {
                  "asOf": 1764200000000,
                  "categories": [
                    { "id": "all", "labelKo": "전체" },
                    { "id": "personal_assistant", "labelKo": "개인 비서·채널" }
                  ],
                  "templates": [
                    {
                      "templateId": "daily_briefing",
                      "packId": "daily_briefing",
                      "packVersion": 1,
                      "galleryCategory": "personal_assistant",
                      "titleKo": "아침 브리핑·일정 요약 봇",
                      "summaryKo": "매일 아침 일정과 메일을 정리해 줍니다.",
                      "source": "builtin",
                      "firstStepsKo": ["캘린더 연결 확인"],
                      "bundledSkills": [{ "skillId": "brief", "nameKo": "브리핑 정리" }],
                      "defaultTriggers": [{ "label": "off", "whenKo": "평일 오전 8시" }],
                      "integrations": [{ "slot": "mail", "displayName": "Gmail", "requirement": "optional", "state": "not_connected" }],
                      "needsSetup": true
                    }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            } else if url.path == "/api/bots/bot-1" && request.httpMethod == "PATCH" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["state"] as? String, "paused")
                let json = """
                {
                  "bot": {
                    "botId": "bot-1",
                    "slug": "scout",
                    "displayName": "스카우트",
                    "role": "research",
                    "state": "paused",
                    "autonomyLevel": 0,
                    "policyEpoch": 2
                  }
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let catalog = try await repo.fetchBotTemplates(botId: nil)
        XCTAssertEqual(catalog.categories.map(\.labelKo), ["전체", "개인 비서·채널"])
        XCTAssertEqual(catalog.templates.count, 1)
        XCTAssertEqual(catalog.templates[0].titleKo, "아침 브리핑·일정 요약 봇")
        XCTAssertEqual(catalog.templates[0].categoryLabelKo, "개인 비서·채널")
        XCTAssertEqual(catalog.templates[0].defaultTriggerWhenKo, "평일 오전 8시")

        let pausedBot = try await repo.toggleBotState(botId: "bot-1", active: false)
        XCTAssertEqual(pausedBot.state, .paused)
        XCTAssertEqual(pausedBot.cardState, .paused)
    }

    // MARK: - Action Gating & Reducer Proofs

    func testMobileActionGatingEnforcesReadonlyBootHoldAndGlobalHalt() async throws {
        // 1. mobile:readonly blocks all mutations
        XCTAssertFalse(MobileBotActionGate.canToggleBotState(scope: .readonly, estopActive: false))
        XCTAssertFalse(MobileBotActionGate.canToggleBotRoutine(scope: .readonly, estopActive: false, hostMode: .normal, currentlyPaused: false))
        XCTAssertFalse(MobileBotActionGate.canResolveWorkflowHandoff(scope: .readonly, estopActive: false, hostMode: .normal))
        XCTAssertFalse(MobileBotActionGate.canApproveOutboundSend(scope: .readonly, estopActive: false, hostMode: .normal))
        XCTAssertFalse(MobileBotActionGate.canResolveBrowserWall(scope: .readonly, estopActive: false))

        // 2. 전체 봇 멈춤 (estopActive) blocks all mutations even for mobile:standard (mobile:rw)
        XCTAssertFalse(MobileBotActionGate.canToggleBotState(scope: .standard, estopActive: true))
        XCTAssertFalse(MobileBotActionGate.canToggleBotRoutine(scope: .standard, estopActive: true, hostMode: .normal, currentlyPaused: true))
        XCTAssertFalse(MobileBotActionGate.canResolveWorkflowHandoff(scope: .standard, estopActive: true, hostMode: .normal))
        XCTAssertFalse(MobileBotActionGate.canApproveOutboundSend(scope: .standard, estopActive: true, hostMode: .normal))
        XCTAssertFalse(MobileBotActionGate.canResolveBrowserWall(scope: .standard, estopActive: true))

        // 3. boot-hold suppresses routine resume, workflow handoff, and outbound send approval
        XCTAssertFalse(MobileBotActionGate.canToggleBotRoutine(scope: .standard, estopActive: false, hostMode: .bootHold, currentlyPaused: true))
        XCTAssertTrue(MobileBotActionGate.canToggleBotRoutine(scope: .standard, estopActive: false, hostMode: .bootHold, currentlyPaused: false))
        XCTAssertFalse(MobileBotActionGate.canResolveWorkflowHandoff(scope: .standard, estopActive: false, hostMode: .bootHold))
        XCTAssertFalse(MobileBotActionGate.canApproveOutboundSend(scope: .standard, estopActive: false, hostMode: .bootHold))

        // 4. Normal mobile:rw with !estopActive & !boot-hold allows controls
        XCTAssertTrue(MobileBotActionGate.canToggleBotState(scope: .standard, estopActive: false))
        XCTAssertTrue(MobileBotActionGate.canToggleBotRoutine(scope: .standard, estopActive: false, hostMode: .normal, currentlyPaused: true))
        XCTAssertTrue(MobileBotActionGate.canResolveWorkflowHandoff(scope: .standard, estopActive: false, hostMode: .normal))
        XCTAssertTrue(MobileBotActionGate.canApproveOutboundSend(scope: .standard, estopActive: false, hostMode: .normal))

        // 5. Repository client-side readonly guard throws mobile_readonly before hitting network
        let readonlyRepo = try await makeRepo(scope: .readonly)
        ParityMockURLProtocol.configure { _ in
            XCTFail("Readonly session must not dispatch mutation HTTP request")
            throw URLError(.cancelled)
        }
        do {
            _ = try await readonlyRepo.toggleBotState(botId: "bot-1", active: false)
            XCTFail("Expected mobile_readonly error")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        do {
            _ = try await readonlyRepo.toggleBotRoutine(botId: "bot-1", routineId: "rt-1", paused: false)
            XCTFail("Expected mobile_readonly error")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        do {
            _ = try await readonlyRepo.completeWorkflowHandoff(runId: "wfr_1", handoffId: "ho_1", decision: .approve, reason: nil)
            XCTFail("Expected mobile_readonly error")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
    }

    func testBotsReducerHandlesWorkflowHandoffRoutineAndCatalogTransitions() {
        let reducer = BotsReducer()
        let bot = BotSummary(
            id: "bot-1",
            slug: "scout",
            displayName: "스카우트",
            role: "research",
            state: .idle,
            cardState: .idle,
            autonomyLevel: 0,
            policyEpoch: 1,
            pendingApprovals: 0
        )
        let loaded = reducer.reduce(state: BotsState(), intent: .loaded([bot]))
        let selected = reducer.reduce(state: loaded.state, intent: .selectBot("bot-1"))
        XCTAssertEqual(selected.effects, [.fetchBotDetail(botId: "bot-1"), .fetchWorkflowRuns(botId: "bot-1")])

        let routine = BotRoutineSummary(routineId: "rt-1", title: "매일 브리핑", watchDisabled: true)
        let detail = BotDetailSnapshot(
            bot: bot,
            deliverables: [],
            routines: [routine],
            browserCapabilities: BotBrowserCapabilities(readEnabled: true, interactEnabled: false)
        )
        let detailed = reducer.reduce(state: selected.state, intent: .botDetailLoaded(botId: "bot-1", detail: detail))
        XCTAssertEqual(detailed.state.routinesByBotId["bot-1"], [routine])
        XCTAssertTrue(detailed.state.browserCapabilitiesByBotId["bot-1"]?.readEnabled == true)

        let toggledRoutine = reducer.reduce(
            state: detailed.state,
            intent: .routineToggled(botId: "bot-1", routine: routine.withPaused(false, state: "active"))
        )
        XCTAssertFalse(toggledRoutine.state.routinesByBotId["bot-1"]?.first?.isPaused ?? true)

        let waitingRun = WorkflowRunSummary(
            workflowRunId: "wfr_1",
            workflowId: "wf_1",
            botId: "bot-1",
            status: .waitingHandoff,
            stepCount: 3,
            completedSteps: 1,
            currentStepIndex: 1
        )
        let wfLoaded = reducer.reduce(state: toggledRoutine.state, intent: .workflowsLoaded([waitingRun]))
        XCTAssertEqual(wfLoaded.effects, [.fetchWorkflowHandoffs(runId: "wfr_1")])
    }

    func testUnifiedStatusTonesForBotsRoomsAndRoutines() {
        XCTAssertEqual(CardState.idle.tone, .done)
        XCTAssertEqual(CardState.paused.tone, .failed)
        XCTAssertEqual(BotCharacterState.idle.tone, .done)
        XCTAssertEqual(BotCharacterState.paused.tone, .failed)
        XCTAssertEqual(BotCharacterState.estopped.tone, .failed)

        let readyRoom = RoomSummary(id: "r1", name: "회의", mode: "pipeline", state: "IDLE", memberCount: 2, maxHops: 6)
        let haltedRoom = RoomSummary(id: "r2", name: "멈춤", mode: "pipeline", state: "HALTED", memberCount: 2, maxHops: 6)
        let pausedRoom = RoomSummary(id: "r3", name: "일시멈춤", mode: "pipeline", state: "PAUSED", memberCount: 2, maxHops: 6)
        let archivedRoom = RoomSummary(id: "r4", name: "보관", mode: "pipeline", state: "ARCHIVED", memberCount: 2, maxHops: 6)
        XCTAssertEqual(readyRoom.statusTone, .done)
        XCTAssertEqual(haltedRoom.statusTone, .failed)
        XCTAssertEqual(pausedRoom.statusTone, .failed)
        XCTAssertEqual(archivedRoom.statusTone, .idle)

        let pausedRoutine = BotRoutineSummary(routineId: "rt-p", title: "루틴", state: "paused", watchDisabled: true)
        let activeRoutine = BotRoutineSummary(routineId: "rt-a", title: "루틴", state: "active", watchDisabled: false)
        XCTAssertEqual(pausedRoutine.statusTone, .failed)
        XCTAssertEqual(activeRoutine.statusTone, .done)

        let offAutomation = BotAutomationSummary(id: "a1", name: "자동화", enabled: false)
        let onAutomation = BotAutomationSummary(id: "a2", name: "자동화", enabled: true)
        XCTAssertEqual(offAutomation.stateTone, .failed)
        XCTAssertEqual(onAutomation.stateTone, .done)
    }

    func testReadOnlyBotProfilePresetsSurviveReloadWithoutAvatarWrites() async throws {
        XCTAssertEqual(Set(BotProfilePreset.allCases.map(\.localizedLabelKo)).count, 16)
        let seeds = (0..<16).map { "preset:\($0)" } + [
            "preset:16", "preset:-1", "preset:01", "preset:+2", "preset: 1", "preset:7 ", "legacy", "img:custom.png"
        ]
        let rows = seeds.enumerated().map { index, seed in
            ["botId": "id-\(index)", "slug": "worker-\(index)", "displayName": "봇 \(index)", "avatarSeed": seed]
        }
        let payload = try JSONSerialization.data(withJSONObject: ["bots": rows])
        ParityMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/bots")
            XCTAssertEqual(request.httpMethod, "GET")
            return (try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)), payload)
        }
        for _ in 0..<2 {
            let repo = try await makeRepo()
            let bots = try await repo.fetchBots()
            XCTAssertEqual(bots.count, seeds.count)
            XCTAssertEqual(bots.compactMap(\.avatarPreset), BotProfilePreset.allCases)
            XCTAssertEqual(bots.compactMap { $0.avatarPreset?.rawValue }, Array(0..<16))
            XCTAssertTrue(bots.dropFirst(16).allSatisfy { $0.avatarPreset == nil && $0.avatarURL == nil })
            XCTAssertEqual(try JSONDecoder().decode([BotSummary].self, from: JSONEncoder().encode(bots)), bots)
        }
        XCTAssertEqual(ParityMockURLProtocol.requests().count, 2)
    }

    func testFetchBotsFiltersArchivedAndRoutineMetaAndNestedPatchDecode() async throws {
        let repo = try await makeRepo()

        ParityMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/bots" {
                let json = """
                {
                  "bots": [
                    { "botId": "bot-active", "slug": "qa-bot", "displayName": "QA 봇", "state": "active" },
                    { "botId": "bot-deleted", "slug": "old-bot", "displayName": "삭제된 봇", "state": "archived" }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            } else if url.path == "/api/bots/bot-active/routines/rt-meta" {
                let json = """
                {
                  "routine": {
                    "routineId": "rt-meta",
                    "state": "paused",
                    "paused": true,
                    "watchDisabled": true,
                    "meta": {
                      "name": "매일 QA 점검",
                      "scheduleExpr": "0 9 * * *",
                      "scheduleKind": "cron",
                      "timezone": "Asia/Seoul"
                    }
                  }
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let bots = try await repo.fetchBots()
        XCTAssertEqual(bots.map(\.id), ["bot-active"])
        XCTAssertNil(bots.first?.avatarPreset)

        let routine = try await repo.toggleBotRoutine(botId: "bot-active", routineId: "rt-meta", paused: true)
        XCTAssertEqual(routine.title, "매일 QA 점검")
        XCTAssertEqual(routine.cron, "0 9 * * *")
        XCTAssertEqual(routine.timezone, "Asia/Seoul")
        XCTAssertTrue(routine.isPaused)
    }

    func testScheduleCalendarRangeQuerySendsWindowAndMapsOccurrences() async throws {
        let repo = try await makeRepo(scope: .standard)
        let recorder = ScheduleQueryRecorder()
        ParityMockURLProtocol.configure { request in
            let url = request.url!
            guard url.path == "/api/schedules/calendar" else { throw URLError(.badURL) }
            recorder.record(URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? [])
            let json = """
            {
              "timezone": "Asia/Seoul",
              "routines": [],
              "upcoming": [],
              "occurrences": [
                {"id": "run:r-1", "routineId": "bot-1:rt-a", "botId": "bot-1", "botName": "딥 드릴", "title": "주간 요약", "scheduledAtMs": 1765524600000, "status": "completed", "runId": "r-1", "scheduleSummary": "매주 금 16:30"},
                {"routineId": "bot-2:rt-b", "botId": "bot-2", "title": "아침 점검", "scheduledAtMs": 1765670400000, "status": "paused"}
              ]
            }
            """
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
        }

        let cal = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: 1765119600000, endMs: 1765724400000)
        let query = recorder.last
        XCTAssertEqual(query["startMs"], "1765119600000")
        XCTAssertEqual(query["endMs"], "1765724400000")
        XCTAssertEqual(query["tzOffsetMinutes"], "540")
        XCTAssertEqual(cal.occurrences.count, 2)
        XCTAssertEqual(cal.occurrences[0].id, "run:r-1")
        XCTAssertEqual(cal.occurrences[0].runId, "r-1")
        XCTAssertEqual(cal.occurrences[0].statusLabel, "완료")
        XCTAssertEqual(cal.occurrences[1].id, "occ:bot-2:rt-b:1765670400000")
        XCTAssertEqual(cal.occurrences[1].botName, "bot-2")
        XCTAssertTrue(cal.occurrences[1].isPaused)
        XCTAssertEqual(cal.occurrences[1].statusLabel, "일시정지")

        _ = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540)
        XCTAssertNil(recorder.last["startMs"])
        XCTAssertNil(recorder.last["endMs"])

        _ = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: 1765724400000, endMs: 1765119600000)
        XCTAssertNil(recorder.last["startMs"])
    }

    func testScheduleCalendarParseCrudAndRunNow() async throws {
        XCTAssertTrue(MobileBotActionGate.canManageBotRoutines(scope: .standard, estopActive: false, hostMode: .normal))
        XCTAssertFalse(MobileBotActionGate.canManageBotRoutines(scope: .readonly, estopActive: false, hostMode: .normal))
        XCTAssertTrue(MobileBotActionGate.canRunBotRoutineNow(scope: .standard, estopActive: false, hostMode: .normal))
        XCTAssertFalse(MobileBotActionGate.canRunBotRoutineNow(scope: .standard, estopActive: false, hostMode: .bootHold))

        let repo = try await makeRepo(scope: .standard)
        ParityMockURLProtocol.configure { request in
            let url = request.url!
            if url.path == "/api/schedules/calendar" {
                let json = """
                {
                  "timezone": "Asia/Seoul",
                  "routines": [
                    {
                      "routineId": "bot-1:rt-deep",
                      "botId": "bot-1",
                      "botName": "기능 감시 봇",
                      "title": "업스트림 기능 비교",
                      "promptMd": "신규 기능 비교 및 반영 제안",
                      "scheduleMode": "daily",
                      "timeOfDay": "22:00",
                      "cron": "0 22 * * *",
                      "scheduleSummary": "매일 22:00",
                      "deepDrill": true,
                      "paused": false
                    },
                    {
                      "routineId": "bot-1:rt-explicit-off",
                      "botId": "bot-1",
                      "botName": "딥 드릴 봇",
                      "title": "단일 패스 점검",
                      "deepDrill": false,
                      "botExecutionMode": "rewrite_and_execute",
                      "paused": false
                    }
                  ],
                  "upcoming": [
                    {
                      "routineId": "bot-1:rt-deep",
                      "botId": "bot-1",
                      "botName": "기능 감시 봇",
                      "title": "업스트림 기능 비교",
                      "scheduledAtMs": 1796400000000,
                      "status": "upcoming",
                      "scheduleSummary": "매일 22:00"
                    }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if url.path == "/api/schedules/parse" {
                let json = """
                {
                  "title": "업스트림 기능 비교 분석",
                  "promptMd": "매일 밤 10시 딥드릴로 업스트림 기능 비교 분석",
                  "scheduleMode": "daily",
                  "timeOfDay": "22:00",
                  "cron": "0 22 * * *",
                  "timezone": "Asia/Seoul",
                  "deepDrill": true,
                  "scheduleSummary": "매일 22:00"
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if url.path == "/api/bots/bot-1/routines" && request.httpMethod == "POST" {
                let json = """
                {
                  "routineId": "bot-1:rt-new",
                  "botId": "bot-1",
                  "routine": {
                    "routineId": "bot-1:rt-new",
                    "botId": "bot-1",
                    "title": "업스트림 기능 비교 분석",
                    "cron": "0 22 * * *",
                    "deepDrill": true,
                    "paused": false
                  }
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 201, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if url.path == "/api/bots/bot-1/routines/bot-1:rt-new/run" && request.httpMethod == "POST" {
                let json = """
                {"runId": "run-live-1", "state": "RUNNING"}
                """
                return (HTTPURLResponse(url: url, statusCode: 201, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if url.path == "/api/bots/bot-1/routines/bot-1:rt-new" && request.httpMethod == "DELETE" {
                let json = """
                {"ok": true, "deleted": true}
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let cal = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540)
        XCTAssertEqual(cal.routines.count, 2)
        XCTAssertEqual(cal.routines.first?.deepDrill, true)
        XCTAssertEqual(cal.routines.last?.deepDrill, false)
        XCTAssertEqual(cal.upcoming.count, 1)
        XCTAssertNil(cal.calendarOccurrences)
        XCTAssertEqual(cal.upcomingRows, cal.upcoming)

        let parsed = try await repo.parseNaturalLanguageSchedule(text: "매일 밤 10시 딥드릴로 업스트림 기능 비교 분석", tzOffsetMinutes: 540)
        XCTAssertTrue(parsed.deepDrill)
        XCTAssertEqual(parsed.cron, "0 22 * * *")

        let created = try await repo.createBotRoutine(
            botId: "bot-1",
            spec: RoutineWriteSpec(title: parsed.title, promptMd: parsed.promptMd, cron: parsed.cron, deepDrill: true)
        )
        XCTAssertTrue(created.deepDrill)

        let runId = try await repo.runBotRoutineNow(botId: "bot-1", routineId: created.routineId)
        XCTAssertEqual(runId, "run-live-1")

        try await repo.deleteBotRoutine(botId: "bot-1", routineId: created.routineId)

        let readonlyRepo = try await makeRepo(scope: .readonly)
        ParityMockURLProtocol.configure { _ in
            XCTFail("Readonly session must not call POST /api/schedules/parse")
            throw URLError(.cancelled)
        }
        do {
            _ = try await readonlyRepo.parseNaturalLanguageSchedule(text: "매일 밤 10시 점검", tzOffsetMinutes: 540)
            XCTFail("Expected mobile_readonly error")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
    }
}

private final class ScheduleQueryRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [String: String] = [:]

    func record(_ queryItems: [URLQueryItem]) {
        lock.lock()
        defer { lock.unlock() }
        items = Dictionary(queryItems.map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { _, last in last })
    }

    var last: [String: String] {
        lock.lock()
        defer { lock.unlock() }
        return items
    }
}
