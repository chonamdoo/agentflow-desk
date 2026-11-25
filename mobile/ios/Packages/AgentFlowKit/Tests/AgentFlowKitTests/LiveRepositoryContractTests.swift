import AgentFlowAGUI
import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

private final class MockDeskURLProtocol: URLProtocol, @unchecked Sendable {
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

    override class func canInit(with request: URLRequest) -> Bool {
        true
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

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

final class LiveRepositoryContractTests: XCTestCase {
    private func makeRepository() async throws -> (LiveAgentFlowRepository, RemoteProfileStore) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let tokenStore = InMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_test_token")
        _ = try await profileStore.selectProfile(id: profile.id)
        return (LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore), profileStore)
    }

    private func readBody(_ request: URLRequest) -> Data {
        if let body = request.httpBody {
            return body
        }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count > 0 {
                data.append(buffer, count: count)
            } else {
                break
            }
        }
        return data
    }

    func testFetchDeliverablesDiffAndIssuesHitRealDeskEndpoints() async throws {
        let (repo, _) = try await makeRepository()

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            let json: String
            if path == "/api/bots/bot-1" {
                json = #"{"deliverables":[{"deliverableId":"del-1","runId":"run-9","type":"pr_patch","artifactSha256":"aaaa1111","sealedSha256":"bbbb2222","sealedAt":1764115200000},{"deliverableId":"del-2","runId":"run-10","type":"report","artifactSha256":"cccc3333","sealedSha256":"dddd4444","sealedAt":1764115260000}],"reviewReceipt":{"verifiedScope":[{"check":"deliverable:del-1","gitSha":"abcdef123456","environment":"pr_patch","result":"sealed"}],"unverifiedScope":[{"check":"deliverable:del-2","reason":"no_git_sha"},{"check":"e2e","reason":"offline"}]}}"#
            } else if path == "/api/sessions/run-9/diff" {
                json = #"{"scope":{"kind":"session"},"files":[{"path":"Sources/App.swift","change":"modify","additions":1,"deletions":1,"patch":"@@ -10,2 +10,2 @@\n let x = 1\n-let y = 2\n+let y = 3"}],"turns":[]}"#
            } else if path == "/api/projects/proj-1/github/issues" {
                json = #"{"issues":[{"projectId":"proj-1","number":42,"title":"Fix SSE empty lines","state":"open","author":"alice","sessionIds":["sess-1"]}]}"#
            } else {
                throw URLError(.fileDoesNotExist)
            }
            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data(json.utf8))
        }

        let deliverables = try await repo.fetchDeliverables(botId: "bot-1")
        XCTAssertEqual(deliverables.count, 2)
        XCTAssertEqual(deliverables[0].id, "del-1")
        XCTAssertEqual(deliverables[0].gitSha, "abcdef123456")
        XCTAssertEqual(deliverables[0].verifiedChecks, ["deliverable:del-1: sealed"])
        XCTAssertEqual(deliverables[0].unverifiedChecks, ["e2e: offline"])
        XCTAssertEqual(deliverables[1].id, "del-2")
        XCTAssertNil(deliverables[1].gitSha)
        XCTAssertEqual(deliverables[1].verifiedChecks, [])
        XCTAssertEqual(deliverables[1].unverifiedChecks, ["deliverable:del-2: no_git_sha", "e2e: offline"])

        let diffFiles = try await repo.fetchRunDiff(runId: "run-9")
        XCTAssertEqual(diffFiles.count, 1)
        XCTAssertEqual(diffFiles[0].path, "Sources/App.swift")
        XCTAssertEqual(diffFiles[0].lines.map(\.kind), [.context, .deletion, .addition])
        XCTAssertEqual(diffFiles[0].lines[2].newLine, 11)

        let issues = try await repo.fetchIssues(projectId: "proj-1")
        XCTAssertEqual(issues.count, 1)
        XCTAssertEqual(issues[0].number, 42)
        XCTAssertEqual(issues[0].cardState, .working)
        XCTAssertEqual(issues[0].assignee, "alice")
    }

    func testBotApprovalUsesSignedTicketEndpointsNotInboxResolve() async throws {
        let (repo, _) = try await makeRepository()

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            let json: String
            let status: Int
            if path == "/api/bots/tickets/issue" {
                let bodyData = self.readBody(request)
                let decoded = try XCTUnwrap(try JSONSerialization.jsonObject(with: bodyData) as? [String: Any])
                XCTAssertEqual(decoded["approvalId"] as? String, "apr-1")
                XCTAssertEqual(decoded["action"] as? String, "approve")
                XCTAssertEqual(decoded["biometricVerified"] as? Bool, true)
                status = 201
                json = #"{"ticket":{"ticketId":"tkt-1","approvalId":"apr-1","cardId":"card-1","botId":"bot-1","action":"approve","policyEpoch":2,"payloadSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","mac":"signed-mac"}}"#
            } else if path == "/api/bots/tickets/dispatch" {
                status = 200
                json = #"{"dispatched":true,"kind":"ticket","ticketId":"tkt-1","cardId":"card-1","approvalId":"apr-1","action":"approve","domainEffect":"approval_approved"}"#
            } else {
                XCTFail("Unexpected endpoint called for bot approval: \(path)")
                throw URLError(.badURL)
            }
            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data(json.utf8))
        }

        let approval = ApprovalRequest(
            id: "apr-1",
            cardId: "card-1",
            source: .botApproval,
            botId: "bot-1",
            botName: "Scout",
            runId: "run-1",
            actionId: "act-1",
            actionClass: .send,
            title: "Send report",
            authorityTool: "mail.send",
            authorityTarget: "ops@example.com",
            payloadSha256: String(repeating: "a", count: 64),
            botExplanation: "Weekly digest",
            reversible: true,
            tainted: false,
            policyEpoch: 2,
            createdAt: Date(),
            expiresAt: Date().addingTimeInterval(300)
        )

        let outcome = try await repo.submitApprovalDecision(
            approval: approval,
            decision: .approve,
            biometricAttested: true
        )
        XCTAssertTrue(outcome.acceptedByServer)
        XCTAssertNil(outcome.refusalCode)

        let paths = MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path }
        XCTAssertEqual(paths, ["/api/bots/tickets/issue", "/api/bots/tickets/dispatch"])
    }

    func testBotApprovalPropagates403BiometricAndReadonlyRefusalsCleanly() async throws {
        let (repo, _) = try await makeRepository()

        let approval = ApprovalRequest(
            id: "apr-403",
            cardId: "card-403",
            source: .botApproval,
            botId: "bot-1",
            botName: "Scout",
            runId: "run-1",
            actionId: "act-403",
            actionClass: .send,
            title: "Send report",
            authorityTool: "mail.send",
            authorityTarget: "ops@example.com",
            payloadSha256: String(repeating: "b", count: 64),
            botExplanation: "Weekly digest",
            reversible: true,
            tainted: false,
            policyEpoch: 2,
            createdAt: Date(),
            expiresAt: Date().addingTimeInterval(300)
        )

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/bots/tickets/issue")
            let bodyData = self.readBody(request)
            let decoded = try XCTUnwrap(try JSONSerialization.jsonObject(with: bodyData) as? [String: Any])
            XCTAssertEqual(decoded["biometricVerified"] as? Bool, false)
            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 403, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            let json = #"{"error":{"code":"biometric_verification_required","message":"Biometric verification is required for remote mobile approval"}}"#
            return (response, Data(json.utf8))
        }

        let missingBioOutcome = try await repo.submitApprovalDecision(
            approval: approval,
            decision: .approve,
            biometricAttested: false
        )
        XCTAssertFalse(missingBioOutcome.acceptedByServer)
        XCTAssertEqual(missingBioOutcome.refusalCode, "biometric_verification_required")
        XCTAssertEqual(missingBioOutcome.message, "Biometric verification is required for remote mobile approval")
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path }, ["/api/bots/tickets/issue"])

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/bots/tickets/issue")
            let bodyData = self.readBody(request)
            let decoded = try XCTUnwrap(try JSONSerialization.jsonObject(with: bodyData) as? [String: Any])
            XCTAssertEqual(decoded["biometricVerified"] as? Bool, true)
            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 403, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            let json = #"{"error":{"code":"mobile_readonly"}}"#
            return (response, Data(json.utf8))
        }

        let readonlyOutcome = try await repo.submitApprovalDecision(
            approval: approval,
            decision: .approve,
            biometricAttested: true
        )
        XCTAssertFalse(readonlyOutcome.acceptedByServer)
        XCTAssertEqual(readonlyOutcome.refusalCode, "mobile_readonly")
        XCTAssertEqual(readonlyOutcome.message, "Read-only mobile session cannot approve or deny bot actions.")
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path }, ["/api/bots/tickets/issue"])
    }

    func testDecisionInboxApprovalPostsValidResolveInboxRequestSchema() async throws {
        let (repo, _) = try await makeRepository()

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let bodyData = self.readBody(request)
            let decoded = try XCTUnwrap(try JSONSerialization.jsonObject(with: bodyData) as? [String: Any])
            XCTAssertEqual(decoded["status"] as? String, "resolved")
            let responseObj = try XCTUnwrap(decoded["response"] as? [String: Any])
            XCTAssertEqual(responseObj["kind"] as? String, "approval")
            XCTAssertEqual(responseObj["decision"] as? String, "allow_once")
            XCTAssertEqual(responseObj["decidedBy"] as? String, "user")

            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data(#"{"id":"inb-1","status":"resolved"}"#.utf8))
        }

        let inboxApproval = ApprovalRequest(
            id: "inb-1",
            source: .decisionInbox,
            botId: "proj-1",
            botName: "Desk Inbox",
            runId: "sess-1",
            actionId: "req-1",
            actionClass: .writeLocal,
            title: "Allow tool call",
            authorityTool: "inbox.approval",
            authorityTarget: "sess-1",
            payloadSha256: "req-1",
            botExplanation: "Run command",
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: Date(),
            expiresAt: Date().addingTimeInterval(300)
        )

        let outcome = try await repo.submitApprovalDecision(
            approval: inboxApproval,
            decision: .narrowScope,
            biometricAttested: false
        )
        XCTAssertTrue(outcome.acceptedByServer)
        XCTAssertEqual(
            MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path },
            ["/api/inbox/inb-1/resolve"]
        )
    }

    func testApiClientBlocksCleartextBearerToRemoteHostAndExternalHosts() async throws {
        let client = AgentFlowAPIClient()

        do {
            let _: ServerHealth = try await client.get(
                baseURL: try XCTUnwrap(URL(string: "http://192.168.1.20:4317")),
                path: "/api/health",
                bearerToken: "cds_secret"
            )
            XCTFail("Expected cleartext Bearer to non-loopback host to fail")
        } catch let error as DomainError {
            XCTAssertEqual(error, .invalidInput("HTTPS is required for authenticated remote requests."))
        }

        do {
            let _: ServerHealth = try await client.get(
                baseURL: try XCTUnwrap(URL(string: "https://attacker.example")),
                path: "/api/health",
                bearerToken: "cds_secret"
            )
            XCTFail("Expected external host to fail")
        } catch let error as DomainError {
            XCTAssertEqual(error, .invalidInput("External hosts are not permitted."))
        }
    }
}
