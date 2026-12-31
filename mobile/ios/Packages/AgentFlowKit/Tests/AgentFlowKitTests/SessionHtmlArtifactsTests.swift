@testable import AgentFlowAGUI
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class SessionHtmlMockTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.withLock { tokens[key] = token }
    }

    func loadToken(forKey key: String) -> String? {
        lock.withLock { tokens[key] }
    }

    func deleteToken(forKey key: String) {
        lock.withLock { _ = tokens.removeValue(forKey: key) }
    }
}

final class SessionHtmlArtifactsTests: XCTestCase {
    private let sha = String(repeating: "a", count: 64)
    private let art1 = "tres-\(String(repeating: "1", count: 64))"
    private let art2 = "tres-\(String(repeating: "2", count: 64))"
    private let rawHtml = "<section><h2>검색 결과</h2><p>안전 본문</p><script>alert(1)</script><img src=\"https://evil.example/x.png\"></section>"

    private func makeArtifact(
        id: String? = nil,
        kind: String = "file",
        name: String = "summary.html",
        mediaType: String = "text/html",
        sizeBytes: Int64? = nil,
        sha256: String? = nil,
        sessionId: String? = "s1",
        threadId: String? = "t1",
        itemId: String? = "m1",
        isExecutable: Bool = false
    ) -> SessionArtifact {
        SessionArtifact(
            id: id ?? art1,
            kind: kind,
            name: name,
            mediaType: mediaType,
            path: "artifacts/s1/results/\(name)",
            sizeBytes: sizeBytes ?? Int64(rawHtml.utf8.count),
            sha256: sha256 ?? sha,
            projectId: "p1",
            sessionId: sessionId,
            threadId: threadId,
            itemId: itemId,
            createdAt: "2026-12-29T10:00:00.000Z",
            isExecutable: isExecutable
        )
    }

    private func makePreview(
        artifactId: String? = nil,
        sessionId: String = "s1",
        itemId: String = "m1",
        title: String = "summary.html"
    ) -> SessionHtmlArtifactPreview {
        SessionHtmlArtifactPreview(
            artifactId: artifactId ?? art1,
            sessionId: sessionId,
            itemId: itemId,
            title: title,
            rawSource: rawHtml,
            htmlPreview: BotHtmlResultPreview(
                schema: BotHtmlResultPreview.expectedSchema,
                supported: true,
                nodes: [
                    .heading(level: 2, text: "검색 결과"),
                    .paragraph(text: "안전 본문")
                ],
                strippedCount: 2,
                truncated: false
            )
        )
    }

    private func makePreviewJSON(
        artifactId: String? = nil,
        sessionId: String = "s1",
        itemId: String = "m1",
        schema: String = "afdesk.html-preview/1",
        strippedCount: Any = 2,
        extraTopKey: String? = nil
    ) throws -> Data {
        var obj: [String: Any] = [
            "artifactId": artifactId ?? art1,
            "sessionId": sessionId,
            "itemId": itemId,
            "title": "summary.html",
            "rawSource": rawHtml,
            "htmlPreview": [
                "schema": schema,
                "supported": true,
                "strippedCount": strippedCount,
                "truncated": false,
                "nodes": [
                    ["kind": "heading", "level": 2, "text": "검색 결과"],
                    ["kind": "paragraph", "text": "안전 본문"]
                ]
            ]
        ]
        if let extraTopKey {
            obj[extraTopKey] = "unexpected"
        }
        return try JSONSerialization.data(withJSONObject: obj, options: [])
    }

