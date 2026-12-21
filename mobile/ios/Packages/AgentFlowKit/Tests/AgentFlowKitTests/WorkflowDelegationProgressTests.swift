@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class WorkflowDelegationMockURLProtocol: URLProtocol {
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

private final class WorkflowDelegationTokenStore: SecureTokenStore, @unchecked Sendable {
    private var tokens: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws { tokens[key] = token }
    func loadToken(forKey key: String) -> String? { tokens[key] }
    func deleteToken(forKey key: String) { tokens.removeValue(forKey: key) }
}

final class WorkflowDelegationProgressTests: XCTestCase {
    private func makeWorkspaceClient() async throws -> WorkspaceClient {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [WorkflowDelegationMockURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let profileStore = RemoteProfileStore(tokenStore: WorkflowDelegationTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: .standard
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok_test")
        _ = try await profileStore.selectProfile(id: profile.id)
        return WorkspaceClient(api: apiClient, profiles: profileStore, host: profile)
    }

    func testRunningWithDelegationNeverFallsBackToPending() throws {
        let data = Data("""
        {
          "workflowRunId": "wfr_1",
          "workflowId": "wf_1",
          "botId": "bot_1",
          "status": "RUNNING",
          "stepCount": 3,
          "completedSteps": 1,
          "currentStepIndex": 1,
          "delegation": {
            "stepIndex": 1,
            "generation": 1,
            "delegationStatus": "RUNNING",
            "afRunId": "run_1",
            "verificationPending": true,
            "futureField": true
          },
          "verifiedStepIndexes": [0],
          "futureRunField": "value"
        }
        """.utf8)

        let dto = try JSONDecoder().decode(WorkflowRunDTO.self, from: data)
        let run = DtoMapper.mapWorkflowRun(dto)

        XCTAssertEqual(run.status, .running)
        XCTAssertNotEqual(run.status, .pending)
        XCTAssertEqual(run.delegation?.stepIndex, 1)
        XCTAssertEqual(run.delegation?.generation, 1)
        XCTAssertEqual(run.delegation?.delegationStatus, "RUNNING")
        XCTAssertEqual(run.delegation?.afRunId, "run_1")
        XCTAssertEqual(run.delegation?.verificationPending, true)
        XCTAssertEqual(run.verifiedStepIndexes, [0])
        XCTAssertEqual(run.completedSteps, 1)
        XCTAssertEqual(workflowRunProgressLabel(run), "코딩 완료 검증 대기")
    }

    func testLegacyRunningWithoutDelegation() throws {
        let data = Data("""
        {
          "workflowRunId": "wfr_legacy",
          "workflowId": "wf_legacy",
          "botId": "bot_1",
          "status": "RUNNING",
          "stepCount": 2,
          "completedSteps": 0,
          "currentStepIndex": 0
        }
        """.utf8)

        let dto = try JSONDecoder().decode(WorkflowRunDTO.self, from: data)
        let run = DtoMapper.mapWorkflowRun(dto)

        XCTAssertEqual(run.status, .running)
        XCTAssertNotEqual(run.status, .pending)
        XCTAssertNil(run.delegation)
        XCTAssertNil(run.verifiedStepIndexes)
        XCTAssertEqual(workflowRunProgressLabel(run), "실행 중")
    }

    func testPendingDelegationWithoutAfRunId() throws {
        let data = Data("""
        {
          "workflowRunId": "wfr_pending",
          "workflowId": "wf_1",
          "botId": "bot_1",
          "status": "RUNNING",
          "stepCount": 3,
          "completedSteps": 1,
          "currentStepIndex": 1,
          "delegation": {
            "stepIndex": 1,
            "generation": 1,
            "delegationStatus": "PENDING"
          }
        }
        """.utf8)

        let dto = try JSONDecoder().decode(WorkflowRunDTO.self, from: data)
        let run = DtoMapper.mapWorkflowRun(dto)

        XCTAssertEqual(run.status, .running)
        XCTAssertNil(run.delegation?.afRunId)
        XCTAssertEqual(run.delegation?.verificationPending, false)
        XCTAssertEqual(run.delegation?.delegationStatus, "PENDING")
        XCTAssertEqual(workflowRunProgressLabel(run), "코딩 위임 제출 준비")
    }

    func testUnknownDelegationStatusPreservesRunning() throws {
        let data = Data("""
        {
          "workflowRunId": "wfr_future",
          "workflowId": "wf_1",
          "botId": "bot_1",
          "status": "RUNNING",
          "stepCount": 3,
          "completedSteps": 1,
          "currentStepIndex": 1,
          "delegation": {
            "stepIndex": 1,
            "generation": 2,
            "delegationStatus": "FUTURE_VERIFYING_V2",
            "afRunId": "run_future",
            "verificationPending": false,
            "unexpectedNested": {"nested": 42}
          },
          "unexpectedTop": [1, 2, 3]
        }
        """.utf8)

        let dto = try JSONDecoder().decode(WorkflowRunDTO.self, from: data)
        let run = DtoMapper.mapWorkflowRun(dto)

        XCTAssertEqual(run.status, .running)
        XCTAssertNotEqual(run.status, .pending)
        XCTAssertEqual(run.delegation?.delegationStatus, "FUTURE_VERIFYING_V2")
        XCTAssertEqual(workflowRunProgressLabel(run), "실행 중")
    }

    func testNeedsYouPreservesReason() throws {
        let data = Data("""
        {
          "workflowRunId": "wfr_needs",
          "workflowId": "wf_1",
          "botId": "bot_1",
          "status": "NEEDS_YOU",
          "stepCount": 3,
          "completedSteps": 1,
          "currentStepIndex": 1,
          "delegation": {
            "stepIndex": 1,
            "generation": 1,
            "delegationStatus": "NEEDS_YOU",
            "afRunId": "run_2",
            "verificationPending": false,
            "reason": "definition_changed_after_submit"
          }
        }
        """.utf8)

        let dto = try JSONDecoder().decode(WorkflowRunDTO.self, from: data)
        let run = DtoMapper.mapWorkflowRun(dto)

        XCTAssertEqual(run.status, .needsYou)
        XCTAssertEqual(run.delegation?.reason, "definition_changed_after_submit")
        XCTAssertEqual(workflowRunProgressLabel(run), "확인 필요")
    }

    func testWaitingHandoffDiffersFromNeedsYou() {
        let waitingRun = WorkflowRunSummary(
            workflowRunId: "wfr_wait",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .waitingHandoff,
            stepCount: 3,
            completedSteps: 1,
            currentStepIndex: 1
        )
        let needsYouRun = WorkflowRunSummary(
            workflowRunId: "wfr_needs",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .needsYou,
            stepCount: 3,
            completedSteps: 1,
            currentStepIndex: 1
        )

        let waitingLabel = workflowRunProgressLabel(waitingRun)
        let needsYouLabel = workflowRunProgressLabel(needsYouRun)
        XCTAssertEqual(waitingLabel, "승인 대기")
        XCTAssertEqual(needsYouLabel, "확인 필요")
        XCTAssertNotEqual(waitingLabel, needsYouLabel)
    }

    func testLegacySuccessHasNoVerificationClaim() throws {
        let plainData = Data("""
        {
          "workflowRunId": "wfr_old_done",
          "workflowId": "wf_1",
          "botId": "bot_1",
          "status": "SUCCEEDED",
          "stepCount": 2,
          "completedSteps": 2,
          "currentStepIndex": 1
        }
        """.utf8)

        let plainDto = try JSONDecoder().decode(WorkflowRunDTO.self, from: plainData)
        let plainRun = DtoMapper.mapWorkflowRun(plainDto)

        XCTAssertEqual(plainRun.status, .succeeded)
        XCTAssertNil(plainRun.verifiedStepIndexes)
        let plainLabel = workflowRunProgressLabel(plainRun)
        XCTAssertEqual(plainLabel, "완료")
        XCTAssertNotEqual(plainLabel, "코딩 검증 완료")

        let emptyVerifiedData = Data("""
        {
          "workflowRunId": "wfr_unverified_done",
          "workflowId": "wf_1",
          "botId": "bot_1",
          "status": "SUCCEEDED",
          "stepCount": 2,
          "completedSteps": 2,
          "currentStepIndex": 1,
          "verifiedStepIndexes": []
        }
        """.utf8)

        let emptyVerifiedDto = try JSONDecoder().decode(WorkflowRunDTO.self, from: emptyVerifiedData)
        let emptyVerifiedRun = DtoMapper.mapWorkflowRun(emptyVerifiedDto)

        XCTAssertEqual(emptyVerifiedRun.status, .succeeded)
        XCTAssertEqual(emptyVerifiedRun.verifiedStepIndexes, [])
        let emptyVerifiedLabel = workflowRunProgressLabel(emptyVerifiedRun)
        XCTAssertEqual(emptyVerifiedLabel, "기록상 완료 · 코딩 검증 미확인")
        XCTAssertNotEqual(emptyVerifiedLabel, "코딩 검증 완료")
    }

    func testMultipleVerifiedDelegationSteps() throws {
        let data = Data("""
        {
          "workflowRunId": "wfr_multi",
          "workflowId": "wf_1",
          "botId": "bot_1",
          "status": "SUCCEEDED",
          "stepCount": 4,
          "completedSteps": 4,
          "currentStepIndex": 3,
          "verifiedStepIndexes": [0, 2, 3]
        }
        """.utf8)

        let dto = try JSONDecoder().decode(WorkflowRunDTO.self, from: data)
        let run = DtoMapper.mapWorkflowRun(dto)

        XCTAssertEqual(run.status, .succeeded)
        XCTAssertEqual(run.verifiedStepIndexes, [0, 2, 3])
        XCTAssertEqual(workflowRunProgressLabel(run), "코딩 검증 완료")
    }

    func testRunningDelegationLabelsAndMismatchedStepFallback() {
        let activeSubmitted = WorkflowRunSummary(
            workflowRunId: "wfr_sub",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .running,
            stepCount: 3,
            completedSteps: 0,
            currentStepIndex: 0,
            delegation: WorkflowDelegationProgress(
                stepIndex: 0,
                generation: 1,
                delegationStatus: "SUBMITTED",
                afRunId: "run_sub",
                verificationPending: false
            )
        )
        XCTAssertEqual(workflowRunProgressLabel(activeSubmitted), "코딩 실행 중")

        let activeRunning = WorkflowRunSummary(
            workflowRunId: "wfr_run",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .running,
            stepCount: 3,
            completedSteps: 0,
            currentStepIndex: 0,
            delegation: WorkflowDelegationProgress(
                stepIndex: 0,
                generation: 1,
                delegationStatus: "RUNNING",
                afRunId: "run_run",
                verificationPending: false
            )
        )
        XCTAssertEqual(workflowRunProgressLabel(activeRunning), "코딩 실행 중")

        let staleStepDelegation = WorkflowRunSummary(
            workflowRunId: "wfr_stale",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .running,
            stepCount: 3,
            completedSteps: 1,
            currentStepIndex: 2,
            delegation: WorkflowDelegationProgress(
                stepIndex: 1,
                generation: 1,
                delegationStatus: "RUNNING",
                afRunId: "run_old",
                verificationPending: true
            )
        )
        XCTAssertEqual(workflowRunProgressLabel(staleStepDelegation), "실행 중")

        let nestedNeedsYou = WorkflowRunSummary(
            workflowRunId: "wfr_nested_needs",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .running,
            stepCount: 3,
            completedSteps: 0,
            currentStepIndex: 0,
            delegation: WorkflowDelegationProgress(stepIndex: 0, generation: 1, delegationStatus: "NEEDS_YOU")
        )
        XCTAssertEqual(workflowRunProgressLabel(nestedNeedsYou), "확인 필요")

        let nestedFailed = WorkflowRunSummary(
            workflowRunId: "wfr_nested_failed",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .running,
            stepCount: 3,
            completedSteps: 0,
            currentStepIndex: 0,
            delegation: WorkflowDelegationProgress(stepIndex: 0, generation: 1, delegationStatus: "FAILED")
        )
        XCTAssertEqual(workflowRunProgressLabel(nestedFailed), "코딩 위임 실패")

        let nestedCancelled = WorkflowRunSummary(
            workflowRunId: "wfr_nested_cancelled",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .running,
            stepCount: 3,
            completedSteps: 0,
            currentStepIndex: 0,
            delegation: WorkflowDelegationProgress(stepIndex: 0, generation: 1, delegationStatus: "CANCELLED")
        )
        XCTAssertEqual(workflowRunProgressLabel(nestedCancelled), "취소됨")

        let topLevelDelegationFailed = WorkflowRunSummary(
            workflowRunId: "wfr_top_failed",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .failed,
            stepCount: 3,
            completedSteps: 0,
            currentStepIndex: 0,
            delegation: WorkflowDelegationProgress(stepIndex: 0, generation: 1, delegationStatus: "FAILED")
        )
        XCTAssertEqual(workflowRunProgressLabel(topLevelDelegationFailed), "코딩 위임 실패")

        let plainFailed = WorkflowRunSummary(
            workflowRunId: "wfr_plain_failed",
            workflowId: "wf_1",
            botId: "bot_1",
            status: .failed,
            stepCount: 3,
            completedSteps: 0,
            currentStepIndex: 0
        )
        XCTAssertEqual(workflowRunProgressLabel(plainFailed), "실패")
    }

    func testRunHistoryRejectsForeignBot() async throws {
        let client = try await makeWorkspaceClient()

        WorkflowDelegationMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
            let queryMap = Dictionary(uniqueKeysWithValues: (components.queryItems ?? []).map { ($0.name, $0.value ?? "") })
            XCTAssertEqual(url.path, "/api/bots/workflows")
            XCTAssertEqual(queryMap["botId"], "bot_1")
            XCTAssertEqual(queryMap["includeDelegation"], "1")
            let json = """
            {
              "workflows": [
                {
                  "workflowRunId": "wfr_foreign",
                  "workflowId": "wf_1",
                  "botId": "bot_other",
                  "status": "RUNNING",
                  "stepCount": 2,
                  "completedSteps": 0,
                  "currentStepIndex": 0
                }
              ]
            }
            """
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
        }

        do {
            _ = try await client.runHistory(for: "bot_1")
            XCTFail("Expected foreign bot mismatch error")
        } catch let error as DomainError {
            guard case .invalidInput(let message) = error else {
                XCTFail("Unexpected DomainError: \(error)")
                return
            }
            XCTAssertFalse(message.isEmpty)
        }
    }

    func testRunHistoryMapsDelegationProgressWithIncludeDelegationQuery() async throws {
        let client = try await makeWorkspaceClient()

        WorkflowDelegationMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
            let queryMap = Dictionary(uniqueKeysWithValues: (components.queryItems ?? []).map { ($0.name, $0.value ?? "") })
            XCTAssertEqual(url.path, "/api/bots/workflows")
            XCTAssertEqual(queryMap["botId"], "bot_1")
            XCTAssertEqual(queryMap["includeDelegation"], "1")
            let json = """
            {
              "workflows": [
                {
                  "workflowRunId": "wfr_ok",
                  "workflowId": "wf_1",
                  "botId": "bot_1",
                  "status": "RUNNING",
                  "stepCount": 3,
                  "completedSteps": 1,
                  "currentStepIndex": 1,
                  "delegation": {
                    "stepIndex": 1,
                    "generation": 1,
                    "delegationStatus": "RUNNING",
                    "afRunId": "run_ok",
                    "verificationPending": false
                  },
                  "verifiedStepIndexes": [0]
                }
              ]
            }
            """
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
        }

        let runs = try await client.runHistory(for: "bot_1")
        XCTAssertEqual(runs.count, 1)
        XCTAssertEqual(runs[0].status, .running)
        XCTAssertEqual(runs[0].delegation?.afRunId, "run_ok")
        XCTAssertEqual(runs[0].verifiedStepIndexes, [0])
        XCTAssertEqual(workflowRunProgressLabel(runs[0]), "코딩 실행 중")
    }
}
