import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures

private final class MockHealthStudioURLProtocol: URLProtocol, @unchecked Sendable {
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

private final class InMemoryHealthStudioTokenStore: SecureTokenStore, @unchecked Sendable {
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

final class HealthStudioTests: XCTestCase {
    private let specSha = String(repeating: "a", count: 64)
    private let benchSha = String(repeating: "b", count: 64)

    private func makeLiveRepo(scope: MobileScope = .standard) async throws -> LiveHealthStudioRepository {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockHealthStudioURLProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profileStore = RemoteProfileStore(tokenStore: InMemoryHealthStudioTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail8f2.ts.net",
            label: "Mac Studio",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail8f2.ts.net")),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_health_token")
        _ = try await profileStore.selectProfile(id: profile.id)
        return LiveHealthStudioRepository(apiClient: apiClient, profileStore: profileStore)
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

    private func sampleHealthSummaryJSON(windowDays: Int = 30) -> String {
        """
        {
          "schemaVersion": "bot-skill-health/1",
          "generatedAt": "2026-12-03T08:00:00Z",
          "windowDays": \(windowDays),
          "bundledSkillCount": 12,
          "summary": {
            "windowDays": \(windowDays),
            "totalBots": 2,
            "healthyBots": 1,
            "degradedBots": 0,
            "failingBots": 1,
            "idleBots": 0,
            "totalPinnedSkills": 3,
            "openOrphanedMessages": 1,
            "overallCacheHitRatio": 0.725
          },
          "bots": [
            {
              "botId": "bot-coder",
              "slug": "coder",
              "displayName": "코딩 전문가",
              "state": "active",
              "pinnedSkillCount": 2,
              "totalAssistantMessages": 20,
              "doneCount": 20,
              "failedCount": 0,
              "openCount": 0,
              "successRate": 1.0,
              "usageTurns": 20,
              "inputTokens": 12000,
              "cacheReadTokens": 45000,
              "cacheWriteTokens": 3000,
              "cacheHitRatio": 0.75,
              "estimatedCostUsd": 1.25,
              "healthStatus": "healthy"
            },
            {
              "botId": "bot-ops",
              "slug": "ops",
              "displayName": "운영 전문가",
              "state": "active",
              "pinnedSkillCount": 1,
              "totalAssistantMessages": 5,
              "doneCount": 1,
              "failedCount": 3,
              "openCount": 1,
              "successRate": 0.25,
              "usageTurns": 5,
              "inputTokens": 4000,
              "cacheReadTokens": 2000,
              "cacheWriteTokens": 500,
              "cacheHitRatio": 0.3077,
              "estimatedCostUsd": 0.0042,
              "healthStatus": "failing"
            }
          ],
          "skills": [
            {
              "skillId": "af-skill-review",
              "pinnedBotCount": 2,
              "bundledPresent": true,
              "activeBots": ["bot-coder", "bot-ops"],
              "healthyBots": 1,
              "failingBots": 1
            }
          ]
        }
        """
    }

    private func sampleReproPlanJSON(planId: String = "repro-abc123-deadbeef", notAfRunDone: Bool = true) -> String {
        """
        {
          "schemaVersion": "oncall-repro/1",
          "planId": "\(planId)",
          "createdAt": "2026-12-03T08:01:00Z",
          "updatedAt": "2026-12-03T08:01:00Z",
          "title": "봇 대화 화면 503 오류",
          "incidentSummary": "봇 상세에서 503 응답이 반복됩니다.",
          "surface": "ios",
          "severity": "high",
          "baselineRef": "HEAD~1",
          "targetRef": "main",
          "affectedRoute": "/api/bots/health-summary",
          "targetUrl": "https://example.com/bots",
          "executionMode": "read_only_sandbox",
          "approvalStatus": "awaiting_owner_approval",
          "decisionActor": null,
          "decisionReason": null,
          "decidedAt": null,
          "signals": {
            "httpStatuses": [503],
            "errorClasses": ["TimeoutError"],
            "routes": ["/api/bots/health-summary"],
            "selectors": ["ios-id:health-studio-screen"],
            "candidateRefs": ["edee263"],
            "featureMapJourneys": ["health_studio"]
          },
          "steps": [
            {
              "stepIndex": 1,
              "id": "step-1",
              "title": "기준 커밋 응답 확인",
              "tool": "http_probe",
              "targetRef": "HEAD~1",
              "actionSummary": "읽기 전용 상태 확인을 수행합니다.",
              "readOnly": true,
              "requiresApproval": true,
              "maxDurationSec": 30
            }
          ],
          "evidenceReceipt": {
            "specSha256": "\(specSha)",
            "redactionApplied": true,
            "redactedFieldCount": 2,
            "paidLlmCalls": 0,
            "autoMutate": false,
            "notAfRunDone": \(notAfRunDone ? "true" : "false"),
            "verifiedScope": ["secret_redaction_clean", "git_refs_validated"],
            "unverifiedScope": ["live_sandbox_execution_not_run"]
          }
        }
        """
    }

    private func sampleHillClimbJSON() -> String {
        """
        {
          "schemaVersion": "hill-climb-summary/1",
          "generatedAt": "2026-12-03T08:02:00Z",
          "hardMaxRoundsCap": 3,
          "offlineLayerZeroDefault": true,
          "totalRuns": 1,
          "passingRuns": 1,
          "escalatedRuns": 0,
          "runs": [
            {
              "runId": "hc-review-01",
              "skillId": "af-skill-review",
              "skillVersion": "1.2.0",
              "verdict": "PASS",
              "baselineScore": 0.72,
              "bestScore": 0.86,
              "skillLift": 0.14,
              "roundsExecuted": 2,
              "maxRounds": 3,
              "hardMaxRoundsCap": 3,
              "cumulativeRoundsUsed": 2,
              "paidLlmCalls": 0,
              "benchmarkSha256": "\(benchSha)",
              "blindAbWinner": "candidate",
              "requiresOwnerApprovalToSwapPin": true,
              "updatedAt": "2026-12-03T08:02:00Z",
              "rounds": [
                {
                  "roundNumber": 1,
                  "candidateLabel": "prompt_guard_v1",
                  "incumbentScore": 0.72,
                  "candidateScore": 0.80,
                  "scoreDelta": 0.08,
                  "accepted": true,
                  "reason": "monotonic improvement",
                  "estimatedCostUsd": 0.0
                },
                {
                  "roundNumber": 2,
                  "candidateLabel": "prompt_guard_v2",
                  "incumbentScore": 0.80,
                  "candidateScore": 0.86,
                  "scoreDelta": 0.06,
                  "accepted": true,
                  "reason": "monotonic improvement",
                  "estimatedCostUsd": 0.0
                }
              ]
            }
          ]
        }
        """
    }

    func testLiveRepositoryDecodesAllFourEndpointsMatchingCanonicalWireContract() async throws {
        let repo = try await makeLiveRepo(scope: .standard)

        MockHealthStudioURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            let makeResp: (Int) throws -> HTTPURLResponse = { status in
                try XCTUnwrap(HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"]))
            }
            XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer cds_health_token")

            switch (request.httpMethod, path) {
            case ("GET", "/api/bots/health-summary"):
                let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
                XCTAssertEqual(items.first(where: { $0.name == "days" })?.value, "30")
                return (try makeResp(200), Data(self.sampleHealthSummaryJSON(windowDays: 30).utf8))
            case ("GET", "/api/oncall/repro-runs"):
                let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
                XCTAssertEqual(items.first(where: { $0.name == "limit" })?.value, "50")
                let json = """
                {"schemaVersion":"oncall-repro/1","generatedAt":"2026-12-03T08:01:00Z","total":1,"awaitingApproval":1,"approved":0,"rejected":0,"runs":[\(self.sampleReproPlanJSON())]}
                """
                return (try makeResp(200), Data(json.utf8))
            case ("POST", "/api/oncall/repro-plan"):
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["title"] as? String, "봇 대화 화면 503 오류")
                XCTAssertEqual(body["surface"] as? String, "ios")
                XCTAssertEqual(body["baselineRef"] as? String, "HEAD~1")
                XCTAssertEqual(body["targetRef"] as? String, "main")
                XCTAssertEqual(body["affectedRoute"] as? String, "/api/bots/health-summary")
                let json = #"{"plan":\#(self.sampleReproPlanJSON(planId: "repro-created-1"))}"#
                return (try makeResp(201), Data(json.utf8))
            case ("GET", "/api/bots/hill-climb-runs"):
                let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
                XCTAssertEqual(items.first(where: { $0.name == "limit" })?.value, "50")
                return (try makeResp(200), Data(self.sampleHillClimbJSON().utf8))
            default:
                XCTFail("Unexpected request: \(request.httpMethod ?? "?") \(path)")
                throw URLError(.badURL)
            }
        }

        let health = try await repo.fetchBotSkillHealthSummary(days: 30)
        XCTAssertEqual(health.windowDays, 30)
        XCTAssertEqual(health.summary.totalBots, 2)
        XCTAssertEqual(health.summary.attentionBots, 1)
        XCTAssertEqual(health.bots.count, 2)
        XCTAssertEqual(health.botsWithFailurePatterns.map(\.botId), ["bot-ops"])
        XCTAssertEqual(health.skills.first?.skillId, "af-skill-review")
        XCTAssertEqual(health.totalEstimatedCostUsd, 1.2542, accuracy: 0.0001)

        let runs = try await repo.fetchOncallReproRuns(limit: 50)
        XCTAssertEqual(runs.total, 1)
        XCTAssertEqual(runs.awaitingApproval, 1)
        XCTAssertEqual(runs.runs.first?.surface, .ios)
        XCTAssertEqual(runs.runs.first?.severity, .high)
        XCTAssertEqual(runs.runs.first?.approvalStatus, .awaitingOwnerApproval)
        XCTAssertEqual(runs.runs.first?.evidenceReceipt.redactedFieldCount, 2)
        XCTAssertEqual(runs.runs.first?.signals.httpStatuses, [503])

        let created = try await repo.createOncallReproPlan(
            CreateOncallReproPlanInput(
                title: "  봇 대화 화면 503 오류  ",
                incidentSummary: "봇 상세에서 503 응답이 반복됩니다.",
                errorLog: "HTTP 503 TimeoutError",
                surface: .ios,
                baselineRef: "HEAD~1",
                targetRef: "main",
                affectedRoute: "/api/bots/health-summary"
            )
        )
        XCTAssertEqual(created.planId, "repro-created-1")
        XCTAssertTrue(created.evidenceReceipt.notAfRunDone)

        let hill = try await repo.fetchHillClimbRuns(limit: 50)
        XCTAssertEqual(hill.hardMaxRoundsCap, 3)
        XCTAssertEqual(hill.passingRuns, 1)
        XCTAssertEqual(hill.runs.first?.verdictLabelKo, "개선 통과")
        XCTAssertEqual(hill.runs.first?.blindAbWinnerLabelKo, "후보안 우세")
        XCTAssertEqual(hill.runs.first?.rounds.count, 2)
    }

