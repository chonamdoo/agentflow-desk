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

    func testWorkflowHandoffApproveAndDenyPostDecisionBody() async throws {
        let repo = try await makeRepo()
        let path = "/api/bots/workflows/wfr_1/handoffs/ho_1/complete"

        for (resolution, decision, approved) in [(ApprovalResolution.approve, "approve", true), (.deny, "deny", false)] {
            ParityMockURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                let output = try XCTUnwrap(body["output"] as? [String: Any])
                XCTAssertEqual(output["decision"] as? String, decision)
                XCTAssertEqual(output["approved"] as? Bool, approved)
                let json = """
                {
                  "workflowRun": {
                    "workflowRunId": "wfr_1",
                    "workflowId": "wf_daily",
                    "botId": "bot-1",
                    "status": "RUNNING",
                    "stepCount": 4,
                    "completedSteps": 1,
                    "currentStepIndex": 1
                  }
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }

            _ = try await repo.completeWorkflowHandoff(runId: "wfr_1", handoffId: "ho_1", decision: resolution, reason: nil)
            XCTAssertEqual(ParityMockURLProtocol.requests().compactMap { $0.url?.path }, [path])
        }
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
                      "scheduleMode": "weekly",
                      "daysOfWeek": ["mon", "wed", "FRI", 7, "화"],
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
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["paused"] as? Bool, true)
                XCTAssertEqual(body["timezone"] as? String, "America/New_York")
                XCTAssertEqual(body["timezoneRule"] as? String, "local")
                let json = """
                {
                  "routineId": "bot-1:rt-new",
                  "botId": "bot-1",
                  "routine": {
                    "routineId": "bot-1:rt-new",
                    "botId": "bot-1",
                    "title": "업스트림 기능 비교 분석",
                    "cron": "0 22 * * *",
                    "timezone": "America/New_York",
                    "timezoneRule": "local",
                    "deepDrill": true,
                    "paused": true
                  }
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 201, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if url.path == "/api/bots/bot-1/routines/bot-1:rt-new" && request.httpMethod == "PATCH" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertNil(body["paused"])
                XCTAssertNil(body["scheduleMode"])
                XCTAssertNil(body["timeOfDay"])
                XCTAssertNil(body["daysOfWeek"])
                XCTAssertNil(body["dayOfMonth"])
                XCTAssertNil(body["cron"])
                XCTAssertNil(body["timezone"])
                XCTAssertNil(body["timezoneRule"])
                XCTAssertNil(body["deepDrill"])
                XCTAssertEqual(body["title"] as? String, "업스트림 기능 비교 수정")
                let json = """
                {
                  "routineId": "bot-1:rt-new",
                  "botId": "bot-1",
                  "paused": true,
                  "state": "paused",
                  "routine": {
                    "routineId": "bot-1:rt-new",
                    "botId": "bot-1",
                    "title": "업스트림 기능 비교 수정",
                    "cron": "0 22 * * *",
                    "timezone": "UTC",
                    "deepDrill": true,
                    "paused": true
                  }
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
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
        XCTAssertEqual(cal.routines.first?.timezoneRule, nil)
        XCTAssertEqual(cal.routines.first?.effectiveTimezoneRule, "legacy")
        XCTAssertEqual(cal.routines.first?.deepDrill, true)
        XCTAssertEqual(cal.routines.last?.deepDrill, false)
        XCTAssertEqual(cal.routines.last?.daysOfWeek, [0, 1, 2, 3, 5])
        XCTAssertEqual(cal.upcoming.count, 1)
        XCTAssertNil(cal.calendarOccurrences)
        XCTAssertEqual(cal.upcomingRows, cal.upcoming)

        let parsed = try await repo.parseNaturalLanguageSchedule(text: "매일 밤 10시 딥드릴로 업스트림 기능 비교 분석", tzOffsetMinutes: 540)
        XCTAssertTrue(parsed.deepDrill)
        XCTAssertEqual(parsed.cron, "0 22 * * *")

        let created = try await repo.createBotRoutine(
            botId: "bot-1",
            spec: RoutineWriteSpec(
                title: parsed.title,
                promptMd: parsed.promptMd,
                cron: parsed.cron,
                timezone: "America/New_York",
                deepDrill: true,
                paused: true
            )
        )
        XCTAssertTrue(created.deepDrill)
        XCTAssertTrue(created.isPaused)
        XCTAssertEqual(created.timezone, "America/New_York")

        let updated = try await repo.updateBotRoutine(
            botId: "bot-1",
            routineId: created.routineId,
            spec: RoutineWriteSpec(
                title: "업스트림 기능 비교 수정",
                promptMd: parsed.promptMd,
                cron: parsed.cron,
                timezone: "UTC",
                deepDrill: true,
                paused: nil,
                omitScheduleFields: true,
                omitTimezone: true,
                omitDeepDrill: true
            )
        )
        XCTAssertTrue(updated.isPaused)
        XCTAssertEqual(updated.timezone, "UTC")
        XCTAssertEqual(updated.title, "업스트림 기능 비교 수정")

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

    func testSchedulePreviewContractOldServerAndReadonly() async throws {
        let repo = try await makeRepo(scope: .standard)
        ParityMockURLProtocol.configure { request in
            let url = request.url!
            if url.path == "/api/schedules/preview" && request.httpMethod == "POST" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(Set(body.keys), ["timezoneRule", "timezone", "scheduleMode", "timeOfDay"])
                XCTAssertEqual(body["timezoneRule"] as? String, "local")
                XCTAssertEqual(body["timezone"] as? String, "Asia/Kolkata")
                XCTAssertEqual(body["scheduleMode"] as? String, "daily")
                XCTAssertEqual(body["timeOfDay"] as? String, "09:00")
                let json = """
                {
                  "timezoneRule": "local",
                  "timezone": "Asia/Kolkata",
                  "nextRunsMs": [1784086200000, 1784172600000, 1784259000000]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }
        let response = try await repo.previewScheduleNextRuns(
            SchedulePreviewRequest(
                timezone: "Asia/Kolkata",
                scheduleMode: "daily",
                timeOfDay: "09:00"
            )
        )
        XCTAssertEqual(response.timezoneRule, "local")
        XCTAssertEqual(response.timezone, "Asia/Kolkata")
        XCTAssertEqual(response.nextRunsMs, [1784086200000, 1784172600000, 1784259000000])

        ParityMockURLProtocol.configure { request in
            let url = request.url!
            return (HTTPURLResponse(url: url, statusCode: 404, httpVersion: nil, headerFields: nil)!, Data("{}".utf8))
        }
        do {
            _ = try await repo.previewScheduleNextRuns(
                SchedulePreviewRequest(timezone: "Asia/Seoul", scheduleMode: "daily", timeOfDay: "09:00")
            )
            XCTFail("Expected preview_unsupported for HTTP 404")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "preview_unsupported")
        }

        let readonlyRepo = try await makeRepo(scope: .readonly)
        ParityMockURLProtocol.configure { _ in
            XCTFail("Readonly session must not call POST /api/schedules/preview")
            throw URLError(.cancelled)
        }
        do {
            _ = try await readonlyRepo.previewScheduleNextRuns(
                SchedulePreviewRequest(timezone: "Asia/Seoul", scheduleMode: "daily", timeOfDay: "09:00")
            )
            XCTFail("Expected mobile_readonly error")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
    }
}
