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
}
