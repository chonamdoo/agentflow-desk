import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

private struct RecallNoopBiometricSigner: BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { false }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "stub-key" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("stub-sig") }
}

private final class RecallMockTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        defer { lock.unlock() }
        tokens[key] = token
    }

    func loadToken(forKey key: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return tokens[key]
    }

    func deleteToken(forKey key: String) {
        lock.lock()
        defer { lock.unlock() }
        tokens.removeValue(forKey: key)
    }
}

private final class RecallResultBox: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Result<(HTTPURLResponse, Data), Error>?

    func set(_ next: Result<(HTTPURLResponse, Data), Error>) {
        lock.lock()
        defer { lock.unlock() }
        value = next
    }

    func get() throws -> (HTTPURLResponse, Data) {
        lock.lock()
        defer { lock.unlock() }
        guard let value else {
            throw DomainError.networkFailure("missing stub response")
        }
        return try value.get()
    }
}

private final class RecallMockURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?

    static func configure(_ next: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        defer { lock.unlock() }
        handler = next
    }

    static func reset() {
        lock.lock()
        defer { lock.unlock() }
        handler = nil
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let activeHandler = Self.handler
        Self.lock.unlock()

        guard let activeHandler else {
            client?.urlProtocol(self, didFailWithError: DomainError.networkFailure("RecallMockURLProtocol not configured"))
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

private struct RecordedRecallRequest: Sendable {
    let method: String
    let path: String
    let query: String?
    let bodyString: String?
}

private actor RecallServerStub {
    var recordedRequests: [RecordedRecallRequest] = []
    var handlers: [String: (RecordedRecallRequest) -> (Int, Data)] = [:]

    func setRoute(method: String, path: String, status: Int, json: String) {
        let data = Data(json.utf8)
        handlers["\(method.uppercased()) \(path)"] = { _ in (status, data) }
    }

    func setRoute(
        method: String,
        path: String,
        handler: @escaping (RecordedRecallRequest) -> (Int, Data)
    ) {
        handlers["\(method.uppercased()) \(path)"] = handler
    }

    func handle(
        method: String,
        path: String,
        query: String?,
        bodyData: Data?
    ) -> (Int, Data) {
        let bodyString = bodyData.flatMap { String(data: $0, encoding: .utf8) }
        let req = RecordedRecallRequest(method: method, path: path, query: query, bodyString: bodyString)
        recordedRequests.append(req)
        if let handler = handlers["\(method.uppercased()) \(path)"] {
            return handler(req)
        }
        return (404, Data(#"{"error":{"code":"not_found","message":"unmatched route"}}"#.utf8))
    }

    func requests() -> [RecordedRecallRequest] {
        recordedRequests
    }
}

private actor StubRecallClient: ConversationRecallClientProtocol {
    var capabilitiesResult: Result<ConversationRecallCapabilities, Error> = .success(.allAvailable)
    var searchResult: Result<OwnerTranscriptSearchResponse, Error> = .success(
        OwnerTranscriptSearchResponse(query: "", hits: [], nextCursor: nil)
    )
    var sourceResults: [String: Result<OwnerItemSource, Error>] = [:]
    var listMemoriesResult: Result<RecallMemoryListResponse, Error> = .success(
        RecallMemoryListResponse(items: [], nextSession: nil)
    )
    var getMemoryResult: Result<RecallMemoryResponse, Error> = .failure(
        ConversationRecallApiError(statusCode: 404, code: "recall_memory_not_found", message: "missing")
    )
    var approveResult: Result<ApproveRecallMemoryResponse, Error> = .failure(
        ConversationRecallApiError(statusCode: 500, code: "unconfigured", message: "unconfigured")
    )
    var revokeResult: Result<RevokeRecallMemoryResponse, Error> = .failure(
        ConversationRecallApiError(statusCode: 500, code: "unconfigured", message: "unconfigured")
    )
    var auditResult: Result<RecallAuditListResponse, Error> = .success(RecallAuditListResponse(items: []))

    var searchCalls: [(query: String, projectId: String?, cursor: String?)] = []
    var sourceCalls: [(sessionId: String, itemId: String)] = []
    var approveCalls: [ApproveRecallMemoryRequest] = []
    var revokeCalls: [String] = []
    var listMemoriesCalls: [(projectId: String?, excludeMemoryIds: [String])] = []

    func setCapabilities(_ next: Result<ConversationRecallCapabilities, Error>) {
        capabilitiesResult = next
    }

    func setSearchResult(_ next: Result<OwnerTranscriptSearchResponse, Error>) {
        searchResult = next
    }

    func setSource(sessionId: String, itemId: String, result: Result<OwnerItemSource, Error>) {
        sourceResults["\(sessionId)::\(itemId)"] = result
    }

    func setListMemoriesResult(_ next: Result<RecallMemoryListResponse, Error>) {
        listMemoriesResult = next
    }

    func setApproveResult(_ next: Result<ApproveRecallMemoryResponse, Error>) {
        approveResult = next
    }

    func setRevokeResult(_ next: Result<RevokeRecallMemoryResponse, Error>) {
        revokeResult = next
    }

    func setAuditResult(_ next: Result<RecallAuditListResponse, Error>) {
        auditResult = next
    }

    func loadCapabilities() async throws -> ConversationRecallCapabilities {
        try capabilitiesResult.get()
    }

    func searchOwnerTranscripts(
        query: String,
        projectId: String?,
        sessionId: String?,
        role: String?,
        includeArchived: Bool,
        limit: Int,
        cursor: String?
    ) async throws -> OwnerTranscriptSearchResponse {
        searchCalls.append((query, projectId, cursor))
        return try searchResult.get()
    }

    func fetchItemSource(sessionId: String, itemId: String) async throws -> OwnerItemSource {
        sourceCalls.append((sessionId, itemId))
        guard let result = sourceResults["\(sessionId)::\(itemId)"] else {
            throw ConversationRecallApiError(
                statusCode: 404,
                code: "source_item_not_found",
                message: "Source not found"
            )
        }
        return try result.get()
    }

    func listMemories(
        projectId: String?,
        excludeMemoryIds: [String]
    ) async throws -> RecallMemoryListResponse {
        listMemoriesCalls.append((projectId, excludeMemoryIds))
        return try listMemoriesResult.get()
    }

    func getMemory(memoryId: String) async throws -> RecallMemoryResponse {
        try getMemoryResult.get()
    }

    func approveMemory(_ request: ApproveRecallMemoryRequest) async throws -> ApproveRecallMemoryResponse {
        approveCalls.append(request)
        return try approveResult.get()
    }

    func revokeMemory(memoryId: String) async throws -> RevokeRecallMemoryResponse {
        revokeCalls.append(memoryId)
        return try revokeResult.get()
    }

    func listAudit(limit: Int) async throws -> RecallAuditListResponse {
        try auditResult.get()
    }
}

final class ConversationRecallTests: XCTestCase {
    private static let sampleSha = String(repeating: "a1b2c3d4", count: 8)
    private static let updatedSha = String(repeating: "f9e8d7c6", count: 8)

    override func tearDown() {
        RecallMockURLProtocol.reset()
        super.tearDown()
    }

    private static func readBodyData(from request: URLRequest) -> Data? {
        if let data = request.httpBody { return data }
        guard let stream = request.httpBodyStream else { return nil }
        stream.open()
        defer { stream.close() }
        var data = Data()
        let bufferSize = 1024
        let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: bufferSize)
        defer { buffer.deallocate() }
        while stream.hasBytesAvailable {
            let read = stream.read(buffer, maxLength: bufferSize)
            if read > 0 { data.append(buffer, count: read) } else { break }
        }
        return data
    }

    private static func makeLiveHarness(
        server: RecallServerStub,
        scope: MobileScope = .standard,
        hostId: String = "desk-a",
        baseURLString: String = "https://desk-a.tail.ts.net"
    ) async throws -> (
        client: LiveConversationRecallClient,
        api: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        profile: RemoteHostProfile
    ) {
        RecallMockURLProtocol.configure { request in
            let bodyData = Self.readBodyData(from: request)
            let url = try XCTUnwrap(request.url)
            let method = request.httpMethod ?? "GET"
            let path = url.path
            let query = url.query
            let box = RecallResultBox()
            let sem = DispatchSemaphore(value: 0)
            Task {
                let (status, respData) = await server.handle(
                    method: method,
                    path: path,
                    query: query,
                    bodyData: bodyData
                )
                let response = HTTPURLResponse(
                    url: url,
                    statusCode: status,
                    httpVersion: nil,
                    headerFields: ["Content-Type": "application/json"]
                )!
                box.set(.success((response, respData)))
                sem.signal()
            }
            sem.wait()
            return try box.get()
        }
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [RecallMockURLProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profileStore = RemoteProfileStore(tokenStore: RecallMockTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: hostId,
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: baseURLString)),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_test_token_\(hostId)")
        _ = try await profileStore.selectProfile(id: profile.id)
        let client = LiveConversationRecallClient(api: apiClient, profileStore: profileStore, boundHost: profile)
        return (client, apiClient, profileStore, profile)
    }

    private func sampleSource(
        sessionId: String = "sess-1",
        itemId: String = "item-1",
        projectId: String? = "proj-1",
        visibilityScope: String = ConversationRecallContract.visibilityPrivateSession,
        revision: Int = 1,
        sha256: String = ConversationRecallTests.sampleSha,
        text: String = "배포 전에는 반드시 마이그레이션 백업을 확인하세요."
    ) -> OwnerItemSource {
        OwnerItemSource(
            sessionId: sessionId,
            threadId: sessionId,
            itemId: itemId,
            kind: "user_message",
            speakerOrigin: "owner",
            projectId: projectId,
            visibilityScope: visibilityScope,
            contentRevision: revision,
            contentSha256: sha256,
            text: text,
            createdAt: "2026-12-16T01:00:00Z",
            updatedAt: "2026-12-16T01:00:00Z"
        )
    }

    private func sampleMemory(
        memoryId: String = "mem-1",
        projectId: String? = "proj-1",
        status: RecallMemoryStatus = .active,
        pinned: Bool = false,
        revision: Int = 1,
        sha256: String = ConversationRecallTests.sampleSha
    ) -> RecallMemory {
        RecallMemory(
            memoryId: memoryId,
            approvedBy: "mobile:standard",
            sourceSessionId: "sess-1",
            sourceItemId: "item-1",
            contentRevision: revision,
            contentSha256: sha256,
            projectId: projectId,
            targetKind: "new_session",
            visibilityScope: "private_session",
            pinned: pinned,
            approvedAt: "2026-12-16T02:00:00Z",
            status: status,
            supersedesId: nil,
            statusReason: status == .revoked ? "approval_revoked" : nil,
            updatedAt: "2026-12-16T02:00:00Z"
        )
    }

    func testDecodeAndEncodeRecallWirePayloadsMatchRustContract() throws {
        let searchJson = #"""
        {
          "query": "백업",
          "hits": [
            {
              "sessionId": "sess-1",
              "threadId": "sess-1",
              "itemId": "item-1",
              "anchorItemId": "item-1",
              "kind": "user_message",
              "speakerOrigin": "owner",
              "projectId": "proj-1",
              "visibilityScope": "private_session",
              "snippet": "배포 전에는 반드시 마이그레이션 백업을 확인하세요.",
              "createdAt": "2026-12-16T01:00:00Z"
            }
          ],
          "nextCursor": "42"
        }
        """#
        let decodedSearch = try JSONDecoder().decode(OwnerTranscriptSearchResponse.self, from: Data(searchJson.utf8))
        XCTAssertEqual(decodedSearch.query, "백업")
        XCTAssertEqual(decodedSearch.hits.count, 1)
        XCTAssertEqual(decodedSearch.hits.first?.speakerOrigin, "owner")
        XCTAssertEqual(decodedSearch.nextCursor, "42")

        let source = sampleSource()
        let quoteRefData = try JSONEncoder().encode(source.quoteRef)
        let quoteRefObject = try XCTUnwrap(JSONSerialization.jsonObject(with: quoteRefData) as? [String: Any])
        XCTAssertEqual(Set(quoteRefObject.keys), ["sessionId", "itemId", "contentRevision", "contentSha256"])
        XCTAssertNil(quoteRefObject["text"])

        let listJson = #"""
        {
          "items": [
            {
              "memoryId": "mem-1",
              "approvedBy": "desktop_owner:local-human",
              "sourceSessionId": "sess-1",
              "sourceItemId": "item-1",
              "contentRevision": 1,
              "contentSha256": "\#(Self.sampleSha)",
              "projectId": "proj-1",
              "targetKind": "new_session",
              "visibilityScope": "private_session",
              "pinned": true,
              "approvedAt": "2026-12-16T02:00:00Z",
              "status": "active",
              "supersedesId": null,
              "statusReason": null,
              "updatedAt": "2026-12-16T02:00:00Z"
            }
          ],
          "nextSession": {
            "memoryIds": ["mem-1"],
            "skipped": [
              { "memoryId": "mem-2", "reasonCode": "excluded_this_request" }
            ],
            "totalBytes": 512
          }
        }
        """#
        let decodedList = try JSONDecoder().decode(RecallMemoryListResponse.self, from: Data(listJson.utf8))
        XCTAssertEqual(decodedList.items.first?.memoryId, "mem-1")
        XCTAssertEqual(decodedList.items.first?.pinned, true)
        XCTAssertEqual(decodedList.nextSession?.memoryIds, ["mem-1"])
        XCTAssertEqual(decodedList.nextSession?.skipped.first?.reasonCode, "excluded_this_request")
        XCTAssertEqual(decodedList.nextSession?.totalBytes, 512)

        let auditJson = #"""
        {
          "items": [
            {
              "auditId": "aud-1",
              "actor": "mobile:standard",
              "action": "one_shot_quote",
              "sourceSessionId": "sess-1",
              "sourceItemId": "item-1",
              "memoryId": null,
              "targetSessionId": "sess-2",
              "clientMessageId": "cmid-1",
              "at": "2026-12-16T03:00:00Z",
              "decision": "allow",
              "reasonCode": null
            }
          ]
        }
        """#
        let decodedAudit = try JSONDecoder().decode(RecallAuditListResponse.self, from: Data(auditJson.utf8))
        XCTAssertEqual(decodedAudit.items.count, 1)
        XCTAssertEqual(decodedAudit.items.first?.decision, "allow")

        let messageDto = SendSessionMessageRequestDTO(
            text: "적용해 주세요",
            quoteRefs: [source.quoteRef],
            excludeMemoryIds: ["mem-2"],
            clientMessageId: "cmid-99"
        )
        let msgData = try JSONEncoder().encode(messageDto)
        let msgObject = try XCTUnwrap(JSONSerialization.jsonObject(with: msgData) as? [String: Any])
        XCTAssertEqual(msgObject["clientMessageId"] as? String, "cmid-99")
        XCTAssertEqual((msgObject["quoteRefs"] as? [[String: Any]])?.count, 1)
        XCTAssertEqual(msgObject["excludeMemoryIds"] as? [String], ["mem-2"])

        let plainDto = SendSessionMessageRequestDTO(text: "일반 메시지")
        let plainData = try JSONEncoder().encode(plainDto)
        let plainObject = try XCTUnwrap(JSONSerialization.jsonObject(with: plainData) as? [String: Any])
        XCTAssertNil(plainObject["quoteRefs"])
        XCTAssertNil(plainObject["excludeMemoryIds"])
    }

    func testLiveClientHitsExactEndpointsForSearchSourceApproveRevokeAndAudit() async throws {
        let server = RecallServerStub()
        await server.setRoute(
            method: "GET",
            path: "/api/snapshot",
            status: 200,
            json: #"""
            {
              "capabilities": {
                "schema": 1,
                "items": {
                  "sessions.conversation_quote": { "state": "available" },
                  "sessions.approved_recall": { "state": "available" }
                }
              }
            }
            """#
        )
        await server.setRoute(
            method: "GET",
            path: "/api/search/transcripts",
            status: 200,
            json: #"""
            {"query":"백업","hits":[{"sessionId":"sess-1","threadId":"sess-1","itemId":"item-1","anchorItemId":"item-1","kind":"user_message","speakerOrigin":"owner","projectId":"proj-1","visibilityScope":"private_session","snippet":"백업 확인","createdAt":"2026-12-16T01:00:00Z"}],"nextCursor":null}
            """#
        )
        await server.setRoute(
            method: "GET",
            path: "/api/sessions/sess-1/items/item-1/source",
            status: 200,
            json: #"""
            {"sessionId":"sess-1","threadId":"sess-1","itemId":"item-1","kind":"user_message","speakerOrigin":"owner","projectId":"proj-1","visibilityScope":"private_session","contentRevision":1,"contentSha256":"\#(Self.sampleSha)","text":"배포 전 백업 확인","createdAt":"2026-12-16T01:00:00Z","updatedAt":"2026-12-16T01:00:00Z"}
            """#
        )
        await server.setRoute(
            method: "POST",
            path: "/api/recall/memories",
            status: 201,
            json: #"""
            {"memory":{"memoryId":"mem-1","approvedBy":"mobile:standard","sourceSessionId":"sess-1","sourceItemId":"item-1","contentRevision":1,"contentSha256":"\#(Self.sampleSha)","projectId":"proj-1","targetKind":"new_session","visibilityScope":"private_session","pinned":true,"approvedAt":"2026-12-16T02:00:00Z","status":"active","supersedesId":null,"statusReason":null,"updatedAt":"2026-12-16T02:00:00Z"},"duplicate":false,"supersededId":null}
            """#
        )
        await server.setRoute(
            method: "GET",
            path: "/api/recall/memories",
            status: 200,
            json: #"""
            {"items":[{"memoryId":"mem-1","approvedBy":"mobile:standard","sourceSessionId":"sess-1","sourceItemId":"item-1","contentRevision":1,"contentSha256":"\#(Self.sampleSha)","projectId":"proj-1","targetKind":"new_session","visibilityScope":"private_session","pinned":true,"approvedAt":"2026-12-16T02:00:00Z","status":"active","supersedesId":null,"statusReason":null,"updatedAt":"2026-12-16T02:00:00Z"}],"nextSession":{"memoryIds":["mem-1"],"skipped":[],"totalBytes":256}}
            """#
        )
        await server.setRoute(
            method: "POST",
            path: "/api/recall/memories/mem-1/revoke",
            status: 200,
            json: #"""
            {"memory":{"memoryId":"mem-1","approvedBy":"mobile:standard","sourceSessionId":"sess-1","sourceItemId":"item-1","contentRevision":1,"contentSha256":"\#(Self.sampleSha)","projectId":"proj-1","targetKind":"new_session","visibilityScope":"private_session","pinned":true,"approvedAt":"2026-12-16T02:00:00Z","status":"revoked","supersedesId":null,"statusReason":"approval_revoked","updatedAt":"2026-12-16T02:05:00Z"},"alreadyRevoked":false}
            """#
        )
        await server.setRoute(
            method: "GET",
            path: "/api/recall/audit",
            status: 200,
            json: #"""
            {"items":[{"auditId":"aud-1","actor":"mobile:standard","action":"memory_revoke","sourceSessionId":"sess-1","sourceItemId":"item-1","memoryId":"mem-1","targetSessionId":null,"clientMessageId":null,"at":"2026-12-16T02:05:00Z","decision":"revoke","reasonCode":"approval_revoked"}]}
            """#
        )

        let harness = try await Self.makeLiveHarness(server: server, scope: .standard)
        let caps = try await harness.client.loadCapabilities()
        XCTAssertTrue(caps.isQuoteAvailable)
        XCTAssertTrue(caps.isApprovedRecallAvailable)

        let search = try await harness.client.searchOwnerTranscripts(query: "백업", projectId: "proj-1")
        XCTAssertEqual(search.hits.count, 1)

        let source = try await harness.client.fetchItemSource(sessionId: "sess-1", itemId: "item-1")
        XCTAssertEqual(source.text, "배포 전 백업 확인")

        let approved = try await harness.client.approveMemory(
            ApproveRecallMemoryRequest(source: source, pinned: true)
        )
        XCTAssertEqual(approved.memory.memoryId, "mem-1")
        XCTAssertFalse(approved.duplicate)

        let list = try await harness.client.listMemories(projectId: "proj-1", excludeMemoryIds: ["mem-2", "mem-1"])
        XCTAssertEqual(list.items.count, 1)

        let revoked = try await harness.client.revokeMemory(memoryId: "mem-1")
        XCTAssertEqual(revoked.memory.status, .revoked)
        XCTAssertFalse(revoked.alreadyRevoked)

        let audit = try await harness.client.listAudit(limit: 25)
        XCTAssertEqual(audit.items.first?.action, "memory_revoke")

        let requests = await server.requests()
        let searchReq = try XCTUnwrap(requests.first { $0.path == "/api/search/transcripts" })
        XCTAssertTrue(searchReq.query?.contains("speaker=owner") == true)
        XCTAssertTrue(searchReq.query?.contains("projectId=proj-1") == true)

        let listReq = try XCTUnwrap(requests.first { $0.method == "GET" && $0.path == "/api/recall/memories" })
        XCTAssertTrue(listReq.query?.contains("projectId=proj-1") == true)
        XCTAssertTrue(listReq.query?.contains("excludeMemoryIds=mem-1,mem-2") == true)

        let revokeReq = try XCTUnwrap(requests.first { $0.path == "/api/recall/memories/mem-1/revoke" })
        XCTAssertEqual(revokeReq.method, "POST")
    }

    func testReadOnlyAllowsSearchSourceAndAuditButBlocksApprovedMemories() async throws {
        let server = RecallServerStub()
        await server.setRoute(
            method: "GET",
            path: "/api/search/transcripts",
            status: 200,
            json: #"{"query":"지시","hits":[],"nextCursor":null}"#
        )
        await server.setRoute(
            method: "GET",
            path: "/api/sessions/sess-1/items/item-1/source",
            status: 200,
            json: #"""
            {"sessionId":"sess-1","threadId":"sess-1","itemId":"item-1","kind":"user_message","speakerOrigin":"owner","projectId":"proj-1","visibilityScope":"private_session","contentRevision":1,"contentSha256":"\#(Self.sampleSha)","text":"읽기 전용 원문","createdAt":"2026-12-16T01:00:00Z","updatedAt":"2026-12-16T01:00:00Z"}
            """#
        )
        await server.setRoute(
            method: "GET",
            path: "/api/recall/audit",
            status: 200,
            json: #"{"items":[]}"#
        )

        let harness = try await Self.makeLiveHarness(server: server, scope: .readonly)
        let search = try await harness.client.searchOwnerTranscripts(query: "지시")
        XCTAssertTrue(search.hits.isEmpty)
        let source = try await harness.client.fetchItemSource(sessionId: "sess-1", itemId: "item-1")
        XCTAssertEqual(source.text, "읽기 전용 원문")
        let audit = try await harness.client.listAudit(limit: 10)
        XCTAssertTrue(audit.items.isEmpty)

        do {
            _ = try await harness.client.listMemories(projectId: "proj-1")
            XCTFail("Expected readonly listMemories refusal")
        } catch {
            XCTAssertEqual(ConversationRecallPolicy.classifyError(error), .readonly)
        }

        do {
            _ = try await harness.client.approveMemory(ApproveRecallMemoryRequest(source: source))
            XCTFail("Expected readonly approveMemory refusal")
        } catch {
            XCTAssertEqual(ConversationRecallPolicy.classifyError(error), .readonly)
        }

        do {
            _ = try await harness.client.revokeMemory(memoryId: "mem-1")
            XCTFail("Expected readonly revokeMemory refusal")
        } catch {
            XCTAssertEqual(ConversationRecallPolicy.classifyError(error), .readonly)
        }

        let quoteReadGate = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities: .allAvailable,
            isConnected: true,
            requiresRepair: false,
            scope: .readonly,
            forWrite: false
        )
        XCTAssertTrue(quoteReadGate.isAllowed)

        let quoteWriteGate = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities: .allAvailable,
            isConnected: true,
            requiresRepair: false,
            scope: .readonly,
            forWrite: true
        )
        XCTAssertEqual(quoteWriteGate.blockReason, .readonly)

        let memoryGate = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities: .allAvailable,
            isConnected: true,
            requiresRepair: false,
            scope: .readonly
        )
        XCTAssertEqual(memoryGate.blockReason, .readonly)
    }

    func testServerErrors403CrossScope401UnauthorizedAnd503CapabilityAreClassifiedAccurately() async throws {
        let server = RecallServerStub()
        await server.setRoute(
            method: "GET",
            path: "/api/sessions/sess-other/items/item-2/source",
            status: 403,
            json: #"{"error":{"code":"cross_scope_recall_forbidden","message":"This session is not permitted to access sources of this project."}}"#
        )
        await server.setRoute(
            method: "GET",
            path: "/api/recall/memories",
            status: 401,
            json: #"{"error":{"code":"unauthorized","message":"Missing or invalid token"}}"#
        )
        await server.setRoute(
            method: "POST",
            path: "/api/recall/memories",
            status: 503,
            json: #"{"error":{"code":"capability_unavailable","message":"This feature is turned off.","capability":"sessions.approved_recall","reason":"disabled"}}"#
        )

        let harness = try await Self.makeLiveHarness(server: server, scope: .standard)

        do {
            _ = try await harness.client.fetchItemSource(sessionId: "sess-other", itemId: "item-2")
            XCTFail("Expected 403 cross_scope_recall_forbidden")
        } catch let error as ConversationRecallApiError {
            XCTAssertEqual(error.statusCode, 403)
            XCTAssertEqual(error.code, "cross_scope_recall_forbidden")
            XCTAssertEqual(ConversationRecallPolicy.classifyError(error), .crossScopeRecallForbidden)
            XCTAssertTrue(ConversationRecallPolicy.isRecallSendError(error, sentQuotes: true, sentExcludes: false))
        }

        do {
            _ = try await harness.client.listMemories(projectId: "proj-1")
            XCTFail("Expected 401 unauthorized")
        } catch let error as DomainError {
            XCTAssertEqual(error, .unauthorized)
            XCTAssertEqual(ConversationRecallPolicy.classifyError(error), .unauthorized)
        }

        do {
            _ = try await harness.client.approveMemory(ApproveRecallMemoryRequest(source: sampleSource()))
            XCTFail("Expected 503 capability_unavailable")
        } catch let error as ConversationRecallApiError {
            XCTAssertEqual(error.statusCode, 503)
            XCTAssertEqual(error.code, "capability_unavailable")
            XCTAssertEqual(error.capability, "sessions.approved_recall")
            XCTAssertEqual(error.reason, "disabled")
            XCTAssertEqual(ConversationRecallPolicy.classifyError(error), .featureDisabled)
            XCTAssertFalse(ConversationRecallPolicy.isRecallSendError(error, sentQuotes: true, sentExcludes: false))
            XCTAssertTrue(ConversationRecallPolicy.isRecallSendError(error, sentQuotes: false, sentExcludes: true))
        }
    }

    func testHostSwitchRejectsBoundLiveClientRequests() async throws {
        let server = RecallServerStub()
        await server.setRoute(
            method: "GET",
            path: "/api/recall/audit",
            status: 200,
            json: #"{"items":[]}"#
        )
        let harness = try await Self.makeLiveHarness(
            server: server,
            scope: .standard,
            hostId: "desk-a",
            baseURLString: "https://desk-a.tail.ts.net"
        )
        let hostB = RemoteHostProfile(
            id: "desk-b",
            label: "Desk B",
            baseURL: try XCTUnwrap(URL(string: "https://desk-b.tail.ts.net")),
            scope: .standard
        )
        try await harness.profileStore.saveProfile(hostB, bearerToken: "cds_test_token_desk-b")
        _ = try await harness.profileStore.selectProfile(id: hostB.id)

        do {
            _ = try await harness.client.listAudit(limit: 10)
            XCTFail("Expected bound client to fail closed after host switch")
        } catch let error as DomainError {
            XCTAssertEqual(error, .noActiveProfile)
        }
        let recorded = await server.requests()
        XCTAssertTrue(recorded.isEmpty)
    }

    @MainActor
    func testNewSessionRecallControllerVerifiesQuotesBlocksRevisionMismatchAndIsolatesHostSwitch() async {
        let stub = StubRecallClient()
        let original = sampleSource(revision: 1, sha256: Self.sampleSha)
        let memory = sampleMemory(memoryId: "mem-1")
        await stub.setCapabilities(.success(.allAvailable))
        await stub.setSource(sessionId: "sess-1", itemId: "item-1", result: .success(original))
        await stub.setListMemoriesResult(
            .success(
                RecallMemoryListResponse(
                    items: [memory],
                    nextSession: RecallNextSessionPlan(memoryIds: ["mem-1"], skipped: [], totalBytes: 256)
                )
            )
        )

        let controller = NewSessionRecallController()
        await controller.loadForNewSession(
            projectId: "proj-1",
            hostId: "desk-a",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        XCTAssertEqual(controller.activePlannedMemories.map(\.memoryId), ["mem-1"])

        XCTAssertTrue(controller.attachQuote(AttachedQuoteDraft(source: original, hostId: "desk-a")))
        controller.toggleExcludeMemory("mem-1")
        XCTAssertEqual(controller.sendableExcludeIds, ["mem-1"])

        let okResult = await controller.verifyBeforeSend(
            projectId: "proj-1",
            hostId: "desk-a",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        switch okResult {
        case .success(let payload):
            XCTAssertEqual(payload.quoteRefs, [original.quoteRef])
            XCTAssertEqual(payload.excludeMemoryIds, ["mem-1"])
        case .failure(let reason):
            XCTFail("Unexpected failure: \(reason)")
        }

        let mutated = sampleSource(revision: 2, sha256: Self.updatedSha, text: "수정된 원문")
        await stub.setSource(sessionId: "sess-1", itemId: "item-1", result: .success(mutated))
        let mismatchResult = await controller.verifyBeforeSend(
            projectId: "proj-1",
            hostId: "desk-a",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        if case .failure(let reason) = mismatchResult {
            XCTAssertEqual(reason, .revisionChanged)
        } else {
            XCTFail("Expected revisionChanged failure")
        }

        await stub.setSource(sessionId: "sess-1", itemId: "item-1", result: .success(original))
        await stub.setCapabilities(
            .success(
                ConversationRecallCapabilities(
                    schema: 1,
                    conversationQuote: .unavailable(reason: "disabled"),
                    approvedRecall: .available
                )
            )
        )
        let disabledResult = await controller.verifyBeforeSend(
            projectId: "proj-1",
            hostId: "desk-a",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        if case .failure(let reason) = disabledResult {
            XCTAssertEqual(reason, .featureDisabled)
        } else {
            XCTFail("Expected featureDisabled failure")
        }

        controller.resetForConnectionChange(hostId: "desk-b", projectId: "proj-2")
        XCTAssertTrue(controller.attachedQuotes.isEmpty)
        XCTAssertTrue(controller.excludedMemoryIds.isEmpty)
        XCTAssertNil(controller.memoriesResponse)
        XCTAssertNil(controller.capabilities)
        XCTAssertFalse(controller.attachQuote(AttachedQuoteDraft(source: original, hostId: "desk-a")))
        XCTAssertEqual(controller.quoteVerificationError, .hostContextChanged)
    }

    @MainActor
    func testOwnerRecallSearchAndApprovedMemoriesLifecycleFlowsAndReset() async {
        let stub = StubRecallClient()
        let hit = OwnerTranscriptSearchHit(
            sessionId: "sess-1",
            threadId: "sess-1",
            itemId: "item-1",
            anchorItemId: "item-1",
            kind: "user_message",
            speakerOrigin: "owner",
            projectId: "proj-1",
            visibilityScope: "private_session",
            snippet: "배포 전 백업",
            createdAt: "2026-12-16T01:00:00Z"
        )
        let source = sampleSource()
        let activeMem = sampleMemory(memoryId: "mem-1", status: .active, pinned: true)
        let revokedMem = sampleMemory(memoryId: "mem-1", status: .revoked, pinned: true)
        let auditEntry = RecallAuditEntry(
            auditId: "aud-1",
            actor: "mobile:standard",
            action: "memory_revoke",
            sourceSessionId: "sess-1",
            sourceItemId: "item-1",
            memoryId: "mem-1",
            targetSessionId: nil,
            clientMessageId: nil,
            at: "2026-12-16T02:10:00Z",
            decision: "revoke",
            reasonCode: "approval_revoked"
        )

        await stub.setCapabilities(.success(.allAvailable))
        await stub.setSearchResult(.success(OwnerTranscriptSearchResponse(query: "백업", hits: [hit], nextCursor: nil)))
        await stub.setSource(sessionId: "sess-1", itemId: "item-1", result: .success(source))
        await stub.setApproveResult(
            .success(ApproveRecallMemoryResponse(memory: activeMem, duplicate: false, supersededId: nil))
        )
        await stub.setListMemoriesResult(
            .success(
                RecallMemoryListResponse(
                    items: [activeMem],
                    nextSession: RecallNextSessionPlan(memoryIds: ["mem-1"], skipped: [], totalBytes: 128)
                )
            )
        )
        await stub.setRevokeResult(
            .success(RevokeRecallMemoryResponse(memory: revokedMem, alreadyRevoked: false))
        )
        await stub.setAuditResult(.success(RecallAuditListResponse(items: [auditEntry])))

        let searchVM = OwnerRecallSearchViewModel(hostId: "desk-a", canEditWorkspace: true)
        await searchVM.search(
            query: "백업",
            projectId: "proj-1",
            client: stub,
            isConnected: true,
            requiresRepair: false,
            scope: .standard
        )
        XCTAssertEqual(searchVM.hits.count, 1)

        await searchVM.inspectSource(
            hit: hit,
            client: stub,
            isConnected: true,
            requiresRepair: false,
            scope: .standard
        )
        XCTAssertEqual(searchVM.inspectedSource?.text, source.text)

        searchVM.beginApproval(for: source)
        searchVM.approvalPinned = true
        let approved = await searchVM.confirmApproval(
            client: stub,
            isConnected: true,
            requiresRepair: false,
            scope: .standard
        )
        XCTAssertEqual(approved?.memory.memoryId, "mem-1")
        XCTAssertEqual(searchVM.approvalSuccessNotice, "다음 대화에서도 사용하도록 승인했습니다.")

        let settingsVM = ApprovedMemoriesViewModel(canEditWorkspace: true)
        await settingsVM.loadInitial(
            projectId: "proj-1",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        XCTAssertEqual(settingsVM.memories.count, 1)
        XCTAssertEqual(settingsVM.auditEntries.count, 1)

        await settingsVM.loadSource(for: activeMem, client: stub)
        XCTAssertEqual(settingsVM.verifiedSourceByMemoryId["mem-1"]?.text, source.text)

        settingsVM.requestRevoke(activeMem)
        let revoked = await settingsVM.confirmRevoke(
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        XCTAssertEqual(revoked?.memory.status, .revoked)
        XCTAssertEqual(settingsVM.memories.first?.status, .revoked)

        searchVM.resetForConnectionChange(hostId: "desk-b", canEditWorkspace: false)
        XCTAssertTrue(searchVM.hits.isEmpty)
        XCTAssertNil(searchVM.inspectedSource)
        XCTAssertFalse(searchVM.canEditWorkspace)

        settingsVM.resetForConnectionChange(canEditWorkspace: false)
        XCTAssertTrue(settingsVM.memories.isEmpty)
        XCTAssertTrue(settingsVM.auditEntries.isEmpty)
        XCTAssertNil(settingsVM.capabilities)
        XCTAssertFalse(settingsVM.canEditWorkspace)
    }

    func testProjectSessionReducerOneShotQuoteLifecycleAndHostReset() {
        let reducer = ProjectSessionReducer()
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-target", projectName: "Alpha", cachedSession: nil)
        ).state

        for idx in 1...8 {
            let src = sampleSource(sessionId: "sess-\(idx)", itemId: "item-\(idx)")
            state = reducer.reduce(
                state: state,
                intent: .attachQuote(AttachedQuoteDraft(source: src, hostId: "desk-a"))
            ).state
        }
        XCTAssertEqual(state.attachedQuotes.count, 8)
        XCTAssertNil(state.recallSendRefusal)

        let ninth = sampleSource(sessionId: "sess-9", itemId: "item-9")
        state = reducer.reduce(
            state: state,
            intent: .attachQuote(AttachedQuoteDraft(source: ninth, hostId: "desk-a"))
        ).state
        XCTAssertEqual(state.attachedQuotes.count, 8)
        XCTAssertEqual(state.recallSendRefusal, .recallBudgetExceeded)

        state = reducer.reduce(state: state, intent: .removeQuote(sessionId: "sess-8", itemId: "item-8")).state
        XCTAssertEqual(state.attachedQuotes.count, 7)
        XCTAssertNil(state.recallSendRefusal)

        state = reducer.reduce(state: state, intent: .updateComposer("이 지시대로 확인해 주세요")).state
        let sendResult = reducer.reduce(state: state, intent: .sendMessage)
        state = sendResult.state
        guard case .postMessageWithRecall(
            let sid,
            let text,
            let sendToken,
            _,
            _,
            _,
            let quoteRefs,
            let cmid
        ) = sendResult.effects.first else {
            XCTFail("Expected postMessageWithRecall effect")
            return
        }
        XCTAssertEqual(sid, "sess-target")
        XCTAssertEqual(text, "이 지시대로 확인해 주세요")
        XCTAssertEqual(quoteRefs.count, 7)
        XCTAssertFalse(cmid.isEmpty)

        let failedState = reducer.reduce(
            state: state,
            intent: .sendFailed(
                sessionId: "sess-target",
                message: "원문이 바뀌었습니다.",
                sendToken: sendToken,
                recallRefusal: .sourceRevisionMismatch
            )
        ).state
        XCTAssertEqual(failedState.attachedQuotes.count, 7)
        XCTAssertEqual(failedState.recallSendRefusal, .sourceRevisionMismatch)

        let sentState = reducer.reduce(
            state: state,
            intent: .messageSent(sessionId: "sess-target", sentText: text, sendToken: sendToken)
        ).state
        XCTAssertTrue(sentState.attachedQuotes.isEmpty)
        XCTAssertNil(sentState.recallSendRefusal)

        let switched = reducer.reduce(
            state: failedState,
            intent: .open(sessionId: "sess-other", projectName: "Beta", cachedSession: nil)
        ).state
        XCTAssertTrue(switched.attachedQuotes.isEmpty)
        XCTAssertNil(switched.recallSendRefusal)

        let reset = reducer.reduce(state: failedState, intent: .resetForConnectionChange).state
        XCTAssertTrue(reset.attachedQuotes.isEmpty)
        XCTAssertNil(reset.recallSendRefusal)
    }

    @MainActor
    func testConfirmRevokeFiresEvenWhenDialogClearsPendingRevokeMemoryBeforeAsyncTask() async {
        let stub = StubRecallClient()
        let activeMem = sampleMemory(memoryId: "mem-42", status: .active)
        let revokedMem = sampleMemory(memoryId: "mem-42", status: .revoked)
        await stub.setCapabilities(.success(.allAvailable))
        await stub.setListMemoriesResult(
            .success(
                RecallMemoryListResponse(
                    items: [activeMem],
                    nextSession: RecallNextSessionPlan(memoryIds: ["mem-42"], skipped: [], totalBytes: 64)
                )
            )
        )
        await stub.setRevokeResult(
            .success(RevokeRecallMemoryResponse(memory: revokedMem, alreadyRevoked: false))
        )
        await stub.setAuditResult(.success(RecallAuditListResponse(items: [])))

        let vm = ApprovedMemoriesViewModel(canEditWorkspace: true)
        await vm.loadInitial(
            projectId: "proj-1",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        vm.requestRevoke(activeMem)
        let captured = vm.pendingRevokeMemory
        vm.cancelRevoke()
        XCTAssertNil(vm.pendingRevokeMemory)

        let response = await vm.confirmRevoke(
            captured,
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        XCTAssertEqual(response?.memory.status, .revoked)
        XCTAssertEqual(vm.memories.first?.status, .revoked)
        let revokeCalls = await stub.revokeCalls
        XCTAssertEqual(revokeCalls, ["mem-42"])
    }

    func testRecallSendPreservesMaterialRefusalDomainErrorWhileClassifyingRecallErrors() async throws {
        let server = RecallServerStub()
        await server.setRoute(
            method: "POST",
            path: "/api/sessions/sess-1/messages",
            status: 409,
            json: #"{"error":{"code":"material_version_mismatch","message":"Material version changed"}}"#
        )
        let harness = try await Self.makeLiveHarness(server: server, scope: .standard)
        let repo = LiveAgentFlowRepository(
            apiClient: harness.api,
            profileStore: harness.profileStore,
            signer: RecallNoopBiometricSigner()
        )
        let materialRef = MaterialRef(
            id: "mat-1",
            projectId: "proj-1",
            sha256: Self.sampleSha,
            kind: .notes
        )
        do {
            _ = try await repo.sendSessionMessage(
                sessionId: "sess-1",
                text: "자료와 인용 함께 전송",
                model: nil,
                attachments: [],
                materialRef: materialRef,
                quoteRefs: [sampleSource().quoteRef],
                excludeMemoryIds: [],
                clientMessageId: "cmid-mat-1"
            )
            XCTFail("Expected material_version_mismatch refusal")
        } catch let domainError as DomainError {
            XCTAssertEqual(MaterialSendRefusalKind.parse(error: domainError), .versionMismatch)
        } catch {
            XCTFail("Expected DomainError.serverRefused, got \(error)")
        }

        await server.setRoute(
            method: "POST",
            path: "/api/sessions/sess-1/messages",
            status: 409,
            json: #"{"error":{"code":"source_revision_mismatch","message":"Quote revision mismatch"}}"#
        )
        do {
            _ = try await repo.sendSessionMessage(
                sessionId: "sess-1",
                text: "인용 전송",
                model: nil,
                attachments: [],
                materialRef: nil,
                quoteRefs: [sampleSource().quoteRef],
                excludeMemoryIds: [],
                clientMessageId: "cmid-quote-1"
            )
            XCTFail("Expected source_revision_mismatch recall error")
        } catch let recallError as ConversationRecallApiError {
            XCTAssertEqual(recallError.code, "source_revision_mismatch")
            XCTAssertEqual(ConversationRecallPolicy.classifyError(recallError), .sourceRevisionMismatch)
        } catch {
            XCTFail("Expected ConversationRecallApiError, got \(error)")
        }
    }

    func testSendMessageWithVerifiedQuotesUsesSnapshotOnlyAndIgnoresLateUnverifiedQuotes() {
        let reducer = ProjectSessionReducer()
        let verifiedSource = sampleSource(sessionId: "sess-1", itemId: "item-1")
        let lateUnverifiedSource = sampleSource(sessionId: "sess-2", itemId: "item-2")
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-target", projectName: "Alpha", cachedSession: nil)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .attachQuote(AttachedQuoteDraft(source: verifiedSource, hostId: "desk-a"))
        ).state
        state = reducer.reduce(
            state: state,
            intent: .attachQuote(AttachedQuoteDraft(source: lateUnverifiedSource, hostId: "desk-a"))
        ).state
        state = reducer.reduce(state: state, intent: .updateComposer("검증된 인용만 전송")).state

        let result = reducer.reduce(
            state: state,
            intent: .sendMessageWithVerifiedQuotes([verifiedSource.quoteRef])
        )
        guard case .postMessageWithRecall(_, _, _, _, _, _, let sentQuoteRefs, _) = result.effects.first else {
            XCTFail("Expected postMessageWithRecall effect")
            return
        }
        XCTAssertEqual(sentQuoteRefs, [verifiedSource.quoteRef])

        let secondVerifiedSource = sampleSource(sessionId: "sess-3", itemId: "item-3")
        var removedState = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-target", projectName: "Alpha", cachedSession: nil)
        ).state
        removedState = reducer.reduce(
            state: removedState,
            intent: .attachQuote(AttachedQuoteDraft(source: verifiedSource, hostId: "desk-a"))
        ).state
        removedState = reducer.reduce(
            state: removedState,
            intent: .attachQuote(AttachedQuoteDraft(source: secondVerifiedSource, hostId: "desk-a"))
        ).state
        removedState = reducer.reduce(state: removedState, intent: .updateComposer("철회된 인용 제외")).state
        removedState = reducer.reduce(
            state: removedState,
            intent: .removeQuote(sessionId: verifiedSource.sessionId, itemId: verifiedSource.itemId)
        ).state
        let partialSend = reducer.reduce(
            state: removedState,
            intent: .sendMessageWithVerifiedQuotes([verifiedSource.quoteRef, secondVerifiedSource.quoteRef])
        )
        guard case .postMessageWithRecall(_, _, _, _, _, _, let remainingQuoteRefs, _) = partialSend.effects.first else {
            XCTFail("Expected postMessageWithRecall with only still-attached verified quote")
            return
        }
        XCTAssertEqual(remainingQuoteRefs, [secondVerifiedSource.quoteRef])

        let allRemovedState = reducer.reduce(
            state: removedState,
            intent: .removeQuote(sessionId: secondVerifiedSource.sessionId, itemId: secondVerifiedSource.itemId)
        ).state
        let plainSend = reducer.reduce(
            state: allRemovedState,
            intent: .sendMessageWithVerifiedQuotes([verifiedSource.quoteRef, secondVerifiedSource.quoteRef])
        )
        guard case .postMessage(let plainSessionId, let plainText, _, _, _) = plainSend.effects.first else {
            XCTFail("Expected plain postMessage when all quotes were removed mid-verification")
            return
        }
        XCTAssertEqual(plainSessionId, "sess-target")
        XCTAssertEqual(plainText, "철회된 인용 제외")
    }

    @MainActor
    func testExcludeMemoryIdsFailsClosedOnInvalidEntriesAndSearchSurfacesCapabilityLoadError() async throws {
        let server = RecallServerStub()
        let harness = try await Self.makeLiveHarness(server: server, scope: .standard)
        let workspace = WorkspaceClient(api: harness.api, profiles: harness.profileStore, host: harness.profile)
        let repo = LiveAgentFlowRepository(
            apiClient: harness.api,
            profileStore: harness.profileStore,
            signer: RecallNoopBiometricSigner()
        )

        do {
            _ = try await workspace.createGeneralSession(
                projectId: "proj-1",
                prompt: "새 대화",
                attachments: [],
                requestId: "req-1",
                quoteRefs: [],
                excludeMemoryIds: ["mem-1", "bad/id"]
            )
            XCTFail("Expected invalid excludeMemoryIds to fail closed")
        } catch let error as DomainError {
            guard case .invalidInput = error else {
                XCTFail("Expected invalidInput, got \(error)")
                return
            }
        }

        do {
            _ = try await repo.sendSessionMessage(
                sessionId: "sess-1",
                text: "메시지",
                model: nil,
                attachments: [],
                materialRef: nil,
                quoteRefs: [],
                excludeMemoryIds: ["mem-1", ""],
                clientMessageId: "cmid-invalid-exclude"
            )
            XCTFail("Expected invalid excludeMemoryIds to fail closed")
        } catch let error as DomainError {
            guard case .invalidInput = error else {
                XCTFail("Expected invalidInput, got \(error)")
                return
            }
        }
        let sentRequests = await server.requests()
        XCTAssertTrue(sentRequests.isEmpty)

        let stub = StubRecallClient()
        await stub.setCapabilities(.success(.allAvailable))
        await stub.setListMemoriesResult(
            .success(
                RecallMemoryListResponse(
                    items: [sampleMemory(memoryId: "mem-1")],
                    nextSession: RecallNextSessionPlan(memoryIds: ["mem-1"], skipped: [], totalBytes: 64)
                )
            )
        )
        let controller = NewSessionRecallController()
        await controller.loadForNewSession(
            projectId: "proj-1",
            hostId: "desk-a",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        controller.toggleExcludeMemory("bad/memory/id")
        let invalidExcludeResult = await controller.verifyBeforeSend(
            projectId: "proj-1",
            hostId: "desk-a",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        if case .failure(let reason) = invalidExcludeResult {
            XCTAssertNotEqual(reason, .checking)
        } else {
            XCTFail("Expected invalid excludeMemoryIds to block send")
        }

        await stub.setCapabilities(.failure(DomainError.transportFailure(.hostUnreachable, "offline")))
        let searchVM = OwnerRecallSearchViewModel(hostId: "desk-a", canEditWorkspace: true)
        await searchVM.search(
            query: "백업",
            projectId: "proj-1",
            client: stub,
            isConnected: true,
            requiresRepair: false,
            scope: .standard
        )
        XCTAssertEqual(searchVM.searchBlockReason, .offline)
        XCTAssertEqual(searchVM.capabilitiesError, .offline)
    }

    @MainActor
    func testRecallViewsRenderInLightDarkAndAccessibilityDynamicType() async {
        let stub = StubRecallClient()
        let memory = sampleMemory(memoryId: "mem-1", pinned: true)
        await stub.setCapabilities(.success(.allAvailable))
        await stub.setListMemoriesResult(
            .success(
                RecallMemoryListResponse(
                    items: [memory],
                    nextSession: RecallNextSessionPlan(memoryIds: ["mem-1"], skipped: [], totalBytes: 128)
                )
            )
        )
        let vm = ApprovedMemoriesViewModel(canEditWorkspace: true)
        await vm.loadInitial(
            projectId: "proj-1",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        let controller = NewSessionRecallController()
        await controller.loadForNewSession(
            projectId: "proj-1",
            hostId: "desk-a",
            isConnected: true,
            requiresRepair: false,
            scope: .standard,
            client: stub
        )
        _ = controller.attachQuote(AttachedQuoteDraft(source: sampleSource(), hostId: "desk-a"))

        let projects = [
            ProjectSummary(id: "proj-1", name: "Alpha", path: "/alpha", activeSessions: 1, needsYouCount: 0, cardState: .idle)
        ]

        XCTAssertEqual(DeskPreference.matches("승인한 기억"), [.approvedMemory])
        XCTAssertEqual(DeskPreference.matches("철회"), [.approvedMemory])

        #if os(macOS)
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            for size in [DynamicTypeSize.medium, DynamicTypeSize.accessibility3] {
                let settingsView = ApprovedMemoriesSettingsView(
                    viewModel: vm,
                    projects: projects,
                    isConnected: true,
                    requiresRepair: false,
                    scope: .standard,
                    client: stub
                )
                .environment(\.colorScheme, scheme)
                .environment(\.dynamicTypeSize, size)
                .frame(width: 390)
                let settingsHost = NSHostingController(rootView: settingsView)
                let settingsSize = settingsHost.sizeThatFits(in: CGSize(width: 390, height: 2400))
                XCTAssertGreaterThan(settingsSize.height, 100)
                XCTAssertLessThanOrEqual(settingsSize.width, 390.5)

                let banner = AttachedQuotesBannerView(
                    quotes: controller.attachedQuotes,
                    refusal: nil,
                    isVerifying: false,
                    onRemoveQuote: { _, _ in },
                    onDismissRefusal: {}
                )
                .environment(\.colorScheme, scheme)
                .environment(\.dynamicTypeSize, size)
                .frame(width: 390)
                let bannerHost = NSHostingController(rootView: banner)
                let bannerSize = bannerHost.sizeThatFits(in: CGSize(width: 390, height: 1200))
                XCTAssertGreaterThan(bannerSize.height, 40)
                XCTAssertLessThanOrEqual(bannerSize.width, 390.5)

                let card = NewSessionApprovedMemoriesCard(
                    controller: controller,
                    client: stub,
                    onManageMemories: {}
                )
                .environment(\.colorScheme, scheme)
                .environment(\.dynamicTypeSize, size)
                .frame(width: 390)
                let cardHost = NSHostingController(rootView: card)
                let cardSize = cardHost.sizeThatFits(in: CGSize(width: 390, height: 1600))
                XCTAssertGreaterThan(cardSize.height, 40)
                XCTAssertLessThanOrEqual(cardSize.width, 390.5)
            }
        }
        #endif
    }
}
