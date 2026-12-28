import AgentFlowAGUI
import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import CryptoKit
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

private enum SHA256Hex {
    static func of(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
}

final class LiveRepositoryContractTests: XCTestCase {
    private func makeRepository(signer: any BiometricSigner = StubSigner()) async throws -> (LiveAgentFlowRepository, RemoteProfileStore) {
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
        return (LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: signer), profileStore)
    }

    func testProjectInspectionBindsSessionAndPublishesOnlyMatchedCommandAndGitData() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let client = repo.workspace(for: try XCTUnwrap(current))
        let session = ProjectSessionSummary(id: "s1", projectId: "p1", title: "대화", status: "idle")
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "GET")
            let body = url.path.hasSuffix("/git/status")
                ? #"{"branch":"main","ahead":1,"behind":2,"clean":false,"truncated":true,"files":[{"path":"draft.txt"}]}"#
                : #"{"session":{"id":"s1","projectId":"p1"},"items":[{"sessionId":"s1","item":{"type":"command_execution"}},{"item":{"type":"message"}},{"item":{"type":"commandExecution"}}]}"#
            return (try self.response(url, 200), Data(body.utf8))
        }
        let snapshot = try await client.projectInspection(projectID: "p1", session: session)
        XCTAssertEqual(snapshot.branch, "main")
        XCTAssertEqual(snapshot.ahead, 1)
        XCTAssertEqual(snapshot.behind, 2)
        XCTAssertEqual(snapshot.changes.label, "있음 (일부만 확인)")
        XCTAssertEqual(snapshot.commandCount, 2)
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path }, ["/api/sessions/s1", "/api/sessions/s1/git/status"])
        do {
            _ = try await client.projectInspection(projectID: "p2", session: session)
            XCTFail("다른 프로젝트의 대화를 요청했습니다.")
        } catch DomainError.invalidInput {}
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().count, 2)
    }

    func testProjectInspectionDistinguishesTruncationWithoutConfirmedFiles() {
        typealias Changes = WorkspaceClient.ProjectInspection.Changes
        XCTAssertEqual(Changes(clean: false, truncated: true, hasFiles: false).label, "일부만 확인")
        XCTAssertEqual(Changes(clean: false, truncated: true, hasFiles: true).label, "있음 (일부만 확인)")
        XCTAssertEqual(Changes(clean: false, truncated: false, hasFiles: true).label, "있음")
        XCTAssertEqual(Changes(clean: true, truncated: false, hasFiles: false).label, "없음")
    }

    func testProjectInspectionRejectsMismatchedResponsesBeforeGitRead() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let client = repo.workspace(for: try XCTUnwrap(current))
        let session = ProjectSessionSummary(id: "s1", projectId: "p1", title: "대화", status: "idle")
        for body in [
            #"{"session":{"id":"s1","projectId":"p2"},"items":[]}"#,
            #"{"session":{"id":"s2","projectId":"p1"},"items":[]}"#,
            #"{"session":{"id":"s1","projectId":"p1"},"items":[{"sessionId":"s2","item":{"type":"commandExecution"}}]}"#
        ] {
            MockDeskURLProtocol.configure { request in
                (try self.response(XCTUnwrap(request.url), 200), Data(body.utf8))
            }
            do {
                _ = try await client.projectInspection(projectID: "p1", session: session)
                XCTFail("일치하지 않는 자료를 사용했습니다.")
            } catch DomainError.invalidInput {}
            XCTAssertEqual(MockDeskURLProtocol.recordedRequests().count, 1)
        }
    }

    func testProjectInspectionRejectsPartialResponseOnEitherAuthorizationFailure() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let client = repo.workspace(for: try XCTUnwrap(current))
        let session = ProjectSessionSummary(id: "s1", projectId: "p1", title: "대화", status: "idle")
        for denySecond in [false, true] {
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                if url.path.hasSuffix("/git/status") == denySecond {
                    return (try self.response(url, 401), Data())
                }
                return (try self.response(url, 200), Data(#"{"session":{"id":"s1","projectId":"p1"},"items":[{"item":{"type":"commandExecution"}}]}"#.utf8))
            }
            do {
                _ = try await client.projectInspection(projectID: "p1", session: session)
                XCTFail("권한 거부 후 일부 결과가 노출됩니다.")
            } catch DomainError.unauthorized {}
            XCTAssertEqual(MockDeskURLProtocol.recordedRequests().count, denySecond ? 2 : 1)
        }
    }

    func testProjectInspectionDropsCancelledAndReplacedRequests() async {
        let first = ProjectInspectionRequest(
            scope: DirectoryScope(ConnectionState()), projectID: "p1",
            session: ProjectSessionSummary(id: "s1", projectId: "p1", title: "대화", status: "idle"),
            active: true, revision: 0
        )
        let next = ProjectInspectionRequest(
            scope: first.scope, projectID: first.projectID, session: first.session, active: true, revision: 1
        )
        var state = ProjectInspectionState()
        state.begin(first)
        state.finish(.failed, for: first)
        XCTAssertNotNil(state.visible(for: first))
        XCTAssertNil(state.visible(for: next))
        state.begin(next)
        state.finish(.failed, for: first)
        XCTAssertNil(state.visible(for: next))
        let cancelled = await Task { () -> Bool in
            var local = ProjectInspectionState()
            local.begin(first)
            withUnsafeCurrentTask { $0?.cancel() }
            local.finish(.failed, for: first)
            return local.visible(for: first) == nil
        }.value
        XCTAssertTrue(cancelled)
    }

    func testProjectInspectionFailureCopyMapsNotARepoAndEvidenceUnavailable() {
        let notRepo = ProjectInspectionState.failureCopy(
            for: DomainError.serverRefused(code: "not_a_repo", message: "Session working directory is not a git repository")
        )
        XCTAssertEqual(notRepo.message, "Git 저장소가 아니에요.")
        XCTAssertEqual(notRepo.reason, "이 대화의 작업 폴더는 Git 저장소가 아니에요.")

        let unavailable = ProjectInspectionState.failureCopy(
            for: DomainError.serverRefused(code: "session_file_evidence_unavailable", message: "이 대화에는 저장된 파일 기록이 없습니다.")
        )
        XCTAssertEqual(unavailable.message, "변경 내용을 확인할 수 없어요.")
        XCTAssertEqual(unavailable.reason, "이 대화에는 저장된 파일 기록이 없습니다.")

        let unexpected = ProjectInspectionState.failureCopy(
            for: DomainError.serverRefused(code: "internal_error", message: "sqlite stack trace")
        )
        XCTAssertEqual(unexpected, .generic)
    }

    func testFetchBoardIncludesOpenInboxApprovalAndPrReview() async throws {
        let (repo, store) = try await makeRepository()
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let surfaceRepo = LiveSurfaceRepository(apiClient: apiClient, profileStore: store, approvals: repo)
        let inboxBody = """
        [
          {"id":"qa-inbox-approval-1","kind":"approval","status":"open","title":"5%에게 먼저 배포할까요?","projectId":"p1","createdAt":1764000000000},
          {"id":"qa-inbox-pr-1","kind":"pr_review","status":"open","title":"PR #482를 머지할까요?","projectId":"p1","createdAt":1764000001000},
          {"id":"qa-inbox-pr-resolved","kind":"pr_review","status":"resolved","title":"PR #481 이미 해결됨","projectId":"p1","createdAt":1764000001500},
          {"id":"qa-inbox-info-1","kind":"info","status":"open","title":"참고 알림","projectId":"p1","createdAt":1764000002000}
        ]
        """
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let body: String
            switch url.path {
            case "/api/af/state":
                body = #"{"projects":[]}"#
            case "/api/bots/approvals":
                body = #"{"approvals":[]}"#
            case "/api/inbox":
                body = inboxBody
            case "/api/tool-approvals":
                body = #"{"approvals":[]}"#
            default:
                body = "{}"
            }
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(body.utf8))
        }
        let snapshot = try await surfaceRepo.fetchBoard()
        XCTAssertEqual(snapshot.cards.map(\.id), ["approval:qa-inbox-approval-1", "approval:qa-inbox-pr-1"])
        XCTAssertEqual(snapshot.cards.first { $0.id == "approval:qa-inbox-pr-1" }?.kindTag, "pr_review")
        XCTAssertEqual(BoardState(cards: BoardState.ordered(snapshot.cards)).titleCount, 2)
    }

    func testProjectRoleDefaultsDecodeOrchestratorAndManagerIndependently() throws {
        let settings = try JSONDecoder().decode(WorkspaceClient.ModelSettings.self, from: Data(
            #"{"settings":{"providers":{"orchestrator":{"provider":"one","model":"a"},"pm":{"provider":"two","model":"b"}}}}"#.utf8
        ))
        XCTAssertEqual(settings.roles?.orchestrator?.model, "a")
        XCTAssertEqual(settings.roles?.pm?.provider, "two")
        let old = try JSONDecoder().decode(WorkspaceClient.ModelSettings.self, from: Data(#"{"settings":{}}"#.utf8))
        XCTAssertNil(old.roles)
    }

    func testSubscriptionMenuReadsOnlyLimitsAndRejectsChangedHost() async throws {
        let (_, store) = try await makeRepository()
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let repository = LiveAccountFailoverRepository(apiClient: api, profileStore: store)
        let url = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let host = RemoteHostProfile(id: url.absoluteString, label: "Desk", baseURL: url)
        MockDeskURLProtocol.configure { request in
            XCTAssertEqual(request.httpMethod, "GET")
            XCTAssertEqual(request.cachePolicy, .reloadIgnoringLocalCacheData)
            let response = try self.response(try XCTUnwrap(request.url), 200)
            return (response, Data(#"{"summary":{"refreshAfterSeconds":60,"entries":[]}}"#.utf8))
        }
        let result = try await repository.subscriptions(for: host)
        XCTAssertEqual(try result.readings(selected: nil, now: Date())?.rows.count, 0)
        let other = RemoteHostProfile(id: host.id, label: "Desk", baseURL: url.appendingPathComponent("other"))
        do {
            _ = try await repository.subscriptions(for: other)
            XCTFail("A changed endpoint must not use the previous connection")
        } catch DomainError.noActiveProfile {}
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path }, ["/api/usage/limits"])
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

    func testContextUsageRejectsWrongSessionAndRecoversAfterFailedRefresh() async throws {
        let (repo, _) = try await makeRepository()
        let url = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let host = RemoteHostProfile(id: url.absoluteString, label: "Desk", baseURL: url)
        let room = ComposerUsageScope(profile: host, sessionID: "room:42")
        var state = ComposerUsageState()
        func respond(_ body: String, status: Int = 200) {
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                XCTAssertEqual(url.path(percentEncoded: true), "/api/usage/sessions/room:42")
                return (try self.response(url, status), Data(body.utf8))
            }
        }
        respond(#"{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","usedTokens":64000,"usedPercent":32}}"#)
        let first = state.begin(room)
        state.finish(first, usage: await first.load(using: repo))
        XCTAssertEqual(state.current(for: room)?.usage.percent, 32)
        XCTAssertEqual(state.current(for: room)?.stale, false)

        let wrongSession = #"{"sessionId":"bot:42","contextUsage":{"usageStatus":"observed","usedTokens":198000,"usedPercent":99}}"#
        respond(wrongSession)
        do {
            _ = try await repo.fetchContextUsage(for: room)
            XCTFail("Mismatched context session must fail")
        } catch let error as DomainError {
            guard case .invalidInput = error else { throw error }
        }
        for (status, body) in [
            (200, wrongSession),
            (200, #"{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","usedPercent":32}}"#),
            (200, #"{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","contextWindowTokens":200000}}"#),
            (200, #"{"sessionId":"room:42","contextUsage":null}"#),
            (503, "{}"),
        ] {
            respond(body, status: status)
            let request = state.begin(room)
            state.finish(request, usage: await request.load(using: repo))
            XCTAssertEqual(state.current(for: room)?.stale, true)
            XCTAssertEqual(state.current(for: room)?.usage.percent, 32)
        }

        respond(#"{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","usedTokens":82000,"usedPercent":41}}"#)
        let recovered = state.begin(room)
        state.finish(recovered, usage: await recovered.load(using: repo))
        XCTAssertEqual(state.current(for: room)?.usage.percent, 41)
        XCTAssertEqual(state.current(for: room)?.stale, false)

        respond(#"{"sessionId":"room:42","contextUsage":{"usageStatus":"unknown","contextWindowTokens":200000}}"#)
        let unknown = state.begin(room)
        state.finish(unknown, usage: await unknown.load(using: repo))
        XCTAssertNil(state.current(for: room)?.usage.percent)
        XCTAssertEqual(state.current(for: room)?.usage.contextWindowTokens, 200000)
        XCTAssertEqual(state.current(for: room)?.stale, false)

        respond(#"{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","usedTokens":0,"usedPercent":0}}"#)
        let zero = state.begin(room)
        state.finish(zero, usage: await zero.load(using: repo))
        XCTAssertEqual(state.current(for: room)?.usage.percent, 0)
        XCTAssertEqual(state.current(for: room)?.stale, false)
    }

    func testContextUsageDiscardsPriorReadingWarningAndLateReplyWhileToolsAreClosed() throws {
        let host = RemoteHostProfile(id: "desk", label: "Desk", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1")))
        let first = ComposerUsageScope(profile: host, sessionID: "one")
        let second = ComposerUsageScope(profile: host, sessionID: "two")
        var state = ComposerUsageState()
        let snapshot = ComposerUsage(usageStatus: "observed", usedTokens: 900, usedPercent: 90)
        let initial = state.begin(first)
        state.finish(initial, usage: snapshot)
        let unavailable = state.begin(first)
        state.finish(unavailable, usage: nil)
        state.transition(to: first)
        XCTAssertEqual(state.current(for: first)?.usage, snapshot)
        XCTAssertEqual(state.current(for: first)?.stale, true)
        let pending = state.begin(first)
        state.transition(to: second)
        XCTAssertNil(state.current(for: first))
        XCTAssertNil(state.current(for: second))
        state.transition(to: first)
        state.finish(pending, usage: snapshot)
        XCTAssertNil(state.current(for: first))
        let refreshed = state.begin(first)
        state.finish(refreshed, usage: snapshot)
        state.transition(to: nil)
        XCTAssertNil(state.current(for: first))
    }

    func testContextUsageNeverReusesOtherHostOrSessionAndRejectsLateReplies() async throws {
        let (repo, _) = try await makeRepository()
        let url = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let host = RemoteHostProfile(id: url.absoluteString, label: "Desk", baseURL: url)
        let bot = ComposerUsageScope(profile: host, sessionID: "bot:42")
        let room = ComposerUsageScope(profile: host, sessionID: "room:42")
        let second = RemoteHostProfile(id: "second", label: "Desk", baseURL: url)
        let otherHost = ComposerUsageScope(profile: second, sessionID: bot.sessionID)
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path(percentEncoded: true) == "/api/usage/sessions/bot:42" {
                return (try self.response(url), Data(#"{"sessionId":"bot:42","contextUsage":{"usageStatus":"observed","usedTokens":64000,"usedPercent":32}}"#.utf8))
            }
            XCTAssertEqual(url.path(percentEncoded: true), "/api/usage/sessions/room:42")
            return (try self.response(url, 503), Data("{}".utf8))
        }
        var state = ComposerUsageState()
        let first = state.begin(bot)
        let firstResponse = await first.load(using: repo)
        let snapshot = try XCTUnwrap(firstResponse)
        state.finish(first, usage: snapshot)
        XCTAssertEqual(state.current(for: bot)?.usage.percent, 32)
        XCTAssertNil(state.current(for: room))
        let late = state.begin(bot)
        let failed = state.begin(room)
        XCTAssertNil(state.current(for: bot))
        state.finish(failed, usage: await failed.load(using: repo))
        XCTAssertNil(state.current(for: room))
        let retry = state.begin(bot)
        state.finish(late, usage: snapshot)
        XCTAssertNil(state.current(for: bot))
        state.finish(retry, usage: snapshot)
        XCTAssertEqual(state.current(for: bot)?.usage.percent, 32)
        let nextHost = state.begin(otherHost)
        state.finish(nextHost, usage: await nextHost.load(using: repo))
        XCTAssertNil(state.current(for: otherHost))
        XCTAssertNil(state.current(for: bot))
    }

    func testContextUsageChecksEndpointEvenWhenProfileAndSessionIDsMatch() async throws {
        let (repo, profiles) = try await makeRepository()
        let active = await profiles.activeProfile()
        let first = try XCTUnwrap(active)
        let otherURL = try XCTUnwrap(URL(string: "https://desk-two.tail.ts.net"))
        let second = RemoteHostProfile(id: first.id, label: first.label, baseURL: otherURL)
        let session = "bot:42"
        let original = ComposerUsageScope(profile: first, sessionID: session)
        let replacement = ComposerUsageScope(profile: second, sessionID: session)
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path(percentEncoded: true), "/api/usage/sessions/bot:42")
            let used = url.host == first.baseURL.host ? 4 : 17
            return (try self.response(url), Data(#"{"sessionId":"bot:42","contextUsage":{"usageStatus":"observed","usedTokens":\#(used)}}"#.utf8))
        }
        var state = ComposerUsageState()
        let firstRequest = state.begin(original)
        state.finish(firstRequest, usage: await firstRequest.load(using: repo))
        XCTAssertEqual(state.current(for: original)?.usage.usedTokens, 4)
        let pending = state.begin(original)
        try await profiles.saveProfile(second, bearerToken: "test-token")
        state.finish(pending, usage: await pending.load(using: repo))
        XCTAssertEqual(state.current(for: original)?.usage.usedTokens, 4)
        XCTAssertEqual(state.current(for: original)?.stale, true)
        XCTAssertNil(state.current(for: replacement))
        let nextRequest = state.begin(replacement)
        state.finish(nextRequest, usage: await nextRequest.load(using: repo))
        XCTAssertEqual(state.current(for: replacement)?.usage.usedTokens, 17)
        let changed = RemoteHostProfile(id: second.id, label: second.label, baseURL: otherURL, environmentId: "other")
        let wrongEnvironment = state.begin(ComposerUsageScope(profile: changed, sessionID: session))
        let value = await wrongEnvironment.load(using: repo)
        XCTAssertNil(value)
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().map { $0.url?.host }, [first.baseURL.host, otherURL.host])
    }

    func testOpeningBotWithNoConversationDecodesInitialHistoryAndSnapshot() async throws {
        let (repo, _) = try await makeRepository()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/bots/new-bot/messages")
            return (try self.response(url, 200), Data(#"{"botId":"new-bot","conversationId":null,"messages":[]}"#.utf8))
        }
        let thread = try await repo.fetchBotMessages(botId: "new-bot", conversationId: nil)
        XCTAssertNil(thread.conversationId)
        XCTAssertTrue(thread.messages.isEmpty)
        let initial = Data(#"{"type":"STATE_SNAPSHOT","snapshot":{"afterSeq":0}}"#.utf8)
        let event = try JSONDecoder().decode(AgUiEvent.self, from: initial)
        guard case .stateSnapshot = event else { return XCTFail("Expected the initial bot snapshot") }
    }

    func testSubscriptionSelectionIsScopedToItsBotOrProjectMessage() async throws {
        let (repo, _) = try await makeRepository()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path.hasSuffix("/chat-models") {
                return (try self.response(url), Data(#"{"models":[{"accountId":"sub-a","provider":"codex","model":"fixture","label":"Fixture"}]}"#.utf8))
            }
            let body = try XCTUnwrap(JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
            XCTAssertEqual(body["modelSelection"] as? [String: String], ["accountId": "sub-a", "model": "fixture"])
            return (try self.response(url, 201), Data(#"{"conversationId":"thread","status":"sent"}"#.utf8))
        }
        let botModels = try await repo.fetchComposerModels(for: .bot("bot-1"))
        let sessionModels = try await repo.fetchComposerModels(for: .session("s1"))
        XCTAssertEqual(botModels.map(\.label), ["Fixture"])
        _ = try await repo.sendBotPrompt(botId: "bot-1", prompt: "hello", model: try XCTUnwrap(botModels.first))
        _ = try await repo.sendSessionMessage(sessionId: "s1", text: "hello", model: try XCTUnwrap(sessionModels.first))
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path }, [
            "/api/bots/bot-1/chat-models", "/api/sessions/s1/chat-models", "/api/bots/bot-1/messages", "/api/sessions/s1/messages"
        ])
    }

    func testComposerCatalogDecodesAgyAndEffortsAndForwardsEffortSelection() async throws {
        let (repo, _) = try await makeRepository()
        var homeCallIndex = 0
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path.hasSuffix("/chat-models") {
                let payload = """
                {"models":[
                    {"accountId":"host:codex","provider":"codex","providerLabel":"Codex","model":"gpt-5.4","label":"Codex · GPT-5.4","efforts":["low","medium","high","xhigh"],"defaultEffort":"high"},
                    {"accountId":"host:agy","provider":"agy","providerLabel":"Antigravity","model":"gemini-4-neon-high","label":"Antigravity · Gemini 4 Neon (High)"}
                ]}
                """
                return (try self.response(url), Data(payload.utf8))
            }
            let body = try XCTUnwrap(JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
            let selection = try XCTUnwrap(body["modelSelection"] as? [String: Any])
            if url.path == "/api/bots/bot-1/messages" {
                XCTAssertEqual(selection["accountId"] as? String, "host:codex")
                XCTAssertEqual(selection["model"] as? String, "gpt-5.4")
                XCTAssertEqual(selection["effort"] as? String, "xhigh")
            } else if url.path == "/api/sessions/s1/messages" {
                XCTAssertEqual(selection["accountId"] as? String, "host:agy")
                XCTAssertEqual(selection["model"] as? String, "gemini-4-neon-high")
                XCTAssertNil(selection["effort"])
            } else if url.path == "/api/orchestration/orchestrator/messages" {
                homeCallIndex += 1
                XCTAssertEqual(selection["accountId"] as? String, "host:codex")
                XCTAssertEqual(selection["model"] as? String, "gpt-5.4")
                if homeCallIndex == 1 {
                    XCTAssertEqual(selection["effort"] as? String, "low")
                } else {
                    XCTAssertTrue(selection["effort"] is NSNull)
                }
            } else {
                XCTFail("Unexpected path: \(url.path)")
            }
            return (try self.response(url, 201), Data(#"{"conversationId":"thread","sessionId":"orch-1","status":"sent"}"#.utf8))
        }
        let models = try await repo.fetchComposerModels(for: .bot("bot-1"))
        XCTAssertEqual(models.count, 2)
        XCTAssertEqual(models[0].providerLabel, "Codex")
        XCTAssertEqual(models[0].efforts, ["low", "medium", "high", "xhigh"])
        XCTAssertEqual(models[0].defaultEffort, "high")
        XCTAssertEqual(models[1].provider, "agy")
        XCTAssertEqual(models[1].providerLabel, "Antigravity")
        XCTAssertTrue(models[1].efforts.isEmpty)

        _ = try await repo.sendBotPrompt(botId: "bot-1", prompt: "hello", model: models[0].withEffort("xhigh"))
        _ = try await repo.sendSessionMessage(sessionId: "s1", text: "hello", model: models[1])
        _ = try await repo.sendOrchestratorPrompt("hello", model: models[0].withEffort("low"))
        _ = try await repo.sendOrchestratorPrompt("reset", model: models[0].withEffort(nil))
        XCTAssertEqual(homeCallIndex, 2)
    }

    func testBotComposerSendsAnOrdinaryChatMessage() async throws {
        let (repo, _) = try await makeRepository()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/bots/bot-1/messages")
            XCTAssertEqual(request.httpMethod, "POST")
            let body = try XCTUnwrap(JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: String])
            XCTAssertNil(body["modelSelection"])
            XCTAssertEqual(body["content"], "hello")
            XCTAssertNotNil(body["clientMessageId"])
            return (try self.response(url, 201), Data(#"{"conversationId":"thread-1","duplicate":false}"#.utf8))
        }
        _ = try await repo.sendBotPrompt(botId: "bot-1", prompt: "hello")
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
            XCTAssertEqual(url.path, "/api/sessions/sess-1/respond")
            XCTAssertEqual(decoded["requestId"] as? String, "req-1")
            let responseObj = try XCTUnwrap(decoded["response"] as? [String: Any])
            XCTAssertEqual(responseObj["kind"] as? String, "approval")
            XCTAssertEqual(responseObj["decision"] as? String, "allow_once")
            XCTAssertEqual(responseObj["decidedBy"] as? String, "user")

            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data(#"{"ok":true,"status":"resolved"}"#.utf8))
        }

        let sessionInboxApproval = ApprovalRequest(
            id: "inb-1",
            source: .decisionInbox,
            botId: "proj-1",
            botName: "Nara Inbox",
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
            expiresAt: Date().addingTimeInterval(300),
            inboxSessionId: "sess-1",
            inboxRequestId: "req-1"
        )

        let outcome = try await repo.submitApprovalDecision(
            approval: sessionInboxApproval,
            decision: .approve,
            biometricAttested: false
        )
        XCTAssertTrue(outcome.acceptedByServer)
        XCTAssertEqual(
            MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path },
            ["/api/sessions/sess-1/respond"]
        )

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let bodyData = self.readBody(request)
            let decoded = try XCTUnwrap(try JSONSerialization.jsonObject(with: bodyData) as? [String: Any])
            XCTAssertEqual(url.path, "/api/sessions/sess-1/respond")
            XCTAssertEqual(decoded["requestId"] as? String, "req-1")
            let responseObj = try XCTUnwrap(decoded["response"] as? [String: Any])
            XCTAssertEqual(responseObj["kind"] as? String, "approval")
            XCTAssertEqual(responseObj["decision"] as? String, "deny")
            XCTAssertEqual(responseObj["decidedBy"] as? String, "user")
            XCTAssertEqual(responseObj["message"] as? String, "Not needed")

            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data(#"{"ok":true,"status":"dismissed"}"#.utf8))
        }

        let denyOutcome = try await repo.submitApprovalDecision(
            approval: sessionInboxApproval,
            decision: .deny,
            biometricAttested: false,
            denialReason: "Not needed"
        )
        XCTAssertTrue(denyOutcome.acceptedByServer)
        XCTAssertEqual(
            MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path },
            ["/api/sessions/sess-1/respond"]
        )

        let fallbackInboxApproval = ApprovalRequest(
            id: "inb-fallback",
            source: .decisionInbox,
            botId: "proj-1",
            botName: "Desk Inbox",
            runId: "inb-fallback",
            actionId: "inb-fallback",
            actionClass: .writeLocal,
            title: "Allow fallback",
            authorityTool: "inbox.approval",
            authorityTarget: "proj-1",
            payloadSha256: "inb-fallback",
            botExplanation: "Run command",
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: Date(),
            expiresAt: Date().addingTimeInterval(300)
        )

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let bodyData = self.readBody(request)
            let decoded = try XCTUnwrap(try JSONSerialization.jsonObject(with: bodyData) as? [String: Any])
            XCTAssertEqual(decoded["status"] as? String, "dismissed")
            let responseObj = try XCTUnwrap(decoded["response"] as? [String: Any])
            XCTAssertEqual(responseObj["decision"] as? String, "deny")

            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data(#"{"id":"inb-fallback","status":"dismissed"}"#.utf8))
        }

        let fallbackDenyOutcome = try await repo.submitApprovalDecision(
            approval: fallbackInboxApproval,
            decision: .deny,
            biometricAttested: false,
            denialReason: "Skip"
        )
        XCTAssertTrue(fallbackDenyOutcome.acceptedByServer)
        XCTAssertEqual(
            MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path },
            ["/api/inbox/inb-fallback/resolve"]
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

    // MARK: - Server gaps

    private func response(_ url: URL, _ status: Int = 200, headers: [String: String] = ["Content-Type": "application/json"]) throws -> HTTPURLResponse {
        try XCTUnwrap(HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: headers))
    }

    private func jsonBody(_ request: URLRequest) throws -> [String: Any] {
        try XCTUnwrap(try JSONSerialization.jsonObject(with: readBody(request)) as? [String: Any])
    }

    private func botApproval(actionClass: ActionClass, reversible: Bool) -> ApprovalRequest {
        ApprovalRequest(
            id: "apr-1", cardId: "card-1", source: .botApproval, botId: "bot-1", botName: "Finance Recon",
            runId: "run-1", actionId: "act-1", actionClass: actionClass, title: "Pay", authorityTool: "pay.invoice",
            authorityTarget: "Vendor A", payloadSha256: String(repeating: "a", count: 64), botExplanation: "Invoice",
            reversible: reversible, tainted: false, policyEpoch: 2, createdAt: Date(), expiresAt: Date().addingTimeInterval(300)
        )
    }

    private let ticketJson = #"{"ticket":{"ticketId":"tkt-12345678","approvalId":"apr-1","cardId":"card-1","botId":"bot-1","action":"approve","policyEpoch":2,"payloadSha256":"aa","mac":"m"}}"#

    private let signingPayload = "agentflow-bio-v1\ntbc_abc12345\nticket:tkt-12345678\n" + String(repeating: "a", count: 64)

    func testFinancialApprovalSignsServerPayloadAndDispatchesWithSignature() async throws {
        let signer = StubSigner(result: .success("TUVVQ0lFUUQ="))
        let (repo, _) = try await makeRepository(signer: signer)
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            switch url.path {
            case "/api/bots/tickets/issue":
                return (try self.response(url, 201), Data(self.ticketJson.utf8))
            case "/api/bots/tickets/biometric-challenge":
                XCTAssertEqual(try self.jsonBody(request)["ticketId"] as? String, "tkt-12345678")
                return (try self.response(url), Data(#"{"biometricChallengeId":"tbc_abc12345","expiresAt":"2026-11-26T00:01:00.000Z","signingPayload":"agentflow-bio-v1\ntbc_abc12345\nticket:tkt-12345678\n\#(String(repeating: "a", count: 64))"}"#.utf8))
            case "/api/bots/tickets/dispatch":
                let body = try self.jsonBody(request)
                XCTAssertEqual(body["biometricChallengeId"] as? String, "tbc_abc12345")
                XCTAssertEqual(body["biometricSignature"] as? String, "TUVVQ0lFUUQ=")
                XCTAssertNil(body["biometricVerified"])
                XCTAssertNil(body["reason"])
                return (try self.response(url), Data(#"{"dispatched":true,"domainEffect":"approval_approved"}"#.utf8))
            default:
                XCTFail("unexpected \(url.path)")
                throw URLError(.badURL)
            }
        }
        let outcome = try await repo.submitApprovalDecision(
            approval: botApproval(actionClass: .financial, reversible: false), decision: .approve, biometricAttested: true
        )
        XCTAssertTrue(outcome.acceptedByServer)
        XCTAssertEqual(
            MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path },
            ["/api/bots/tickets/issue", "/api/bots/tickets/biometric-challenge", "/api/bots/tickets/dispatch"]
        )
        // The signer gets exactly the server's payload string, byte for byte.
        XCTAssertEqual(signer.signedPayloads, [signingPayload])
        XCTAssertEqual(Array(signer.signedPayloads[0].utf8), Array(signingPayload.utf8))
        XCTAssertEqual(signer.reasons, ["pay.invoice → Vendor A 승인"])
    }

    func testCancelledBiometricPromptDispatchesNothing() async throws {
        let (repo, _) = try await makeRepository(signer: StubSigner(result: .failure(.biometricFailed("취소됨"))))
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            switch url.path {
            case "/api/bots/tickets/issue": return (try self.response(url, 201), Data(self.ticketJson.utf8))
            case "/api/bots/tickets/biometric-challenge":
                return (try self.response(url), Data(#"{"biometricChallengeId":"tbc_abc12345","expiresAt":"x","signingPayload":"p"}"#.utf8))
            default:
                XCTFail("nothing may be dispatched after a cancelled prompt: \(url.path)")
                throw URLError(.badURL)
            }
        }
        do {
            _ = try await repo.submitApprovalDecision(
                approval: botApproval(actionClass: .financial, reversible: false), decision: .approve, biometricAttested: false
            )
            XCTFail("expected the cancelled prompt to fail the approval")
        } catch let error as DomainError {
            XCTAssertEqual(error, .biometricFailed("취소됨"))
        }
        XCTAssertFalse(MockDeskURLProtocol.recordedRequests().contains { $0.url?.path == "/api/bots/tickets/dispatch" })
    }

    func testBotDenialSendsReasonAndSaysWhetherItWasDelivered() async throws {
        let (repo, _) = try await makeRepository()
        let approval = botApproval(actionClass: .financial, reversible: false)

        func configure(dispatchJson: String) {
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                if url.path == "/api/bots/tickets/issue" { return (try self.response(url, 201), Data(self.ticketJson.utf8)) }
                XCTAssertEqual(url.path, "/api/bots/tickets/dispatch")
                let body = try self.jsonBody(request)
                XCTAssertEqual(body["reason"] as? String, "금액이 달라요")
                XCTAssertNil(body["biometricChallengeId"])
                XCTAssertNil(body["biometricVerified"])
                return (try self.response(url), Data(dispatchJson.utf8))
            }
        }

        configure(dispatchJson: #"{"dispatched":true,"reworkInstructionRecorded":true}"#)
        let delivered = try await repo.submitApprovalDecision(approval: approval, decision: .deny, biometricAttested: true, denialReason: "  금액이 달라요 ")
        XCTAssertTrue(delivered.acceptedByServer)
        XCTAssertEqual(delivered.message, "거절했고, 이유를 재작업 지시로 전달했습니다.")
        XCTAssertEqual(
            MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path },
            ["/api/bots/tickets/issue", "/api/bots/tickets/dispatch"]
        )

        configure(dispatchJson: #"{"dispatched":true}"#)
        let notDelivered = try await repo.submitApprovalDecision(approval: approval, decision: .deny, biometricAttested: true, denialReason: "금액이 달라요")
        XCTAssertTrue(notDelivered.acceptedByServer)
        XCTAssertEqual(notDelivered.message, "거절은 접수됐지만 이유는 전달되지 않았습니다. 진행 중인 run이 없습니다.")

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/bots/tickets/issue" { return (try self.response(url, 201), Data(self.ticketJson.utf8)) }
            XCTAssertNil(try self.jsonBody(request)["reason"])
            return (try self.response(url), Data(#"{"dispatched":true,"domainEffect":"approval_denied"}"#.utf8))
        }
        let blank = try await repo.submitApprovalDecision(approval: approval, decision: .deny, biometricAttested: true, denialReason: "   ")
        XCTAssertEqual(blank.message, "approval_denied")
    }

    func testEstopReleaseUsesChallengeThenReleaseWithSignature() async throws {
        let (repo, _) = try await makeRepository()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/bots/estop/release-challenge" {
                return (try self.response(url), Data(#"{"biometricChallengeId":"rc_12345678","expiresAt":"2026-11-26T00:01:00.000Z","signingPayload":"agentflow-bio-v1\nrc_12345678\nestop-release:3\n-"}"#.utf8))
            }
            XCTAssertEqual(url.path, "/api/bots/estop")
            let body = try self.jsonBody(request)
            XCTAssertEqual(body["active"] as? Bool, false)
            XCTAssertEqual(body["biometricChallengeId"] as? String, "rc_12345678")
            XCTAssertEqual(body["biometricSignature"] as? String, "c2ln")
            XCTAssertNil(body["releaseChallengeId"])
            return (try self.response(url), Data(#"{"estop":false,"estopEpoch":4,"channel":"mobile_biometric"}"#.utf8))
        }
        let challenge = try await repo.requestReleaseChallenge()
        XCTAssertEqual(challenge.signingPayload, "agentflow-bio-v1\nrc_12345678\nestop-release:3\n-")
        let state = try await repo.releaseEstop(challengeId: challenge.id, biometricSignature: "c2ln")
        XCTAssertFalse(state.active)
        XCTAssertEqual(state.estopEpoch, 4)
    }

    func testGenUiSubmitPostsValuesToSubmitRouteAndReturnsApproval() async throws {
        let (repo, _) = try await makeRepository()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/bots/bot-1/genui/gen_abc/submit")
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual((try self.jsonBody(request)["values"] as? [String: String]), ["name": "카페"])
            return (try self.response(url, 201), Data(#"{"blockId":"gen_abc","approvalId":"apr_9","cardId":"apr:apr_9","runId":"r","actionClass":"write_external","payloadSha256":"aa","policyEpoch":1,"expiresAt":"2026-11-26T00:10:00.000Z"}"#.utf8))
        }
        let submission = try await repo.submitGenUi(botId: "bot-1", blockId: "gen_abc", values: ["name": "카페"])
        XCTAssertEqual(submission, GenUiSubmission(blockId: "gen_abc", approvalId: "apr_9", cardId: "apr:apr_9"))

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, 409), Data(#"{"error":{"code":"block_not_open","message":"already submitted"}}"#.utf8))
        }
        do {
            _ = try await repo.submitGenUi(botId: "bot-1", blockId: "gen_closed", values: [:])
            XCTFail("a refused submit must not look accepted")
        } catch let error as DomainError {
            XCTAssertEqual(error, .serverRefused(code: "block_not_open", message: "already submitted"))
        }
    }

    private func makeSurface() async throws -> LiveSurfaceRepository {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profileStore = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net", label: "Desk", baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_test_token")
        _ = try await profileStore.selectProfile(id: profile.id)
        let live = LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: StubSigner())
        return LiveSurfaceRepository(apiClient: apiClient, profileStore: profileStore, approvals: live)
    }

    func testDevicesComeFromMobileRouteAndRevokeIsOwnOnly() async throws {
        let surface = try await makeSurface()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if request.httpMethod == "DELETE" {
                XCTAssertEqual(url.path, "/api/mobile/devices/current")
                return (try self.response(url), Data(#"{"revoked":true,"id":"d1"}"#.utf8))
            }
            XCTAssertEqual(url.path, "/api/mobile/devices")
            return (try self.response(url), Data(#"{"devices":[{"id":"d1","label":"iPhone 16 Pro","scope":"mobile:readonly","last_seen_at":"2026-11-26T00:00:00.000Z","is_current":true,"biometricKeyRegistered":true}],"push":{"apns":true,"fcm":false}}"#.utf8))
        }
        let directory = try await surface.fetchDevices()
        XCTAssertEqual(directory.devices.count, 1)
        XCTAssertTrue(directory.devices[0].isCurrent)
        XCTAssertEqual(directory.devices[0].scope, "mobile:readonly")
        XCTAssertEqual(directory.devices[0].biometricKeyRegistered, true)
        XCTAssertNotNil(directory.devices[0].lastSeenAt)
        XCTAssertEqual(directory.push, ServerPushStatus(apns: true, fcm: false))
        try await surface.revokeCurrentDevice()
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().last?.httpMethod, "DELETE")
    }

    func testApnsTokenIsRegisteredOnlyWhenServerSaysRegistered() async throws {
        let surface = try await makeSurface()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/mobile/push-token")
            let body = try self.jsonBody(request)
            XCTAssertEqual(body["platform"] as? String, "apns")
            XCTAssertEqual(body["token"] as? String, "abcdef0123456789")
            return (try self.response(url), Data(#"{"registered":true,"platform":"apns","enabled":{"apns":false,"fcm":false},"serverPushEnabled":false}"#.utf8))
        }
        try await surface.registerApnsToken("abcdef0123456789")

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, 403), Data(#"{"error":{"code":"mobile_scope_denied","message":"no"}}"#.utf8))
        }
        do {
            try await surface.registerApnsToken("abcdef0123456789")
            XCTFail("a refused registration must throw")
        } catch let error as DomainError {
            XCTAssertEqual(error, .serverRefused(code: "mobile_scope_denied", message: "no"))
        }
    }

    func testApnsTokenRegistrationSendsQuietHoursAndHandlesDisabledState() async throws {
        let surface = try await makeSurface()
        let realServerResponse = Data(#"{"ok":true,"registered":true,"platform":"apns","serverPushEnabled":true}"#.utf8)
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/mobile/push-token")
            XCTAssertEqual(request.httpMethod, "POST")
            return (try self.response(url), realServerResponse)
        }

        let overnight = QuietHours(isEnabled: true, startMinute: 22 * 60, endMinute: 7 * 60)
            .schedule(timeZoneIdentifier: "Asia/Seoul")
        try await surface.registerApnsToken("abcdef0123456789", quietHours: overnight)

        let disabled = QuietHours(isEnabled: false, startMinute: 9 * 60 + 5, endMinute: 18 * 60 + 30)
            .schedule(timeZoneIdentifier: "America/New_York")
        try await surface.registerApnsToken("abcdef0123456789", quietHours: disabled)

        try await surface.registerApnsToken("abcdef0123456789", quietHours: nil)

        let requests = MockDeskURLProtocol.recordedRequests()
        XCTAssertEqual(requests.count, 3)

        let firstBody = try jsonBody(requests[0])
        XCTAssertEqual(firstBody["platform"] as? String, "apns")
        XCTAssertEqual(firstBody["token"] as? String, "abcdef0123456789")
        let firstQuiet = try XCTUnwrap(firstBody["quietHours"] as? [String: Any])
        XCTAssertEqual(firstQuiet["enabled"] as? Bool, true)
        XCTAssertEqual(firstQuiet["start"] as? String, "22:00")
        XCTAssertEqual(firstQuiet["end"] as? String, "07:00")
        XCTAssertEqual(firstQuiet["timezone"] as? String, "Asia/Seoul")

        let secondBody = try jsonBody(requests[1])
        let secondQuiet = try XCTUnwrap(secondBody["quietHours"] as? [String: Any])
        XCTAssertEqual(secondQuiet["enabled"] as? Bool, false)
        XCTAssertEqual(secondQuiet["start"] as? String, "09:05")
        XCTAssertEqual(secondQuiet["end"] as? String, "18:30")
        XCTAssertEqual(secondQuiet["timezone"] as? String, "America/New_York")

        let thirdBody = try jsonBody(requests[2])
        XCTAssertNil(thirdBody["quietHours"])
    }

    @MainActor
    func testPushRegistrationCoordinatorDedupesResendsOnChangeAndRetriesAfterFailure() async throws {
        final class RecordingPushRepo: PushRegistrationRepository, @unchecked Sendable {
            struct Call: Sendable, Equatable {
                let token: String
                let quietHours: QuietHoursSchedule?
            }

            private let lock = NSLock()
            private var _calls: [Call] = []
            private var _results: [Result<Void, Error>] = []

            func enqueue(_ result: Result<Void, Error>) {
                lock.lock()
                _results.append(result)
                lock.unlock()
            }

            func calls() -> [Call] {
                lock.lock()
                defer { lock.unlock() }
                return _calls
            }

            func registerApnsToken(_ token: String, quietHours: QuietHoursSchedule?) async throws {
                let next: Result<Void, Error> = lock.withLock {
                    _calls.append(Call(token: token, quietHours: quietHours))
                    return _results.isEmpty ? .success(()) : _results.removeFirst()
                }
                try next.get()
            }
        }

        final class TimeZoneBox {
            var id = "Asia/Seoul"
        }

        let suiteName = "agentflow.test.push.quiet.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let repo = RecordingPushRepo()
        let timeZone = TimeZoneBox()
        let coordinator = PushRegistrationCoordinator(
            pushRepo: repo,
            defaults: defaults,
            tokenProvider: { "abcdef0123456789" },
            timeZoneProvider: { timeZone.id }
        )
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            environmentId: "env-1"
        )
        let state = ConnectionState(profiles: [profile], activeProfileId: profile.id)

        let firstExp = expectation(description: "first sync")
        coordinator.sync(
            connectionState: state,
            onRegistered: { firstExp.fulfill() },
            onUnauthorized: { XCTFail("unexpected unauthorized") },
            onFailed: { XCTFail("unexpected failure: \($0)") }
        )
        await fulfillment(of: [firstExp], timeout: 2.0)

        coordinator.sync(
            connectionState: state,
            onRegistered: { XCTFail("duplicate sync should not re-register") },
            onUnauthorized: { XCTFail("unexpected unauthorized") },
            onFailed: { XCTFail("unexpected failure: \($0)") }
        )
        await Task.yield()
        XCTAssertEqual(repo.calls().count, 1)
        XCTAssertEqual(
            repo.calls()[0].quietHours,
            QuietHoursSchedule(enabled: true, start: "22:00", end: "07:00", timezone: "Asia/Seoul")
        )

        timeZone.id = "America/New_York"
        let tzExp = expectation(description: "timezone change sync")
        coordinator.sync(
            connectionState: state,
            onRegistered: { tzExp.fulfill() },
            onUnauthorized: { XCTFail("unexpected unauthorized") },
            onFailed: { XCTFail("unexpected failure: \($0)") }
        )
        await fulfillment(of: [tzExp], timeout: 2.0)
        XCTAssertEqual(repo.calls().count, 2)
        XCTAssertEqual(repo.calls()[1].quietHours?.timezone, "America/New_York")

        defaults.set(false, forKey: DevicePreferences.quietEnabledKey)
        repo.enqueue(.failure(DomainError.networkFailure("offline")))
        let failExp = expectation(description: "failed sync")
        var recordedFailure: String?
        coordinator.sync(
            connectionState: state,
            onRegistered: { XCTFail("failed sync must not report registered") },
            onUnauthorized: { XCTFail("unexpected unauthorized") },
            onFailed: { message in
                recordedFailure = message
                failExp.fulfill()
            }
        )
        await fulfillment(of: [failExp], timeout: 2.0)
        XCTAssertEqual(recordedFailure, UserFacingCopy.errorMessageKo(DomainError.networkFailure("offline")))
        XCTAssertEqual(defaults.object(forKey: DevicePreferences.quietEnabledKey) as? Bool, false)
        XCTAssertNil(coordinator.lastSentKey)

        let retryExp = expectation(description: "retry sync")
        coordinator.sync(
            connectionState: state,
            onRegistered: { retryExp.fulfill() },
            onUnauthorized: { XCTFail("unexpected unauthorized") },
            onFailed: { XCTFail("unexpected failure: \($0)") }
        )
        await fulfillment(of: [retryExp], timeout: 2.0)
        XCTAssertEqual(repo.calls().count, 4)
        XCTAssertEqual(
            repo.calls()[3].quietHours,
            QuietHoursSchedule(enabled: false, start: "22:00", end: "07:00", timezone: "America/New_York")
        )
        XCTAssertEqual(coordinator.lastSentKey?.quietHours.enabled, false)

        coordinator.sync(
            connectionState: state,
            onRegistered: { XCTFail("duplicate retry should not re-register") },
            onUnauthorized: { XCTFail("unexpected unauthorized") },
            onFailed: { XCTFail("unexpected failure: \($0)") }
        )
        await Task.yield()
        XCTAssertEqual(repo.calls().count, 4)

        let hostB = RemoteHostProfile(
            id: "host-b",
            label: "Mac-B",
            baseURL: URL(string: "https://desk-b.ts.net")!,
            environmentId: "env-2",
            scope: .standard
        )
        var stateB = ConnectionState(profiles: [hostB], activeProfileId: hostB.id)
        stateB = ConnectionReducer().reduce(state: stateB, intent: .pairingSucceeded(hostB, attemptId: stateB.pairingAttemptId)).state
        let hostBExp = expectation(description: "host switch sync")
        coordinator.sync(
            connectionState: stateB,
            onRegistered: { hostBExp.fulfill() },
            onUnauthorized: { XCTFail("unexpected unauthorized") },
            onFailed: { XCTFail("unexpected failure: \($0)") }
        )
        await fulfillment(of: [hostBExp], timeout: 2.0)
        XCTAssertEqual(repo.calls().count, 5)
        XCTAssertEqual(coordinator.lastSentKey?.profileId, "host-b")

        stateB = ConnectionReducer().reduce(state: stateB, intent: .pairingSucceeded(hostB, attemptId: stateB.pairingAttemptId)).state
        let repairExp = expectation(description: "re-pair generation bump sync")
        coordinator.sync(
            connectionState: stateB,
            onRegistered: { repairExp.fulfill() },
            onUnauthorized: { XCTFail("unexpected unauthorized") },
            onFailed: { XCTFail("unexpected failure: \($0)") }
        )
        await fulfillment(of: [repairExp], timeout: 2.0)
        XCTAssertEqual(repo.calls().count, 6)
        XCTAssertEqual(coordinator.lastSentKey?.pairedGeneration, 2)

        coordinator.reset()
        XCTAssertNil(coordinator.lastSentKey)
        repo.enqueue(.failure(DomainError.unauthorized))
        let unauthExp = expectation(description: "401 triggers onUnauthorized and resets")
        coordinator.sync(
            connectionState: stateB,
            onRegistered: { XCTFail("401 must not register") },
            onUnauthorized: { unauthExp.fulfill() },
            onFailed: { XCTFail("401 must call onUnauthorized not onFailed: \($0)") }
        )
        await fulfillment(of: [unauthExp], timeout: 2.0)
        XCTAssertNil(coordinator.lastSentKey)
    }

    func testEvidenceImageIsShownOnlyWhenBytesMatchRecordedSha256() async throws {
        let surface = try await makeSurface()
        let bytes = Data("png-bytes".utf8)
        let sha = SHA256Hex.of(bytes)
        let item = VisualEvidenceItem(id: "art-1", kind: "moru_screenshot_jpeg", mimeType: "image/jpeg", sha256: sha, capturedAt: "t", evidenceId: "qa-1")

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/qa-evidence/qa-1/image")
            XCTAssertEqual(URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "artifactId" }?.value, "art-1")
            XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer cds_test_token")
            return (try self.response(url, headers: ["Content-Type": "image/jpeg", "X-Content-SHA256": sha]), bytes)
        }
        let loaded = try await surface.fetchEvidenceImage(item)
        XCTAssertEqual(loaded, bytes)

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, headers: ["Content-Type": "image/jpeg"]), Data("tampered".utf8))
        }
        do {
            _ = try await surface.fetchEvidenceImage(item)
            XCTFail("bytes that do not match the recorded hash must not be shown")
        } catch let error as DomainError {
            XCTAssertEqual(error, .networkFailure("이미지 해시가 기록과 달라 표시하지 않습니다."))
        }
    }

    func testHostEnvironmentReadsAfVersionWithoutToken() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let store = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: AgentFlowAPIClient(session: URLSession(configuration: config)))
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/.well-known/afdesk/environment")
            XCTAssertNil(request.value(forHTTPHeaderField: "Authorization"))
            return (try self.response(url), Data(#"{"environmentId":"env-1","serverVersion":"0.7.10","afVersion":"1.97.0"}"#.utf8))
        }
        let env = try await store.fetchHostEnvironment(baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")))
        XCTAssertEqual(env, HostEnvironment(environmentId: "env-1", serverVersion: "0.7.10", afVersion: "1.97.0"))

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            return (try self.response(url), Data(#"{"environmentId":"env-1","serverVersion":"0.7.10"}"#.utf8))
        }
        let unknown = try await store.fetchHostEnvironment(baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")))
        XCTAssertNil(unknown.afVersion)
    }

    func testBiometricKeyRegistrationPostsPublicKeyAndServerRefusalSurfaces() async throws {
        let surface = try await makeSurface()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/mobile/biometric-key")
            XCTAssertEqual(try self.jsonBody(request)["publicKey"] as? String, "a2V5")
            return (try self.response(url), Data("{}".utf8))
        }
        try await surface.registerBiometricKey(publicKey: "a2V5")

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, 409), Data(#"{"error":{"code":"biometric_key_exists","message":"key exists"}}"#.utf8))
        }
        do {
            try await surface.registerBiometricKey(publicKey: "a2V5")
            XCTFail("a second key must be refused")
        } catch let error as DomainError {
            XCTAssertEqual(error, .serverRefused(code: "biometric_key_exists", message: "key exists"))
        }
    }

    func testPairExchangeCarriesBiometricPublicKey() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let store = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: AgentFlowAPIClient(session: URLSession(configuration: config)))
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/auth/pair/exchange")
            XCTAssertEqual(try self.jsonBody(request)["biometricPublicKey"] as? String, "a2V5")
            XCTAssertEqual(try self.jsonBody(request)["env"] as? String, "env-probed")
            return (try self.response(url), Data(#"{"sessionId":"s","sessionToken":"cds_t","scope":"mobile:standard","boundHost":"desk.tail.ts.net","expiresAt":"x","hostId":"env-1","serverVersion":"0.7.10"}"#.utf8))
        }
        let payload = try PairingUriParser.parse("afdesk-pair://v1?url=https://desk.tail.ts.net&code=afp_123&env=env-1")
        let exchanged = try await store.exchangePairing(
            payload: payload,
            environmentId: "env-probed",
            deviceLabel: "iPhone",
            biometricPublicKey: "a2V5"
        )
        XCTAssertEqual(exchanged.profile.scope, .standard)
    }

    func testFetchEvidenceQueriesCanonicalQaEvidenceRoute() async throws {
        let surface = try await makeSurface()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            switch url.path {
            case "/api/af/state":
                return (try self.response(url), Data(#"{"projects":[],"runs":[]}"#.utf8))
            case "/api/snapshot":
                return (try self.response(url), Data(#"{"sessions":[]}"#.utf8))
            case "/api/qa-evidence":
                let runId = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "runId" }?.value
                XCTAssertEqual(runId, "run-qa-1")
                return (
                    try self.response(url),
                    Data(#"{"records":[{"evidenceId":"qa-1","artifacts":[{"artifactId":"art-1","kind":"screenshot","mimeType":"image/png","sha256":"abcd1234","capturedAt":"2026-11-26T00:00:00Z"}]}]}"#.utf8)
                )
            default:
                XCTFail("Unexpected endpoint called during fetchEvidence: \(url.path)")
                throw URLError(.fileDoesNotExist)
            }
        }

        let evidence = try await surface.fetchEvidence(
            project: "proj-1",
            run: "run-qa-1",
            state: .readyToMerge,
            title: "QA check",
            pullRequests: []
        )
        XCTAssertEqual(evidence.visualItems.count, 1)
        XCTAssertEqual(evidence.visualItems.first?.id, "art-1")
        XCTAssertEqual(evidence.visualItems.first?.evidenceId, "qa-1")

        let paths = MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path }
        XCTAssertTrue(paths.contains("/api/qa-evidence"))
        XCTAssertFalse(paths.contains("/api/harness-progress/qa-evidence"))
    }

    func testFetchEvidenceTreatsMissingSessionFileEvidenceAsEmptyDiffAndLoadsQaImages() async throws {
        let surface = try await makeSurface()
        var diffStatus = 409
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            switch url.path {
            case "/api/af/state":
                return (try self.response(url), Data(#"{"projects":[],"runs":[]}"#.utf8))
            case "/api/snapshot":
                return (try self.response(url), Data(#"{"sessions":[{"id":"sess-no-files","projectId":"proj-1","title":"s","status":"idle","afRun":"run-no-files","af_run":"run-no-files"}]}"#.utf8))
            case "/api/sessions/sess-no-files/diff":
                if diffStatus == 0 { throw URLError(.timedOut) }
                if diffStatus == 409 {
                    return (
                        try self.response(url, 409),
                        Data(#"{"error":{"code":"session_file_evidence_unavailable","message":"이 대화에는 저장된 파일 기록이 없습니다."}}"#.utf8)
                    )
                }
                if diffStatus == 200 {
                    return (
                        try self.response(url),
                        Data(#"{"files":[],"riskBriefing":{"schema":1,"riskTier":"human_required","hardestToUndoPaths":[{"path":"db/migrations/001.sql","category":"migration"}],"verifiedScope":[],"unverifiedScope":[],"diffIncomplete":false,"isRunDoneTruth":false}}"#.utf8)
                    )
                }
                if diffStatus == 401 {
                    return (try self.response(url, 401), Data(#"{"error":{"code":"unauthorized","message":"no"}}"#.utf8))
                }
                return (
                    try self.response(url, 500),
                    Data(#"{"error":{"code":"internal","message":"서버 오류"}}"#.utf8)
                )
            case "/api/qa-evidence":
                return (
                    try self.response(url),
                    Data(#"{"records":[{"evidenceId":"qa-2","artifacts":[{"artifactId":"art-2","kind":"screenshot","mimeType":"image/png","sha256":"efgh5678","capturedAt":"2026-11-26T00:00:00Z"}]}]}"#.utf8)
                )
            default:
                XCTFail("Unexpected endpoint called during fetchEvidence: \(url.path)")
                throw URLError(.fileDoesNotExist)
            }
        }

        let evidence = try await surface.fetchEvidence(
            project: "proj-1",
            run: "run-no-files",
            state: .readyToMerge,
            title: "No files",
            pullRequests: []
        )
        XCTAssertTrue(evidence.diffFiles.isEmpty)
        XCTAssertEqual(evidence.visualItems.count, 1)
        XCTAssertEqual(evidence.visualItems.first?.id, "art-2")

        XCTAssertNil(evidence.diffUnavailableReason)

        diffStatus = 500
        let failed = try await surface.fetchEvidence(
            project: "proj-1", run: "run-no-files", state: .readyToMerge, title: "Server error", pullRequests: []
        )
        XCTAssertEqual(failed.diffUnavailableReason, DomainError.serverRefused(code: "internal", message: "서버 오류").userFacingMessageKo)
        XCTAssertEqual(failed.visualItems.map(\.id), ["art-2"])
        XCTAssertEqual(failed.sessionId, "sess-no-files")

        diffStatus = 0
        let timedOut = try await surface.fetchEvidence(
            project: "proj-1", run: "run-no-files", state: .readyToMerge, title: "Timed out", pullRequests: []
        )
        XCTAssertEqual(timedOut.diffUnavailableReason, DomainError.transportFailure(.timedOut, "").userFacingMessageKo)
        XCTAssertEqual(timedOut.visualItems.map(\.id), ["art-2"])

        diffStatus = 200
        let briefed = try await surface.fetchEvidence(
            project: "proj-1", run: "run-no-files", state: .readyToMerge, title: "Briefed", pullRequests: []
        )
        XCTAssertNil(briefed.diffUnavailableReason)
        XCTAssertEqual(briefed.riskBriefing?.title, "머지 전에 볼 것 · 사람 확인 필요")
        XCTAssertEqual(briefed.riskBriefing.map { Array($0.lines.prefix(2)) }, ["되돌리기 어려운 파일 1개", "db/migrations/001.sql"])

        diffStatus = 401
        do {
            _ = try await surface.fetchEvidence(
                project: "proj-1", run: "run-no-files", state: .readyToMerge, title: "Signed out", pullRequests: []
            )
            XCTFail("로그인이 풀린 Diff 응답은 사유로 삼키지 않아야 합니다")
        } catch DomainError.unauthorized {}
    }

    func testFetchEvidenceShowsTheStateTheServerHasNow() async throws {
        let surface = try await makeSurface()
        for (raw, expected) in [("WORKING", CardState.working), ("needs_you", .needsYou), ("SOMETHING_NEW", .idle)] {
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let body: String
                switch url.path {
                case "/api/af/state": body = #"{"projects":[{"id":"p1","runs":[{"run":"r1","card_state":"\#(raw)"}]}]}"#
                case "/api/snapshot": body = #"{"sessions":[]}"#
                default: body = #"{"records":[]}"#
                }
                return (try self.response(url), Data(body.utf8))
            }
            let evidence = try await surface.fetchEvidence(
                project: "p1", run: "r1", state: .readyToMerge, title: "t", pullRequests: []
            )
            XCTAssertEqual(evidence.cardState, expected, raw)
        }
    }

    func testFetchProjectsDecodesRegisteredProjectsAndNonArchivedSessionsWithoutAfRuns() async throws {
        let (repo, _) = try await makeRepository()

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/snapshot")
            let json = #"""
            {
              "projects": [
                {
                  "id": "proj-desk",
                  "name": "agentflow-desk",
                  "path": "/Users/dev/agentflow-desk",
                  "defaultProvider": "claude",
                  "archivedAt": null
                },
                {
                  "id": "proj-trading",
                  "name": "ai_bot_trading",
                  "path": "/Users/dev/ai_bot_trading",
                  "archivedAt": null
                },
                {
                  "id": "proj-old",
                  "name": "archived-proj",
                  "path": "/Users/dev/archived",
                  "archivedAt": "2026-11-29T00:00:00Z"
                }
              ],
              "sessions": [
                {
                  "id": "sess-older",
                  "projectId": "proj-desk",
                  "title": "초기 대화",
                  "status": "idle",
                  "role": "agent",
                  "provider": "claude",
                  "updatedAt": "2026-11-30T01:00:00Z",
                  "archivedAt": null
                },
                {
                  "id": "sess-latest",
                  "projectId": "proj-desk",
                  "title": "하잉",
                  "status": "running",
                  "role": "pm",
                  "provider": "codex",
                  "model": "gpt-5",
                  "updatedAt": "2026-11-30T02:45:00Z",
                  "archivedAt": null
                },
                {
                  "id": "sess-archived",
                  "projectId": "proj-desk",
                  "title": "보관된 대화",
                  "status": "idle",
                  "updatedAt": "2026-11-30T02:49:00Z",
                  "archivedAt": "2026-11-30T02:49:30Z"
                },
                {
                  "id": "sess-side-chat",
                  "projectId": "proj-desk",
                  "title": "곁가지 질문",
                  "status": "idle",
                  "role": "agent",
                  "provider": "codex",
                  "updatedAt": "2026-11-30T02:50:00Z",
                  "archivedAt": null,
                  "forkedFrom": { "sessionId": "sess-latest", "kind": "side_chat" }
                }
              ]
            }
            """#
            return (try self.response(url), Data(json.utf8))
        }

        let projects = try await repo.fetchProjects()
        XCTAssertEqual(projects.map(\.name), ["agentflow-desk", "ai_bot_trading"])
        XCTAssertEqual(projects[0].activeSessions, 2)
        XCTAssertEqual(projects[0].cardState, .idle)
        XCTAssertEqual(projects[0].sessions.map(\.title), ["하잉", "초기 대화"])
        XCTAssertEqual(projects[0].sessions[0].statusLabelKo, "실행 중")
        XCTAssertEqual(projects[0].sessions[0].statusTone, .running)
        XCTAssertNil(projects[0].sessions[0].linkedCardState)
        XCTAssertEqual(projects[0].sessions[0].provider, "codex")
        XCTAssertEqual(projects[0].sessions[1].statusLabelKo, "대기")
        XCTAssertEqual(projects[0].sessions[1].statusTone, .idle)
        XCTAssertNil(projects[0].sessions[1].linkedCardState)
        XCTAssertTrue(projects[1].sessions.isEmpty)
        XCTAssertEqual(projects[1].cardState, .idle)
    }

    func testFetchSessionDetailAndSendSessionMessageWithReadonlyGuard() async throws {
        let (repo, profileStore) = try await makeRepository()

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/sessions/sess-1", request.httpMethod == "GET" {
                let json = #"""
                {
                  "session": {
                    "id": "sess-1",
                    "projectId": "proj-desk",
                    "title": "하잉",
                    "status": "idle",
                    "provider": "claude",
                    "model": "claude-sonnet-4"
                  },
                  "items": [
                    {
                      "sessionId": "sess-1",
                      "turnId": "t1",
                      "position": 1,
                      "item": { "id": "i1", "kind": "user_message", "input": { "text": "하잉" } },
                      "createdAt": "2026-11-30T02:40:00Z"
                    },
                    {
                      "sessionId": "sess-1",
                      "turnId": "t1",
                      "position": 2,
                      "item": { "id": "i2", "kind": "tool_call", "text": "skip" }
                    },
                    {
                      "sessionId": "sess-1",
                      "turnId": "t1",
                      "position": 3,
                      "item": { "id": "i3", "kind": "assistant_message", "text": "안녕하세요!" },
                      "createdAt": "2026-11-30T02:40:05Z"
                    },
                    {
                      "sessionId": "sess-1",
                      "turnId": "t2",
                      "position": 4,
                      "item": { "id": "i4", "kind": "error", "error": { "message": "시간 초과" } }
                    }
                  ]
                }
                """#
                return (try self.response(url), Data(json.utf8))
            }
            if url.path == "/api/sessions/sess-1/messages", request.httpMethod == "POST" {
                let decoded = try self.jsonBody(request)
                let input = try XCTUnwrap(decoded["input"] as? [String: Any])
                XCTAssertEqual(input["text"] as? String, "이어서 진행해줘")
                XCTAssertEqual(decoded["whenBusy"] as? String, "queue")
                let clientMessageId = decoded["clientMessageId"] as? String
                XCTAssertFalse((clientMessageId ?? "").isEmpty)
                XCTAssertLessThanOrEqual((clientMessageId ?? "").utf8.count, 256)
                return (try self.response(url), Data(#"{"ok":true,"status":"running"}"#.utf8))
            }
            XCTFail("Unexpected endpoint \(request.httpMethod ?? "") \(url.path)")
            throw URLError(.badURL)
        }

        let detail = try await repo.fetchSessionDetail(sessionId: "sess-1")
        XCTAssertEqual(detail.session.title, "하잉")
        XCTAssertEqual(detail.messages.count, 3)
        XCTAssertEqual(detail.messages[0].role, .user)
        XCTAssertEqual(detail.messages[0].content, "하잉")
        XCTAssertEqual(detail.messages[1].role, .assistant)
        XCTAssertEqual(detail.messages[1].content, "안녕하세요!")
        XCTAssertEqual(detail.messages[2].role, .system)
        XCTAssertTrue(detail.messages[2].isError)

        let status = try await repo.sendSessionMessage(sessionId: "sess-1", text: "  이어서 진행해줘  ")
        XCTAssertEqual(status, "running")

        let roProfile = RemoteHostProfile(
            id: "https://ro.tail.ts.net",
            label: "RO Desk",
            baseURL: try XCTUnwrap(URL(string: "https://ro.tail.ts.net")),
            scope: .readonly
        )
        try await profileStore.saveProfile(roProfile, bearerToken: "cds_ro")
        _ = try await profileStore.selectProfile(id: roProfile.id)
        do {
            _ = try await repo.sendSessionMessage(sessionId: "sess-1", text: "blocked")
            XCTFail("Expected readonly refusal")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
    }

    func testQueuedMessagesSideChatPmForwardAndReadonlyGuards() async throws {
        let (repo, profileStore) = try await makeRepository()

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if request.httpMethod == "GET", url.path == "/api/sessions/sess-1" {
                let json = #"""
                {
                  "session": { "id": "sess-1", "projectId": "proj-1", "title": "작업", "status": "running", "role": "agent" },
                  "turns": [
                    { "id": "t-done", "status": "completed", "kind": "messages" },
                    { "id": "t-queued", "status": "queued", "kind": "messages" }
                  ],
                  "items": [
                    { "turnId": "t-done", "position": 0, "item": { "id": "m-1", "kind": "user_message", "input": { "text": "첫 요청" } } },
                    { "turnId": "t-queued", "position": 1, "item": { "id": "m-2", "kind": "user_message", "input": { "text": "대기 중" } } },
                    { "turnId": "t-done", "position": 2, "item": { "id": "m-3", "kind": "user_message", "status": "cancelled", "input": { "text": "" } } }
                  ],
                  "queuedMessages": [
                    { "id": "turn-t-queued", "sessionId": "sess-1", "input": { "text": "대기 중" }, "sender": "user", "createdAt": "2026-11-30T02:51:00Z" }
                  ]
                }
                """#
                return (try self.response(url), Data(json.utf8))
            }
            if request.httpMethod == "DELETE", url.path == "/api/sessions/sess-1/queue/turn-t-queued" {
                return (try self.response(url), Data(#"{"ok":true,"messages":[]}"#.utf8))
            }
            if request.httpMethod == "POST", url.path == "/api/sessions/sess-1/queue/turn-t-queued/send-now" {
                return (try self.response(url), Data(#"{"ok":true,"status":"steered","messages":[]}"#.utf8))
            }
            if request.httpMethod == "POST", url.path == "/api/sessions/sess-1/side-chat" {
                return (try self.response(url), Data(#"{"sessionId":"sess-sc","session":{"id":"sess-sc","projectId":"proj-1","title":"곁가지","status":"idle","forkedFrom":{"sessionId":"sess-1","kind":"side_chat"}}}"#.utf8))
            }
            if request.httpMethod == "POST", url.path == "/api/orchestration/projects/proj-1/pm/messages" {
                return (try self.response(url), Data(#"{"status":"queued"}"#.utf8))
            }
            throw URLError(.badURL)
        }

        let detail = try await repo.fetchSessionDetail(sessionId: "sess-1")
        XCTAssertEqual(detail.messages.map(\.id), ["m-1", "m-2"])
        XCTAssertEqual(detail.messages.map(\.turnState), [.sent, .queued])
        XCTAssertEqual(detail.queuedMessages.map(\.id), ["turn-t-queued"])
        XCTAssertEqual(detail.queuedMessages.first?.text, "대기 중")

        let afterDelete = try await repo.deleteQueuedMessage(sessionId: "sess-1", messageId: "turn-t-queued")
        XCTAssertEqual(afterDelete, [])
        let afterSendNow = try await repo.sendQueuedMessageNow(sessionId: "sess-1", messageId: "turn-t-queued")
        XCTAssertEqual(afterSendNow, [])
        let sideChat = try await repo.createSideChat(sessionId: "sess-1", turnId: "t-done", question: "왜 이 방식인가요?")
        XCTAssertEqual(sideChat.id, "sess-sc")
        XCTAssertTrue(sideChat.isSideChat)
        let pmStatus = try await repo.sendProjectPmMessage(projectId: "proj-1", text: "요약 전달")
        XCTAssertEqual(pmStatus, "queued")

        let roProfile = RemoteHostProfile(
            id: "https://ro-q.tail.ts.net",
            label: "RO Desk",
            baseURL: try XCTUnwrap(URL(string: "https://ro-q.tail.ts.net")),
            scope: .readonly
        )
        try await profileStore.saveProfile(roProfile, bearerToken: "cds_ro")
        _ = try await profileStore.selectProfile(id: roProfile.id)
        for action in [
            { () async throws in _ = try await repo.deleteQueuedMessage(sessionId: "sess-1", messageId: "turn-t-queued") },
            { () async throws in _ = try await repo.sendQueuedMessageNow(sessionId: "sess-1", messageId: "turn-t-queued") },
            { () async throws in _ = try await repo.createSideChat(sessionId: "sess-1", turnId: nil, question: "질문") },
            { () async throws in _ = try await repo.sendProjectPmMessage(projectId: "proj-1", text: "전달") }
        ] {
            do {
                try await action()
                XCTFail("Expected readonly refusal")
            } catch let DomainError.serverRefused(code, _) {
                XCTAssertEqual(code, "mobile_readonly")
            }
        }
    }

    func testFetchSessionDetailValidatesStoredBlocksFromTheResponseText() async throws {
        let (repo, _) = try await makeRepository()
        let models = [
            (#"{"K":1}"#, "form"),
            (#"{"K":1,"\u212a":2}"#, "a2ui_rejected:invalid_surface"),
            (#"{"\u212a":2,"K":1}"#, "a2ui_rejected:invalid_surface"),
            (#"{"\u00e9":1,"e\u0301":2}"#, "a2ui_rejected:invalid_surface"),
            (#"{"e\u0301":2,"\u00e9":1}"#, "a2ui_rejected:invalid_surface"),
            (#"{"n":9007199254740993}"#, "a2ui_rejected:invalid_surface")
        ]
        let deep = String(repeating: "[", count: 130) + String(repeating: "]", count: 130)
        for (model, expectedKind) in models {
            let nodes = #"""
            [{"id":"root","component":"Card","child":"col"},{"id":"col","component":"Column","children":["topic"]},
             {"id":"topic","component":"TextField","label":"안건","value":"전시"}]
            """#
            let json = #"""
            {"session":{"id":"sess-raw","projectId":"p1","title":"기록","status":"idle"},"items":[
              {"sessionId":"sess-raw","turnId":"t1","position":2,"item":{"id":"m2","kind":"assistant_message","text":"카드","genuiBlocks":[
                {"blockId":"m2:0","fenceIndex":0,"block":{"surfaceId":"express-0","root":"root","components":\#(nodes),"dataModel":\#(model)}}]}},
              {"sessionId":"sess-raw","turnId":"t1","position":1,"item":{"id":"m1","kind":"assistant_message","text":"앞글","metadata":\#(deep)}}
            ]}
            """#
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                XCTAssertEqual(url.path, "/api/sessions/sess-raw")
                return (try self.response(url), Data(json.utf8))
            }

            let detail = try await repo.fetchSessionDetail(sessionId: "sess-raw")
            XCTAssertEqual(detail.messages.map(\.id), ["m1", "m2"], model)
            XCTAssertNil(detail.messages[0].genuiBlocksJson, model)
            let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: detail.messages[1].genuiBlocksJson, agentName: "봇")
            XCTAssertEqual(core.map(\.block.rawKind), [expectedKind], model)
            XCTAssertEqual(core.map(\.block.id), ["m2:0"], model)
        }
    }

    func testOneBrokenStoredBlockDoesNotHideTheSession() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let client = repo.workspace(for: try XCTUnwrap(current))
        let tooDeep = String(repeating: "[", count: 600) + String(repeating: "]", count: 600)
        func entry(_ id: String, _ index: Int, _ note: String) -> String {
            #"{"blockId":"\#(id)","fenceIndex":\#(index),"block":{"kind":"choice_list","title":"고르기","note":\#(note),"options":[{"id":"a","title":"A"}]}}"#
        }
        for note in ["01", #""\ud83d""#, tooDeep, "1e400", "oops"] {
            let blocks = [entry("m2:0", 0, "1"), entry("m2:1", 1, note), entry("m2:2", 2, "2")].joined(separator: ",")
            let json = #"""
            {"session":{"id":"sess-raw","projectId":"p1","title":"기록","status":"idle"},"items":[
              {"sessionId":"sess-raw","turnId":"t1","position":1,"item":{"id":"m1","kind":"user_message","text":"질문"}},
              {"sessionId":"sess-raw","turnId":"t1","position":2,"item":{"id":"m2","kind":"assistant_message","text":"카드","genuiBlocks":[\#(blocks)]}},
              {"sessionId":"sess-raw","turnId":"t1","position":3,"item":{"id":"m3","kind":"assistant_message","text":"뒷글","genuiBlocks":[\#(entry("m3:0", 0, "3"))]}}
            ]}
            """#
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let body = url.path.hasSuffix("/git/status")
                    ? #"{"branch":"main","ahead":0,"behind":0,"clean":true,"truncated":false}"#
                    : json
                return (try self.response(url), Data(body.utf8))
            }
            let detail = try await repo.fetchSessionDetail(sessionId: "sess-raw")
            XCTAssertEqual(detail.messages.map(\.content), ["질문", "카드", "뒷글"], note)
            let core = detail.messages.map {
                GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: $0.genuiBlocksJson, agentName: "봇").map(\.block)
            }
            XCTAssertEqual(core.map { $0.map(\.id) }, [[], ["m2:0", "m2:1", "m2:2"], ["m3:0"]], note)
            XCTAssertEqual(
                core.map { $0.map(\.rawKind) },
                [[], ["choice_list", "a2ui_rejected:invalid_surface", "choice_list"], ["choice_list"]], note
            )
            XCTAssertEqual(core.flatMap { $0 }.filter { $0.id == "m2:1" }.flatMap(\.options).count, 0, note)

            let session = ProjectSessionSummary(id: "sess-raw", projectId: "p1", title: "기록", status: "idle")
            let inspection = try await client.projectInspection(projectID: "p1", session: session)
            XCTAssertEqual(inspection.branch, "main", note)
        }
    }

    func testOversizedStoredEntryDoesNotHideTheSession() async throws {
        let (repo, _) = try await makeRepository()
        let wide = "[" + Array(repeating: "0", count: 32_999).joined(separator: ",") + "]"
        func entry(_ index: Int, _ fields: String) -> String {
            #"{"blockId":"m1:\#(index)","fenceIndex":\#(index),\#(fields)"block":{"kind":"choice_list","title":"고르기","options":[{"id":"a","title":"A"}]}}"#
        }
        let blocks = [
            entry(0, ""), entry(1, #""x":\#(wide),"y":\#(wide),"#), entry(2, #""botId":"a b","#), entry(3, #""botId":"bot-K","#)
        ].joined(separator: ",")
        let json = #"""
        {"session":{"id":"sess-raw","projectId":"p1","title":"기록","status":"idle"},"items":[
          {"sessionId":"sess-raw","turnId":"t1","position":1,"item":{"id":"m1","kind":"assistant_message","text":"카드","genuiBlocks":[\#(blocks)]}},
          {"sessionId":"sess-raw","turnId":"t1","position":2,"item":{"id":"m2","kind":"assistant_message","text":"뒷글"}}
        ]}
        """#
        MockDeskURLProtocol.configure { request in
            (try self.response(XCTUnwrap(request.url)), Data(json.utf8))
        }
        let detail = try await repo.fetchSessionDetail(sessionId: "sess-raw")
        XCTAssertEqual(detail.messages.map(\.content), ["카드", "뒷글"])
        let core = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: detail.messages.first?.genuiBlocksJson, agentName: "봇")
        XCTAssertEqual(core.map(\.block.id), ["m1:0", "m1:1", "m1:2", "m1:3"])
        XCTAssertEqual(
            core.map(\.block.rawKind),
            ["choice_list", "a2ui_rejected:invalid_surface", "a2ui_rejected:invalid_surface", "choice_list"]
        )
    }

    func testProjectSessionsNeutralStatusesLinkedAfCardStateAndAttachmentOnlyMessages() async throws {
        let (repo, _) = try await makeRepository()

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/snapshot", request.httpMethod == "GET" {
                let json = #"""
                {
                  "projects": [
                    { "id": "proj-1", "name": "agentflow-desk", "path": "/repo" }
                  ],
                  "sessions": [
                    { "id": "s-done", "projectId": "proj-1", "title": "완료 대화", "status": "completed", "updatedAt": "2026-11-30T04:00:00Z" },
                    { "id": "s-stop", "projectId": "proj-1", "title": "중단 대화", "status": "stopped", "updatedAt": "2026-11-30T03:00:00Z" },
                    { "id": "s-fail", "projectId": "proj-1", "title": "오류 대화", "status": "failed", "updatedAt": "2026-11-30T02:00:00Z" },
                    { "id": "s-linked", "projectId": "proj-1", "title": "연결 대화", "status": "completed", "afRun": "run_42", "updatedAt": "2026-11-30T01:00:00Z" }
                  ],
                  "af": {
                    "projects": [
                      {
                        "id": "proj-1",
                        "runs": [
                          { "run": "run_42", "project": "proj-1", "card_state": "PR_OPEN" }
                        ]
                      }
                    ]
                  }
                }
                """#
                return (try self.response(url), Data(json.utf8))
            }
            if url.path == "/api/sessions/sess-att", request.httpMethod == "GET" {
                let json = #"""
                {
                  "session": { "id": "sess-att", "projectId": "proj-1", "title": "첨부", "status": "idle" },
                  "items": [
                    {
                      "sessionId": "sess-att",
                      "turnId": "t1",
                      "position": 1,
                      "item": {
                        "id": "m1",
                        "kind": "user_message",
                        "input": { "text": "", "attachments": [{ "name": "trace.log", "kind": "file" }] }
                      }
                    },
                    {
                      "sessionId": "sess-att",
                      "turnId": "t1",
                      "position": 2,
                      "item": {
                        "id": "m2",
                        "kind": "user_message",
                        "input": { "text": "   ", "attachments": [{}, {}] }
                      }
                    },
                    {
                      "sessionId": "sess-att",
                      "turnId": "t1",
                      "position": 3,
                      "item": {
                        "id": "m3",
                        "kind": "user_message",
                        "input": { "text": "확인해줘", "attachments": [{ "path": "/tmp/logs/crash.txt" }] }
                      }
                    },
                    {
                      "sessionId": "sess-att",
                      "turnId": "t1",
                      "position": 4,
                      "item": {
                        "id": "m4",
                        "kind": "assistant_message",
                        "text": "",
                        "attachments": [{ "filename": "patch.diff" }]
                      }
                    },
                    {
                      "sessionId": "sess-att",
                      "turnId": "t1",
                      "position": 5,
                      "item": {
                        "id": "m5",
                        "kind": "user_message",
                        "input": { "text": "  ", "attachments": [] }
                      }
                    }
                  ]
                }
                """#
                return (try self.response(url), Data(json.utf8))
            }
            XCTFail("Unexpected endpoint \(request.httpMethod ?? "") \(url.path)")
            throw URLError(.badURL)
        }

        let projects = try await repo.fetchProjects()
        let sessions = Dictionary(uniqueKeysWithValues: projects[0].sessions.map { ($0.id, $0) })
        XCTAssertEqual(sessions["s-done"]?.statusLabelKo, "완료")
        XCTAssertEqual(sessions["s-done"]?.statusTone, .done)
        XCTAssertNil(sessions["s-done"]?.linkedCardState)

        XCTAssertEqual(sessions["s-stop"]?.statusLabelKo, "중단")
        XCTAssertEqual(sessions["s-stop"]?.statusTone, .idle)
        XCTAssertNil(sessions["s-stop"]?.linkedCardState)

        XCTAssertEqual(sessions["s-fail"]?.statusLabelKo, "오류")
        XCTAssertEqual(sessions["s-fail"]?.statusTone, .failed)
        XCTAssertNil(sessions["s-fail"]?.linkedCardState)

        XCTAssertEqual(sessions["s-linked"]?.statusLabelKo, "완료")
        XCTAssertEqual(sessions["s-linked"]?.linkedCardState, .prOpen)

        let detail = try await repo.fetchSessionDetail(sessionId: "sess-att")
        XCTAssertEqual(detail.messages.count, 4)
        XCTAssertEqual(detail.messages[0].content, "첨부 파일: trace.log")
        XCTAssertEqual(detail.messages[1].content, "첨부 파일 2개")
        XCTAssertEqual(detail.messages[2].content, "확인해줘\n\n첨부 파일: crash.txt")
        XCTAssertEqual(detail.messages[3].role, .assistant)
        XCTAssertEqual(detail.messages[3].content, "첨부 파일: patch.diff")
    }

    func testFetchSessionDetailResolvesLiveCardStateAndDeduplicatesNeedsYouCount() async throws {
        let (repo, _) = try await makeRepository()

        var snapshotCardState = "WORKING"
        var failSnapshot = false
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == "/api/snapshot", request.httpMethod == "GET" {
                if failSnapshot {
                    throw URLError(.cannotConnectToHost)
                }
                let json = """
                {
                  "projects": [
                    { "id": "proj-1", "name": "agentflow-desk", "path": "/repo" }
                  ],
                  "sessions": [
                    { "id": "sess-af", "projectId": "proj-1", "title": "런 대화", "status": "running", "afRun": "run_42" }
                  ],
                  "af": {
                    "projects": [
                      {
                        "id": "proj-1",
                        "runs": [
                          { "run": "run_42", "project": "proj-1", "card_state": "\(snapshotCardState)" },
                          { "run": "run_dup", "project": "proj-1", "card_state": "NEEDS_YOU" }
                        ]
                      }
                    ],
                    "runs": [
                      { "run": "run_dup", "project": "proj-1", "card_state": "NEEDS_YOU" }
                    ]
                  }
                }
                """
                return (try self.response(url), Data(json.utf8))
            }
            if url.path == "/api/sessions/sess-af", request.httpMethod == "GET" {
                let json = """
                {
                  "session": { "id": "sess-af", "projectId": "proj-1", "title": "런 대화", "status": "running", "afRun": "run_42" },
                  "items": []
                }
                """
                return (try self.response(url), Data(json.utf8))
            }
            XCTFail("Unexpected endpoint \(request.httpMethod ?? "") \(url.path)")
            throw URLError(.badURL)
        }

        let projects = try await repo.fetchProjects()
        XCTAssertEqual(projects.count, 1)
        XCTAssertEqual(projects[0].needsYouCount, 1)

        let workingDetail = try await repo.fetchSessionDetail(sessionId: "sess-af")
        XCTAssertTrue(workingDetail.hasResolvedCardState)
        XCTAssertEqual(workingDetail.session.linkedCardState, .working)

        snapshotCardState = "PR_OPEN"
        let prOpenDetail = try await repo.fetchSessionDetail(sessionId: "sess-af")
        XCTAssertTrue(prOpenDetail.hasResolvedCardState)
        XCTAssertEqual(prOpenDetail.session.linkedCardState, .prOpen)

        failSnapshot = true
        let fallbackDetail = try await repo.fetchSessionDetail(sessionId: "sess-af")
        XCTAssertFalse(fallbackDetail.hasResolvedCardState)
        XCTAssertNil(fallbackDetail.session.linkedCardState)
    }
}

extension LiveRepositoryContractTests {
    private static let environmentPath = "/.well-known/afdesk/environment"
    private static let exchangePath = "/api/auth/pair/exchange"
    private static let exchangeOkJson = #"{"sessionId":"s","sessionToken":"cds_granted","scope":"mobile:readonly","boundHost":"desk.tail.ts.net","expiresAt":"x","hostId":"env-real","serverVersion":"0.7.10"}"#

    private func makePairingUseCase(now: Date = Date()) -> (PairRemoteHostUseCase, RemoteProfileStore) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let store = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: AgentFlowAPIClient(session: URLSession(configuration: config)))
        return (PairRemoteHostUseCase(repository: store, now: { now }), store)
    }

    private func recordedPaths() -> [String] {
        MockDeskURLProtocol.recordedRequests().compactMap { $0.url?.path }
    }

    private func pairingError(
        _ useCase: PairRemoteHostUseCase,
        uri: String,
        file: StaticString = #filePath,
        line: UInt = #line
    ) async -> PairingError? {
        do {
            _ = try await useCase.execute(rawURI: uri, deviceLabel: "iPhone")
            XCTFail("pairing should have failed", file: file, line: line)
            return nil
        } catch let error as PairingError {
            return error
        } catch {
            XCTFail("expected PairingError, got \(error)", file: file, line: line)
            return nil
        }
    }

    func testManualExchangeCodeReadsHostEnvironmentAndStoresServerGrantedScope() async throws {
        let (useCase, store) = makePairingUseCase()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            switch url.path {
            case Self.environmentPath:
                XCTAssertNil(request.value(forHTTPHeaderField: "Authorization"))
                return (try self.response(url), Data(#"{"environmentId":"env-real","serverVersion":"0.7.10"}"#.utf8))
            case Self.exchangePath:
                let body = try self.jsonBody(request)
                XCTAssertEqual(body["env"] as? String, "env-real")
                XCTAssertEqual(body["code"] as? String, "afp_manual_1")
                XCTAssertNil(body["scope"])
                return (try self.response(url), Data(Self.exchangeOkJson.utf8))
            default:
                XCTFail("unexpected path \(url.path)")
                throw URLError(.badURL)
            }
        }
        let uri = try PairingUriParser.buildManualPairingURI(host: "https://desk.tail.ts.net", credential: "afp_manual_1")
        let profile = try await useCase.execute(rawURI: uri, deviceLabel: "iPhone")

        XCTAssertEqual(recordedPaths(), [Self.environmentPath, Self.exchangePath])
        XCTAssertEqual(profile.scope, .readonly)
        XCTAssertEqual(profile.environmentId, "env-real")
        let token = await store.bearerToken(for: profile.id)
        XCTAssertEqual(token, "cds_granted")
        XCTAssertNotEqual(token, "afp_manual_1", "the exchange code is never stored as a session token")
    }

    func testQrWithoutEnvironmentUsesProbedEnvironmentAndDefaultIsNeverSent() async throws {
        let (useCase, _) = makePairingUseCase()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == Self.environmentPath {
                return (try self.response(url), Data(#"{"environmentId":"env-real"}"#.utf8))
            }
            let env = try self.jsonBody(request)["env"] as? String
            XCTAssertEqual(env, "env-real")
            XCTAssertNotEqual(env, "default")
            return (try self.response(url), Data(Self.exchangeOkJson.utf8))
        }
        _ = try await useCase.execute(
            rawURI: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_qr_1",
            deviceLabel: "iPhone"
        )
        XCTAssertEqual(recordedPaths(), [Self.environmentPath, Self.exchangePath])
    }

    func testMatchingQrAndHostEnvironmentSucceeds() async throws {
        let (useCase, _) = makePairingUseCase()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == Self.environmentPath {
                return (try self.response(url), Data(#"{"environmentId":"env-real"}"#.utf8))
            }
            let env = try self.jsonBody(request)["env"] as? String
            XCTAssertEqual(env, "env-real")
            return (try self.response(url), Data(Self.exchangeOkJson.utf8))
        }
        _ = try await useCase.execute(
            rawURI: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_qr_1&env=env-real",
            deviceLabel: "iPhone"
        )
        XCTAssertEqual(recordedPaths(), [Self.environmentPath, Self.exchangePath])
    }

    func testMismatchedQrAndHostEnvironmentAbortsBeforeExchangePost() async throws {
        let (useCase, _) = makePairingUseCase()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == Self.environmentPath {
                return (try self.response(url), Data(#"{"environmentId":"env-other-mac"}"#.utf8))
            }
            XCTFail("exchange POST must not fire when environment IDs disagree")
            throw URLError(.badURL)
        }
        let failure = await pairingError(
            useCase,
            uri: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_qr_mismatch&env=env-from-qr"
        )
        XCTAssertEqual(failure, PairingError(reason: .environmentMismatch, exchangeSent: false))
        XCTAssertEqual(failure?.canRetrySameQr, false)
        XCTAssertEqual(recordedPaths(), [Self.environmentPath])
    }

    func testProbeHttp404AfterMismatchSendsZeroExchangePosts() async throws {
        let (useCase, _) = makePairingUseCase()
        var callCount = 0
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == Self.environmentPath {
                callCount += 1
                if callCount == 1 {
                    return (try self.response(url), Data(#"{"environmentId":"env-other-mac"}"#.utf8))
                }
                return (try self.response(url, 404), Data())
            }
            XCTFail("exchange POST must not fire when environment probe fails")
            throw URLError(.badURL)
        }
        let uri = "agentflow://pair?host=https://desk.tail.ts.net&code=afp_qr_404&env=env-from-qr"
        let firstFailure = await pairingError(useCase, uri: uri)
        XCTAssertEqual(firstFailure, PairingError(reason: .environmentMismatch, exchangeSent: false))

        let secondFailure = await pairingError(useCase, uri: uri)
        XCTAssertEqual(secondFailure, PairingError(reason: .other("HTTP 404"), exchangeSent: false))
        XCTAssertEqual(recordedPaths(), [Self.environmentPath, Self.environmentPath])
    }

    func testDnsFailureIsHostNotFoundBeforeAnyExchangeAndSafeToRetry() async throws {
        let (useCase, _) = makePairingUseCase()
        MockDeskURLProtocol.configure { _ in throw URLError(.cannotFindHost) }
        let failure = await pairingError(useCase, uri: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_dns_1&env=env-1")

        XCTAssertEqual(failure, PairingError(reason: .hostNotFound, exchangeSent: false))
        XCTAssertEqual(failure?.canRetrySameQr, true)
        XCTAssertEqual(recordedPaths(), [Self.environmentPath], "the exchange code never left the phone")
    }

    func testInvalidPairCode401KeepsServerCodeAndIsCodeRejected() async throws {
        let (useCase, _) = makePairingUseCase()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == Self.environmentPath {
                return (try self.response(url), Data(#"{"environmentId":"env-1"}"#.utf8))
            }
            return (try self.response(url, 401), Data(#"{"error":{"code":"invalid_pair_code","message":"Invalid or expired pairing code."}}"#.utf8))
        }
        let failure = await pairingError(useCase, uri: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_used_1&env=env-1")

        XCTAssertEqual(failure, PairingError(reason: .codeRejected, exchangeSent: true))
        XCTAssertEqual(failure?.canRetrySameQr, false)
    }

    func testDroppedExchangeResponseIsResponseLostAndNotRetryable() async throws {
        let (useCase, _) = makePairingUseCase()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == Self.environmentPath {
                return (try self.response(url), Data(#"{"environmentId":"env-1"}"#.utf8))
            }
            throw URLError(.timedOut)
        }
        let failure = await pairingError(useCase, uri: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_drop_1&env=env-1")

        XCTAssertEqual(failure, PairingError(reason: .responseLost, exchangeSent: true))
        XCTAssertEqual(failure?.canRetrySameQr, false)
    }

    func testExchangeThatNeverConnectedStaysRetryable() async throws {
        let (useCase, _) = makePairingUseCase()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == Self.environmentPath {
                return (try self.response(url), Data(#"{"environmentId":"env-1"}"#.utf8))
            }
            throw URLError(.cannotConnectToHost)
        }
        let failure = await pairingError(useCase, uri: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_refused_1&env=env-1")

        XCTAssertEqual(failure, PairingError(reason: .hostUnreachable, exchangeSent: false))
        XCTAssertEqual(failure?.canRetrySameQr, true)
    }

    func testExpiredQrFailsLocallyWithoutTouchingTheNetwork() async throws {
        let (useCase, _) = makePairingUseCase(now: Date(timeIntervalSince1970: 1_893_456_001))
        MockDeskURLProtocol.configure { request in
            XCTFail("no request may be sent for an expired QR: \(request.url?.path ?? "")")
            throw URLError(.badURL)
        }
        let failure = await pairingError(
            useCase,
            uri: "agentflow://pair?host=https://desk.tail.ts.net&code=afp_old_1&env=env-1&expiresAt=1893456000000"
        )

        XCTAssertEqual(failure, PairingError(reason: .ticketExpired, exchangeSent: false))
        XCTAssertTrue(recordedPaths().isEmpty)
    }

    func testSessionAuth401StillMeansUnauthorized() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let client = AgentFlowAPIClient(session: URLSession(configuration: config))
        for body in [#"{"error":{"code":"unauthorized","message":"Missing or invalid token"}}"#, ""] {
            MockDeskURLProtocol.configure { request in
                (try self.response(try XCTUnwrap(request.url), 401), Data(body.utf8))
            }
            do {
                let _: ServerHealth = try await client.get(baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), path: "/api/health")
                XCTFail("401 must throw")
            } catch let error as DomainError {
                XCTAssertEqual(error, .unauthorized)
            }
        }
    }

    func testTransportErrorsKeepTheirKind() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let client = AgentFlowAPIClient(session: URLSession(configuration: config))
        let cases: [(URLError.Code, TransportFailureKind)] = [
            (.cannotFindHost, .hostNotFound),
            (.dnsLookupFailed, .hostNotFound),
            (.cannotConnectToHost, .hostUnreachable),
            (.secureConnectionFailed, .tlsFailed),
            (.serverCertificateUntrusted, .tlsFailed),
            (.timedOut, .timedOut),
            (.networkConnectionLost, .connectionLost)
        ]
        for (code, kind) in cases {
            MockDeskURLProtocol.configure { _ in throw URLError(code) }
            do {
                let _: ServerHealth = try await client.get(baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), path: "/api/health")
                XCTFail("\(code) must throw")
            } catch let DomainError.transportFailure(actual, _) {
                XCTAssertEqual(actual, kind, "\(code)")
            }
        }
    }

    func testAbortedShouldCommitLeavesStoreProfilesTokensAndActiveHostUnchanged() async throws {
        let tokenStore = InMemoryTokenStore()
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [MockDeskURLProtocol.self]
        let repo = RemoteProfileStore(tokenStore: tokenStore, apiClient: AgentFlowAPIClient(session: URLSession(configuration: config)))
        let existing = RemoteHostProfile(
            id: "https://existing.tail.ts.net",
            label: "Existing",
            baseURL: try XCTUnwrap(URL(string: "https://existing.tail.ts.net")),
            environmentId: "env-existing"
        )
        try await repo.saveProfile(existing, bearerToken: "cds_existing")
        _ = try await repo.selectProfile(id: existing.id)
        let initialProfiles = await repo.loadProfiles()

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if url.path == Self.environmentPath {
                return (try self.response(url), Data(#"{"environmentId":"env-qr"}"#.utf8))
            }
            return (try self.response(url), Data(Self.exchangeOkJson.utf8))
        }
        let useCase = PairRemoteHostUseCase(repository: repo)
        do {
            _ = try await useCase.execute(
                rawURI: "agentflow://pair?host=https://superseded.tail.ts.net&code=afp_late_1&env=env-qr",
                deviceLabel: "iPhone",
                shouldCommit: { false }
            )
            XCTFail("superseded commit should abort")
        } catch is CancellationError {}

        let profiles = await repo.loadProfiles()
        let active = await repo.activeProfile()
        let replacedToken = tokenStore.loadToken(forKey: "token.https://superseded.tail.ts.net")
        XCTAssertEqual(profiles, initialProfiles)
        XCTAssertEqual(active, existing)
        XCTAssertNil(replacedToken)
        XCTAssertEqual(tokenStore.loadToken(forKey: "token.\(existing.id)"), "cds_existing")
    }

    @MainActor
    func testLateExchangeCompletionAfterEnvironmentMismatchDoesNotSaveProfileOrSwitchActiveHost() async throws {
        actor RaceConnectionRepository: ConnectionRepository {
            var profiles: [RemoteHostProfile]
            var activeId: String?
            var tokens: [String: String]
            var exchangeEntered: CheckedContinuation<Void, Never>?
            var exchangeResume: CheckedContinuation<(profile: RemoteHostProfile, bearerToken: String), Error>?

            init(existing: RemoteHostProfile, token: String) {
                self.profiles = [existing]
                self.activeId = existing.id
                self.tokens = [existing.id: token]
            }

            func loadProfiles() async -> [RemoteHostProfile] { profiles }
            func activeProfile() async -> RemoteHostProfile? { profiles.first(where: { $0.id == activeId }) }

            func saveProfile(_ profile: RemoteHostProfile, bearerToken: String?) async throws {
                if let idx = profiles.firstIndex(where: { $0.id == profile.id }) {
                    profiles[idx] = profile
                } else {
                    profiles.insert(profile, at: 0)
                }
                if let bearerToken {
                    tokens[profile.id] = bearerToken
                }
            }

            func selectProfile(id: String) async throws -> RemoteHostProfile {
                activeId = id
                return profiles.first(where: { $0.id == id }) ?? profiles[0]
            }

            func deleteProfile(id: String) async throws {
                profiles.removeAll { $0.id == id }
            }

            func checkHealth(profile: RemoteHostProfile) async throws -> ServerHealth {
                ServerHealth(ok: true, name: "agentflow", version: "0.7.10", uptimeSec: 1)
            }

            func exchangePairing(
                payload: PairingPayload,
                environmentId: String,
                deviceLabel: String,
                biometricPublicKey: String?
            ) async throws -> (profile: RemoteHostProfile, bearerToken: String) {
                exchangeEntered?.resume()
                exchangeEntered = nil
                return try await withCheckedThrowingContinuation { cont in
                    exchangeResume = cont
                }
            }

            func currentVpnStatus() async -> VpnInterfaceStatus {
                VpnInterfaceStatus(isConnected: true, hasUtunInterface: true, tailscaleIPv4: "100.72.1.5", interfaceNames: ["utun4"])
            }

            func fetchHostEnvironment(baseURL: URL) async throws -> HostEnvironment {
                HostEnvironment(environmentId: "env-qr", serverVersion: "0.7.10", afVersion: "1.97.0")
            }

            func waitForExchangeStart() async {
                if exchangeResume != nil { return }
                await withCheckedContinuation { cont in
                    exchangeEntered = cont
                }
            }

            func finishExchange(with profile: RemoteHostProfile, token: String) {
                exchangeResume?.resume(returning: (profile, token))
                exchangeResume = nil
            }
        }

        struct NoopDeviceRepo: DeviceRepository {
            func fetchDevices() async throws -> DeviceDirectory { DeviceDirectory(devices: [], push: ServerPushStatus(apns: false, fcm: false)) }
            func revokeCurrentDevice() async throws {}
            func registerBiometricKey(publicKey: String) async throws {}
        }

        struct NoopPushRepo: PushRegistrationRepository {
            func registerApnsToken(_ token: String, quietHours: QuietHoursSchedule?) async throws {}
        }

        let existing = RemoteHostProfile(
            id: "https://existing.tail.ts.net",
            label: "Existing",
            baseURL: try XCTUnwrap(URL(string: "https://existing.tail.ts.net")),
            environmentId: "env-existing"
        )
        let repo = RaceConnectionRepository(existing: existing, token: "cds_existing")
        let store = AppStores.makeConnectionStore(
            connectionRepo: repo,
            deviceRepo: NoopDeviceRepo(),
            pushRepo: NoopPushRepo(),
            signer: StubSigner(),
            pairRemoteHost: PairRemoteHostUseCase(repository: repo)
        )

        let uri = "agentflow://pair?host=https://desk.tail.ts.net&code=afp_race_1&env=env-qr"
        store.send(.submitPairingURI(uri))
        store.send(.confirmPendingPairing)
        let probeAttemptId = store.state.pairingAttemptId
        let pending = try XCTUnwrap(store.state.pendingConfirmation)

        store.send(.hostEnvironmentLoaded(HostEnvironment(environmentId: "env-qr", serverVersion: "0.7.10", afVersion: "1.97.0"), attemptId: probeAttemptId))
        store.send(.hostCodeMatches)
        store.send(.qrSummaryConfirmed)
        store.send(.scopeAccepted)
        store.send(.finishPairing)

        await repo.waitForExchangeStart()

        store.send(.hostEnvironmentLoaded(HostEnvironment(environmentId: "env-other-mac", serverVersion: "0.7.10", afVersion: "1.97.0"), attemptId: probeAttemptId))
        XCTAssertEqual(store.state.stage, .failed(.environmentMismatch))

        let newProfile = RemoteHostProfile(
            id: pending.id,
            label: "Attacker",
            baseURL: pending.payload.primaryURL,
            environmentId: "env-other-mac"
        )
        await repo.finishExchange(with: newProfile, token: "cds_attacker")
        try await Task.sleep(for: .milliseconds(50))

        XCTAssertEqual(store.state.stage, .failed(.environmentMismatch))
        let profiles = await repo.loadProfiles()
        let active = await repo.activeProfile()
        let tokens = await repo.tokens
        XCTAssertEqual(profiles, [existing])
        XCTAssertEqual(active, existing)
        XCTAssertEqual(tokens, [existing.id: "cds_existing"])
    }

    func testHomeSessionResolutionMessagesFetchAndModelForwarding() async throws {
        let (repo, _) = try await makeRepository()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if request.httpMethod == "GET" && url.path == "/api/orchestration/orchestrator" {
                let json = #"{"session":{"id":"orch-live-1","projectId":null,"title":"홈","status":"idle","role":"orchestrator","provider":"claude","model":"claude-sonnet"},"seq":10}"#
                return (try self.response(url), Data(json.utf8))
            }
            if request.httpMethod == "GET" && url.path == "/api/sessions/orch-live-1" {
                let json = #"{"session":{"id":"orch-live-1","projectId":null,"title":"홈","status":"idle","role":"orchestrator","provider":"codex","model":"gpt-5"},"items":[{"sessionId":"orch-live-1","turnId":"t1","position":1,"item":{"id":"i1","kind":"user_message","input":{"text":"오늘 할 일"}}},{"sessionId":"orch-live-1","turnId":"t1","position":2,"item":{"id":"i2","kind":"assistant_message","text":"2건이 대기 중입니다."}}]}"#
                return (try self.response(url), Data(json.utf8))
            }
            if request.httpMethod == "POST" && url.path == "/api/orchestration/orchestrator/messages" {
                let body = try XCTUnwrap(JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual((body["input"] as? [String: String])?["text"], "오늘 할 일")
                XCTAssertEqual(body["whenBusy"] as? String, "queue")
                XCTAssertEqual(body["modelSelection"] as? [String: String], ["accountId": "sub-codex", "model": "gpt-5"])
                let json = #"{"ok":true,"sessionId":"orch-live-1","turnId":"turn-99","status":"running"}"#
                return (try self.response(url), Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let resolved = try await repo.resolveOrchestratorSession()
        XCTAssertEqual(resolved.id, "orch-live-1")
        XCTAssertEqual(resolved.model, "claude-sonnet")

        let selectedModel = ComposerModel(accountId: "sub-codex", provider: "codex", model: "gpt-5", label: "GPT-5")
        let receipt = try await repo.sendOrchestratorPrompt("오늘 할 일", model: selectedModel)
        XCTAssertEqual(receipt.sessionId, "orch-live-1")
        XCTAssertEqual(receipt.turnId, "turn-99")
        XCTAssertEqual(receipt.status, "running")

        let detail = try await repo.fetchSessionDetail(sessionId: resolved.id)
        XCTAssertEqual(detail.session.model, "gpt-5")
        XCTAssertEqual(detail.messages.map(\.role), [.user, .assistant])
        XCTAssertEqual(detail.messages.map(\.content), ["오늘 할 일", "2건이 대기 중입니다."])
    }

    func testFetchIncidentsUsesNoTrailingSlashAndDecodesBothServerShapes() async throws {
        let repo = try await makeSurface()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "GET")
            XCTAssertEqual(url.path, "/api/af/incidents")
            let rawUrlString = url.absoluteString
            XCTAssertFalse(rawUrlString.hasSuffix("/api/af/incidents/"), "must not include trailing slash: \(rawUrlString)")
            let json = #"{"incidents":[],"drafts":{}}"#
            return (try self.response(url), Data(json.utf8))
        }
        let storeEmpty = try await repo.fetchIncidents()
        XCTAssertTrue(storeEmpty.sharedDrafts.isEmpty)
        XCTAssertTrue(storeEmpty.privateDrafts.isEmpty)

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/af/incidents")
            let json = #"{"drafts":[{"draft_id":"drf_1","contract_id":"c1","reason_code":"r1","status":"confirmed","owner_repo":"both","unique_occurrence_count":4,"linked_issue":"org/repo#12"}],"privateDrafts":[],"unobserved":[],"envOnly":[{"occurrence_id":"e1"}],"publishSupported":true}"#
            return (try self.response(url), Data(json.utf8))
        }
        let rich = try await repo.fetchIncidents()
        XCTAssertEqual(rich.sharedDrafts.count, 1)
        XCTAssertEqual(rich.sharedDrafts.first?.ownerRepoLabel, "agentflow-core · desk")
        XCTAssertEqual(rich.sharedDrafts.first?.linkedIssue, "org/repo#12")
        XCTAssertEqual(rich.envOnlyCount, 1)
        XCTAssertTrue(rich.publishSupported)
    }

    func testWorkspaceRejectsReadOnlyMutationBeforeOpeningARequest() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let host = try XCTUnwrap(current)
        let workspace = repo.workspace(for: host)
        let limited = RemoteHostProfile(id: host.id, label: host.label, baseURL: host.baseURL, scope: .readonly)
        try await profiles.saveProfile(limited, bearerToken: "test")
        _ = try await profiles.selectProfile(id: limited.id)
        MockDeskURLProtocol.configure { request in
            XCTFail("읽기 전용 전환 뒤에 변경 요청이 전송됐습니다.")
            return (try self.response(XCTUnwrap(request.url), 403), Data())
        }
        do {
            try await workspace.update("p1", change: .pinned(true))
            XCTFail("읽기 전용 전환이 반영되지 않았습니다.")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        XCTAssertTrue(MockDeskURLProtocol.recordedRequests().isEmpty)
    }

    func testVisionEditChecksOriginalAndWritesOnlyTheVisionFieldOnce() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let workspace = repo.workspace(for: try XCTUnwrap(current))
        let draft = "# 다음 목표\n\n  한국어 & \"인용\"\n"
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/projects/p1/vision")
            if request.httpMethod == "GET" {
                return (try self.response(url), Data(#"{"projectId":"p1","vision":"원본"}"#.utf8))
            }
            let body = try self.jsonBody(request)
            XCTAssertEqual(body as? [String: String], ["vision": draft])
            let receipt = Data(##"{"ok":true,"projectId":"p1","vision":"# 다음 목표\n\n  한국어 & \"인용\"\n"}"##.utf8)
            return (try self.response(url), receipt)
        }
        try await workspace.saveVision("p1", original: "원본", draft: draft)
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().map(\.httpMethod), ["GET", "PUT"])
    }

    func testVisionChangedOnDeskPreservesRemoteEditWithoutWriting() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let workspace = repo.workspace(for: try XCTUnwrap(current))
        MockDeskURLProtocol.configure { request in
            (try self.response(XCTUnwrap(request.url)), Data(#"{"projectId":"p1","vision":"다른 곳에서 수정"}"#.utf8))
        }
        do {
            try await workspace.saveVision("p1", original: "원본", draft: "모바일 수정")
            XCTFail("원본이 변경된 비전을 덮어썼습니다.")
        } catch DomainError.invalidInput(let message) {
            XCTAssertTrue(message.contains("초안"))
        }
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().map(\.httpMethod), ["GET"])
    }

    func testModelSettingsDropTheUtilityModelWhenTheNextSnapshotDisablesIt() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let workspace = repo.workspace(for: try XCTUnwrap(current))
        for available in [true, false] {
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                XCTAssertEqual(url.path, "/api/snapshot")
                let flag = available ? #"{"state":"available"}"# : #"{"state":"unavailable","reason":"disabled"}"#
                let body = #"{"capabilities":{"schema":1,"items":{"settings.utility_model":\#(flag)}},"settings":{"imageGeneration":{"dailyCap":0},"utilityModel":{"provider":"auto","model":"configured"}}}"#
                return (try self.response(url), Data(body.utf8))
            }
            let settings = try await workspace.modelSettings()
            XCTAssertEqual(settings.imageGeneration?.dailyCap, 0)
            XCTAssertEqual(settings.utilityModelAvailable, available)
            XCTAssertEqual(settings.utilityModel?.model, available ? "configured" : nil)
            XCTAssertEqual(MockDeskURLProtocol.recordedRequests().map(\.httpMethod), ["GET"])
        }
    }

    func testProjectRegistrationRequiresKitReceiptAndDoesNotRetryAsLegacyCreation() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let workspace = repo.workspace(for: try XCTUnwrap(current))
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/af/project-add")
            XCTAssertEqual(try self.jsonBody(request)["path"] as? String, "/workspace/한글 저장소")
            return (try self.response(url), Data(#"{"code":0,"registration":{"project":{"id":"p"},"kit":{"action":"blocked"}}}"#.utf8))
        }
        do {
            _ = try await workspace.register(path: "/workspace/한글 저장소")
            XCTFail("실행 도구 설치가 차단된 프로젝트를 선택했습니다.")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "kit_upgrade_blocked")
        }
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().count, 1)
    }

    func testCreateEmptyProjectChecksCodeAndMapsRefusalMessages() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let workspace = repo.workspace(for: try XCTUnwrap(current))

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/projects/empty")
            let body = try self.jsonBody(request)
            XCTAssertEqual(body["name"] as? String, "우리 동네 지도")
            XCTAssertNil(body["parentDir"])
            let reply = #"{"code":0,"registration":{"project":{"id":"p-empty","path":"/home/me/AgentFlow/우리 동네 지도"}}}"#
            return (try self.response(url), Data(reply.utf8))
        }
        let created = try await workspace.createEmpty(name: "우리 동네 지도")
        XCTAssertEqual(created, WorkspaceClient.CreatedEmptyProject(id: "p-empty", path: "/home/me/AgentFlow/우리 동네 지도"))

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let body = try self.jsonBody(request)
            XCTAssertEqual(body["name"] as? String, "alpha")
            XCTAssertEqual(body["parentDir"] as? String, "/tmp/work")
            return (try self.response(url), Data(#"{"code":2,"stderr":"af: project_moved"}"#.utf8))
        }
        do {
            _ = try await workspace.createEmpty(name: "alpha", parentDir: "  /tmp/work  ")
            XCTFail("code가 0이 아닌 응답을 성공으로 처리했습니다.")
        } catch {
            XCTAssertEqual(WorkspaceClient.emptyProjectErrorMessage(for: error), "af: project_moved")
            XCTAssertFalse(WorkspaceClient.isProjectFolderExists(error))
        }

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let reply = #"{"code":0,"registration":{"project":{"id":"p-blocked","path":"/home/me/AgentFlow/alpha"},"kit":{"action":"blocked"}}}"#
            return (try self.response(url), Data(reply.utf8))
        }
        do {
            _ = try await workspace.createEmpty(name: "alpha")
            XCTFail("kit이 blocked인 응답을 성공으로 처리했습니다.")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "kit_upgrade_blocked")
        }

        let cases: [(Int, String)] = [
            (400, "invalid_project_name"),
            (400, "project_folder_unavailable"),
            (409, "project_folder_exists"),
            (503, "git_not_found"),
            (403, "project_add_restricted"),
            (403, "forbidden")
        ]
        var messages = Set<String>()
        for (status, code) in cases {
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let reply = #"{"error":{"code":"\#(code)","message":"raw"}}"#
                return (try self.response(url, status), Data(reply.utf8))
            }
            do {
                _ = try await workspace.createEmpty(name: "alpha")
                XCTFail("\(code) 오류를 실패로 처리하지 못했습니다.")
            } catch {
                let message = WorkspaceClient.emptyProjectErrorMessage(for: error)
                XCTAssertNotEqual(message, WorkspaceClient.emptyProjectFallbackMessage)
                XCTAssertTrue(messages.insert(message).inserted, "중복 오류 문구: \(code)")
                XCTAssertEqual(WorkspaceClient.isProjectFolderExists(error), code == "project_folder_exists")
            }
        }

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            return (try self.response(url, 500), Data(#"{"error":{"code":"future_unknown_code","message":"internal"}}"#.utf8))
        }
        do {
            _ = try await workspace.createEmpty(name: "alpha")
            XCTFail("모르는 오류 코드를 실패로 처리하지 못했습니다.")
        } catch {
            XCTAssertEqual(WorkspaceClient.emptyProjectErrorMessage(for: error), WorkspaceClient.emptyProjectFallbackMessage)
        }
    }

    func testArchiveAndSearchDoNotMixProjectsOrLoseKoreanQuery() async throws {
        let (repo, profiles) = try await makeRepository()
        let current = await profiles.activeProfile()
        let workspace = repo.workspace(for: try XCTUnwrap(current))
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let params = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems)
            XCTAssertTrue(params.contains(URLQueryItem(name: "projectId", value: "p")))
            if url.path == "/api/sessions" {
                XCTAssertTrue(params.contains(URLQueryItem(name: "archived", value: "true")))
                return (try self.response(url), Data(#"[{"id":"a","projectId":"p","archivedAt":"2026-01-01"},{"id":"b","projectId":"p"},{"id":"c","projectId":"q","status":"archived"}]"#.utf8))
            }
            XCTAssertEqual(url.path, "/api/search/transcripts")
            XCTAssertTrue(params.contains(URLQueryItem(name: "q", value: "긴 이름 & #1")))
            XCTAssertTrue(params.contains(URLQueryItem(name: "cursor", value: "a+b")))
            return (try self.response(url), Data(#"{"hits":[{"sessionId":"b","itemId":"2","snippet":"긴 이름 & #1"}],"nextCursor":null}"#.utf8))
        }
        let archive = try await workspace.archivedSessions(projectId: "p")
        XCTAssertEqual(archive.map(\.id), ["a"])
        let page = try await workspace.search("긴 이름 & #1", projectId: "p", cursor: "a+b")
        XCTAssertEqual(page.hits.first?.sessionId, "b")
        XCTAssertEqual(page.hits.first?.snippet, "긴 이름 & #1")
    }

    func testHomeProjectRequestAndConfirmContracts() async throws {
        let (repo, _) = try await makeRepository()
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/orchestration/home/project-request")
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            XCTAssertEqual(body?["content"] as? String, "Fix CI")
            XCTAssertEqual(body?["projectName"] as? String, "Alpha")
            let json = #"{"kind":"ambiguous_project_target","bindingId":"bind-1","homeMessageId":"hm-1","reason":"multiple_matches","candidates":[{"projectId":"p1","name":"Alpha A","targetEpoch":"10"}],"wakes":0}"#
            return (try self.response(url), Data(json.utf8))
        }
        let amb = try await repo.sendHomeProjectRequest(
            HomeProjectRequestInput(content: "Fix CI", projectName: "Alpha")
        )
        XCTAssertEqual(
            amb,
            .ambiguous(
                bindingId: "bind-1",
                homeMessageId: "hm-1",
                reason: "multiple_matches",
                candidates: [HomeProjectCandidate(projectId: "p1", projectName: "Alpha A", targetEpoch: "10")],
                wakes: 0
            )
        )

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, "/api/orchestration/home/project-request/bind-1/confirm")
            let body = try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            XCTAssertNil(body?["materialRef"])
            XCTAssertEqual(body?["targetProjectId"] as? String, "p1")
            XCTAssertEqual(body?["targetEpoch"] as? String, "10")
            let json = #"{"kind":"delivered","bindingId":"bind-1","homeMessageId":"hm-1","projectId":"p1","sessionId":"pm-1"}"#
            return (try self.response(url), Data(json.utf8))
        }
        let delivered = try await repo.confirmHomeProjectRequest(
            bindingId: "bind-1",
            input: ConfirmHomeProjectRequestInput(content: "Fix CI", targetProjectId: "p1", targetEpoch: "10")
        )
        XCTAssertEqual(delivered, .delivered(bindingId: "bind-1", homeMessageId: "hm-1", projectId: "p1", sessionId: "pm-1"))

        do {
            _ = try await repo.confirmHomeProjectRequest(
                bindingId: "../escape",
                input: ConfirmHomeProjectRequestInput(content: "Fix CI", targetProjectId: "p1", targetEpoch: "10")
            )
            XCTFail("Expected traversal rejection")
        } catch let DomainError.invalidInput(msg) {
            XCTAssertFalse(msg.isEmpty)
        }

        do {
            _ = try await repo.confirmHomeProjectRequest(
                bindingId: ".",
                input: ConfirmHomeProjectRequestInput(content: "Fix CI", targetProjectId: "p1", targetEpoch: "10")
            )
            XCTFail("Expected single-dot rejection")
        } catch let DomainError.invalidInput(msg) {
            XCTAssertFalse(msg.isEmpty)
        }

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let json = #"{"kind":"direct_routed","bindingId":"bind-1","homeMessageId":"hm-1","projectId":"p1","sessionId":"pm-1"}"#
            return (try self.response(url), Data(json.utf8))
        }
        do {
            _ = try await repo.sendHomeProjectRequest(HomeProjectRequestInput(content: "Fix CI", targetProjectId: "p1"))
            XCTFail("Expected strict kind rejection")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "invalid_response")
        }
    }
}

extension LiveRepositoryContractTests {
    private func toolFixture(risk: String = "medium", mobile: Bool = true, status: String = "pending", decision: String? = nil, hash: String = String(repeating: "a", count: 64)) -> String {
        """
        {"approvalId":"a1","sessionId":"s1","turnId":"t1","provider":"claude","requestId":"r1","toolName":"Bash","toolInput":{"command":"pwd"},"projectId":"public-first","executionCwd":"/work/first/src","riskLevel":"\(risk)","mobileApprovable":\(mobile),"actionHash":"\(hash)","status":"\(status)","decision":\(decision.map { "\"\($0)\"" } ?? "null"),"createdAt":"2026-01-01T00:00:00Z","expiresAt":"2099-01-01T00:00:00Z"}
        """
    }

    private func serveTool(_ row: String, response: String = "") {
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let body: String
            switch url.path {
            case "/api/bots/approvals": body = #"{"approvals":[]}"#
            case "/api/inbox": body = "[]"
            case "/api/tool-approvals": body = "{\"approvals\":[\(row)]}"
            case "/api/snapshot":
                return (HTTPURLResponse(url: url, statusCode: 503, httpVersion: nil, headerFields: nil)!, Data())
            case "/api/sessions/s1/tool-approvals/a1/decision": body = "{\"approval\":\(response)}"
            default: throw URLError(.badURL)
            }
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(body.utf8))
        }
    }

    func testToolApprovalResolvesOnlyTheBoundSession() async throws {
        let (repo, _) = try await makeRepository()
        serveTool(toolFixture(), response: toolFixture(status: "denied", decision: "deny"))
        let items = try await repo.fetchPendingApprovals()
        let item = try XCTUnwrap(items.first)
        XCTAssertEqual(item.id, "tool-approval:a1")
        XCTAssertEqual(item.orderedActionButtons, [.deny, .approve])
        XCTAssertTrue(item.botExplanation.contains("pwd"))
        XCTAssertTrue(item.authorityTarget.contains("/work/first/src"))
        XCTAssertTrue(item.requiresBiometric)
        do {
            _ = try await repo.submitApprovalDecision(approval: item, decision: .approve, biometricAttested: false, denialReason: nil)
            XCTFail("승인에 필요한 생체 인증이 누락되었습니다.")
        } catch DomainError.biometricRequired {}
        let noProject = toolFixture().replacingOccurrences(of: #""projectId":"public-first","#, with: "")
        serveTool(noProject, response: toolFixture(status: "denied", decision: "deny"))
        let denyOnly = try await repo.fetchPendingApprovals()
        XCTAssertEqual(denyOnly.first?.orderedActionButtons, [.deny])
        XCTAssertTrue(denyOnly.first?.authorityTarget.contains("/work/first/src") == true)
        let result = try await repo.submitApprovalDecision(approval: item, decision: .deny, biometricAttested: false, denialReason: "수정 요청")
        XCTAssertTrue(result.acceptedByServer)
        XCTAssertFalse(MockDeskURLProtocol.recordedRequests().contains { $0.url?.path == "/api/snapshot" })
        let posts = MockDeskURLProtocol.recordedRequests().filter { $0.httpMethod == "POST" }
        XCTAssertEqual(posts.map { $0.url?.path }, ["/api/sessions/s1/tool-approvals/a1/decision"])
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: readBody(try XCTUnwrap(posts.first))) as? [String: String])
        XCTAssertEqual(body, ["decision": "deny", "reason": "수정 요청", "actionHash": String(repeating: "a", count: 64)])
    }

    func testToolApprovalBlocksRestrictedRisksAndChangedInputs() async throws {
        let (repo, _) = try await makeRepository()
        let uncertainInput = toolFixture().replacingOccurrences(of: #""command":"pwd""#, with: #""sequence":18446744073709551615"#)
        let collidingKeys = toolFixture().replacingOccurrences(
            of: #""command":"pwd""#, with: #""files":{"\u00e9":"first","e\u0301":"second"}"#
        )
        let reorderedInput = toolFixture().replacingOccurrences(
            of: #""command":"pwd""#, with: #""file_path":"\u202Etxt.etadpu\u202C""#
        )
        let reorderedFolder = toolFixture().replacingOccurrences(of: "/work/first/src", with: #"/work/\u202Efirst"#)
        let reorderedTool = toolFixture().replacingOccurrences(of: #""toolName":"Bash""#, with: #""toolName":"Bash\u202Ehsab""#)
        let reorderedProvider = toolFixture().replacingOccurrences(of: #""provider":"claude""#, with: #""provider":"claude\u2066x""#)
        let hiddenInput = toolFixture().replacingOccurrences(of: #""command":"pwd""#, with: #""command":"cat READ\u200BME.md""#)
        let wideSpaceInput = toolFixture().replacingOccurrences(of: #""command":"pwd""#, with: #""command":"rm a\u00A0b""#)
        let reorderedApproval = toolFixture().replacingOccurrences(of: #""approvalId":"a1""#, with: #""approvalId":"a1\u200F""#)
        for row in [
            toolFixture(risk: "critical"), toolFixture(risk: "high"), toolFixture(mobile: false), uncertainInput, collidingKeys,
            reorderedInput, reorderedFolder, reorderedTool, reorderedProvider, reorderedApproval, hiddenInput, wideSpaceInput
        ] {
            serveTool(row)
            let items = try await repo.fetchPendingApprovals()
            let item = try XCTUnwrap(items.first)
            XCTAssertEqual(item.orderedActionButtons, [.deny])
            XCTAssertFalse(item.requiresBiometric)
            do {
                _ = try await repo.submitApprovalDecision(approval: item, decision: .approve, biometricAttested: true, denialReason: nil)
                XCTFail("Restricted tool was accepted")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "mobile_tool_risk_blocked")
            }
            XCTAssertFalse(MockDeskURLProtocol.recordedRequests().contains { $0.httpMethod == "POST" })
        }
        serveTool(toolFixture().replacingOccurrences(of: "/work/first/src", with: #"/work/\u00e9"#))
        let composedItems = try await repo.fetchPendingApprovals()
        let composed = try XCTUnwrap(composedItems.first)
        serveTool(toolFixture().replacingOccurrences(of: "/work/first/src", with: #"/work/e\u0301"#))
        let decomposedItems = try await repo.fetchPendingApprovals()
        let decomposed = try XCTUnwrap(decomposedItems.first)
        XCTAssertTrue(composed.isIdentical(to: composed))
        XCTAssertFalse(composed.isIdentical(to: decomposed))
        do {
            _ = try await repo.submitApprovalDecision(approval: composed, decision: .approve, biometricAttested: true, denialReason: nil)
            XCTFail("A different folder spelling was accepted")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "approval_changed")
        }
        serveTool(toolFixture().replacingOccurrences(of: #""turnId":"t1""#, with: #""turnId":"t\u00e9""#))
        let composedTurnItems = try await repo.fetchPendingApprovals()
        let composedTurn = try XCTUnwrap(composedTurnItems.first)
        serveTool(toolFixture().replacingOccurrences(of: #""turnId":"t1""#, with: #""turnId":"te\u0301""#))
        let decomposedTurnItems = try await repo.fetchPendingApprovals()
        let decomposedTurn = try XCTUnwrap(decomposedTurnItems.first)
        XCTAssertEqual(composedTurn, decomposedTurn)
        XCTAssertFalse(composedTurn.isIdentical(to: decomposedTurn))
        serveTool(toolFixture())
        let items = try await repo.fetchPendingApprovals()
        let item = try XCTUnwrap(items.first)
        serveTool(toolFixture(hash: String(repeating: "b", count: 64)))
        do {
            _ = try await repo.submitApprovalDecision(approval: item, decision: .approve, biometricAttested: true, denialReason: nil)
            XCTFail("Stale approval was accepted")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "approval_changed")
        }
        XCTAssertFalse(MockDeskURLProtocol.recordedRequests().contains { $0.httpMethod == "POST" })
    }

    func testToolApprovalRejectsMismatchedResponse() async throws {
        let (repo, _) = try await makeRepository()
        serveTool(toolFixture(), response: toolFixture(status: "approved", decision: "approve", hash: String(repeating: "c", count: 64)))
        let items = try await repo.fetchPendingApprovals()
        let item = try XCTUnwrap(items.first)
        do {
            _ = try await repo.submitApprovalDecision(approval: item, decision: .approve, biometricAttested: true, denialReason: nil)
            XCTFail("Wrong acknowledgement")
        } catch DomainError.invalidInput(let message) {
            XCTAssertTrue(message.contains("원래 요청"))
        }
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().filter { $0.httpMethod == "POST" }.count, 1)
    }

    func testInboxAccessLossReachesTheApprovalGate() async throws {
        let (repo, _) = try await makeRepository()
        for (status, code) in [(403, "mobile_scope_denied"), (403, "approval_device_retired"), (500, "database_error")] {
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let failing = url.path == "/api/inbox"
                let body = failing ? #"{"error":{"code":""# + code + #"","message":"x"}}"#
                    : url.path == "/api/bots/approvals" ? #"{"approvals":[]}"# : #"{"approvals":[]}"#
                return (HTTPURLResponse(url: url, statusCode: failing ? status : 200, httpVersion: nil, headerFields: nil)!, Data(body.utf8))
            }
            do {
                let items = try await repo.fetchPendingApprovals()
                XCTAssertEqual(status, 500)
                XCTAssertTrue(items.isEmpty)
            } catch let error as DomainError {
                XCTAssertEqual(status, 403)
                XCTAssertTrue(error.revokesApprovalAccess)
            }
        }
    }

    func testToolApprovalOutagePreservesInboxAndBlocksPost() async throws {
        let (repo, _) = try await makeRepository()
        serveTool(toolFixture())
        let items = try await repo.fetchPendingApprovals()
        let item = try XCTUnwrap(items.first)
        let structured = [500: "database_error", 503: "service_unavailable", 403: "mobile_scope_denied"]
        for status in [404, 500, 502, 503, 200, 401, 403] {
            MockDeskURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let code = url.path == "/api/tool-approvals" ? status : 200
                let body = url.path == "/api/inbox"
                    ? #"[{"id":"other","kind":"approval","status":"open","title":"Review"}]"#
                    : url.path == "/api/bots/approvals" ? #"{"approvals":[]}"#
                    : structured[code].map { #"{"error":{"code":""# + $0 + #"","message":"unavailable"}}"# } ?? "{}"
                return (HTTPURLResponse(url: url, statusCode: code, httpVersion: nil, headerFields: nil)!, Data(body.utf8))
            }
            do {
                let existing = try await repo.fetchPendingApprovalsWithWarning()
                XCTAssertFalse([401, 403].contains(status))
                XCTAssertEqual(existing.approvals.map(\.title), ["Review"])
                XCTAssertNotNil(existing.toolApprovalsWarning)
            } catch DomainError.unauthorized {
                XCTAssertEqual(status, 401)
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(status, 403)
                XCTAssertEqual(code, "mobile_scope_denied")
            }
            do {
                _ = try await repo.submitApprovalDecision(approval: item, decision: .approve, biometricAttested: true, denialReason: nil)
                XCTFail("Tool verification was unavailable")
            } catch DomainError.networkFailure {
                XCTAssertNotEqual(status, 500)
                XCTAssertNotEqual(status, 401)
            } catch DomainError.unauthorized {
                XCTAssertEqual(status, 401)
            } catch let error as DomainError {
                guard case .serverRefused(let code, _) = error else { throw error }
                XCTAssertEqual(code, structured[status])
                XCTAssertEqual(error.revokesApprovalAccess, status == 403)
            }
            XCTAssertFalse(MockDeskURLProtocol.recordedRequests().contains { $0.httpMethod == "POST" })
        }
    }

    func testApproveRunExit75ReturnsRemoteUnreachableOutcome() async throws {
        let (repo, _) = try await makeRepository()
        let action = RunAction(index: 0, op: "approve", label: "병합 승인", actionKey: "k-approve")
        let approval = ApprovalRequest(
            id: "af:p1:c1:approval:0",
            cardId: "c1",
            source: .decisionInbox,
            botId: "r1",
            botName: "작업 r1",
            runId: "r1",
            actionId: "a1",
            actionClass: .writeLocal,
            title: "병합 승인 요청",
            authorityTool: "af act",
            authorityTarget: "r1",
            payloadSha256: "hash",
            botExplanation: "병합 승인",
            reversible: true,
            tainted: false,
            policyEpoch: 0,
            createdAt: Date(),
            expiresAt: Date().addingTimeInterval(3600),
            runAction: RunActionTarget(project: "p1", run: "r1", action: action)
        )
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/af/act")
            return (try self.response(url), Data(#"{"code":75,"stderr":"ssh failed"}"#.utf8))
        }
        let outcome = try await repo.submitApprovalDecision(
            approval: approval,
            decision: .approve,
            biometricAttested: false,
            denialReason: nil
        )
        XCTAssertFalse(outcome.acceptedByServer)
        XCTAssertEqual(outcome.refusalCode, "remote_unreachable")
        XCTAssertTrue(outcome.message.contains("결과를 확인하고 있어요"))
    }

    func testCreateEmptySendsNormalizedParentAndHandlesReceiptFailures() async throws {
        let (repo, profiles) = try await makeRepository()
        let activeProfile = await profiles.activeProfile()
        let active = try XCTUnwrap(activeProfile)
        let workspace = repo.workspace(for: active)
        let route = "/api/projects/empty"

        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(url.path, route)
            let body = try XCTUnwrap(JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
            let name = body["name"] as? String
            if name == "alpha" {
                XCTAssertNil(body["parentDir"])
            } else if name == "beta" {
                XCTAssertEqual(body["parentDir"] as? String, "/tmp/custom")
            }
            let payload: String
            switch name {
            case "timeout":
                payload = #"{"timedOut":true}"#
            case "dup":
                payload = #"{"code":1,"error":{"code":"project_folder_exists","message":"already exists"}}"#
            case "blocked":
                payload = #"{"code":0,"registration":{"project":{"id":"p-2","path":"/tmp/blocked"},"kit":{"action":"blocked"}}}"#
            default:
                payload = #"{"code":0,"registration":{"project":{"id":"p-1","path":"/tmp/alpha"},"kit":{"action":"ok"}}}"#
            }
            return (try self.response(url, 200), Data(payload.utf8))
        }

        let created = try await workspace.createEmpty(name: "alpha", parentDir: "   ")
        XCTAssertEqual(created, WorkspaceClient.CreatedEmptyProject(id: "p-1", path: "/tmp/alpha"))
        _ = try await workspace.createEmpty(name: "beta", parentDir: " /tmp/custom ")

        do {
            _ = try await workspace.createEmpty(name: "timeout")
            XCTFail("Expected timedOut refusal")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "project_add_failed")
        }

        do {
            _ = try await workspace.createEmpty(name: "dup")
            XCTFail("Expected project_folder_exists")
        } catch {
            XCTAssertTrue(WorkspaceClient.isProjectFolderExists(error))
        }

        do {
            _ = try await workspace.createEmpty(name: "blocked")
            XCTFail("Expected kit_upgrade_blocked")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "kit_upgrade_blocked")
        }

        let readonly = RemoteHostProfile(
            id: "https://ro-desk.tail.ts.net",
            label: "RO",
            baseURL: try XCTUnwrap(URL(string: "https://ro-desk.tail.ts.net")),
            scope: .readonly
        )
        try await profiles.saveProfile(readonly, bearerToken: "ro_token")
        _ = try await profiles.selectProfile(id: readonly.id)
        let beforeCount = MockDeskURLProtocol.recordedRequests().count
        do {
            _ = try await repo.workspace(for: readonly).createEmpty(name: "ro")
            XCTFail("Expected readonly refusal")
        } catch {}
        XCTAssertEqual(MockDeskURLProtocol.recordedRequests().count, beforeCount)
    }

    func testProjectModeCreateEmptyGeneralRequiresCreatedTrueAndGeneralMode() async throws {
        let (repo, profiles) = try await makeRepository()
        let active = await profiles.activeProfile()
        let current = try XCTUnwrap(active)
        let workspace = repo.workspace(for: current)

        var bodies: [[String: Any]] = []
        var paths: [String] = []
        var queue: [(Int, String)] = [
            (201, #"{"project":{"id":"p-gen-1","path":"/home/owner/AgentFlow/원고","isGitRepo":false,"projectMode":"general","codeScopeGlobs":null},"created":true}"#),
            (200, #"{"code":0,"registration":{"project":{"id":"p-code-1","path":"/home/owner/AgentFlow/앱"},"kit":{"action":"none"}}}"#),
            (201, #"{"project":{"id":"p-gen-2","path":"/home/owner/AgentFlow/누락","isGitRepo":false,"projectMode":"general"}}"#),
            (201, #"{"project":{"id":"p-gen-3","path":"/home/owner/AgentFlow/거짓","isGitRepo":false,"projectMode":"general"},"created":false}"#),
            (201, #"{"project":{"id":"p-gen-4","path":"/home/owner/AgentFlow/모드누락","isGitRepo":false},"created":true}"#),
            (201, #"{"project":{"id":"p-gen-5","path":"/home/owner/AgentFlow/모드불일치","isGitRepo":false,"projectMode":"coding"},"created":true}"#)
        ]
        MockDeskURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            paths.append(url.path)
            let data: Data? = {
                if let body = request.httpBody { return body }
                guard let stream = request.httpBodyStream else { return nil }
                stream.open()
                defer { stream.close() }
                var collected = Data()
                var buffer = [UInt8](repeating: 0, count: 1024)
                while stream.hasBytesAvailable {
                    let count = stream.read(&buffer, maxLength: buffer.count)
                    if count <= 0 { break }
                    collected.append(buffer, count: count)
                }
                return collected
            }()
            if let data, let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                bodies.append(json)
            }
            let next = queue.removeFirst()
            return (try self.response(url, next.0), Data(next.1.utf8))
        }

        let general = try await workspace.createEmpty(name: "원고", projectMode: .general)
        XCTAssertEqual(general.id, "p-gen-1")
        XCTAssertEqual(general.path, "/home/owner/AgentFlow/원고")
        XCTAssertEqual(general.projectMode, .general)
        XCTAssertEqual(general.isGitRepo, false)

        let legacy = try await workspace.createEmpty(name: "앱", projectMode: nil)
        XCTAssertEqual(legacy.id, "p-code-1")
        XCTAssertEqual(legacy.path, "/home/owner/AgentFlow/앱")
        XCTAssertNil(legacy.projectMode)
        XCTAssertNil(legacy.isGitRepo)

        for name in ["누락", "거짓", "모드누락", "모드불일치"] {
            do {
                _ = try await workspace.createEmpty(name: name, projectMode: .general)
                XCTFail("Expected mismatch for \(name)")
            } catch DomainError.invalidInput {}
        }

        do {
            _ = try await workspace.createEmpty(name: "혼합", projectMode: .mixed)
            XCTFail("Expected mixed mode to be rejected")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "invalid_request")
        }

        XCTAssertEqual(paths.count, 6)
        XCTAssertTrue(paths.allSatisfy { $0 == "/api/projects/empty" })
        XCTAssertEqual(bodies[0]["name"] as? String, "원고")
        XCTAssertEqual(bodies[0]["projectMode"] as? String, "general")
        XCTAssertEqual(bodies[1]["name"] as? String, "앱")
        XCTAssertNil(bodies[1]["projectMode"])
        XCTAssertTrue(
            WorkspaceClient.emptyProjectErrorMessage(
                for: DomainError.serverRefused(code: "project_create_failed", message: "")
            ).contains("일반 프로젝트")
        )
    }
}