    func testDtoMapperFailsClosedOnUnknownEnumsAndInvalidNotAfRunDoneContract() throws {
        let invalidBotJson = sampleHealthSummaryJSON().replacingOccurrences(of: "\"healthy\"", with: "\"mystery_state\"")
        let invalidHealthDto = try JSONDecoder().decode(BotSkillHealthSummaryDTO.self, from: Data(invalidBotJson.utf8))
        XCTAssertThrowsError(try HealthStudioDtoMapper.mapHealthSummary(invalidHealthDto))

        let forgedReproJson = sampleReproPlanJSON(notAfRunDone: false)
        let forgedReproDto = try JSONDecoder().decode(OncallReproPlanDTO.self, from: Data(forgedReproJson.utf8))
        XCTAssertThrowsError(try HealthStudioDtoMapper.mapReproPlan(forgedReproDto))

        let unknownSurfaceJson = sampleReproPlanJSON().replacingOccurrences(of: "\"ios\"", with: "\"smartwatch\"")
        let unknownSurfaceDto = try JSONDecoder().decode(OncallReproPlanDTO.self, from: Data(unknownSurfaceJson.utf8))
        XCTAssertThrowsError(try HealthStudioDtoMapper.mapReproPlan(unknownSurfaceDto))
    }

    func testCapabilityUnavailable503ReadonlyClientGuardAndServer403AreHandledGracefully() async throws {
        let readonlyRepo = try await makeLiveRepo(scope: .readonly)
        MockHealthStudioURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/oncall/repro-runs" {
                let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 503, httpVersion: nil, headerFields: ["Content-Type": "application/json"]))
                let json = #"{"error":{"code":"capability_unavailable","message":"On-call auto-repro is disabled because AFDESK_B_OFF=1."}}"#
                return (response, Data(json.utf8))
            }
            XCTFail("Readonly profile must block createOncallReproPlan client-side without sending HTTP requests")
            throw URLError(.badURL)
        }

        do {
            _ = try await readonlyRepo.fetchOncallReproRuns(limit: 50)
            XCTFail("Expected 503 capability_unavailable")
        } catch let error as DomainError {
            XCTAssertEqual(
                error,
                .serverRefused(code: "capability_unavailable", message: "On-call auto-repro is disabled because AFDESK_B_OFF=1.")
            )
        }

        let requestsBeforeBlockedCreate = MockHealthStudioURLProtocol.recordedRequests().count
        do {
            _ = try await readonlyRepo.createOncallReproPlan(
                CreateOncallReproPlanInput(title: "장애", incidentSummary: "요약")
            )
            XCTFail("Expected client-side mobile_readonly refusal")
        } catch let error as DomainError {
            XCTAssertEqual(
                error,
                .serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 새 재현 계획을 만들 수 없습니다.")
            )
        }
        XCTAssertEqual(MockHealthStudioURLProtocol.recordedRequests().count, requestsBeforeBlockedCreate)

        let standardRepo = try await makeLiveRepo(scope: .standard)
        MockHealthStudioURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 403, httpVersion: nil, headerFields: ["Content-Type": "application/json"]))
            let json = #"{"error":{"code":"mobile_scope_denied","message":"Read-only mobile session cannot create repro plans"}}"#
            return (response, Data(json.utf8))
        }
        do {
            _ = try await standardRepo.createOncallReproPlan(
                CreateOncallReproPlanInput(title: "장애", incidentSummary: "요약")
            )
            XCTFail("Expected 403 mobile_scope_denied from server")
        } catch let error as DomainError {
            XCTAssertEqual(
                error,
                .serverRefused(code: "mobile_scope_denied", message: "Read-only mobile session cannot create repro plans")
            )
        }

        let reducer = HealthStudioReducer()
        let loadStart = reducer.reduce(state: HealthStudioState(sessionScope: .readonly), intent: .loadReproRuns)
        let degraded = reducer.reduce(
            state: loadStart.state,
            intent: .reproRunsFailed(code: "capability_unavailable", message: "disabled", generation: loadStart.state.reproRequestGeneration)
        )
        XCTAssertTrue(degraded.state.reproCapabilityUnavailable)
        XCTAssertFalse(degraded.state.canCreateReproPlan)
        XCTAssertTrue(degraded.state.reproError?.contains("확장 기능") == true)
        XCTAssertFalse(degraded.state.reproError?.contains("AFDESK_B_OFF") == true)

        let readonlySubmit = reducer.reduce(
            state: HealthStudioState(sessionScope: .readonly),
            intent: .submitReproPlan(CreateOncallReproPlanInput(title: "장애", incidentSummary: "요약"))
        )
        XCTAssertTrue(readonlySubmit.effects.isEmpty)
        XCTAssertTrue(readonlySubmit.state.reproCreateReadonlyBlocked)
        XCTAssertFalse(readonlySubmit.state.canCreateReproPlan)
        XCTAssertTrue(readonlySubmit.state.reproCreateError?.contains("보기 전용") == true)

        let nilScopeSubmit = reducer.reduce(
            state: HealthStudioState(sessionScope: nil),
            intent: .submitReproPlan(CreateOncallReproPlanInput(title: "장애", incidentSummary: "요약"))
        )
        XCTAssertTrue(nilScopeSubmit.effects.isEmpty)
        XCTAssertFalse(nilScopeSubmit.state.canCreateReproPlan)
        XCTAssertNotNil(nilScopeSubmit.state.reproCreateError)

        let serverBlockedSubmit = reducer.reduce(
            state: HealthStudioState(sessionScope: .standard, reproCreateGeneration: 1),
            intent: .reproPlanCreateFailed(code: "forbidden", message: "denied", generation: 1)
        )
        XCTAssertTrue(serverBlockedSubmit.state.reproCreateReadonlyBlocked)
        XCTAssertFalse(serverBlockedSubmit.state.canCreateReproPlan)
    }

    func testMonotonicRequestGenerationGuardDropsStaleAndConnectionResetResponsesAcrossAllFourOperations() throws {
        let reducer = HealthStudioReducer()
        let summary7Dto = try JSONDecoder().decode(BotSkillHealthSummaryDTO.self, from: Data(sampleHealthSummaryJSON(windowDays: 7).utf8))
        let summary30Dto = try JSONDecoder().decode(BotSkillHealthSummaryDTO.self, from: Data(sampleHealthSummaryJSON(windowDays: 30).utf8))
        let summary7 = try HealthStudioDtoMapper.mapHealthSummary(summary7Dto)
        let summary30 = try HealthStudioDtoMapper.mapHealthSummary(summary30Dto)
        let reproPlanDto = try JSONDecoder().decode(OncallReproPlanDTO.self, from: Data(sampleReproPlanJSON(planId: "repro-host-a").utf8))
        let reproPlan = try HealthStudioDtoMapper.mapReproPlan(reproPlanDto)
        let reproSnapshot = OncallReproRunsSnapshot(
            schemaVersion: "oncall-repro/1",
            generatedAt: "2026-12-03T08:01:00Z",
            total: 1,
            awaitingApproval: 1,
            approved: 0,
            rejected: 0,
            runs: [reproPlan]
        )
        let hillDto = try JSONDecoder().decode(HillClimbRunsResponseDTO.self, from: Data(sampleHillClimbJSON().utf8))
        let hillSnapshot = HealthStudioDtoMapper.mapHillClimbRuns(hillDto)

        let first = reducer.reduce(state: HealthStudioState(sessionScope: .standard), intent: .loadAll)
        XCTAssertEqual(first.state.healthRequestGeneration, 1)
        XCTAssertEqual(first.state.reproRequestGeneration, 1)
        XCTAssertEqual(first.state.hillClimbRequestGeneration, 1)

        let switched = reducer.reduce(state: first.state, intent: .selectWindow(.thirty))
        XCTAssertEqual(switched.state.windowDays, .thirty)
        XCTAssertEqual(switched.state.healthRequestGeneration, 2)
        XCTAssertEqual(switched.effects, [.fetchHealthSummary(days: 30, generation: 2)])

        let staleHealthIgnored = reducer.reduce(state: switched.state, intent: .healthLoaded(summary7, generation: 1))
        XCTAssertNil(staleHealthIgnored.state.healthSummary)
        XCTAssertTrue(staleHealthIgnored.state.isLoadingHealth)

        let staleHealthErrIgnored = reducer.reduce(
            state: staleHealthIgnored.state,
            intent: .healthFailed(code: "http_500", message: "boom", generation: 1)
        )
        XCTAssertNil(staleHealthErrIgnored.state.healthError)
        XCTAssertTrue(staleHealthErrIgnored.state.isLoadingHealth)

        let freshLoaded = reducer.reduce(state: staleHealthErrIgnored.state, intent: .healthLoaded(summary30, generation: 2))
        XCTAssertEqual(freshLoaded.state.healthSummary?.windowDays, 30)
        XCTAssertFalse(freshLoaded.state.isLoadingHealth)

        let submitStarted = reducer.reduce(
            state: freshLoaded.state,
            intent: .submitReproPlan(CreateOncallReproPlanInput(title: "장애 A", incidentSummary: "요약 A"))
        )
        XCTAssertEqual(submitStarted.state.reproCreateGeneration, 1)
        XCTAssertTrue(submitStarted.state.isSubmittingReproPlan)
        XCTAssertEqual(
            submitStarted.effects,
            [.createReproPlan(CreateOncallReproPlanInput(title: "장애 A", incidentSummary: "요약 A"), generation: 1)]
        )

        let afterReset = reducer.reduce(state: submitStarted.state, intent: .resetForConnectionChange)
        XCTAssertNil(afterReset.state.healthSummary)
        XCTAssertNil(afterReset.state.reproRuns)
        XCTAssertNil(afterReset.state.hillClimbRuns)
        XCTAssertFalse(afterReset.state.isSubmittingReproPlan)
        XCTAssertEqual(afterReset.state.healthRequestGeneration, 3)
        XCTAssertEqual(afterReset.state.reproRequestGeneration, 2)
        XCTAssertEqual(afterReset.state.reproCreateGeneration, 2)
        XCTAssertEqual(afterReset.state.hillClimbRequestGeneration, 2)

        let staleHealthAfterReset = reducer.reduce(state: afterReset.state, intent: .healthLoaded(summary30, generation: 2))
        XCTAssertNil(staleHealthAfterReset.state.healthSummary)

        let staleReproAfterReset = reducer.reduce(state: afterReset.state, intent: .reproRunsLoaded(reproSnapshot, generation: 1))
        XCTAssertNil(staleReproAfterReset.state.reproRuns)

        let staleHillAfterReset = reducer.reduce(state: afterReset.state, intent: .hillClimbLoaded(hillSnapshot, generation: 1))
        XCTAssertNil(staleHillAfterReset.state.hillClimbRuns)

        let staleCreateSuccess = reducer.reduce(state: afterReset.state, intent: .reproPlanCreated(reproPlan, generation: 1))
        XCTAssertNil(staleCreateSuccess.state.reproRuns)
        XCTAssertNil(staleCreateSuccess.state.lastCreatedPlanId)
        XCTAssertTrue(staleCreateSuccess.effects.isEmpty)

        let staleCreateFailure = reducer.reduce(
            state: afterReset.state,
            intent: .reproPlanCreateFailed(code: "capability_unavailable", message: "off", generation: 1)
        )
        XCTAssertFalse(staleCreateFailure.state.reproCapabilityUnavailable)
        XCTAssertNil(staleCreateFailure.state.reproCreateError)
    }

    func testDraftFormValidationEnforcesRequiredFieldsGitRefsUrlsAndByteBudget() {
        let empty = ReproPlanDraftValidation.validate(
            CreateOncallReproPlanInput(title: "   ", incidentSummary: "", errorLog: nil)
        )
        XCTAssertEqual(empty, .failure(.emptyIncident))

        let badRefs = ["-rf", "../main", "a..b", "a//b", "refs/main.lock", "HEAD@{1}", "bad ref", String(repeating: "a", count: 65)]
        for ref in badRefs {
            XCTAssertFalse(ReproPlanDraftValidation.isSafeGitRef(ref), "Expected ref \(ref) to be rejected")
            let res = ReproPlanDraftValidation.validate(
                CreateOncallReproPlanInput(title: "장애", incidentSummary: "요약", baselineRef: ref, targetRef: "main")
            )
            XCTAssertEqual(res, .failure(.invalidBaselineRef))
        }

        let goodRefs = ["HEAD~1", "main", "feat/195-health_studio.v1", "v1.2.3^2"]
        for ref in goodRefs {
            XCTAssertTrue(ReproPlanDraftValidation.isSafeGitRef(ref), "Expected ref \(ref) to be accepted")
        }

        let badUrls = [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://169.254.169.254/latest/meta-data",
            "http://10.0.0.1/admin",
            "http://192.168.1.5/test",
            "http://100.64.0.1/cgnat",
            "http://metadata.google.internal/computeMetadata",
            "http://service.internal/api",
            "http://printer.local/",
            "http://[fc00::1]/",
            "http://[fe80::1]/",
            "http://[fe80::1%25en0]/",
            "http://[::]/",
            "http://[::ffff:169.254.169.254]/latest",
            "http://[::169.254.169.254]/latest",
            "http://[64:ff9b::a9fe:a9fe]/latest",
            "http://2852039166/",
            "http://0xa9fea9fe/",
            "http://0177.0.0.1/"
        ]
        for badUrl in badUrls {
            XCTAssertFalse(ReproPlanDraftValidation.isSafeTargetUrl(badUrl), "Expected URL \(badUrl) to be blocked")
            let res = ReproPlanDraftValidation.validate(
                CreateOncallReproPlanInput(title: "장애", incidentSummary: "요약", targetUrl: badUrl)
            )
            XCTAssertEqual(res, .failure(.invalidTargetUrl))
        }

        XCTAssertTrue(ReproPlanDraftValidation.isSafeTargetUrl("https://example.com/bots"))
        XCTAssertTrue(ReproPlanDraftValidation.isSafeTargetUrl("http://localhost:3000/bots"))
        XCTAssertTrue(ReproPlanDraftValidation.isSafeTargetUrl("http://127.0.0.1:8080/health"))
        XCTAssertTrue(ReproPlanDraftValidation.isSafeTargetUrl("http://[::1]:8080/health"))

        let jsonOverheadLog = String(repeating: "\"", count: (HealthStudioConstants.maxIncidentTextBytes / 2) + 10)
        XCTAssertLessThan(jsonOverheadLog.utf8.count, HealthStudioConstants.maxIncidentTextBytes)
        let oversizedByJsonEscaping = ReproPlanDraftValidation.validate(
            CreateOncallReproPlanInput(
                title: "t",
                incidentSummary: "s",
                errorLog: jsonOverheadLog
            )
        )
        XCTAssertEqual(oversizedByJsonEscaping, .failure(.payloadTooLarge))

        let valid = ReproPlanDraftValidation.validate(
            CreateOncallReproPlanInput(
                title: "  봇 오류  ",
                incidentSummary: "",
                errorLog: "HTTP 503",
                surface: .ios,
                baselineRef: "",
                targetRef: "",
                affectedRoute: " /bots ",
                targetUrl: "https://example.com/bots"
            )
        )
        XCTAssertEqual(
            valid,
            .success(
                CreateOncallReproPlanInput(
                    title: "봇 오류",
                    incidentSummary: "",
                    errorLog: "HTTP 503",
                    surface: .ios,
                    baselineRef: "HEAD~1",
                    targetRef: "main",
                    affectedRoute: "/bots",
                    targetUrl: "https://example.com/bots"
                )
            )
        )
    }

    @MainActor
    func testHealthStudioViewConstructsAcrossAllTabsAndAppRoutePushesCleanly() throws {
        let healthDto = try JSONDecoder().decode(BotSkillHealthSummaryDTO.self, from: Data(sampleHealthSummaryJSON().utf8))
        let health = try HealthStudioDtoMapper.mapHealthSummary(healthDto)
        let reproPlanDto = try JSONDecoder().decode(OncallReproPlanDTO.self, from: Data(sampleReproPlanJSON().utf8))
        let reproPlan = try HealthStudioDtoMapper.mapReproPlan(reproPlanDto)
        let reproRuns = OncallReproRunsSnapshot(
            schemaVersion: "oncall-repro/1",
            generatedAt: "2026-12-03T08:01:00Z",
            total: 1,
            awaitingApproval: 1,
            approved: 0,
            rejected: 0,
            runs: [reproPlan]
        )
        let hillDto = try JSONDecoder().decode(HillClimbRunsResponseDTO.self, from: Data(sampleHillClimbJSON().utf8))
        let hillRuns = HealthStudioDtoMapper.mapHillClimbRuns(hillDto)

        let profile = RemoteHostProfile(
            id: "https://desk.tail8f2.ts.net",
            label: "Mac Studio",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail8f2.ts.net")),
            scope: .standard
        )
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }

        for tab in HealthStudioTab.allCases {
            let store = HealthStudioStore(
                initialState: HealthStudioState(
                    activeTab: tab,
                    sessionScope: .standard,
                    healthSummary: health,
                    reproRuns: reproRuns,
                    hillClimbRuns: hillRuns,
                    selectedPlanId: reproPlan.planId
                ),
                reducer: HealthStudioReducer()
            ) { _, _ in }
            let view = HealthStudioView(store: store, connection: connection)
            XCTAssertNotNil(view.body)
        }

        let router = AppRouter()
        router.selectedTab = .bots
        router.push(.healthStudio)
        XCTAssertEqual(router.botsPath, [.healthStudio])
    }

    func testHealthStudioCopyFollowsAdr0003Adr0008AndExposesNoOwnerDecisionMutation() throws {
        let primaryLabels =
            HealthStudioTab.allCases.map(\.labelKo)
            + HealthWindowDays.allCases.map(\.labelKo)
            + BotHealthStatus.allCases.map(\.labelKo)
            + BotHealthFilter.allCases.map(\.labelKo)
            + ReproSurface.allCases.map(\.labelKo)
            + IncidentSeverity.allCases.map(\.labelKo)
            + ReproApprovalStatus.allCases.map(\.labelKo)
            + [
                HealthStudioFormat.decisionActorLabelKo("desktop_owner:local"),
                HealthStudioFormat.decisionActorLabelKo("ssh_attach:session-1"),
                HealthStudioFormat.translateErrorKo(code: "capability_unavailable", fallback: "", context: .reproRuns),
                HealthStudioFormat.translateErrorKo(code: "owner_approval_required", fallback: "", context: .createReproPlan),
                HealthStudioFormat.translateErrorKo(code: "mobile_readonly", fallback: "", context: .createReproPlan),
                HealthStudioFormat.translateErrorKo(code: "http_403", fallback: "HTTP 403", context: .healthSummary),
                HealthStudioFormat.translateErrorKo(code: "http_403", fallback: "HTTP 403", context: .hillClimb),
                HealthStudioFormat.translateErrorKo(code: nil, fallback: "HTTP 503", context: .reproRuns),
                HealthStudioFormat.translateErrorKo(code: nil, fallback: "HTTP 500", context: .healthSummary)
            ]

        XCTAssertEqual(
            HealthStudioTab.allCases.map(\.labelKo),
            ["봇·스킬 상태", "문제 재현", "스킬 자동 개선"]
        )

        let legacyStudioTitle = ["건강", "스튜디오"].joined(separator: " ")
        let forbiddenPatterns = [
            #"AFDESK_B_OFF"#,
            #"\brun\.done\b"#,
            #"\bL[0-3]\b"#,
            #"오케스트레이터"#,
            #"mobile:readonly"#,
            #"HTTP 503"#,
            #"HTTP 500"#,
            #"desktop_owner:"#,
            legacyStudioTitle,
            #"힐클라이밍"#,
            #"온콜 자동 재현"#,
            #"온콜 재현"#,
            #"실행 건강"#,
            #"단조 개선"#,
            #"봉인된 벤치마크"#,
            #"릴리스 핀"#,
            #"하드 캡"#
        ]
        for label in primaryLabels {
            for pattern in forbiddenPatterns {
                XCTAssertNil(
                    label.range(of: pattern, options: [.regularExpression, .caseInsensitive]),
                    "Forbidden token \(pattern) leaked into primary label: \(label)"
                )
            }
        }

        let health403 = HealthStudioFormat.translateErrorKo(code: "http_403", fallback: "HTTP 403", context: .healthSummary)
        XCTAssertFalse(health403.contains("새 재현 계획"))
        let create403 = HealthStudioFormat.translateErrorKo(code: "http_403", fallback: "HTTP 403", context: .createReproPlan)
        XCTAssertTrue(create403.contains("새 재현 계획"))

        let testFileURL = URL(fileURLWithPath: #filePath)
        let sourcesRoot = testFileURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources")
        let viewSource = try String(
            contentsOf: sourcesRoot.appendingPathComponent("AgentFlowFeatures/HealthStudioView.swift"),
            encoding: .utf8
        )
        let repoSource = try String(
            contentsOf: sourcesRoot.appendingPathComponent("AgentFlowData/HealthStudioRepository.swift"),
            encoding: .utf8
        )
        XCTAssertNil(
            viewSource.range(of: #"#[0-9a-fA-F]{6}|0x[0-9a-fA-F]{6}|Color\(red:"#, options: .regularExpression),
            "HealthStudioView.swift must use AgentFlowPalette SSOT tokens with zero hardcoded hex or RGB colors"
        )
        XCTAssertFalse(
            repoSource.contains("/decision"),
            "Mobile HealthStudioRepository must never expose desktop-owner decision mutation endpoint"
        )
        XCTAssertFalse(
            viewSource.contains("승인 기록") || viewSource.contains("onDecidePlan"),
            "Mobile HealthStudioView must never render desktop-owner approve/reject mutation controls"
        )
        for forbidden in [
            legacyStudioTitle,
            "힐클라이밍",
            "온콜 자동 재현",
            "온콜 재현",
            "실행 건강",
            "단조 개선",
            "봉인된 벤치마크",
            "릴리스 핀",
            "하드 캡",
            "대상 표면",
            "원장 단가 집계"
        ] {
            XCTAssertFalse(
                viewSource.contains(forbidden),
                "HealthStudioView.swift must not contain literal translation '\(forbidden)'"
            )
        }
    }
}
