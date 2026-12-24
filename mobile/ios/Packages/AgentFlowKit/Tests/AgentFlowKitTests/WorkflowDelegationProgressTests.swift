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
}