    private static func makeWorkspace(
        scope: MobileScope = .standard,
        hostId: String = "host-a"
    ) async throws -> (workspace: WorkspaceClient, profiles: RemoteProfileStore, host: RemoteHostProfile) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [Wave3StubURLProtocol.self]
        let session = URLSession(configuration: config)
        let api = AgentFlowAPIClient(session: session)
        let store = RemoteProfileStore(tokenStore: SessionHtmlMockTokenStore(), apiClient: api)
        let host = RemoteHostProfile(
            id: hostId,
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            environmentId: "env-a",
            scope: scope
        )
        try await store.saveProfile(host, bearerToken: "tok_html")
        _ = try await store.selectProfile(id: host.id)
        let fetchedActive = await store.activeProfile()
        let active = try XCTUnwrap(fetchedActive)
        return (WorkspaceClient(api: api, profiles: store, host: active), store, active)
    }

    func testStrictAttributionAcceptsOnlyServerAttributedHtmlTurnResults() {
        let valid = makeArtifact(mediaType: "text/html; charset=utf-8")
        XCTAssertTrue(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(valid, sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(id: "art-1"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(id: "tres-\(String(repeating: "A", count: 64))"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(kind: "image"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(sessionId: "s2"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(threadId: "t2"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(threadId: ""), sessionId: "s1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(itemId: " "), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(mediaType: "text/markdown"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(sha256: "short"), sessionId: "s1", threadId: "t1"))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(isExecutable: true), sessionId: "s1", threadId: "t1"))

        let grouped = SessionHtmlArtifactPolicy.groupByItem(
            [valid, makeArtifact(id: art2, threadId: "t2", itemId: "m1")],
            sessionId: "s1"
        )
        let assistant = ProjectSessionMessage(id: "m1", threadId: "t1", turnId: "turn-1", role: .assistant, content: "완료")
        XCTAssertEqual(
            SessionHtmlArtifactPolicy.attributedArtifacts(for: assistant, in: grouped, sessionId: "s1").map(\.id),
            [art1]
        )
        XCTAssertTrue(
            SessionHtmlArtifactPolicy.attributedArtifacts(for: assistant, in: grouped, sessionId: "s1", activeTurnId: "turn-1").isEmpty
        )
        let userMsg = ProjectSessionMessage(id: "m1", threadId: "t1", role: .user, content: "질문")
        let errorMsg = ProjectSessionMessage(id: "m1", threadId: "t1", role: .assistant, content: "오류", isError: true)
        let queuedMsg = ProjectSessionMessage(id: "m1", threadId: "t1", role: .assistant, content: "대기", turnState: .queued)
        let missingThreadMsg = ProjectSessionMessage(id: "m1", threadId: nil, role: .assistant, content: "스레드 없음")
        let blankThreadMsg = ProjectSessionMessage(id: "m1", threadId: "   ", role: .assistant, content: "빈 스레드")
        let paddedThreadMsg = ProjectSessionMessage(id: "m1", threadId: " t1 ", role: .assistant, content: "공백 스레드")
        let nulThreadMsg = ProjectSessionMessage(id: "m1", threadId: "t1\0", role: .assistant, content: "널 스레드")
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: userMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: errorMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: queuedMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: missingThreadMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: blankThreadMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: paddedThreadMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertTrue(SessionHtmlArtifactPolicy.attributedArtifacts(for: nulThreadMsg, in: grouped, sessionId: "s1").isEmpty)
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(valid, sessionId: "s1", threadId: nil, requireThreadId: true))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(valid, sessionId: "s1", threadId: "", requireThreadId: false))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(valid, sessionId: " s1 ", threadId: "t1", requireThreadId: true))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(threadId: " t1"), sessionId: "s1", threadId: "t1", requireThreadId: true))
        XCTAssertFalse(SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(makeArtifact(itemId: "m1\0"), sessionId: "s1", threadId: "t1", requireThreadId: true))
    }

    func testCoexistsWithInlineReportV1OnSameAssistantMessage() throws {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            root.deleteLastPathComponent()
        }
        let fixtureURL = root.appendingPathComponent("design/fixtures/inline-reports/v1/01-complete-report.json")
        let fixtureData = try Data(contentsOf: fixtureURL)
        let fixture = try XCTUnwrap(JSONSerialization.jsonObject(with: fixtureData) as? [String: Any])
        let wire = try XCTUnwrap(fixture["wire"] as? [String: Any])
        let blocks = try XCTUnwrap(wire["genuiBlocks"])
        let genuiData = try JSONSerialization.data(withJSONObject: blocks, options: [])
        let genuiJson = String(decoding: genuiData, as: UTF8.self)
        let message = ProjectSessionMessage(
            id: "m1",
            threadId: "t1",
            turnId: "turn-1",
            role: .assistant,
            content: "요약입니다.",
            genuiBlocksJson: genuiJson
        )
        let cores = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: message.genuiBlocksJson, agentName: "어시스턴트")
        let partitioned = NaraInlineReportParser.partition(cores)
        let grouped = SessionHtmlArtifactPolicy.groupByItem([makeArtifact()], sessionId: "s1")
        let attached = SessionHtmlArtifactPolicy.attributedArtifacts(for: message, in: grouped, sessionId: "s1")
        XCTAssertEqual(partitioned.reports.count, 4)
        XCTAssertEqual(attached.map(\.id), [art1])
    }

    func testStrictDecodeRejectsBadSchemaExtraKeysAndIdentityMismatch() throws {
        let validData = try makePreviewJSON()
        let decoded = try SessionHtmlArtifactPreview.decodeStrict(
            from: validData,
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        )
        XCTAssertEqual(decoded.rawSource, rawHtml)
        XCTAssertEqual(decoded.htmlPreview.strippedCount, 2)
        XCTAssertEqual(decoded.htmlPreview.nodes.count, 2)

        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: try makePreviewJSON(schema: "afdesk.inline-report/1"),
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        ))
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: try makePreviewJSON(extraTopKey: "script"),
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        ))
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: try makePreviewJSON(strippedCount: -1),
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        ))
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: validData,
            expectedArtifactId: art2,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        )) { error in
            XCTAssertEqual(error as? SessionHtmlArtifactPreviewError, .identityMismatch)
        }

        let badHeadingData = Data("""
        {
          "artifactId": "\(art1)",
          "sessionId": "s1",
          "itemId": "m1",
          "title": "summary.html",
          "rawSource": "<p>ok</p>",
          "htmlPreview": {
            "schema": "afdesk.html-preview/1",
            "supported": true,
            "strippedCount": 0,
            "truncated": false,
            "nodes": [{ "kind": "heading", "level": 7, "text": "invalid" }]
          }
        }
        """.utf8)
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: badHeadingData,
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        ))
    }

    func testWorkspaceClientFetchMapsNoStoreQueryAndErrorsWithoutLeakingRawSource() async throws {
        let (workspace, _, _) = try await Self.makeWorkspace()
        let okData = try makePreviewJSON()
        final class RequestCapture: @unchecked Sendable {
            private let lock = NSLock()
            private var storedCacheControl: String?
            private var storedCachePolicy: URLRequest.CachePolicy?

            func record(_ request: URLRequest) {
                lock.withLock {
                    storedCacheControl = request.value(forHTTPHeaderField: "Cache-Control")
                    storedCachePolicy = request.cachePolicy
                }
            }

            var cacheControl: String? { lock.withLock { storedCacheControl } }
            var cachePolicy: URLRequest.CachePolicy? { lock.withLock { storedCachePolicy } }
        }
        let capture = RequestCapture()
        Wave3StubURLProtocol.install { request, _ in
            capture.record(request)
            return (200, okData)
        }
        let fetched = try await workspace.fetchArtifactHtmlPreview(
            artifactId: art1,
            sessionId: "s1",
            itemId: "m1"
        )
        XCTAssertEqual(fetched.artifactId, art1)
        XCTAssertEqual(capture.cacheControl, "no-store")
        XCTAssertEqual(capture.cachePolicy, .reloadIgnoringLocalCacheData)
        let req = try XCTUnwrap(Wave3StubURLProtocol.requests.last)
        XCTAssertEqual(req.path, "/api/artifacts/\(art1)")
        let query = req.query ?? ""
        XCTAssertTrue(query.contains("view=html-preview"))
        XCTAssertTrue(query.contains("sessionId=s1"))
        XCTAssertTrue(query.contains("itemId=m1"))

        let errorCases: [(Int, String, SessionHtmlArtifactPreviewError)] = [
            (413, #"{"error":{"code":"preview_too_large","message":"too large"},"rawSource":"<script>leak()</script>"}"#, .tooLarge),
            (401, #"{"error":{"code":"unauthorized","message":"expired"},"rawSource":"<script>leak()</script>"}"#, .unauthorized),
            (403, #"{"error":{"code":"token_revoked","message":"revoked"}}"#, .unauthorized),
            (403, #"{"error":{"code":"forbidden_file","message":"exec"}}"#, .forbidden(code: "forbidden_file")),
            (404, #"{"error":{"code":"artifact_not_found","message":"missing"}}"#, .notFound),
            (409, #"{"error":{"code":"preview_changed","message":"changed"}}"#, .conflict(code: "preview_changed")),
            (422, #"{"error":{"code":"invalid_utf8","message":"bad utf8"}}"#, .invalidPayload)
        ]
        for (status, body, expected) in errorCases {
            Wave3StubURLProtocol.install { _, _ in (status, Data(body.utf8)) }
            do {
                _ = try await workspace.fetchArtifactHtmlPreview(
                    artifactId: art1,
                    sessionId: "s1",
                    itemId: "m1"
                )
                XCTFail("Expected error for status \(status)")
            } catch let error as SessionHtmlArtifactPreviewError {
                XCTAssertEqual(error, expected)
                XCTAssertFalse(error.userMessageKo.contains("leak"))
            }
        }
    }

    @MainActor
    func testModelDiscardsRawSourceAndExpandedOnScopeChangesRevokeOfflineExpiryAndLateResponse() async {
        let model = SessionHtmlArtifactsModel()
        let baseScope = SessionHtmlArtifactScope(
            sessionId: "s1",
            hostId: "host-a",
            origin: "https://desk.tail.ts.net",
            hostEnvironmentId: "env-a",
            authContextKey: "host-a:1:standard:1",
            pairedGeneration: 1,
            scope: .standard
        )
        let artifact = makeArtifact()
        let preview = makePreview()

        await model.loadList(scope: baseScope, refreshToken: 0) { _ in [artifact] }
        await model.loadPreview(for: artifact, scope: baseScope, itemId: "m1") { _, _, _ in preview }
        model.setShowRaw(true, for: artifact.id)
        model.setExpanded(true, for: artifact.id)
        XCTAssertTrue(model.isExpanded(artifact.id))
        XCTAssertTrue(model.isShowingRaw(artifact.id))
        XCTAssertEqual(model.previewsByArtifactId[artifact.id]?.rawSource, rawHtml)

        let invalidatingScopes: [SessionHtmlArtifactScope] = [
            SessionHtmlArtifactScope(sessionId: "s2", hostId: "host-a", origin: "https://desk.tail.ts.net", hostEnvironmentId: "env-a", authContextKey: "host-a:1:standard:1", pairedGeneration: 1, scope: .standard),
            SessionHtmlArtifactScope(sessionId: "s1", hostId: "host-b", origin: "https://desk.tail.ts.net", hostEnvironmentId: "env-a", authContextKey: "host-b:1:standard:1", pairedGeneration: 1, scope: .standard),
            SessionHtmlArtifactScope(sessionId: "s1", hostId: "host-a", origin: "https://desk.tail.ts.net", hostEnvironmentId: "env-b", authContextKey: "host-a:1:standard:1", pairedGeneration: 1, scope: .standard),
            SessionHtmlArtifactScope(sessionId: "s1", hostId: "host-a", origin: "https://desk.tail.ts.net", hostEnvironmentId: "env-a", authContextKey: "host-a:2:standard:1", pairedGeneration: 2, scope: .standard),
            SessionHtmlArtifactScope(sessionId: "s1", hostId: "host-a", origin: "https://desk.tail.ts.net", hostEnvironmentId: "env-a", authContextKey: "host-a:1:standard:1", pairedGeneration: 1, scope: .standard, isAuthorized: false),
            SessionHtmlArtifactScope(sessionId: "s1", hostId: "host-a", origin: "https://desk.tail.ts.net", hostEnvironmentId: "env-a", authContextKey: "host-a:1:standard:1", pairedGeneration: 1, scope: .standard, isOffline: true),
            SessionHtmlArtifactScope(sessionId: "s1", hostId: "host-a", origin: "https://desk.tail.ts.net", hostEnvironmentId: "env-a", authContextKey: "host-a:1:standard:1", pairedGeneration: 1, scope: .standard, isAccessUnavailable: true),
            SessionHtmlArtifactScope(sessionId: "s1", hostId: "host-a", origin: "https://desk.tail.ts.net", hostEnvironmentId: "env-a", authContextKey: "host-a:1:standard:1", pairedGeneration: 1, scope: .standard, isExpired: true)
        ]

        for nextScope in invalidatingScopes {
            await model.loadList(scope: baseScope, refreshToken: 1, force: true) { _ in [artifact] }
            await model.loadPreview(for: artifact, scope: baseScope, itemId: "m1") { _, _, _ in preview }
            model.setShowRaw(true, for: artifact.id)
            model.setExpanded(true, for: artifact.id)

            model.syncScope(nextScope)

            XCTAssertTrue(model.groupedByItem.isEmpty)
            XCTAssertTrue(model.previewsByArtifactId.isEmpty)
            XCTAssertFalse(model.isExpanded(artifact.id))
            XCTAssertFalse(model.isShowingRaw(artifact.id))
            XCTAssertNil(model.expandedArtifactId)
            XCTAssertTrue(model.rawModeArtifactIds.isEmpty)
        }

        await model.loadList(scope: baseScope, refreshToken: 2, force: true) { _ in [artifact] }
        await model.loadPreview(for: artifact, scope: baseScope, itemId: "m1") { _, _, _ in preview }
        model.setShowRaw(true, for: artifact.id)
        model.setExpanded(true, for: artifact.id)
        await model.loadList(scope: baseScope, refreshToken: 3, force: true) { _ in [] }
        XCTAssertTrue(model.previewsByArtifactId.isEmpty)
        XCTAssertNil(model.expandedArtifactId)
        XCTAssertTrue(model.rawModeArtifactIds.isEmpty)

        await model.loadList(scope: baseScope, refreshToken: 4, force: true) { _ in [artifact] }
        let entered = AsyncStream<Void>.makeStream()
        let release = AsyncStream<Void>.makeStream()
        let lateTask = Task { @MainActor in
            await model.loadPreview(for: artifact, scope: baseScope, itemId: "m1") { _, _, _ in
                entered.continuation.yield(())
                entered.continuation.finish()
                for await _ in release.stream { break }
                return preview
            }
        }
        for await _ in entered.stream { break }
        let switchedScope = SessionHtmlArtifactScope(
            sessionId: "s1",
            hostId: "host-b",
            origin: "https://desk.tail.ts.net",
            hostEnvironmentId: "env-b",
            authContextKey: "host-b:1:standard:1",
            pairedGeneration: 1,
            scope: .standard
        )
        model.syncScope(switchedScope)
        release.continuation.finish()
        await lateTask.value
        XCTAssertTrue(model.previewsByArtifactId.isEmpty)
        XCTAssertNil(model.expandedArtifactId)
        XCTAssertTrue(model.groupedByItem.isEmpty)

        await model.loadList(scope: baseScope, refreshToken: 5, force: true) { _ in [artifact] }
        let errEntered = AsyncStream<Void>.makeStream()
        let errRelease = AsyncStream<Void>.makeStream()
        let lateErrorTask = Task { @MainActor in
            await model.loadPreview(for: artifact, scope: baseScope, itemId: "m1") { _, _, _ in
                errEntered.continuation.yield(())
                errEntered.continuation.finish()
                for await _ in errRelease.stream { break }
                throw SessionHtmlArtifactPreviewError.conflict(code: "preview_changed")
            }
        }
        for await _ in errEntered.stream { break }
        await model.loadList(scope: baseScope, refreshToken: 6, force: true) { _ in [] }
        errRelease.continuation.finish()
        await lateErrorTask.value
        XCTAssertNil(model.errorsByArtifactId[artifact.id])

        await model.loadList(scope: baseScope, refreshToken: 7, force: true) { _ in [artifact] }
        let authEntered = AsyncStream<Void>.makeStream()
        let authRelease = AsyncStream<Void>.makeStream()
        let staleAuthTask = Task { @MainActor in
            await model.loadPreview(for: artifact, scope: baseScope, itemId: "m1") { _, _, _ in
                authEntered.continuation.yield(())
                authEntered.continuation.finish()
                for await _ in authRelease.stream { break }
                throw SessionHtmlArtifactPreviewError.unauthorized
            }
        }
        for await _ in authEntered.stream { break }
        model.syncScope(switchedScope)
        await model.loadList(scope: switchedScope, refreshToken: 0, force: true) { _ in [artifact] }
        authRelease.continuation.finish()
        await staleAuthTask.value
        XCTAssertEqual(model.currentScope, switchedScope)
        XCTAssertTrue(model.hasLoadedList)
    }

    func testRealtimeArtifactCreatedTriggersCurrentSessionRefreshOnly() {
        let matchingFrame = Data("""
        {
          "events": [{
            "seq": 10,
            "type": "artifact.created",
            "payload": {
              "artifact": { "id": "\(art1)", "sessionId": "s1" }
            }
          }]
        }
        """.utf8)
        let otherSessionFrame = Data("""
        {
          "events": [{
            "seq": 11,
            "type": "artifact.created",
            "payload": {
              "artifact": { "id": "\(art2)", "sessionId": "s2" }
            }
          }]
        }
        """.utf8)
        let matching = DeskRealtimeFrameParser.parseSessionEvents(from: matchingFrame, sessionId: "s1")
        let other = DeskRealtimeFrameParser.parseSessionEvents(from: otherSessionFrame, sessionId: "s1")
        XCTAssertEqual(matching, [.changed(sessionId: "s1")])
        XCTAssertTrue(other.isEmpty)
    }

    @MainActor
    func testRetryableErrorsRecoverOnRefreshAndRetryWhilePreservingSucceededCards() async {
        let model = SessionHtmlArtifactsModel()
        let scope = SessionHtmlArtifactScope(
            sessionId: "s1",
            hostId: "host-a",
            origin: "https://desk.tail.ts.net",
            hostEnvironmentId: "env-a",
            authContextKey: "host-a:1:standard:1",
            pairedGeneration: 1,
            scope: .standard
        )
        let okArtifact = makeArtifact(id: art1, name: "ok.html")
        let flakyArtifact = makeArtifact(id: art2, name: "flaky.html")
        let okPreview = makePreview(artifactId: art1, title: "ok.html")
        let flakyPreview = makePreview(artifactId: art2, title: "flaky.html")

        await model.loadList(scope: scope, refreshToken: 0) { _ in [okArtifact, flakyArtifact] }
        await model.loadPreview(for: okArtifact, scope: scope, itemId: "m1") { _, _, _ in okPreview }
        await model.loadPreview(for: flakyArtifact, scope: scope, itemId: "m1") { _, _, _ in
            throw SessionHtmlArtifactPreviewError.conflict(code: "preview_changed")
        }
        model.setShowRaw(true, for: okArtifact.id)
        model.setExpanded(true, for: okArtifact.id)

        XCTAssertEqual(model.errorsByArtifactId[flakyArtifact.id], .conflict(code: "preview_changed"))
        XCTAssertEqual(model.retryNonce(for: flakyArtifact.id), 0)

        await model.loadList(scope: scope, refreshToken: 0) { _ in [okArtifact, flakyArtifact] }
        XCTAssertEqual(model.errorsByArtifactId[flakyArtifact.id], .conflict(code: "preview_changed"))
        XCTAssertEqual(model.retryNonce(for: flakyArtifact.id), 0)

        await model.loadList(scope: scope, refreshToken: 1) { _ in [okArtifact, flakyArtifact] }
        XCTAssertNil(model.errorsByArtifactId[flakyArtifact.id])
        XCTAssertEqual(model.retryNonce(for: flakyArtifact.id), 1)
        XCTAssertEqual(model.previewsByArtifactId[okArtifact.id]?.rawSource, rawHtml)
        XCTAssertTrue(model.isExpanded(okArtifact.id))
        XCTAssertTrue(model.isShowingRaw(okArtifact.id))
        XCTAssertEqual(model.retryNonce(for: okArtifact.id), 0)

        await model.loadPreview(for: flakyArtifact, scope: scope, itemId: "m1") { _, _, _ in
            throw SessionHtmlArtifactPreviewError.failed(statusCode: 503, message: "unavailable")
        }
        XCTAssertEqual(model.errorsByArtifactId[flakyArtifact.id], .failed(statusCode: 503, message: "unavailable"))
        model.retryPreview(flakyArtifact.id)
        XCTAssertNil(model.errorsByArtifactId[flakyArtifact.id])
        XCTAssertEqual(model.retryNonce(for: flakyArtifact.id), 2)
        await model.loadPreview(for: flakyArtifact, scope: scope, itemId: "m1") { _, _, _ in flakyPreview }
        XCTAssertEqual(model.previewsByArtifactId[flakyArtifact.id]?.title, "flaky.html")

        model.handleHostDisappear()
        XCTAssertTrue(model.isExpanded(okArtifact.id))
        XCTAssertEqual(model.previewsByArtifactId[okArtifact.id]?.rawSource, rawHtml)
        XCTAssertTrue(model.isShowingRaw(okArtifact.id))
        model.setExpanded(false, for: okArtifact.id)
        XCTAssertEqual(model.previewsByArtifactId[okArtifact.id]?.rawSource, rawHtml)
        XCTAssertTrue(model.isShowingRaw(okArtifact.id))
        XCTAssertNil(model.expandedArtifactId)

        let artCap = "tres-\(String(repeating: "4", count: 64))"
        let cappedArtifact = makeArtifact(id: artCap, name: "capped.html")
        await model.loadList(scope: scope, refreshToken: 2, force: true) { _ in [okArtifact, cappedArtifact] }
        for attempt in 0...SessionHtmlArtifactsModel.maxAutoRetriesPerArtifact {
            await model.loadPreview(for: cappedArtifact, scope: scope, itemId: "m1") { _, _, _ in
                throw SessionHtmlArtifactPreviewError.conflict(code: "preview_changed")
            }
            XCTAssertEqual(model.errorsByArtifactId[cappedArtifact.id], .conflict(code: "preview_changed"))
            let nextToken = UInt64(3 + attempt)
            await model.loadList(scope: scope, refreshToken: nextToken) { _ in [okArtifact, cappedArtifact] }
            if attempt < SessionHtmlArtifactsModel.maxAutoRetriesPerArtifact {
                XCTAssertNil(model.errorsByArtifactId[cappedArtifact.id])
            } else {
                XCTAssertEqual(model.errorsByArtifactId[cappedArtifact.id], .conflict(code: "preview_changed"))
            }
        }
        await model.loadList(scope: scope, refreshToken: 99) { _ in [okArtifact, cappedArtifact] }
        XCTAssertEqual(model.errorsByArtifactId[cappedArtifact.id], .conflict(code: "preview_changed"))
        model.retryPreview(cappedArtifact.id)
        XCTAssertNil(model.errorsByArtifactId[cappedArtifact.id])
        let cappedPreview = makePreview(artifactId: artCap, title: "capped.html")
        await model.loadPreview(for: cappedArtifact, scope: scope, itemId: "m1") { _, _, _ in
            cappedPreview
        }
        XCTAssertEqual(model.previewsByArtifactId[cappedArtifact.id]?.title, "capped.html")

        await model.loadList(scope: scope, refreshToken: 100) { _ in
            throw DomainError.serverRefused(code: "http_503", message: "down")
        }
        XCTAssertNotNil(model.listErrorMessage)
        XCTAssertEqual(model.previewsByArtifactId[okArtifact.id]?.rawSource, rawHtml)
        XCTAssertTrue(model.isShowingRaw(okArtifact.id))

        model.setExpanded(true, for: okArtifact.id)
        model.handleHostDisappear()
        await model.loadList(scope: scope, refreshToken: 101) { _ in
            throw DomainError.serverRefused(code: "token_revoked", message: "revoked")
        }
        XCTAssertTrue(model.isAuthRevoked(for: scope))
        XCTAssertTrue(model.previewsByArtifactId.isEmpty)
        XCTAssertNil(model.expandedArtifactId)
        XCTAssertTrue(model.rawModeArtifactIds.isEmpty)

        final class RequestCounter: @unchecked Sendable {
            private let lock = NSLock()
            private var stored = 0

            func increment() {
                lock.withLock { stored += 1 }
            }

            var value: Int {
                lock.withLock { stored }
            }
        }
        let extraRequestsAfterRevoke = RequestCounter()
        await model.loadList(scope: scope, refreshToken: 102, force: true) { _ in
            extraRequestsAfterRevoke.increment()
            return [okArtifact]
        }
        model.retryList()
        await model.loadPreview(for: okArtifact, scope: scope, itemId: "m1") { _, _, _ in
            extraRequestsAfterRevoke.increment()
            return okPreview
        }
        XCTAssertEqual(extraRequestsAfterRevoke.value, 0)
        XCTAssertTrue(model.groupedByItem.isEmpty)
        XCTAssertTrue(model.previewsByArtifactId.isEmpty)

        let restoredScope = SessionHtmlArtifactScope(
            sessionId: "s1",
            hostId: "host-a",
            origin: "https://desk.tail.ts.net",
            hostEnvironmentId: "env-a",
            authContextKey: "host-a:2:standard:1",
            pairedGeneration: 2,
            scope: .standard
        )
        let art3 = "tres-\(String(repeating: "3", count: 64))"
        let hugeArtifact = makeArtifact(id: art3, name: "huge.html")
        var lastHandledRetryNonce = model.listRetryNonce
        model.syncScope(restoredScope)
        XCTAssertFalse(model.isAuthRevoked(for: restoredScope))
        await model.loadList(scope: restoredScope, refreshToken: 200) { _ in
            throw DomainError.networkFailure("offline")
        }
        XCTAssertNotNil(model.listErrorMessage)
        XCTAssertTrue(model.groupedByItem.isEmpty)
        model.retryList()
        let retryNonceAfterManual = model.listRetryNonce
        XCTAssertEqual(retryNonceAfterManual, lastHandledRetryNonce + 1)
        let keyBeforeRevoke = SessionHtmlArtifactsLifecycle.refreshKey(
            scope: restoredScope,
            refreshToken: 200,
            listRetryNonce: model.listRetryNonce
        )
        let isManualRetry = SessionHtmlArtifactsLifecycle.consumeManualRetry(
            currentNonce: model.listRetryNonce,
            lastHandledNonce: &lastHandledRetryNonce
        )
        XCTAssertTrue(isManualRetry)
        await model.loadList(scope: restoredScope, refreshToken: 200, force: isManualRetry) { _ in [hugeArtifact] }
        XCTAssertNil(model.listErrorMessage)

        await model.loadPreview(for: hugeArtifact, scope: restoredScope, itemId: "m1") { _, _, _ in
            throw SessionHtmlArtifactPreviewError.forbidden(code: "token_revoked")
        }
        XCTAssertTrue(model.isAuthRevoked(for: restoredScope))
        XCTAssertEqual(model.listRetryNonce, retryNonceAfterManual)
        XCTAssertEqual(
            SessionHtmlArtifactsLifecycle.refreshKey(
                scope: restoredScope,
                refreshToken: 200,
                listRetryNonce: model.listRetryNonce
            ),
            keyBeforeRevoke
        )
        XCTAssertFalse(
            SessionHtmlArtifactsLifecycle.consumeManualRetry(
                currentNonce: model.listRetryNonce,
                lastHandledNonce: &lastHandledRetryNonce
            )
        )
        model.syncScope(restoredScope)
        XCTAssertEqual(model.listRetryNonce, retryNonceAfterManual)

        let lateAfterRevoke = AsyncStream<Void>.makeStream()
        let lateAfterRevokeRelease = AsyncStream<Void>.makeStream()
        let sessionSwitchArtifact = makeArtifact(id: art3, name: "huge.html", sessionId: "s2")
        let sessionSwitchScope = SessionHtmlArtifactScope(
            sessionId: "s2",
            hostId: "host-a",
            origin: "https://desk.tail.ts.net",
            hostEnvironmentId: "env-a",
            authContextKey: "host-a:2:standard:1",
            pairedGeneration: 2,
            scope: .standard
        )
        model.syncScope(sessionSwitchScope)
        lastHandledRetryNonce = model.listRetryNonce
        XCTAssertFalse(model.isAuthRevoked(for: sessionSwitchScope))
        await model.loadList(scope: sessionSwitchScope, refreshToken: 0, force: true) { _ in [sessionSwitchArtifact] }
        let sessionSwitchPreview = makePreview(artifactId: art3, sessionId: "s2", title: "huge.html")
        let pendingPreview = Task { @MainActor in
            await model.loadPreview(for: sessionSwitchArtifact, scope: sessionSwitchScope, itemId: "m1") { _, _, _ in
                lateAfterRevoke.continuation.yield(())
                lateAfterRevoke.continuation.finish()
                for await _ in lateAfterRevokeRelease.stream { break }
                return sessionSwitchPreview
            }
        }
        for await _ in lateAfterRevoke.stream { break }
        model.invalidateForAuthRevocation()
        XCTAssertTrue(model.isAuthRevoked(for: sessionSwitchScope))
        XCTAssertEqual(model.listRetryNonce, retryNonceAfterManual)
        lateAfterRevokeRelease.continuation.finish()
        await pendingPreview.value
        XCTAssertTrue(model.previewsByArtifactId.isEmpty)
        XCTAssertNil(model.expandedArtifactId)
        XCTAssertTrue(model.rawModeArtifactIds.isEmpty)

        let recoveredScope = SessionHtmlArtifactScope(
            sessionId: "s2",
            hostId: "host-a",
            origin: "https://desk.tail.ts.net",
            hostEnvironmentId: "env-a",
            authContextKey: "host-a:3:standard:1",
            pairedGeneration: 3,
            scope: .standard
        )
        model.syncScope(recoveredScope)
        lastHandledRetryNonce = model.listRetryNonce
        XCTAssertFalse(model.isAuthRevoked(for: recoveredScope))
        await model.loadList(scope: recoveredScope, refreshToken: 200, force: true) { _ in [sessionSwitchArtifact] }
        await model.loadPreview(for: sessionSwitchArtifact, scope: recoveredScope, itemId: "m1") { _, _, _ in
            throw SessionHtmlArtifactPreviewError.tooLarge
        }
        await model.loadList(scope: recoveredScope, refreshToken: 201) { _ in [sessionSwitchArtifact] }
        XCTAssertEqual(model.errorsByArtifactId[sessionSwitchArtifact.id], .tooLarge)
        model.retryPreview(sessionSwitchArtifact.id)
        XCTAssertEqual(model.errorsByArtifactId[sessionSwitchArtifact.id], .tooLarge)

        model.handleHostDisappear()
        XCTAssertTrue(model.groupedByItem.isEmpty)
        XCTAssertTrue(model.errorsByArtifactId.isEmpty)
        XCTAssertEqual(model.listRetryNonce, retryNonceAfterManual)
    }

    @MainActor
    func testSizeLimitNulFingerprintChangeAndPermissionLossClearStaleState() async throws {
        let exactLimitSource = String(repeating: "a", count: SessionHtmlArtifactPolicy.maxPreviewBytes)
        let overLimitSource = String(repeating: "a", count: SessionHtmlArtifactPolicy.maxPreviewBytes + 1)
        let exactLimitPayload = try JSONSerialization.data(withJSONObject: [
            "artifactId": art1,
            "sessionId": "s1",
            "itemId": "m1",
            "title": "limit.html",
            "rawSource": exactLimitSource,
            "htmlPreview": [
                "schema": "afdesk.html-preview/1",
                "supported": true,
                "strippedCount": 0,
                "truncated": false,
                "nodes": [["kind": "paragraph", "text": "ok"]]
            ]
        ])
        let decodedExact = try SessionHtmlArtifactPreview.decodeStrict(
            from: exactLimitPayload,
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        )
        XCTAssertEqual(decodedExact.rawSource.utf8.count, SessionHtmlArtifactPolicy.maxPreviewBytes)

        let overLimitPayload = try JSONSerialization.data(withJSONObject: [
            "artifactId": art1,
            "sessionId": "s1",
            "itemId": "m1",
            "title": "over.html",
            "rawSource": overLimitSource,
            "htmlPreview": [
                "schema": "afdesk.html-preview/1",
                "supported": true,
                "strippedCount": 0,
                "truncated": false,
                "nodes": [["kind": "paragraph", "text": "too big"]]
            ]
        ])
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: overLimitPayload,
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        )) { error in
            XCTAssertEqual(error as? SessionHtmlArtifactPreviewError, .tooLarge)
        }

        let nulSourcePayload = try JSONSerialization.data(withJSONObject: [
            "artifactId": art1,
            "sessionId": "s1",
            "itemId": "m1",
            "title": "nul.html",
            "rawSource": "<p>bad\0html</p>",
            "htmlPreview": [
                "schema": "afdesk.html-preview/1",
                "supported": true,
                "strippedCount": 0,
                "truncated": false,
                "nodes": [["kind": "paragraph", "text": "ok"]]
            ]
        ])
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: nulSourcePayload,
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        )) { error in
            XCTAssertEqual(error as? SessionHtmlArtifactPreviewError, .invalidPayload)
        }

        let nullUnsupportedReasonPayload = Data("""
        {
          "artifactId": "\(art1)",
          "sessionId": "s1",
          "itemId": "m1",
          "title": "null-reason.html",
          "rawSource": "<p>ok</p>",
          "htmlPreview": {
            "schema": "afdesk.html-preview/1",
            "supported": false,
            "strippedCount": 0,
            "truncated": false,
            "unsupportedReason": null,
            "nodes": []
          }
        }
        """.utf8)
        XCTAssertThrowsError(try SessionHtmlArtifactPreview.decodeStrict(
            from: nullUnsupportedReasonPayload,
            expectedArtifactId: art1,
            expectedSessionId: "s1",
            expectedItemId: "m1"
        )) { error in
            XCTAssertEqual(error as? SessionHtmlArtifactPreviewError, .invalidPayload)
        }

        let (workspace, _, _) = try await Self.makeWorkspace()
        do {
            _ = try await workspace.fetchArtifactHtmlPreview(
                artifactId: art1,
                sessionId: " s1 ",
                itemId: "m1"
            )
            XCTFail("Expected invalidPayload for padded sessionId")
        } catch let error as SessionHtmlArtifactPreviewError {
            XCTAssertEqual(error, .invalidPayload)
        }
        do {
            _ = try await workspace.fetchArtifactHtmlPreview(
                artifactId: art1,
                sessionId: "s1",
                itemId: "m1\0"
            )
            XCTFail("Expected invalidPayload for NUL itemId")
        } catch let error as SessionHtmlArtifactPreviewError {
            XCTAssertEqual(error, .invalidPayload)
        }

        let model = SessionHtmlArtifactsModel()
        let scope = SessionHtmlArtifactScope(
            sessionId: "s1",
            hostId: "host-a",
            origin: "https://desk.tail.ts.net",
            hostEnvironmentId: "env-a",
            authContextKey: "host-a:1:standard:1",
            pairedGeneration: 1,
            scope: .standard
        )
        let shaRev1 = String(repeating: "a", count: 64)
        let shaRev2 = String(repeating: "b", count: 64)
        let rev1Artifact = makeArtifact(id: art1, name: "summary.html", sha256: shaRev1)
        let rev2Artifact = makeArtifact(id: art1, name: "summary.html", sha256: shaRev2)
        let oversizedArtifact = makeArtifact(
            id: art2,
            name: "oversized.html",
            sizeBytes: Int64(SessionHtmlArtifactPolicy.maxPreviewBytes + 1)
        )
        let rev1Preview = makePreview(artifactId: art1, title: "summary.html")

        await model.loadList(scope: scope, refreshToken: 0) { _ in [rev1Artifact, oversizedArtifact] }
        await model.loadPreview(for: rev1Artifact, scope: scope, itemId: "m1", threadId: "t1") { _, _, _ in rev1Preview }
        model.setShowRaw(true, for: art1)
        model.setExpanded(true, for: art1)
        XCTAssertTrue(model.isExpanded(art1))
        XCTAssertTrue(model.isShowingRaw(art1))

        final class FetchFlag: @unchecked Sendable {
            private let lock = NSLock()
            private var called = false
            func mark() { lock.withLock { called = true } }
            var wasCalled: Bool { lock.withLock { called } }
        }
        let oversizedFetch = FetchFlag()
        await model.loadPreview(for: oversizedArtifact, scope: scope, itemId: "m1", threadId: "t1") { _, _, _ in
            oversizedFetch.mark()
            return rev1Preview
        }
        XCTAssertFalse(oversizedFetch.wasCalled)
        XCTAssertEqual(model.errorsByArtifactId[art2], .tooLarge)

        await model.loadList(scope: scope, refreshToken: 1) { _ in [rev2Artifact] }
        XCTAssertNil(model.previewsByArtifactId[art1])
        XCTAssertFalse(model.isExpanded(art1))
        XCTAssertFalse(model.isShowingRaw(art1))
        XCTAssertNil(model.expandedArtifactId)
        XCTAssertTrue(model.rawModeArtifactIds.isEmpty)

        await model.loadPreview(for: rev2Artifact, scope: scope, itemId: "m1", threadId: "t2") { _, _, _ in rev1Preview }
        XCTAssertNil(model.previewsByArtifactId[art1])

        await model.loadPreview(for: rev2Artifact, scope: scope, itemId: "m1", threadId: "t1") { _, _, _ in rev1Preview }
        model.setShowRaw(true, for: art1)
        model.setExpanded(true, for: art1)
        XCTAssertTrue(model.isExpanded(art1))

        await model.loadList(scope: scope, refreshToken: 2) { _ in
            throw DomainError.serverRefused(code: "project_forbidden", message: "forbidden")
        }
        XCTAssertTrue(model.isAuthRevoked(for: scope))
        XCTAssertTrue(model.previewsByArtifactId.isEmpty)
        XCTAssertNil(model.expandedArtifactId)
        XCTAssertTrue(model.rawModeArtifactIds.isEmpty)
    }
}
