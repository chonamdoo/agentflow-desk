import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class BotChatMockURLProtocol: URLProtocol, @unchecked Sendable {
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

private final class BotChatTestTokenStore: SecureTokenStore, @unchecked Sendable {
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

private struct BotChatStubSigner: BiometricSigner {
    var isHardwareSecureEnclaveAvailable: Bool { true }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "stub-key" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

private final class ControlledAgUiStreamClient: AgUiStreamingClient, @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: AsyncStream<AgUiStreamOutput>.Continuation?

    var isSubscribed: Bool {
        lock.lock()
        defer { lock.unlock() }
        return continuation != nil
    }

    func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput> {
        AsyncStream { continuation in
            self.lock.lock()
            self.continuation = continuation
            self.lock.unlock()
        }
    }

    func emit(_ output: AgUiStreamOutput) {
        lock.lock()
        let active = continuation
        lock.unlock()
        active?.yield(output)
    }

    func finish() {
        lock.lock()
        let active = continuation
        continuation = nil
        lock.unlock()
        active?.finish()
    }
}

private final class ControlledDeskProgressClient: DeskProgressStreamingClient, @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: AsyncStream<AgUiEvent>.Continuation?

    var isSubscribed: Bool {
        lock.lock()
        defer { lock.unlock() }
        return continuation != nil
    }

    func streamProgressEvents(botId: String, runId: String?) -> AsyncStream<AgUiEvent> {
        AsyncStream { continuation in
            self.lock.lock()
            self.continuation = continuation
            self.lock.unlock()
        }
    }

    func emit(_ event: AgUiEvent) {
        lock.lock()
        let active = continuation
        lock.unlock()
        active?.yield(event)
    }

    func finish() {
        lock.lock()
        let active = continuation
        continuation = nil
        lock.unlock()
        active?.finish()
    }
}

private final class ScriptedWebSocketConnection: DeskWebSocketConnection, @unchecked Sendable {
    enum Step: Sendable {
        case receive(String)
        case fail(URLError.Code)
        case suspendUntilCancelled
    }

    private let lock = NSLock()
    private var steps: [Step]
    private var sentTexts: [String] = []

    init(steps: [Step]) {
        self.steps = steps
    }

    func resume() {}

    func receive() async throws -> URLSessionWebSocketTask.Message {
        let next = dequeueStep()
        switch next {
        case .receive(let text):
            return .string(text)
        case .fail(let code):
            throw URLError(code)
        case .suspendUntilCancelled, nil:
            try await Task.sleep(for: .seconds(3600))
            throw CancellationError()
        }
    }

    private func dequeueStep() -> Step? {
        lock.withLock {
            guard !steps.isEmpty else { return nil }
            return steps.removeFirst()
        }
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {
        if case .string(let text) = message {
            recordSent(text)
        }
    }

    private func recordSent(_ text: String) {
        lock.withLock {
            sentTexts.append(text)
        }
    }

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {}

    func recordedSentTexts() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return sentTexts
    }
}

final class BotChatRealtimeRecoveryTests: XCTestCase {
    private func makeRepository() async throws -> (LiveAgentFlowRepository, RemoteProfileStore) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [BotChatMockURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let tokenStore = BotChatTestTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_test_token")
        _ = try await profileStore.selectProfile(id: profile.id)
        return (
            LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: BotChatStubSigner()),
            profileStore
        )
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

    @MainActor
    private func waitUntil(
        timeoutSeconds: TimeInterval = 2.0,
        condition: @MainActor () -> Bool
    ) async throws {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while !condition() {
            if Date() >= deadline {
                XCTFail("Condition was not satisfied within \(timeoutSeconds)s")
                return
            }
            await Task.yield()
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func testRealListBotChatMessagesPagePayloadDecodesOverlappingTurnsCleanly() throws {
        let botId = "b01a7f01-0003-4000-8000-af0000000003"
        let convId = "conv-b01a7f01-0003-4000-8000-af0000000003"
        let longReply = String(repeating: "경쟁 레포 분석 결과 요약입니다. ", count: 380)
        let json = """
        {
          "ok": true,
          "botId": "\(botId)",
          "conversationId": "\(convId)",
          "messages": [
            {
              "messageId": "m-5",
              "conversationId": "\(convId)",
              "botId": "\(botId)",
              "seq": 5,
              "pageSeq": "5",
              "role": "user",
              "content": "조사해",
              "contentRevision": 0,
              "phase": "done",
              "isFinal": true,
              "clientMessageId": "mob-965cccbc-1",
              "linkedRunId": null,
              "linkedApprovalId": null,
              "linkedProjectId": null,
              "statusCode": null,
              "reasonCode": null,
              "toolEvents": [],
              "createdAt": 1764755066000,
              "toolOutputBlobId": null,
              "truncated": false
            },
            {
              "messageId": "m-6",
              "conversationId": "\(convId)",
              "botId": "\(botId)",
              "seq": 6,
              "pageSeq": "6",
              "role": "assistant",
              "content": "\(longReply)",
              "contentRevision": 1,
              "phase": "done",
              "isFinal": true,
              "clientMessageId": null,
              "linkedRunId": null,
              "linkedApprovalId": null,
              "linkedProjectId": null,
              "statusCode": null,
              "reasonCode": null,
              "toolEvents": [{"kind": "tool", "name": "web_search", "detail": "github releases"}],
              "createdAt": 1764755172000,
              "toolOutputBlobId": null,
              "truncated": false
            },
            {
              "messageId": "m-7",
              "conversationId": "\(convId)",
              "botId": "\(botId)",
              "seq": 7,
              "pageSeq": "7",
              "role": "user",
              "content": "너 스케줄 돌고 있어?",
              "contentRevision": 0,
              "phase": "done",
              "isFinal": true,
              "clientMessageId": "mob-f1f2543d-2",
              "linkedRunId": null,
              "linkedApprovalId": null,
              "linkedProjectId": null,
              "statusCode": null,
              "reasonCode": null,
              "toolEvents": [],
              "createdAt": 1764755116000,
              "toolOutputBlobId": null,
              "truncated": false
            },
            {
              "messageId": "m-8",
              "conversationId": "\(convId)",
              "botId": "\(botId)",
              "seq": 8,
              "pageSeq": "8",
              "role": "assistant",
              "content": "네, 매일 오전 9시 스케줄이 활성화되어 있습니다.",
              "contentRevision": 1,
              "phase": "done",
              "isFinal": true,
              "clientMessageId": null,
              "linkedRunId": null,
              "linkedApprovalId": null,
              "linkedProjectId": null,
              "statusCode": null,
              "reasonCode": null,
              "toolEvents": [],
              "createdAt": 1764755180000,
              "toolOutputBlobId": null,
              "truncated": false
            }
          ],
          "items": [],
          "hasMore": false,
          "nextBeforeSeq": null
        }
        """

        let dto = try JSONDecoder().decode(BotChatMessagesResponseDTO.self, from: Data(json.utf8))
        let thread = DtoMapper.mapBotChatThread(dto, fallbackBotId: botId)
        XCTAssertEqual(thread.conversationId, convId)
        XCTAssertEqual(thread.messages.map(\.seq), [5, 6, 7, 8])
        XCTAssertEqual(thread.messages[1].contentRevision, 1)
        XCTAssertEqual(thread.messages[1].phase, .done)
        XCTAssertEqual(thread.messages[1].toolEvents.map(\.name), ["web_search"])
        XCTAssertFalse(BotChatPollPolicy.hasInProgressAssistantMessage(in: thread.messages))
    }

    func testSendBotChatMessageSendsConversationIdBackfillsOmittedIdsAndFailsClosedOnCorruptPayload() async throws {
        let botId = "b01a7f01-0003-4000-8000-af0000000003"
        let convId = "conv-b01a7f01-0003-4000-8000-af0000000003"
        let (repo, _) = try await makeRepository()

        BotChatMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.path, "/api/bots/\(botId)/messages")
            let body = try XCTUnwrap(JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
            XCTAssertEqual(body["conversationId"] as? String, convId)
            XCTAssertEqual(body["content"] as? String, "조사해")
            let payload = """
            {
              "ok": true,
              "conversationId": "\(convId)",
              "duplicate": false,
              "userMessage": {
                "messageId": "m-5",
                "role": "user",
                "content": "조사해",
                "seq": 5,
                "phase": "done",
                "isFinal": true
              },
              "assistantMessage": {
                "messageId": "m-6",
                "role": "assistant",
                "content": "생각 중...",
                "seq": 6,
                "phase": "pending",
                "isFinal": false,
                "toolEvents": []
              }
            }
            """
            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 201, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data(payload.utf8))
        }

        let result = try await repo.sendBotChatMessage(
            botId: botId,
            prompt: "조사해",
            conversationId: convId,
            model: nil,
            attachments: []
        )
        XCTAssertEqual(result.conversationId, convId)
        XCTAssertNil(result.linkedRunId)
        XCTAssertEqual(result.userMessage?.messageId, "m-5")
        XCTAssertEqual(result.userMessage?.conversationId, convId)
        XCTAssertEqual(result.userMessage?.botId, botId)
        XCTAssertEqual(result.assistantMessage?.messageId, "m-6")
        XCTAssertEqual(result.assistantMessage?.conversationId, convId)
        XCTAssertEqual(result.assistantMessage?.botId, botId)
        XCTAssertEqual(result.assistantMessage?.phase, .pending)

        BotChatMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let mismatchedPayload = """
            {
              "ok": true,
              "conversationId": "\(convId)",
              "userMessage": {
                "messageId": "m-wrong",
                "conversationId": "conv-other",
                "role": "user",
                "content": "mismatch",
                "seq": 9,
                "phase": "done"
              }
            }
            """
            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 201, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data(mismatchedPayload.utf8))
        }
        let mismatched = try await repo.sendBotChatMessage(
            botId: botId,
            prompt: "mismatch",
            conversationId: convId,
            model: nil,
            attachments: []
        )
        XCTAssertEqual(mismatched.userMessage?.conversationId, "conv-other")
        let reduced = BotsReducer().reduce(
            state: BotsState(selectedBotId: botId, chatConversationIdByBotId: [botId: convId]),
            intent: .promptAccepted(botId: botId, result: mismatched)
        )
        XCTAssertTrue(reduced.state.chatMessagesByBotId[botId]?.isEmpty ?? true)

        BotChatMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 201, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, Data("{invalid-json".utf8))
        }
        do {
            _ = try await repo.sendBotChatMessage(
                botId: botId,
                prompt: "broken",
                conversationId: convId,
                model: nil,
                attachments: []
            )
            XCTFail("Expected decoding failure for malformed BotChatReceipt JSON")
        } catch let error as DomainError {
            guard case .networkFailure = error else {
                return XCTFail("Expected .networkFailure, got \(error)")
            }
            let sendState = BotsReducer().reduce(
                state: BotsState(selectedBotId: botId),
                intent: .sendPrompt(botId: botId, prompt: "broken")
            ).state
            XCTAssertTrue(sendState.sendingPromptBotIds.contains(botId))
            let failedState = BotsReducer().reduce(
                state: sendState,
                intent: .promptFailed(botId: botId, message: error.localizedDescription)
            ).state
            XCTAssertFalse(failedState.sendingPromptBotIds.contains(botId))
            XCTAssertEqual(failedState.promptErrors[botId], error.localizedDescription)
        }
    }

    func testBotsReducerAppendsTwoOverlappingTurnsAndClearsFetchingOnFailureAndConversationSwitch() {
        let botId = "b01a7f01-0003-4000-8000-af0000000003"
        let convId = "conv-b01a7f01-0003-4000-8000-af0000000003"
        let reducer = BotsReducer()
        var state = reducer.reduce(state: BotsState(), intent: .selectBot(botId)).state

        let send1 = reducer.reduce(state: state, intent: .sendPrompt(botId: botId, prompt: "조사해"))
        state = send1.state
        XCTAssertEqual(
            send1.effects,
            [.dispatchPrompt(botId: botId, prompt: "조사해", conversationId: nil, model: nil, attachments: [])]
        )

        let turn1Result = BotChatSendResult(
            conversationId: convId,
            linkedRunId: nil,
            userMessage: BotChatMessage(
                messageId: "m-5",
                conversationId: convId,
                botId: botId,
                seq: 5,
                role: .user,
                content: "조사해",
                contentRevision: 0,
                phase: .done,
                isFinal: true
            ),
            assistantMessage: BotChatMessage(
                messageId: "m-6",
                conversationId: convId,
                botId: botId,
                seq: 6,
                role: .assistant,
                content: "생각 중...",
                contentRevision: 0,
                phase: .pending,
                isFinal: false
            )
        )
        let accepted1 = reducer.reduce(state: state, intent: .promptAccepted(botId: botId, result: turn1Result))
        state = accepted1.state
        XCTAssertEqual(state.chatConversationIdByBotId[botId], convId)
        XCTAssertEqual(state.chatMessagesByBotId[botId]?.map(\.messageId), ["m-5", "m-6"])
        XCTAssertTrue(state.fetchingChatBotIds.contains(botId))
        XCTAssertEqual(BotChatPollPolicy.activeMessageIds(in: state.chatMessagesByBotId[botId] ?? []), ["m-6"])

        let send2 = reducer.reduce(state: state, intent: .sendPrompt(botId: botId, prompt: "너 스케줄 돌고 있어?"))
        state = send2.state
        XCTAssertEqual(
            send2.effects,
            [.dispatchPrompt(botId: botId, prompt: "너 스케줄 돌고 있어?", conversationId: convId, model: nil, attachments: [])]
        )

        let turn2Result = BotChatSendResult(
            conversationId: convId,
            linkedRunId: nil,
            userMessage: BotChatMessage(
                messageId: "m-7",
                conversationId: convId,
                botId: botId,
                seq: 7,
                role: .user,
                content: "너 스케줄 돌고 있어?",
                contentRevision: 0,
                phase: .done,
                isFinal: true
            ),
            assistantMessage: BotChatMessage(
                messageId: "m-8",
                conversationId: convId,
                botId: botId,
                seq: 8,
                role: .assistant,
                content: "생각 중...",
                contentRevision: 0,
                phase: .pending,
                isFinal: false
            )
        )
        let accepted2 = reducer.reduce(state: state, intent: .promptAccepted(botId: botId, result: turn2Result))
        state = accepted2.state
        let genAfterTurn2 = state.chatLoadGenerationByBotId[botId]
        XCTAssertEqual(state.chatMessagesByBotId[botId]?.map(\.messageId), ["m-5", "m-6", "m-7", "m-8"])
        XCTAssertEqual(BotChatPollPolicy.activeMessageIds(in: state.chatMessagesByBotId[botId] ?? []), ["m-6", "m-8"])

        state = reducer.reduce(
            state: state,
            intent: .botMessagesFailed(
                botId: botId,
                requestedConversationId: convId,
                generation: (genAfterTurn2 ?? 0) - 1,
                message: "stale",
                isNotFound: false
            )
        ).state
        XCTAssertTrue(state.fetchingChatBotIds.contains(botId))

        state = reducer.reduce(
            state: state,
            intent: .botMessagesFailed(
                botId: botId,
                requestedConversationId: convId,
                generation: genAfterTurn2,
                message: "HTTP 503",
                isNotFound: false
            )
        ).state
        XCTAssertFalse(state.fetchingChatBotIds.contains(botId))
        XCTAssertEqual(state.chatMessagesErrorByBotId[botId], "HTTP 503")

        let reloadAfterFail = reducer.reduce(state: state, intent: .loadBotMessages(botId: botId))
        state = reloadAfterFail.state
        let genAfterReload = state.chatLoadGenerationByBotId[botId]
        XCTAssertTrue(state.fetchingChatBotIds.contains(botId))

        let m6Done = BotChatMessage(
            messageId: "m-6",
            conversationId: convId,
            botId: botId,
            seq: 6,
            role: .assistant,
            content: "조사 완료 본문",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let m8Pending = turn2Result.assistantMessage!
        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: botId,
                requestedConversationId: convId,
                generation: genAfterReload,
                thread: BotChatThread(conversationId: convId, messages: [turn1Result.userMessage!, m6Done, turn2Result.userMessage!, m8Pending])
            )
        ).state
        XCTAssertFalse(state.fetchingChatBotIds.contains(botId))
        XCTAssertNil(state.chatMessagesErrorByBotId[botId])
        XCTAssertEqual(BotChatPollPolicy.activeMessageIds(in: state.chatMessagesByBotId[botId] ?? []), ["m-8"])

        let m8Done = BotChatMessage(
            messageId: "m-8",
            conversationId: convId,
            botId: botId,
            seq: 8,
            role: .assistant,
            content: "네, 스케줄이 동작 중입니다.",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let loadFinal = reducer.reduce(state: state, intent: .loadBotMessages(botId: botId))
        state = loadFinal.state
        let finalGen = state.chatLoadGenerationByBotId[botId]
        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: botId,
                requestedConversationId: convId,
                generation: finalGen,
                thread: BotChatThread(conversationId: convId, messages: [turn1Result.userMessage!, m6Done, turn2Result.userMessage!, m8Done])
            )
        ).state
        XCTAssertFalse(BotChatPollPolicy.hasInProgressAssistantMessage(in: state.chatMessagesByBotId[botId] ?? []))

        let queued = reducer.reduce(state: BotsState(selectedBotId: botId), intent: .promptQueued(botId: botId, runId: "run-legacy"))
        XCTAssertTrue(queued.state.fetchingChatBotIds.contains(botId))
        let queuedGen = queued.state.chatLoadGenerationByBotId[botId]
        let queuedFailed = reducer.reduce(
            state: queued.state,
            intent: .botMessagesFailed(
                botId: botId,
                requestedConversationId: nil,
                generation: queuedGen,
                message: "timeout",
                isNotFound: false
            )
        ).state
        XCTAssertFalse(queuedFailed.fetchingChatBotIds.contains(botId))

        state = reducer.reduce(state: state, intent: .loadBotMessages(botId: botId)).state
        XCTAssertTrue(state.fetchingChatBotIds.contains(botId))
        state = reducer.reduce(state: state, intent: .selectBotConversation(botId: botId, conversationId: "conv-other")).state
        XCTAssertFalse(state.fetchingChatBotIds.contains(botId))
        state = reducer.reduce(state: state, intent: .promptAccepted(botId: botId, result: turn1Result)).state
        XCTAssertEqual(state.chatConversationIdByBotId[botId], "conv-other")
        XCTAssertTrue(state.chatMessagesByBotId[botId]?.isEmpty ?? false)
    }

    func testDeskRealtimeClientSubscribesFromLastSeenSeqOnReconnectAndYieldsResyncRequired() async throws {
        let tokenStore = BotChatTestTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_ws_tok")
        _ = try await profileStore.selectProfile(id: profile.id)

        let socket1 = ScriptedWebSocketConnection(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":898}"#),
            .receive(#"{"type":"events","events":[{"seq":899,"type":"bot.chat.message","payload":{"botId":"b1","conversationId":"c1","messageId":"m-6","phase":"done","isFinal":true,"contentRevision":1},"ts":1000}]}"#),
            .fail(.networkConnectionLost)
        ])
        let socket2 = ScriptedWebSocketConnection(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":902}"#),
            .receive(#"{"type":"resync_required","reason":"retention_gap","requestedFromSeq":899,"minAvailableSeq":901,"headSeq":902}"#),
            .receive(#"{"type":"events","events":[{"seq":902,"type":"bot.chat.message","payload":{"botId":"b1","conversationId":"c1","messageId":"m-8","phase":"done","isFinal":true,"contentRevision":1},"ts":2000}]}"#),
            .suspendUntilCancelled
        ])

        final class SocketQueue: @unchecked Sendable {
            private let lock = NSLock()
            private var sockets: [ScriptedWebSocketConnection]
            private var sleepDelays: [Double] = []

            init(_ sockets: [ScriptedWebSocketConnection]) {
                self.sockets = sockets
            }

            func nextSocket() -> ScriptedWebSocketConnection {
                lock.lock()
                defer { lock.unlock() }
                if !sockets.isEmpty {
                    return sockets.removeFirst()
                }
                return ScriptedWebSocketConnection(steps: [.suspendUntilCancelled])
            }

            func recordSleep(_ delay: Double) {
                lock.lock()
                sleepDelays.append(delay)
                lock.unlock()
            }

            func recordedSleeps() -> [Double] {
                lock.lock()
                defer { lock.unlock() }
                return sleepDelays
            }
        }

        let queue = SocketQueue([socket1, socket2])
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in queue.nextSocket() },
            retrySleep: { delay in queue.recordSleep(delay) }
        )

        var received: [AgUiEvent] = []
        for await event in client.streamProgressEvents(botId: "b1", runId: nil) {
            received.append(event)
            if received.count == 4 {
                break
            }
        }

        XCTAssertEqual(socket1.recordedSentTexts(), [#"{"type":"subscribe","fromSeq":898}"#])
        XCTAssertEqual(socket2.recordedSentTexts(), [#"{"type":"subscribe","fromSeq":899}"#])
        XCTAssertEqual(queue.recordedSleeps(), [0.75])
        XCTAssertEqual(received.count, 4)

        guard case .botChatMessage(let firstMsg, _) = received[0] else {
            return XCTFail("Expected first event to be .botChatMessage")
        }
        XCTAssertEqual(firstMsg.messageId, "m-6")

        guard case .custom(let reconnectName, _, _) = received[1] else {
            return XCTFail("Expected second event to be reconnect resync")
        }
        XCTAssertEqual(reconnectName, "desk.realtime.resync")

        guard case .custom(let gapResyncName, _, _) = received[2] else {
            return XCTFail("Expected third event to be retention-gap resync")
        }
        XCTAssertEqual(gapResyncName, "desk.realtime.resync")

        guard case .botChatMessage(let secondMsg, _) = received[3] else {
            return XCTFail("Expected fourth event to be .botChatMessage")
        }
        XCTAssertEqual(secondMsg.messageId, "m-8")

        var cursor = DeskRealtimeReconnectState()
        _ = cursor.handleHello(headSeq: 898)
        _ = cursor.recordFrame(maxEventSeq: 899, isResyncRequired: false)
        XCTAssertEqual(cursor.recordFailureDelaySeconds(), 0.75, accuracy: 0.001)
        XCTAssertEqual(cursor.recordFailureDelaySeconds(), 1.5, accuracy: 0.001)
        XCTAssertEqual(cursor.recordFailureDelaySeconds(), 3.0, accuracy: 0.001)
        let reset = cursor.handleHello(headSeq: 5)
        XCTAssertEqual(reset.subscribeFromSeq, 5)
        XCTAssertEqual(cursor.lastSeenSeq, 5)
        XCTAssertTrue(reset.shouldResync)
    }

    func testAgUiStreamClientSendsLastEventIdOnReconnectAndDecodesResyncRequired() async throws {
        final class HeaderRecorder: @unchecked Sendable {
            private let lock = NSLock()
            private var headers: [String?] = []

            func record(_ value: String?) -> Int {
                lock.lock()
                defer { lock.unlock() }
                headers.append(value)
                return headers.count
            }

            func snapshot() -> [String?] {
                lock.lock()
                defer { lock.unlock() }
                return headers
            }
        }

        let recorder = HeaderRecorder()
        BotChatMockURLProtocol.configure { request in
            let attempt = recorder.record(request.value(forHTTPHeaderField: "Last-Event-ID"))
            let url = try XCTUnwrap(request.url)
            let response = try XCTUnwrap(
                HTTPURLResponse(
                    url: url,
                    statusCode: 200,
                    httpVersion: nil,
                    headerFields: ["Content-Type": "text/event-stream"]
                )
            )
            if attempt == 1 {
                let firstStream = """
                id: r:0,g:898
                event: CUSTOM
                data: {"type":"CUSTOM","name":"bot.chat.message","value":{"botId":"b1","conversationId":"c1","messageId":"m-6","phase":"pending"}}

                """
                return (response, Data(firstStream.utf8))
            }
            let secondStream = """
            id: r:0,g:900
            event: resync_required
            data: {"type":"RESYNC_REQUIRED","reason":"retention_gap","headSeq":900}

            """
            return (response, Data(secondStream.utf8))
        }

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [BotChatMockURLProtocol.self]
        let client = URLSessionAgUiStreamClient(
            session: URLSession(configuration: config),
            reconnectPolicy: AgUiReconnectPolicy(initialDelaySeconds: 0.01, maxDelaySeconds: 0.02, multiplier: 2, maxAttempts: 1)
        )
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:4317/api/ag-ui/bots/b1/stream"))
        var events: [AgUiEvent] = []
        for await output in client.stream(url: url, bearerToken: "cds_tok") {
            if case .event(let event) = output {
                events.append(event)
            }
            if events.count >= 2 {
                break
            }
        }

        let seenLastEventIds = recorder.snapshot()
        XCTAssertEqual(seenLastEventIds.count, 2)
        XCTAssertNil(seenLastEventIds[0])
        XCTAssertEqual(seenLastEventIds[1], "r:0,g:898")
        XCTAssertEqual(events.count, 2)

        var sessionState = AgUiSessionState(activeConversationId: "c1")
        for event in events {
            sessionState = AgUiStateReducer.apply(event, to: sessionState)
        }
        XCTAssertEqual(sessionState.botChatRevision, 2)
    }

    @MainActor
    func testBotLiveStreamViewModelTriggersResyncOnSseReconnectAndWsResync() async throws {
        let tokenStore = BotChatTestTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_tok")
        _ = try await profileStore.selectProfile(id: profile.id)

        let sseClient = ControlledAgUiStreamClient()
        let wsClient = ControlledDeskProgressClient()
        let viewModel = BotLiveStreamViewModel(
            client: sseClient,
            progressClient: wsClient,
            profileStore: profileStore
        )

        viewModel.connect(botId: "b1", runId: nil)
        try await waitUntil { sseClient.isSubscribed && wsClient.isSubscribed }

        sseClient.emit(.status(.connected))
        try await waitUntil { viewModel.sessionState.connectionStatus == .connected }
        XCTAssertEqual(viewModel.sessionState.botChatRevision, 0)

        sseClient.emit(.status(.reconnecting(attempt: 1)))
        sseClient.emit(.status(.connected))
        try await waitUntil { viewModel.sessionState.botChatRevision == 1 }
        XCTAssertEqual(viewModel.sessionState.botResyncRevision, 1)

        wsClient.emit(.custom(name: "desk.realtime.resync", value: .object(["botId": .string("b1")]), timestamp: 0))
        try await waitUntil { viewModel.sessionState.botChatRevision == 2 }
        XCTAssertEqual(viewModel.sessionState.botResyncRevision, 2)

        viewModel.disconnect()
        sseClient.finish()
        wsClient.finish()
    }

    func testOneToOneBotChatProgressAcceptedWithoutRunStartedAndIsolatedAcrossOverlappingTurns() {
        let pending6 = BotChatMessage(
            messageId: "m-6",
            conversationId: "c1",
            botId: "b1",
            seq: 6,
            role: .assistant,
            content: "생각 중...",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )
        let pending8 = BotChatMessage(
            messageId: "m-8",
            conversationId: "c1",
            botId: "b1",
            seq: 8,
            role: .assistant,
            content: "생각 중...",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )

        var state = AgUiSessionState(isRunning: false, activeConversationId: "c1")
        state = AgUiStateReducer.reconcileStream(with: [pending6, pending8], conversationId: "c1", in: state)
        XCTAssertEqual(state.activeChatMessageIds, ["m-6", "m-8"])

        let progress6 = AgUiEvent.botChatProgress(
            BotChatProgressEvent(
                botId: "b1",
                conversationId: "c1",
                messageId: "m-6",
                phase: "pass2",
                label: "레포 릴리즈 조회 중…",
                heartbeat: true,
                hasOutput: false
            ),
            timestamp: 1000
        )
        state = AgUiStateReducer.apply(progress6, to: state)
        XCTAssertEqual(state.liveProgressLabel, "레포 릴리즈 조회 중…")
        XCTAssertEqual(state.activeStreamMessageId, "m-6")

        let done6 = AgUiEvent.botChatMessage(
            BotChatMessageEvent(
                botId: "b1",
                conversationId: "c1",
                messageId: "m-6",
                phase: .done,
                isFinal: true,
                contentRevision: 1
            ),
            timestamp: 2000
        )
        state = AgUiStateReducer.apply(done6, to: state)
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertEqual(state.activeChatMessageIds, ["m-8"])

        state = AgUiStateReducer.apply(progress6, to: state)
        XCTAssertNil(state.liveProgressLabel)

        let progress8 = AgUiEvent.botChatProgress(
            BotChatProgressEvent(
                botId: "b1",
                conversationId: "c1",
                messageId: "m-8",
                phase: "pass1",
                label: "스케줄 상태 확인 중…",
                heartbeat: true,
                hasOutput: false
            ),
            timestamp: 3000
        )
        state = AgUiStateReducer.apply(progress8, to: state)
        XCTAssertEqual(state.liveProgressLabel, "스케줄 상태 확인 중…")
        XCTAssertEqual(state.activeStreamMessageId, "m-8")

        let done8 = AgUiEvent.botChatMessage(
            BotChatMessageEvent(
                botId: "b1",
                conversationId: "c1",
                messageId: "m-8",
                phase: .done,
                isFinal: true,
                contentRevision: 1
            ),
            timestamp: 4000
        )
        state = AgUiStateReducer.apply(done8, to: state)
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertTrue(state.activeChatMessageIds.isEmpty)

        state = AgUiStateReducer.apply(progress8, to: state)
        XCTAssertNil(state.liveProgressLabel)
    }

    @MainActor
    func testBotChatActiveTurnSyncLoopResetsFastBudgetPerTurnAndBacksOffInsteadOfStoppingEarly() async {
        let policy = BotChatPollPolicy(activeIntervalSeconds: 2, idleIntervalSeconds: 10, maxActivePolls: 2)
        XCTAssertEqual(policy.nextStep(hasActiveTurn: true, activePolls: 0)?.delaySeconds, 2)
        XCTAssertEqual(policy.nextStep(hasActiveTurn: true, activePolls: 1)?.delaySeconds, 2)
        XCTAssertEqual(policy.nextStep(hasActiveTurn: true, activePolls: 2)?.delaySeconds, 10)
        XCTAssertNil(policy.nextStep(hasActiveTurn: false, activePolls: 0))

        var polls = 0
        var sleepDelays: [TimeInterval] = []
        var activeIds = ["m-6", "m-8"]

        await BotLiveRunView.runActiveTurnSyncLoop(
            policy: policy,
            activeMessageIds: { activeIds },
            isFetching: { false },
            onPoll: {
                polls += 1
                if polls == 3 {
                    activeIds = ["m-8"]
                } else if polls == 6 {
                    activeIds = []
                }
            },
            sleep: { seconds in
                sleepDelays.append(seconds)
            }
        )

        XCTAssertEqual(polls, 6)
        XCTAssertEqual(sleepDelays, [2, 2, 10, 2, 2, 10])

        var stuckFetchTicks = 0
        var stuckFetchPolls = 0
        await BotLiveRunView.runActiveTurnSyncLoop(
            policy: BotChatPollPolicy(activeIntervalSeconds: 2, idleIntervalSeconds: 10, maxActivePolls: 2),
            activeMessageIds: { stuckFetchTicks < 3 ? ["m-6"] : [] },
            isFetching: { true },
            onPoll: { stuckFetchPolls += 1 },
            sleep: { _ in stuckFetchTicks += 1 }
        )
        XCTAssertEqual(stuckFetchTicks, 3)
        XCTAssertEqual(stuckFetchPolls, 0)
    }

    func testBotLiveRunViewPresentationHelpersSurfaceHistoryErrorsAndPendingFallback() {
        XCTAssertNil(BotLiveRunView.historyErrorBanner(error: nil))
        XCTAssertNil(BotLiveRunView.historyErrorBanner(error: "   "))
        let banner = BotLiveRunView.historyErrorBanner(error: "HTTP 503")
        XCTAssertEqual(banner?.title, "대화 기록을 불러오지 못했습니다")
        XCTAssertEqual(banner?.detail, "HTTP 503")
        XCTAssertEqual(banner?.retryTitle, "다시 불러오기")

        let emptyPending = BotChatMessage(
            messageId: "m-6",
            conversationId: "c1",
            botId: "b1",
            seq: 6,
            role: .assistant,
            content: "   ",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )
        XCTAssertEqual(BotLiveRunView.resolvedAssistantBody(for: emptyPending), "생각 중…")

        let populatedPass1 = BotChatMessage(
            messageId: "m-6",
            conversationId: "c1",
            botId: "b1",
            seq: 6,
            role: .assistant,
            content: "1단계 심화 프롬프트 재작성 중…",
            contentRevision: 0,
            phase: .pass1,
            isFinal: false
        )
        XCTAssertEqual(BotLiveRunView.resolvedAssistantBody(for: populatedPass1), "1단계 심화 프롬프트 재작성 중…")

        let sessionWithoutLive = AgUiSessionState(activeConversationId: "c1")
        XCTAssertEqual(
            BotLiveRunView.inProgressIndicatorLabel(for: populatedPass1, sessionState: sessionWithoutLive),
            "응답 생성 중…"
        )

        let sessionWithLive = AgUiSessionState(
            liveProgressLabel: "레포 릴리즈 조회 중…",
            activeConversationId: "c1",
            activeStreamMessageId: "m-6"
        )
        XCTAssertEqual(
            BotLiveRunView.inProgressIndicatorLabel(for: populatedPass1, sessionState: sessionWithLive),
            "레포 릴리즈 조회 중…"
        )

        let doneMessage = BotChatMessage(
            messageId: "m-6",
            conversationId: "c1",
            botId: "b1",
            seq: 6,
            role: .assistant,
            content: "완료 응답",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        XCTAssertNil(BotLiveRunView.inProgressIndicatorLabel(for: doneMessage, sessionState: sessionWithLive))
    }

    func testStopBotConversationUsesDedicatedEndpointAndFailsClosed() async throws {
        let botId = "bot A/1?x#y%z"
        let convId = "conv B/2?k#v%w"
        let encodedBot = try XCTUnwrap(RemoteHostProfile.encodePathSegment(botId))
        let encodedConv = try XCTUnwrap(RemoteHostProfile.encodePathSegment(convId))
        let (repo, profileStore) = try await makeRepository()

        BotChatMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "POST")
            let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
            XCTAssertEqual(components.percentEncodedPath, "/api/bots/\(encodedBot)/conversations/\(encodedConv)/stop")
            let body = try XCTUnwrap(JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
            XCTAssertTrue(body.isEmpty)
            let payload = try JSONSerialization.data(withJSONObject: [
                "ok": true,
                "botId": botId,
                "conversationId": convId
            ])
            let response = try XCTUnwrap(
                HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
            )
            return (response, payload)
        }

        try await repo.stopBotConversation(botId: botId, conversationId: convId)
        let okRequests = BotChatMockURLProtocol.recordedRequests()
        XCTAssertEqual(okRequests.count, 1)
        XCTAssertTrue(okRequests.allSatisfy { $0.httpMethod == "POST" })

        for badPair in [("", "conv-1"), ("bot-1", ""), (".", "conv-1"), ("bot-1", ".."), ("  ", "conv-1")] {
            BotChatMockURLProtocol.configure { _ in throw URLError(.badURL) }
            do {
                try await repo.stopBotConversation(botId: badPair.0, conversationId: badPair.1)
                XCTFail("Expected invalid input for \(badPair)")
            } catch DomainError.invalidInput {}
            XCTAssertTrue(BotChatMockURLProtocol.recordedRequests().isEmpty)
        }

        for status in [401, 403, 404, 405, 500] {
            BotChatMockURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let response = try XCTUnwrap(
                    HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
                )
                return (response, Data(#"{"error":"failed"}"#.utf8))
            }
            do {
                try await repo.stopBotConversation(botId: "bot-a", conversationId: "conv-a")
                XCTFail("Expected failure for HTTP \(status)")
            } catch {
                let recorded = BotChatMockURLProtocol.recordedRequests()
                XCTAssertEqual(recorded.count, 1)
                XCTAssertFalse(recorded.contains { $0.httpMethod == "PATCH" })
            }
        }

        let badPayloads = [
            #"{"ok":false,"botId":"bot-a","conversationId":"conv-a"}"#,
            #"{"ok":true,"botId":"other-bot","conversationId":"conv-a"}"#,
            #"{"ok":true,"botId":"bot-a","conversationId":"other-conv"}"#,
            #"{"botId":"bot-a","conversationId":"conv-a"}"#,
            #"not-json"#
        ]
        for badPayload in badPayloads {
            BotChatMockURLProtocol.configure { request in
                let url = try XCTUnwrap(request.url)
                let response = try XCTUnwrap(
                    HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])
                )
                return (response, Data(badPayload.utf8))
            }
            do {
                try await repo.stopBotConversation(botId: "bot-a", conversationId: "conv-a")
                XCTFail("Expected failure for payload \(badPayload)")
            } catch {
                XCTAssertEqual(BotChatMockURLProtocol.recordedRequests().count, 1)
                XCTAssertFalse(BotChatMockURLProtocol.recordedRequests().contains { $0.httpMethod == "PATCH" })
            }
        }

        let readonlyProfile = RemoteHostProfile(
            id: "https://readonly.tail.ts.net",
            label: "Readonly",
            baseURL: try XCTUnwrap(URL(string: "https://readonly.tail.ts.net")),
            scope: .readonly
        )
        try await profileStore.saveProfile(readonlyProfile, bearerToken: "ro_token")
        _ = try await profileStore.selectProfile(id: readonlyProfile.id)
        BotChatMockURLProtocol.configure { _ in throw URLError(.badURL) }
        do {
            try await repo.stopBotConversation(botId: "bot-a", conversationId: "conv-a")
            XCTFail("Expected readonly refusal")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "mobile_forbidden")
        }
        XCTAssertTrue(BotChatMockURLProtocol.recordedRequests().isEmpty)
    }

    func testBotsReducerConversationStopLockSurvivesSwitchAndAcceptUntilTerminalOrReset() {
        let reducer = BotsReducer()
        let pendingA1 = BotChatMessage(
            messageId: "m-a1",
            conversationId: "conv-a",
            botId: "bot-a",
            seq: 2,
            role: .assistant,
            content: "생각 중...",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )
        let targetA1 = BotStopTarget(botId: "bot-a", conversationId: "conv-a", messageId: "m-a1")

        var state = reducer.reduce(state: BotsState(), intent: .selectBot("bot-a")).state
        state = reducer.reduce(state: state, intent: .selectBotConversation(botId: "bot-a", conversationId: "conv-a")).state
        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-a",
                requestedConversationId: "conv-a",
                generation: state.chatLoadGenerationByBotId["bot-a"],
                thread: BotChatThread(conversationId: "conv-a", messages: [pendingA1])
            )
        ).state

        let firstStop = reducer.reduce(state: state, intent: .stopBotConversation(targetA1))
        state = firstStop.state
        guard firstStop.effects.count == 1,
              case .postBotConversationStop(let stopKey, let requestId) = firstStop.effects[0] else {
            return XCTFail("Expected single postBotConversationStop effect, got \(firstStop.effects)")
        }
        XCTAssertEqual(state.conversationStops[stopKey]?.phase, .inFlight)
        XCTAssertFalse(firstStop.effects.contains { if case .patchBotState = $0 { return true }; return false })

        let duplicateStop = reducer.reduce(state: state, intent: .stopBotConversation(targetA1))
        XCTAssertTrue(duplicateStop.effects.isEmpty)

        state = reducer.reduce(state: state, intent: .selectBotConversation(botId: "bot-a", conversationId: "conv-b")).state
        let acceptedWhileAway = reducer.reduce(
            state: state,
            intent: .botConversationStopAccepted(key: stopKey, requestId: requestId)
        )
        state = acceptedWhileAway.state
        XCTAssertEqual(state.conversationStops[stopKey]?.phase, .requested)
        XCTAssertTrue(acceptedWhileAway.effects.isEmpty)

        state = reducer.reduce(state: state, intent: .selectBotConversation(botId: "bot-a", conversationId: "conv-a")).state
        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-a",
                requestedConversationId: "conv-a",
                generation: state.chatLoadGenerationByBotId["bot-a"],
                thread: BotChatThread(conversationId: "conv-a", messages: [pendingA1])
            )
        ).state
        XCTAssertEqual(state.conversationStops[stopKey]?.phase, .requested)
        XCTAssertTrue(reducer.reduce(state: state, intent: .stopBotConversation(targetA1)).effects.isEmpty)

        let terminalEvent = BotChatMessageEvent(
            botId: "bot-a",
            conversationId: "conv-a",
            messageId: "m-a1",
            phase: .pending,
            isFinal: true,
            contentRevision: 1
        )
        state = reducer.reduce(state: state, intent: .botConversationTerminal(terminalEvent)).state
        XCTAssertNil(state.conversationStops[stopKey])

        let pendingA2 = BotChatMessage(
            messageId: "m-a2",
            conversationId: "conv-a",
            botId: "bot-a",
            seq: 4,
            role: .assistant,
            content: "새 응답 중...",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )
        let targetA2 = BotStopTarget(botId: "bot-a", conversationId: "conv-a", messageId: "m-a2")
        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-a",
                requestedConversationId: "conv-a",
                generation: state.chatLoadGenerationByBotId["bot-a"],
                thread: BotChatThread(conversationId: "conv-a", messages: [pendingA2])
            )
        ).state
        let nextStop = reducer.reduce(state: state, intent: .stopBotConversation(targetA2))
        state = nextStop.state
        guard nextStop.effects.count == 1,
              case .postBotConversationStop(let stopKey2, let requestId2) = nextStop.effects[0] else {
            return XCTFail("Expected single stop effect for second turn")
        }

        let failedStop = reducer.reduce(
            state: state,
            intent: .botConversationStopFailed(key: stopKey2, requestId: requestId2, message: "응답 지연")
        )
        state = failedStop.state
        XCTAssertEqual(state.conversationStops[stopKey2]?.phase, .unconfirmed("응답 지연"))
        XCTAssertTrue(failedStop.effects.isEmpty)

        let retriedStop = reducer.reduce(state: state, intent: .stopBotConversation(targetA2))
        state = retriedStop.state
        guard retriedStop.effects.count == 1,
              case .postBotConversationStop(let retryKey, let retryRequestId) = retriedStop.effects[0] else {
            return XCTFail("Expected retry stop effect from unconfirmed state, got \(retriedStop.effects)")
        }
        XCTAssertEqual(retryKey, stopKey2)
        XCTAssertNotEqual(retryRequestId, requestId2)
        XCTAssertEqual(state.conversationStops[stopKey2]?.phase, .inFlight)
        XCTAssertTrue(reducer.reduce(state: state, intent: .stopBotConversation(targetA2)).effects.isEmpty)
        state = reducer.reduce(
            state: state,
            intent: .botConversationStopFailed(key: stopKey2, requestId: retryRequestId, message: "응답 지연")
        ).state
        XCTAssertEqual(state.conversationStops[stopKey2]?.phase, .unconfirmed("응답 지연"))

        let unknownPhaseMsg = BotChatMessage(
            messageId: "m-u1",
            conversationId: "conv-a",
            botId: "bot-a",
            seq: 5,
            role: .assistant,
            content: "미확인 상태",
            contentRevision: 0,
            phase: .unknown,
            isFinal: false
        )
        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-a",
                requestedConversationId: "conv-a",
                generation: state.chatLoadGenerationByBotId["bot-a"],
                thread: BotChatThread(conversationId: "conv-a", messages: [unknownPhaseMsg])
            )
        ).state
        XCTAssertTrue(
            reducer.reduce(
                state: state,
                intent: .stopBotConversation(
                    BotStopTarget(botId: "bot-a", conversationId: "conv-a", messageId: "m-u1")
                )
            ).effects.isEmpty
        )

        let siblingMessage = BotChatMessage(
            messageId: "m-b1",
            conversationId: "conv-b",
            botId: "bot-a",
            seq: 1,
            role: .assistant,
            content: "완료",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        state = reducer.reduce(
            state: state,
            intent: .botConversationTerminal(
                BotChatMessageEvent(
                    botId: "bot-a",
                    conversationId: siblingMessage.conversationId,
                    messageId: siblingMessage.messageId,
                    phase: .done,
                    isFinal: true,
                    contentRevision: 1
                )
            )
        ).state
        XCTAssertEqual(state.conversationStops[stopKey2]?.phase, .unconfirmed("응답 지연"))

        let reset = reducer.reduce(state: state, intent: .resetForConnectionChange).state
        XCTAssertEqual(reset.botStopGeneration, state.botStopGeneration + 1)
        XCTAssertTrue(reset.conversationStops.isEmpty)
        let staleAccepted = reducer.reduce(
            state: reset,
            intent: .botConversationStopAccepted(key: stopKey2, requestId: requestId2)
        )
        XCTAssertTrue(staleAccepted.state.conversationStops.isEmpty)
        XCTAssertTrue(staleAccepted.effects.isEmpty)
        let staleFailed = reducer.reduce(
            state: reset,
            intent: .botConversationStopFailed(key: stopKey2, requestId: requestId2, message: "늦은 오류")
        )
        XCTAssertTrue(staleFailed.state.conversationStops.isEmpty)

        let streamingState = AgUiSessionState(
            isRunning: true,
            liveProgressLabel: "작업 중…",
            activeConversationId: "conv-a",
            activeStreamMessageId: "m-a1",
            activeStreamConversationId: "conv-a"
        )
        XCTAssertEqual(
            BotLiveRunView.resolveStopTarget(
                botId: "bot-a",
                activeConversationId: "conv-a",
                sessionState: streamingState,
                chatMessages: []
            ),
            BotStopTarget(botId: "bot-a", conversationId: "conv-a", messageId: "m-a1")
        )
        XCTAssertNil(
            BotLiveRunView.resolveStopTarget(
                botId: "bot-a",
                activeConversationId: "conv-b",
                sessionState: streamingState,
                chatMessages: []
            )
        )
        XCTAssertFalse(
            BotLiveRunView.resolveHasActiveConversationTurn(
                activeStopTarget: nil,
                activeConversationId: "conv-b",
                sessionState: streamingState
            )
        )
        let pendingB = BotChatMessage(
            messageId: "m-b1",
            conversationId: "conv-b",
            botId: "bot-a",
            seq: 2,
            role: .assistant,
            content: "B 응답 중",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )
        XCTAssertEqual(
            BotLiveRunView.resolveStopTarget(
                botId: "bot-a",
                activeConversationId: "conv-b",
                sessionState: streamingState,
                chatMessages: [pendingB]
            ),
            BotStopTarget(botId: "bot-a", conversationId: "conv-b", messageId: "m-b1")
        )
    }

    @MainActor
    func testUpdateActiveConversationIdClearsStreamIdentityOnSwitch() async throws {
        let tokenStore = BotChatTestTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_tok")
        _ = try await profileStore.selectProfile(id: profile.id)

        let sseClient = ControlledAgUiStreamClient()
        let wsClient = ControlledDeskProgressClient()
        let vm = BotLiveStreamViewModel(
            client: sseClient,
            progressClient: wsClient,
            profileStore: profileStore
        )
        let pendingA1 = BotChatMessage(
            messageId: "m-a1",
            conversationId: "conv-a",
            botId: "bot-a",
            seq: 2,
            role: .assistant,
            content: "응답 중…",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )
        vm.updateActiveConversationId("conv-a")
        vm.reconcileStream(with: [pendingA1], conversationId: "conv-a")
        vm.connect(botId: "bot-a", runId: nil)
        try await waitUntil { sseClient.isSubscribed }

        sseClient.emit(
            .event(
                .botChatProgress(
                    BotChatProgressEvent(
                        botId: "bot-a",
                        conversationId: "conv-a",
                        messageId: "m-a1",
                        phase: "pass1",
                        label: "작업 중…",
                        heartbeat: true,
                        hasOutput: false
                    ),
                    timestamp: 1000
                )
            )
        )
        try await waitUntil { vm.sessionState.activeStreamMessageId == "m-a1" }
        XCTAssertEqual(vm.sessionState.activeStreamConversationId, "conv-a")

        vm.updateActiveConversationId("conv-a")
        XCTAssertEqual(vm.sessionState.activeStreamMessageId, "m-a1")
        XCTAssertEqual(vm.sessionState.activeStreamConversationId, "conv-a")

        vm.updateActiveConversationId("conv-b")
        XCTAssertEqual(vm.sessionState.activeConversationId, "conv-b")
        XCTAssertNil(vm.sessionState.activeStreamMessageId)
        XCTAssertNil(vm.sessionState.activeStreamConversationId)
        XCTAssertNil(vm.sessionState.liveProgressLabel)
        XCTAssertNil(vm.sessionState.liveProgressPhase)
        XCTAssertTrue(vm.sessionState.activeChatMessageIds.isEmpty)
        XCTAssertNil(vm.sessionState.lastTerminalBotChatMessage)

        vm.disconnect()
        sseClient.finish()
        wsClient.finish()
    }

    @MainActor
    func testAppStoresPostBotConversationStopBlocksReadonlyAndDiscardsStaleResults() async {
        struct RecordingBotRepo: BotRepository {
            let result: Result<Void, Error>
            let onCall: @Sendable (String, String) -> Void

            func fetchBots() async throws -> [BotSummary] { [] }
            func fetchRooms() async throws -> [RoomSummary] { [] }
            func fetchDeliverables(botId: String) async throws -> [DeliverableReceipt] { [] }
            func fetchRunDiff(runId: String) async throws -> [DiffFile] { [] }
            func sendBotPrompt(botId: String, prompt: String, model: ComposerModel?, attachments: [ChatAttachmentDraft]) async throws -> String? { nil }
            func sendBotPrompt(botId: String, prompt: String, model: ComposerModel?) async throws -> String? { nil }
            func sendBotChatMessage(botId: String, prompt: String, conversationId: String?, model: ComposerModel?, attachments: [ChatAttachmentDraft]) async throws -> BotChatSendResult { BotChatSendResult() }
            func submitGenUi(botId: String, blockId: String, values: [String: String]) async throws -> GenUiSubmission { fatalError("unused") }
            func fetchMcpInstalls() async throws -> [McpInstallSummary] { [] }
            func toggleBotMcpInstall(installId: String, botId: String, enabled: Bool) async throws -> McpInstallSummary { fatalError("unused") }
            func fetchBotDetail(botId: String) async throws -> BotDetailSnapshot { fatalError("unused") }
            func fetchBrowserScreenshot(botId: String, artifactId: String) async throws -> Data { Data() }
            func resolveBrowserWall(botId: String, action: String, runId: String?) async throws {}
            func toggleBotState(botId: String, active: Bool) async throws -> BotSummary { fatalError("unused") }
            func toggleBotRoutine(botId: String, routineId: String, paused: Bool) async throws -> BotRoutineSummary { fatalError("unused") }
            func fetchScheduleCalendar(tzOffsetMinutes: Int) async throws -> ScheduleCalendarSnapshot { fatalError("unused") }
            func fetchScheduleCalendar(tzOffsetMinutes: Int, startMs: Int64?, endMs: Int64?) async throws -> ScheduleCalendarSnapshot { fatalError("unused") }
            func parseNaturalLanguageSchedule(text: String, tzOffsetMinutes: Int) async throws -> ParsedScheduleDraft { fatalError("unused") }
            func createBotRoutine(botId: String, spec: RoutineWriteSpec) async throws -> BotRoutineSummary { fatalError("unused") }
            func updateBotRoutine(botId: String, routineId: String, spec: RoutineWriteSpec) async throws -> BotRoutineSummary { fatalError("unused") }
            func deleteBotRoutine(botId: String, routineId: String) async throws {}
            func runBotRoutineNow(botId: String, routineId: String) async throws -> String { "" }
            func fetchWorkflowRuns(botId: String?) async throws -> [WorkflowRunSummary] { [] }
            func fetchWorkflowHandoffs(runId: String) async throws -> [WorkflowHandoffSummary] { [] }
            func completeWorkflowHandoff(runId: String, handoffId: String, decision: ApprovalResolution, reason: String?) async throws -> WorkflowRunSummary { fatalError("unused") }
            func fetchBotTemplates(botId: String?) async throws -> BotTemplatesCatalog { fatalError("unused") }
            func fetchConnectors() async throws -> [ConnectorHealthSummary] { [] }
            func fetchResumableSessions() async throws -> [ResumableSessionSummary] { [] }
            func resumeSessionRecovery(sessionId: String) async throws -> ResumeRecoveryOutcome { fatalError("unused") }
            func fetchMcpPreview(projectId: String?, botId: String?) async throws -> [McpPreviewServer] { [] }
            func fetchBotIntegrations(botId: String) async throws -> [BotIntegrationItem] { [] }
            func fetchBotAutomations(botId: String, limit: Int?) async throws -> [BotAutomationSummary] { [] }
            func fetchBotMessages(botId: String, conversationId: String?) async throws -> BotChatThread { BotChatThread() }
            func stopBotConversation(botId: String, conversationId: String) async throws {
                onCall(botId, conversationId)
                try result.get()
            }
            func deleteBot(botId: String) async throws {}
            func fetchRoomDetail(roomId: String) async throws -> RoomSummary { fatalError("unused") }
            func fetchRoomMessagesPage(roomId: String, beforeSeq: String?, limit: Int) async throws -> RoomMessagesPage? { nil }
            func createRoom(name: String, mode: String, botIds: [String], maxHops: Int?, coordinatorBotId: String?, starterPrompt: String?) async throws -> RoomSummary { fatalError("unused") }
            func updateRoom(roomId: String, name: String?, botIds: [String]?, mode: String?, maxHops: Int?, coordinatorBotId: String?) async throws -> RoomSummary { fatalError("unused") }
            func sendRoomMessage(roomId: String, content: String, turnSeq: Int?, targetBotId: String?, attachments: [ChatAttachmentDraft]) async throws -> RoomSummary { fatalError("unused") }
            func stopRoom(roomId: String) async throws -> RoomSummary { fatalError("unused") }
            func commitRoomCard(roomId: String, cardId: String, actionKind: RoomCardActionKind, optionId: String?, params: [String: String]?) async throws -> RoomCardCommitResult { fatalError("unused") }
        }

        final class CallLog: @unchecked Sendable {
            private let lock = NSLock()
            private var entries: [(String, String)] = []

            func append(_ botId: String, _ conversationId: String) {
                lock.lock()
                entries.append((botId, conversationId))
                lock.unlock()
            }

            var count: Int {
                lock.lock()
                defer { lock.unlock() }
                return entries.count
            }

            var isEmpty: Bool { count == 0 }
        }

        let target = BotStopTarget(botId: "bot-a", conversationId: "conv-a", messageId: "m-1")
        let key = BotStopKey(generation: 1, target: target)
        let called = CallLog()
        let repo = RecordingBotRepo(result: .success(())) { botId, convId in
            called.append(botId, convId)
        }

        var readonlyDispatched: [BotsIntent] = []
        await AppStores.handlePostBotConversationStopEffect(
            key: key,
            requestId: 7,
            scope: .readonly,
            botRepo: repo,
            notifyIfUnauthorized: { _ in },
            dispatch: { readonlyDispatched.append($0) }
        )
        XCTAssertTrue(called.isEmpty)
        guard readonlyDispatched.count == 1,
              case .botConversationStopFailed(let failedKey, let failedRequestId, _) = readonlyDispatched[0] else {
            return XCTFail("Expected stop failed for readonly scope")
        }
        XCTAssertEqual(failedKey, key)
        XCTAssertEqual(failedRequestId, 7)

        var staleDispatched: [BotsIntent] = []
        await AppStores.handlePostBotConversationStopEffect(
            key: key,
            requestId: 8,
            scope: .standard,
            botRepo: repo,
            isCurrent: { false },
            notifyIfUnauthorized: { _ in },
            dispatch: { staleDispatched.append($0) }
        )
        XCTAssertTrue(called.isEmpty)
        XCTAssertTrue(staleDispatched.isEmpty)

        var okDispatched: [BotsIntent] = []
        await AppStores.handlePostBotConversationStopEffect(
            key: key,
            requestId: 9,
            scope: .standard,
            botRepo: repo,
            notifyIfUnauthorized: { _ in },
            dispatch: { okDispatched.append($0) }
        )
        XCTAssertEqual(called.count, 1)
        XCTAssertEqual(okDispatched, [.botConversationStopAccepted(key: key, requestId: 9)])

        let throwingRepo = RecordingBotRepo(
            result: .failure(DomainError.unauthorized)
        ) { botId, convId in
            called.append(botId, convId)
        }
        var unauthorizedCount = 0
        var errDispatched: [BotsIntent] = []
        await AppStores.handlePostBotConversationStopEffect(
            key: key,
            requestId: 10,
            scope: .standard,
            botRepo: throwingRepo,
            notifyIfUnauthorized: { _ in unauthorizedCount += 1 },
            dispatch: { errDispatched.append($0) }
        )
        XCTAssertEqual(unauthorizedCount, 1)
        guard errDispatched.count == 1,
              case .botConversationStopFailed(let errKey, let errReqId, _) = errDispatched[0] else {
            return XCTFail("Expected stop failed after repo throw, got \(errDispatched)")
        }
        XCTAssertEqual(errKey, key)
        XCTAssertEqual(errReqId, 10)

        let stopGate = CallLog()
        let flipStopRepo = RecordingBotRepo(result: .success(())) { botId, convId in
            stopGate.append(botId, convId)
        }
        var stopChecks = 0
        var midFlightStopDispatched: [BotsIntent] = []
        await AppStores.handlePostBotConversationStopEffect(
            key: key,
            requestId: 11,
            scope: .standard,
            botRepo: flipStopRepo,
            isCurrent: {
                stopChecks += 1
                return stopChecks == 1
            },
            notifyIfUnauthorized: { _ in },
            dispatch: { midFlightStopDispatched.append($0) }
        )
        XCTAssertEqual(stopGate.count, 1)
        XCTAssertTrue(midFlightStopDispatched.isEmpty)

        var fetchChecks = 0
        var midFlightFetchDispatched: [BotsIntent] = []
        await AppStores.handleFetchBotMessagesEffect(
            botId: "bot-a",
            conversationId: "conv-a",
            generation: 1,
            botRepo: flipStopRepo,
            isCurrent: {
                fetchChecks += 1
                return fetchChecks == 1
            },
            notifyIfUnauthorized: { _ in },
            dispatch: { midFlightFetchDispatched.append($0) }
        )
        XCTAssertTrue(midFlightFetchDispatched.isEmpty)
    }
}
