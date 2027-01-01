import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

private final class ParityV024MockURLProtocol: URLProtocol, @unchecked Sendable {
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

private final class ParityV024TokenStore: SecureTokenStore, @unchecked Sendable {
    private var storage: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws { storage[key] = token }
    func loadToken(forKey key: String) -> String? { storage[key] }
    func deleteToken(forKey key: String) { storage.removeValue(forKey: key) }
}

private final class ParityV024Signer: BiometricSigner, @unchecked Sendable {
    func existingPublicKey() -> String? { "pub" }
    func createKeyIfNeeded() throws -> String { "pub" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

private struct StubRoomRealtimeClient: RoomRealtimeClient {
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> {
        AsyncStream { continuation in
            continuation.finish()
        }
    }
}

private final class ScriptedAgUiStreamClient: AgUiStreamingClient, @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: AsyncStream<AgUiStreamOutput>.Continuation?

    func stream(url: URL, bearerToken: String?) -> AsyncStream<AgUiStreamOutput> {
        AsyncStream { continuation in
            self.lock.lock()
            self.continuation = continuation
            self.lock.unlock()
            continuation.yield(.status(.connected))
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

private final class ScriptedDeskProgressClient: DeskProgressStreamingClient, @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: AsyncStream<AgUiEvent>.Continuation?
    private var lastBotId: String?
    private var cancelledCount = 0

    func streamProgressEvents(botId: String, runId: String?) -> AsyncStream<AgUiEvent> {
        AsyncStream { continuation in
            self.lock.lock()
            self.lastBotId = botId
            self.continuation = continuation
            self.lock.unlock()
            continuation.onTermination = { _ in
                self.lock.lock()
                self.cancelledCount += 1
                self.lock.unlock()
            }
        }
    }

    func emitRawWsFrame(_ json: String) {
        lock.lock()
        let active = continuation
        let botId = lastBotId ?? ""
        lock.unlock()
        let parsed = DeskRealtimeFrameParser.parseAgUiEvents(from: Data(json.utf8))
            .filter { LiveDeskRoomRealtimeClient.matchesBotScope(event: $0, botId: botId, runId: nil) }
        for event in parsed {
            active?.yield(event)
        }
    }

    func terminationCount() -> Int {
        lock.lock()
        defer { lock.unlock() }
        return cancelledCount
    }
}

final class MobileParityV024Tests: XCTestCase {
    private func makeRepo(scope: MobileScope = .standard) async throws -> LiveAgentFlowRepository {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ParityV024MockURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let profileStore = RemoteProfileStore(tokenStore: ParityV024TokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok_v024")
        _ = try await profileStore.selectProfile(id: profile.id)
        return LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: ParityV024Signer())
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

    func testProgressHeartbeatsRefreshLivenessAndPreventFalseStallOnLongRuns() throws {
        let startJson = #"{"type":"RUN_STARTED","threadId":"t1","runId":"run-1","timestamp":1000}"#
        let turnBeat1 = #"{"type":"agent.turn.progress","payload":{"sessionId":"s1","turnId":"turn-1","label":"심층 분석 진행 중…","phase":"pass1","heartbeat":true,"hasOutput":false},"timestamp":11000}"#
        let botBeat2 = #"{"type":"bot.chat.progress","payload":{"botId":"bot-1","conversationId":"c1","messageId":"msg-1","phase":"pass2","label":"2단계: 재작성된 프롬프트 자동 실행 중…","heartbeat":true,"hasOutput":true},"timestamp":150000}"#

        var state = AgUiSessionState()
        state = AgUiStateReducer.apply(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: startJson)), to: state)
        let seqAfterStart = state.lastHeartbeatSequence

        state = AgUiStateReducer.apply(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: turnBeat1)), to: state)
        XCTAssertEqual(state.liveProgressLabel, "심층 분석 진행 중…")
        XCTAssertEqual(state.liveProgressPhase, "pass1")
        XCTAssertEqual(state.lastHeartbeatSequence, seqAfterStart + 1)

        state = AgUiStateReducer.apply(try SseLineParser.decodeAgUiEvent(from: SseFrame(data: botBeat2)), to: state)
        XCTAssertEqual(state.liveProgressLabel, "2단계: 재작성된 프롬프트 자동 실행 중…")
        XCTAssertEqual(state.liveProgressPhase, "pass2")
        XCTAssertEqual(state.lastHeartbeatSequence, seqAfterStart + 2)

        let workingModel = WorkingCardMapper.from(
            sessionState: state,
            botId: "bot-1",
            botName: "Deep Drill",
            elapsedSeconds: 150,
            silenceSeconds: 8
        )
        XCTAssertEqual(workingModel?.state, .running)
        XCTAssertEqual(workingModel?.stage, .usingTools)
        XCTAssertNil(workingModel?.note)
        XCTAssertEqual(workingModel?.effectiveLiveHeartbeatLabel, "2단계: 재작성된 프롬프트 자동 실행 중…")
        XCTAssertTrue(workingModel?.showsLiveHeartbeat ?? false)
    }

    func testLateProgressHeartbeatsAreStrictlyRejectedAfterCompletionAndFailure() throws {
        var state = AgUiSessionState()
        let start = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"RUN_STARTED","threadId":"t1","runId":"run-1","timestamp":1000}"#)
        )
        state = AgUiStateReducer.apply(start, to: state)

        let completedTurn = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"agent.turn.completed","payload":{"turnId":"turn-9"},"timestamp":2000}"#)
        )
        state = AgUiStateReducer.apply(completedTurn, to: state)
        let seqBeforeLateTurn = state.lastHeartbeatSequence

        let lateTurnHeartbeat = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"agent.turn.progress","payload":{"sessionId":"s1","turnId":"turn-9","label":"늦게 도착한 진행 표시","phase":"pass1","heartbeat":true,"hasOutput":false},"timestamp":3000}"#)
        )
        state = AgUiStateReducer.apply(lateTurnHeartbeat, to: state)
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertEqual(state.lastHeartbeatSequence, seqBeforeLateTurn)

        let doneBotMessage = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"bot.chat.message","payload":{"botId":"bot-1","conversationId":"c1","messageId":"msg-9","phase":"done","isFinal":true},"timestamp":4000}"#)
        )
        state = AgUiStateReducer.apply(doneBotMessage, to: state)
        let seqBeforeLateBot = state.lastHeartbeatSequence

        let lateBotHeartbeat = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"bot.chat.progress","payload":{"botId":"bot-1","conversationId":"c1","messageId":"msg-9","phase":"pass2","label":"이미 끝난 메시지 하트비트","heartbeat":true,"hasOutput":false},"timestamp":5000}"#)
        )
        state = AgUiStateReducer.apply(lateBotHeartbeat, to: state)
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertEqual(state.lastHeartbeatSequence, seqBeforeLateBot)

        let finish = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"RUN_FINISHED","threadId":"t1","runId":"run-1","outcome":"success","timestamp":6000}"#)
        )
        state = AgUiStateReducer.apply(finish, to: state)
        let seqAfterFinish = state.lastHeartbeatSequence

        let postFinishHeartbeat = try SseLineParser.decodeAgUiEvent(
            from: SseFrame(data: #"{"type":"agent.turn.progress","payload":{"sessionId":"s1","turnId":"turn-fresh","label":"종료 후 하트비트","phase":"pass1","heartbeat":true,"hasOutput":false},"timestamp":7000}"#)
        )
        state = AgUiStateReducer.apply(postFinishHeartbeat, to: state)
        XCTAssertFalse(state.isRunning)
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertEqual(state.lastHeartbeatSequence, seqAfterFinish)
    }

    func testRoomDtoDecodesCanonicalContractLegacyAliasesAndUnknownMode() throws {
        let json = """
        {
          "roomId": "room_r1",
          "name": "릴리스 검토방",
          "mode": "custom_debate_v2",
          "coordinatorBotId": "bot-a",
          "state": "COMPLETED",
          "turnOwner": "bot-b",
          "turnSeq": 5,
          "hopCount": 2,
          "maxHops": 6,
          "standupNextIndex": 1,
          "policyEpoch": 3,
          "taint": 0,
          "starterPrompt": "v0.2.4 배포 전 리스크 점검",
          "haltReason": null,
          "activeChainId": "chain-1",
          "interruptRequested": false,
          "inRoomHandoff": true,
          "members": ["bot-a", "bot-b"],
          "memberDetails": [
            { "botId": "bot-a", "ordinal": 0, "displayName": "아키텍트", "slug": "architect", "provider": "anthropic", "model": "claude-sonnet-4" },
            { "botId": "bot-b", "ordinal": 1, "displayName": "검증봇", "slug": "verifier", "provider": "openai", "model": "gpt-5" }
          ],
          "messages": [
            {
              "messageId": "m-1",
              "roomId": "room_r1",
              "senderRole": "assistant",
              "senderBotId": "bot-a",
              "content": "계약 점검 완료했습니다.",
              "hop": 1,
              "turnSeq": 2,
              "handoffTo": "bot-b",
              "handoffSummary": "테스트 확인 요청",
              "inRoomHandoff": true,
              "provider": "anthropic",
              "model": "claude-sonnet-4",
              "status": "done",
              "createdAt": 1764200000000
            },
            {
              "msgId": "m-legacy",
              "originClass": "owner",
              "authorRef": "owner",
              "bodyText": "추가로 보안 체크도 부탁해요",
              "seqOrder": 3,
              "createdAt": 1764200005000
            }
          ]
        }
        """
        let envelope = try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(json.utf8))
        let room = SurfaceMapper.room(envelope.room)

        XCTAssertEqual(room.id, "room_r1")
        XCTAssertEqual(room.name, "릴리스 검토방")
        XCTAssertEqual(room.roomMode, .unknown("custom_debate_v2"))
        XCTAssertEqual(room.roomMode.rawValue, "custom_debate_v2")
        XCTAssertEqual(room.roomMode.labelKo, "custom_debate_v2")
        XCTAssertEqual(room.starterPrompt, "v0.2.4 배포 전 리스크 점검")
        XCTAssertEqual(room.members, ["bot-a", "bot-b"])
        XCTAssertEqual(room.memberCount, 2)
        XCTAssertEqual(room.memberDetails.count, 2)
        XCTAssertEqual(room.memberDetails[0].providerModelBadge, "anthropic · claude-sonnet-4")
        XCTAssertEqual(room.messages.count, 2)
        XCTAssertEqual(room.messages[0].messageId, "m-1")
        XCTAssertEqual(room.messages[0].senderRole, .assistant)
        XCTAssertEqual(room.messages[0].senderBotId, "bot-a")
        XCTAssertEqual(room.messages[0].providerModelBadge, "anthropic · claude-sonnet-4")
        XCTAssertEqual(room.messages[1].messageId, "m-legacy")
        XCTAssertEqual(room.messages[1].senderRole, .user)
        XCTAssertEqual(room.messages[1].content, "추가로 보안 체크도 부탁해요")
        XCTAssertTrue(room.isCompleted)
        XCTAssertTrue(room.canSendMessage)
    }

    func testRoomRepositoryCreatePatchMessageAndStopContracts() async throws {
        let repo = try await makeRepo()

        ParityV024MockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let method = request.httpMethod ?? "GET"
            let path = url.path

            if method == "GET" && path == "/api/bots/rooms/room_new" {
                let json = #"{"roomId":"room_new","roomSendScope":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","maxHops":6}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if method == "POST" && path == "/api/bots/rooms" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["name"] as? String, "기획 회의")
                XCTAssertEqual(body["botIds"] as? [String], ["bot-1", "bot-2"])
                let json = #"{"roomId":"room_new","name":"기획 회의","mode":"coordinator","state":"IDLE","maxHops":6,"members":["bot-1","bot-2"]}"#
                return (HTTPURLResponse(url: url, statusCode: 201, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if method == "PATCH" && path == "/api/bots/rooms/room_new" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["botIds"] as? [String], ["bot-1", "bot-2", "bot-3"])
                let json = #"{"roomId":"room_new","name":"기획 회의","mode":"pipeline","state":"IDLE","maxHops":6,"members":["bot-1","bot-2","bot-3"]}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if method == "POST" && path == "/api/bots/rooms/room_new/messages" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
                XCTAssertEqual(body["content"] as? String, "@bot-2 후속 검토 부탁합니다")
                XCTAssertEqual(body["toBotId"] as? String, "bot-2")
                let json = #"{"roomId":"room_new","name":"기획 회의","mode":"pipeline","state":"TURN_ACTIVE","turnSeq":2,"maxHops":6,"members":["bot-1","bot-2","bot-3"],"messages":[{"messageId":"msg-u1","roomId":"room_new","senderRole":"user","content":"@bot-2 후속 검토 부탁합니다","hop":0,"turnSeq":2,"status":"done"}]}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if method == "POST" && path == "/api/bots/rooms/room_new/stop" {
                let json = #"{"roomId":"room_new","name":"기획 회의","mode":"pipeline","state":"HALTED","haltReason":"stopped_by_owner","maxHops":6,"members":["bot-1","bot-2","bot-3"]}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let createUseCase = CreateRoomUseCase(repository: repo)
        do {
            _ = try await createUseCase.execute(name: "혼자방", botIds: ["bot-1"])
            XCTFail("Expected invalidInput when fewer than 2 bots are selected")
        } catch let error as DomainError {
            guard case .invalidInput = error else {
                return XCTFail("Unexpected error: \(error)")
            }
        }

        let created = try await createUseCase.execute(name: "기획 회의", mode: "coordinator", botIds: ["bot-1", "bot-2"])
        XCTAssertEqual(created.id, "room_new")
        XCTAssertEqual(created.members, ["bot-1", "bot-2"])

        let patched = try await repo.updateRoom(
            roomId: "room_new",
            name: "기획 회의",
            botIds: ["bot-1", "bot-2", "bot-3"],
            mode: "pipeline",
            maxHops: nil,
            coordinatorBotId: "bot-1"
        )
        XCTAssertEqual(patched.members.count, 3)
        XCTAssertEqual(patched.roomMode, .pipeline)

        let afterMessage = try await repo.sendRoomMessage(
            roomId: "room_new",
            content: "@bot-2 후속 검토 부탁합니다",
            turnSeq: 1,
            targetBotId: "bot-2"
        )
        XCTAssertEqual(afterMessage.state, "TURN_ACTIVE")
        XCTAssertEqual(afterMessage.messages.count, 1)

        let stopped = try await repo.stopRoom(roomId: "room_new")
        XCTAssertEqual(stopped.state, "HALTED")
        XCTAssertEqual(stopped.haltReason, "stopped_by_owner")
    }

    func testRoomDetailReducerHandlesLiveWsEventsFollowUpsAndRejectsLateRoomProgress() throws {
        let reducer = RoomDetailReducer()
        let t0 = Date(timeIntervalSince1970: 1_764_200_000)

        var state = RoomDetailState()
        let openResult = reducer.reduce(state: state, intent: .open(roomId: "room-1"))
        state = openResult.state
        XCTAssertEqual(openResult.effects, [.fetchRoom(roomId: "room-1")])

        let initialRoom = RoomSummary(
            id: "room-1",
            name: "디자인 검토",
            mode: "coordinator",
            state: "TURN_ACTIVE",
            memberCount: 2,
            maxHops: 4,
            activeChainId: "chain-1",
            members: ["bot-a", "bot-b"],
            memberDetails: [
                RoomMemberDetail(botId: "bot-a", ordinal: 0, displayName: "리서처", slug: "researcher"),
                RoomMemberDetail(botId: "bot-b", ordinal: 1, displayName: "코더", slug: "coder")
            ]
        )
        state = reducer.reduce(state: state, intent: .loaded(initialRoom)).state

        let wsFrameJson = """
        {
          "type": "events",
          "events": [
            {
              "seq": 10,
              "type": "room.progress",
              "payload": {
                "roomId": "room-1",
                "chainId": "chain-1",
                "botId": "bot-a",
                "displayName": "리서처",
                "provider": "anthropic",
                "model": "claude-sonnet-4",
                "hop": 1,
                "maxHops": 4,
                "phase": "pass1",
                "label": "리서처 · 자료 분석 중…",
                "heartbeat": true,
                "hasOutput": false
              }
            },
            {
              "seq": 11,
              "type": "room.message",
              "payload": {
                "roomId": "room-1",
                "chainId": "chain-1",
                "state": "TURN_ACTIVE",
                "turnSeq": 2,
                "message": {
                  "messageId": "rm-1",
                  "roomId": "room-1",
                  "senderRole": "assistant",
                  "senderBotId": "bot-a",
                  "content": "초안 정리 완료",
                  "hop": 1,
                  "turnSeq": 2,
                  "provider": "anthropic",
                  "model": "claude-sonnet-4",
                  "status": "done"
                }
              }
            },
            {
              "seq": 12,
              "type": "room.completed",
              "payload": {
                "roomId": "room-1",
                "chainId": "chain-1",
                "state": "COMPLETED",
                "turnSeq": 3,
                "hopCount": 1
              }
            }
          ]
        }
        """
        let events = DeskRealtimeFrameParser.parseRoomEvents(from: Data(wsFrameJson.utf8))
        XCTAssertEqual(events.count, 3)

        state = reducer.reduce(state: state, intent: .realtimeEvent(events[0], receivedAt: t0)).state
        XCTAssertEqual(state.liveProgress?.label, "리서처 · 자료 분석 중…")
        XCTAssertEqual(state.heartbeatSequence, 1)

        state = reducer.reduce(state: state, intent: .realtimeEvent(events[1], receivedAt: t0.addingTimeInterval(5))).state
        XCTAssertEqual(state.room?.messages.count, 1)
        XCTAssertNil(state.liveProgress)

        state = reducer.reduce(state: state, intent: .realtimeEvent(events[2], receivedAt: t0.addingTimeInterval(6))).state
        XCTAssertEqual(state.room?.state, "COMPLETED")
        let seqAtComplete = state.heartbeatSequence

        state = reducer.reduce(state: state, intent: .realtimeEvent(events[0], receivedAt: t0.addingTimeInterval(15))).state
        XCTAssertNil(state.liveProgress)
        XCTAssertEqual(state.heartbeatSequence, seqAtComplete)

        state = reducer.reduce(state: state, intent: .updateComposer("후속 질문 @co")).state
        XCTAssertEqual(RoomMentionParser.activeQuery(in: state.composerText), "co")
        state = reducer.reduce(state: state, intent: .insertMention(token: "coder")).state
        XCTAssertEqual(state.composerText, "후속 질문 @coder ")
        state = reducer.reduce(state: state, intent: .updateComposer(state.composerText + "확인해 주세요")).state

        let followUp = reducer.reduce(
            state: state,
            intent: .sendMessage(now: t0.addingTimeInterval(20))
        )
        XCTAssertEqual(
            followUp.effects,
            [.postMessage(roomId: "room-1", content: "후속 질문 @coder 확인해 주세요", turnSeq: 3, targetBotId: nil)]
        )
    }

    func testDeleteBotRepositoryAndReducerCleanupAndReadonlyGuard() async throws {
        let repo = try await makeRepo(scope: .standard)
        ParityV024MockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "DELETE")
            XCTAssertEqual(url.absoluteString, "https://desk.tail.ts.net/api/bots/bot%20special")
            let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil))
            return (response, Data(#"{"ok":true}"#.utf8))
        }

        let useCase = DeleteBotUseCase(repository: repo)
        try await useCase.execute(botId: "bot special")
        XCTAssertEqual(ParityV024MockURLProtocol.requests().count, 1)

        let readonlyRepo = try await makeRepo(scope: .readonly)
        do {
            try await readonlyRepo.deleteBot(botId: "bot-1")
            XCTFail("Expected mobile_readonly refusal")
        } catch let error as DomainError {
            guard case .serverRefused(let code, _) = error else {
                return XCTFail("Unexpected error: \(error)")
            }
            XCTAssertEqual(code, "mobile_readonly")
        }

        let reducer = BotsReducer()
        let botA = BotSummary(id: "bot-a", slug: "a", displayName: "A봇", role: "coding", state: .idle, cardState: .idle, autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0)
        let botB = BotSummary(id: "bot-b", slug: "b", displayName: "B봇", role: "research", state: .idle, cardState: .idle, autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0)
        var botsState = BotsState(
            bots: [botA, botB],
            selectedBotId: "bot-a",
            deliverables: [DeliverableReceipt(id: "d1", runId: "r1", type: "report", artifactSha256: "abc", sealedSha256: nil)],
            queuedRunIds: ["bot-a": "run-1"],
            routinesByBotId: ["bot-a": [BotRoutineSummary(routineId: "rt-1")]],
            workflowRuns: [WorkflowRunSummary(workflowRunId: "wf-1", workflowId: "w", botId: "bot-a", status: .running, stepCount: 2, completedSteps: 0, currentStepIndex: 0)]
        )

        let req = reducer.reduce(state: botsState, intent: .deleteBot(botId: "bot-a"))
        botsState = req.state
        XCTAssertEqual(req.effects, [.deleteBot(botId: "bot-a")])
        XCTAssertTrue(botsState.deletingBotIds.contains("bot-a"))

        let done = reducer.reduce(state: botsState, intent: .botDeleted(botId: "bot-a"))
        botsState = done.state
        XCTAssertEqual(botsState.bots.map(\.id), ["bot-b"])
        XCTAssertNil(botsState.selectedBotId)
        XCTAssertTrue(botsState.deliverables.isEmpty)
        XCTAssertNil(botsState.queuedRunIds["bot-a"])
        XCTAssertNil(botsState.routinesByBotId["bot-a"])
        XCTAssertTrue(botsState.workflowRuns.isEmpty)
        XCTAssertEqual(botsState.lastDeletedBotId, "bot-a")
        XCTAssertEqual(UserFacingCopy.deleteBotConfirmTitle, "봇을 삭제할까요?")
    }

    func testChatFollowWhileReadingAndReturningToBottom() {
        var follow = ChatScrollFollow()
        XCTAssertTrue(follow.shouldFollow(isInteracting: false))
        XCTAssertFalse(follow.shouldFollow(isInteracting: true))
        follow.userScrolled(distanceFromBottom: 180)
        XCTAssertFalse(follow.shouldFollow(isInteracting: false))
        follow.userScrolled(distanceFromBottom: 0)
        XCTAssertFalse(follow.shouldFollow(isInteracting: true))
        XCTAssertTrue(follow.shouldFollow(isInteracting: false))
    }

    func testBotChatRevisionIncrementsAcrossPhases() {
        var live = AgUiSessionState(activeConversationId: "conv-1")
        let missingConvEvent = AgUiEvent.custom(name: "bot.chat.message", value: .object([
            "botId": .string("bot-1"), "messageId": .string("reply"), "phase": .string("done")
        ]), timestamp: 0)
        live = AgUiStateReducer.apply(missingConvEvent, to: live)
        XCTAssertEqual(live.botChatRevision, 0)
        for phase in ["pass1", "pass2", "done"] {
            let event = AgUiEvent.custom(name: "bot.chat.message", value: .object([
                "botId": .string("bot-1"),
                "conversationId": .string("conv-1"),
                "messageId": .string("reply"),
                "phase": .string(phase)
            ]), timestamp: 0)
            live = AgUiStateReducer.apply(event, to: live)
        }
        XCTAssertEqual(live.botChatRevision, 3)
    }

    func testWritingTemplateFromServerCatalogMapsBothSkillsOnce() throws {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        let data = try Data(contentsOf: root.appendingPathComponent("server-rs/crates/af-desk-server/src/routes_batch3/bot_templates_catalog.json"))
        let source = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let entries = try XCTUnwrap(source["templates"] as? [[String: Any]])
        let listings = try entries.map { try XCTUnwrap($0["listing"] as? [String: Any]) }
        let payload = try JSONSerialization.data(withJSONObject: [
            "categories": try XCTUnwrap(source["categories"]), "templates": listings, "asOf": 0
        ])
        let dto = try JSONDecoder().decode(BotTemplatesResponseDTO.self, from: payload)
        let rows = DtoMapper.mapTemplatesCatalog(dto).templates.filter { $0.templateId == "writing-editor" }
        XCTAssertEqual(rows.count, 1)
        let writing = try XCTUnwrap(rows.first)
        XCTAssertEqual(writing.titleKo, "글쓰기")
        XCTAssertEqual(writing.galleryCategory, "planning_docs")
        XCTAssertEqual(writing.bundledSkillNamesKo, ["업무 글쓰기", "원고 쓰기와 퇴고"])
        XCTAssertFalse(writing.needsSetup)
        XCTAssertEqual(writing.executionMode, .singlePass)
    }

    func testExecutionModeDecodingAcrossBotListDetailAndTemplates() throws {
        let listJson = """
        {
          "bots": [
            { "botId": "b-deep", "slug": "drill", "displayName": "심층 분석 봇", "role": "research", "state": "IDLE", "executionMode": "rewrite_and_execute" },
            { "botId": "b-std", "slug": "std", "displayName": "일반 봇", "role": "general", "state": "IDLE", "executionMode": "single_pass" },
            { "botId": "b-legacy", "slug": "legacy", "displayName": "구버전 봇", "role": "general", "state": "IDLE" }
          ]
        }
        """
        let listDto = try JSONDecoder().decode(BotsListResponseDTO.self, from: Data(listJson.utf8))
        let bots = listDto.bots.map { DtoMapper.mapBot($0) }
        XCTAssertEqual(bots[0].executionMode, .rewriteAndExecute)
        XCTAssertTrue(bots[0].executionMode.isDeepDrill)
        XCTAssertEqual(bots[1].executionMode, .singlePass)
        XCTAssertFalse(bots[1].executionMode.isDeepDrill)
        XCTAssertEqual(bots[2].executionMode, .singlePass)

        let detailJson = """
        {
          "bot": { "botId": "b-deep", "slug": "drill", "displayName": "심층 분석 봇", "role": "research", "state": "IDLE" },
          "executionMode": "rewrite_and_execute"
        }
        """
        let detailDto = try JSONDecoder().decode(BotDetailResponseDTO.self, from: Data(detailJson.utf8))
        let detail = DtoMapper.mapBotDetail(detailDto)
        XCTAssertEqual(detail.bot?.executionMode, .rewriteAndExecute)

        let templatesJson = """
        {
          "templates": [
            {
              "templateId": "tpl-deep",
              "packId": "pack-1",
              "galleryCategory": "planning_docs",
              "titleKo": "기획 심화 봇",
              "summaryKo": "요구사항을 2단계로 정교화합니다.",
              "executionMode": "rewrite_and_execute"
            }
          ]
        }
        """
        let templatesDto = try JSONDecoder().decode(BotTemplatesResponseDTO.self, from: Data(templatesJson.utf8))
        let catalog = DtoMapper.mapTemplatesCatalog(templatesDto)
        XCTAssertEqual(catalog.templates.first?.executionMode, .rewriteAndExecute)
        XCTAssertFalse(UserFacingCopy.primaryLabelInventory.contains("2단계 심화 자동 실행"))
    }

    @MainActor
    func testRoomAndCatalogViewsConstructCleanly() {
        let botsStore = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { _, _ in }
        let roomStore = RoomDetailStore(initialState: RoomDetailState(), reducer: RoomDetailReducer()) { _, _ in }
        let createSheet = CreateRoomSheetView(bots: [], isCreating: false, errorMessage: nil, estopActive: false, scope: .standard) { _, _, _, _ in }
        let roomView = RoomDetailView(
            roomId: "room-1",
            initialRoomName: "테스트 그룹",
            store: roomStore,
            allBots: [],
            realtimeClient: StubRoomRealtimeClient()
        )
        let catalogView = BotCatalogView(bots: botsStore, onDeleteBot: { _ in })

        let router = AppRouter()
        router.selectedTab = .bots
        router.push(.roomDetail(roomId: "r1", roomName: "방"))
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
        router.pop()
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .botsBack)
        _ = createSheet
        _ = roomView
        _ = catalogView
    }

    @MainActor
    func testBotLiveStreamViewModelSubscribesToWsProgressEventsAndRejectsLateHeartbeats() async throws {
        let tokenStore = ParityV024TokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok_ws")
        _ = try await profileStore.selectProfile(id: profile.id)

        let sseClient = ScriptedAgUiStreamClient()
        let wsProgressClient = ScriptedDeskProgressClient()
        let viewModel = BotLiveStreamViewModel(
            client: sseClient,
            progressClient: wsProgressClient,
            profileStore: profileStore
        )

        viewModel.connect(botId: "bot-target", runId: "run-42")
        try await Task.sleep(nanoseconds: 40_000_000)

        sseClient.emit(.event(.runStarted(threadId: "t1", runId: "run-42", timestamp: 1000)))
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertTrue(viewModel.sessionState.isRunning)
        let seqAfterStart = viewModel.sessionState.lastHeartbeatSequence

        let mismatchedBotFrame = """
        {
          "type": "events",
          "events": [{
            "seq": 1,
            "type": "bot.chat.progress",
            "payload": {
              "botId": "bot-other",
              "conversationId": "c2",
              "messageId": "m-other",
              "phase": "pass1",
              "label": "다른 봇 진행 메시지",
              "heartbeat": true,
              "hasOutput": false
            },
            "ts": 2000
          }]
        }
        """
        wsProgressClient.emitRawWsFrame(mismatchedBotFrame)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertNil(viewModel.sessionState.liveProgressLabel)
        XCTAssertEqual(viewModel.sessionState.lastHeartbeatSequence, seqAfterStart)

        let matchingBotFrame = """
        {
          "type": "events",
          "events": [{
            "seq": 2,
            "type": "bot.chat.progress",
            "payload": {
              "botId": "bot-target",
              "conversationId": "c1",
              "messageId": "m-1",
              "phase": "pass1",
              "label": "1단계: 4항목 분석 중…",
              "heartbeat": true,
              "hasOutput": false
            },
            "ts": 3000
          }]
        }
        """
        wsProgressClient.emitRawWsFrame(matchingBotFrame)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertEqual(viewModel.sessionState.liveProgressLabel, "1단계: 4항목 분석 중…")
        XCTAssertEqual(viewModel.sessionState.liveProgressPhase, "pass1")
        XCTAssertEqual(viewModel.sessionState.lastHeartbeatSequence, seqAfterStart + 1)

        let singleEnvelopeTurnProgress = """
        {
          "seq": 3,
          "type": "agent.turn.progress",
          "payload": {
            "sessionId": "sess-99",
            "turnId": "turn-distinct-99",
            "label": "2단계: 재작성된 프롬프트 실행 중…",
            "phase": "pass2",
            "heartbeat": true,
            "hasOutput": true
          },
          "ts": 4000
        }
        """
        wsProgressClient.emitRawWsFrame(singleEnvelopeTurnProgress)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertEqual(viewModel.sessionState.liveProgressLabel, "2단계: 재작성된 프롬프트 실행 중…")
        XCTAssertEqual(viewModel.sessionState.lastHeartbeatSequence, seqAfterStart + 2)

        let terminalAndLateFrame = """
        {
          "type": "events",
          "events": [
            {
              "seq": 4,
              "type": "bot.chat.message",
              "payload": {
                "botId": "bot-target",
                "conversationId": "c1",
                "messageId": "m-1",
                "phase": "done",
                "isFinal": true
              },
              "ts": 5000
            },
            {
              "seq": 5,
              "type": "bot.chat.progress",
              "payload": {
                "botId": "bot-target",
                "conversationId": "c1",
                "messageId": "m-1",
                "phase": "pass2",
                "label": "완료 후 지연 하트비트",
                "heartbeat": true,
                "hasOutput": false
              },
              "ts": 6000
            }
          ]
        }
        """
        wsProgressClient.emitRawWsFrame(terminalAndLateFrame)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertNil(viewModel.sessionState.liveProgressLabel)
        XCTAssertEqual(viewModel.sessionState.lastHeartbeatSequence, seqAfterStart + 2)

        sseClient.emit(.event(.runFinished(threadId: "t1", runId: "run-42", timestamp: 7000, outcome: .success, interrupt: nil, result: nil)))
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertFalse(viewModel.sessionState.isRunning)

        wsProgressClient.emitRawWsFrame(singleEnvelopeTurnProgress)
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertFalse(viewModel.sessionState.isRunning)
        XCTAssertNil(viewModel.sessionState.liveProgressLabel)
        XCTAssertEqual(viewModel.sessionState.lastHeartbeatSequence, seqAfterStart + 2)

        viewModel.disconnect()
        sseClient.finish()
        try await Task.sleep(nanoseconds: 40_000_000)
        XCTAssertGreaterThanOrEqual(wsProgressClient.terminationCount(), 1)
    }

    func testPersistedToolEventsAndLegacyToolCallsDecodeNormalizeDedupAndFilterOnBotChatAndRoomMessages() async throws {
        let repo = try await makeRepo()
        ParityV024MockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if request.httpMethod == "GET" && url.path == "/api/bots/bot-1/messages" {
                let json = """
                {
                  "ok": true,
                  "botId": "bot-1",
                  "conversationId": "conv-1",
                  "messages": [
                    {
                      "messageId": "m-user",
                      "conversationId": "conv-1",
                      "botId": "bot-1",
                      "seq": 1,
                      "role": "user",
                      "content": "배포 리스크 점검해 줘",
                      "toolEvents": null,
                      "createdAt": 1764200000000
                    },
                    {
                      "messageId": "m-bot",
                      "conversationId": "conv-1",
                      "botId": "bot-1",
                      "seq": 2,
                      "role": "assistant",
                      "content": "점검 완료했습니다.",
                      "contentRevision": 5,
                      "toolEvents": [
                        null,
                        "ignored-primitive",
                        { "kind": "skill", "name": "release-check", "detail": "활성 스킬" },
                        { "kind": "collaboration", "name": "@딥 드릴", "detail": "협업 분석" },
                        { "kind": "tool", "name": "web_search", "detail": "swift 6 release" },
                        { "kind": "tool", "name": "web_search", "detail": "swift 6 release" },
                        { "tool": "bot_call_outgoing", "summary": "{\\"kind\\":\\"outgoing\\",\\"peerBotName\\":\\"alpha\\"}", "status": "allowed" },
                        { "tool": "bot_handoff_received", "name": "bot_handoff", "detail": "handoff" },
                        { "kind": "unknown_future_kind", "name": null, "detail": null }
                      ],
                      "toolCalls": [
                        { "tool": "web_search", "actionClass": "read_only", "summary": "swift 6 release", "status": "done" },
                        { "tool": "bash", "actionClass": "exec", "summary": "swift test", "status": "done" }
                      ],
                      "createdAt": 1764200005000
                    }
                  ]
                }
                """
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let thread = try await repo.fetchBotMessages(botId: "bot-1", conversationId: nil)
        let messagesReq = try XCTUnwrap(ParityV024MockURLProtocol.requests().first { $0.url?.path == "/api/bots/bot-1/messages" })
        let limitParam = URLComponents(url: try XCTUnwrap(messagesReq.url), resolvingAgainstBaseURL: false)?
            .queryItems?
            .first(where: { $0.name == "limit" })?
            .value
        XCTAssertEqual(limitParam, "100")
        XCTAssertEqual(thread.conversationId, "conv-1")
        XCTAssertEqual(thread.messages.count, 2)
        XCTAssertEqual(thread.messages[0].role, .user)
        XCTAssertTrue(thread.messages[0].toolEvents.isEmpty)
        XCTAssertEqual(thread.messages[1].contentRevision, 5)

        let botActivities = thread.messages[1].toolEvents
        XCTAssertEqual(botActivities.count, 4)
        XCTAssertEqual(botActivities[0].kind, .skill)
        XCTAssertEqual(botActivities[0].displayLabelKo, "스킬 · release-check")
        XCTAssertEqual(botActivities[0].detail, "활성 스킬")
        XCTAssertEqual(botActivities[1].kind, .bot)
        XCTAssertEqual(botActivities[1].name, "딥 드릴")
        XCTAssertEqual(botActivities[1].displayLabelKo, "협업 · @딥 드릴")
        XCTAssertEqual(botActivities[2].kind, .tool)
        XCTAssertEqual(botActivities[2].displayLabelKo, "도구 · web_search")
        XCTAssertEqual(botActivities[3].kind, .tool)
        XCTAssertEqual(botActivities[3].displayLabelKo, "도구 · bash")
        XCTAssertEqual(botActivities[3].detail, "swift test")

        let roomJson = """
        {
          "roomId": "room-tools",
          "name": "도구 점검방",
          "mode": "coordinator",
          "state": "COMPLETED",
          "maxHops": 4,
          "members": ["bot-1", "bot-2"],
          "messages": [
            {
              "messageId": "rm-tools-1",
              "roomId": "room-tools",
              "senderRole": "assistant",
              "senderBotId": "bot-1",
              "content": "도구와 협업 결과를 모았습니다.",
              "hop": 1,
              "turnSeq": 1,
              "status": "done",
              "toolEvents": [
                { "type": "bot", "name": "verifier", "detail": "검증 요청" },
                { "kind": "skill", "name": "qa-audit", "detail": null },
                { "tool": "bot_call_reply", "summary": "{\\"kind\\":\\"reply\\",\\"peerBotName\\":\\"verifier\\"}" }
              ],
              "toolCalls": [
                { "tool": "rg", "actionClass": "read_only", "summary": "toolEvents", "status": "done" },
                { "tool": "rg", "actionClass": "read_only", "summary": "toolEvents", "status": "done" }
              ]
            }
          ]
        }
        """
        let envelope = try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(roomJson.utf8))
        let room = SurfaceMapper.room(envelope.room)
        let roomActivities = try XCTUnwrap(room.messages.first?.toolEvents)
        XCTAssertEqual(roomActivities.count, 3)
        XCTAssertEqual(roomActivities[0].displayLabelKo, "협업 · @verifier")
        XCTAssertEqual(roomActivities[1].displayLabelKo, "스킬 · qa-audit")
        XCTAssertEqual(roomActivities[2].displayLabelKo, "도구 · rg")

        let reducer = BotsReducer()
        let loaded = reducer.reduce(state: BotsState(), intent: .botMessagesLoaded(botId: "bot-1", thread: thread))
        XCTAssertEqual(loaded.state.chatMessagesByBotId["bot-1"]?.count, 2)
        XCTAssertEqual(loaded.state.chatConversationIdByBotId["bot-1"], "conv-1")
        let deleted = reducer.reduce(state: loaded.state, intent: .botDeleted(botId: "bot-1"))
        XCTAssertNil(deleted.state.chatMessagesByBotId["bot-1"])
        XCTAssertNil(deleted.state.chatConversationIdByBotId["bot-1"])
    }

    @MainActor
    func testToolActivityStripAndViewsConstructCleanlyWithPersistedActivities() {
        let activities = [
            BotToolActivity(kind: .skill, name: "release-check", detail: "활성 스킬"),
            BotToolActivity(kind: .bot, name: "딥 드릴", detail: "협업 분석"),
            BotToolActivity(kind: .tool, name: "web_search", detail: String(repeating: "long-query-", count: 10))
        ]
        let summarized = BotToolActivityStrip.summarize([
            BotToolActivity(kind: .tool, name: "Glob", detail: nil),
            BotToolActivity(kind: .tool, name: "Glob", detail: "docs/*.md"),
            BotToolActivity(kind: .tool, name: "Glob", detail: "server-rs/**/*.rs"),
            BotToolActivity(kind: .tool, name: "Read", detail: "README.md"),
            BotToolActivity(kind: .skill, name: "release-check", detail: "활성 스킬")
        ])
        XCTAssertEqual(summarized.map(\.activity.name), ["Glob", "Read", "release-check"])
        XCTAssertEqual(summarized.map(\.count), [2, 1, 1])

        let strip = BotToolActivityStrip(activities: activities)
        let prose = BotProseCard(agentName: "리서처", text: "요약", toolEvents: activities)
        let chatMsg = BotChatMessage(
            messageId: "m-ui-1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 1,
            role: .assistant,
            content: "요약",
            toolEvents: activities
        )
        let liveView = BotLiveRunView(
            botId: "bot-1",
            botName: "리서처",
            runId: nil,
            chatMessages: [chatMsg],
            hasPendingApproval: false,
            onSendPrompt: { _, _, _, _ in },
            onSubmitForm: { _, _ in },
            onOpenApproval: { _ in },
            onOpenApprovals: {}
        )
        let room = RoomSummary(
            id: "r-1",
            name: "방",
            mode: "coordinator",
            state: "COMPLETED",
            memberCount: 2,
            maxHops: 4,
            members: ["bot-1", "bot-2"],
            messages: [
                RoomMessage(
                    messageId: "rm-ui-1",
                    roomId: "r-1",
                    senderRole: .assistant,
                    senderBotId: "bot-1",
                    content: "검토 완료",
                    toolEvents: activities
                )
            ]
        )
        let roomStore = RoomDetailStore(
            initialState: RoomDetailState(room: room),
            reducer: RoomDetailReducer()
        ) { _, _ in }
        let roomView = RoomDetailView(
            roomId: "r-1",
            initialRoomName: "방",
            store: roomStore,
            allBots: [],
            realtimeClient: StubRoomRealtimeClient()
        )
        _ = strip
        _ = prose
        _ = liveView
        _ = roomView
    }

    @MainActor
    func testUnifiedChatComposerAndModelPickerConstructCleanlyAcrossTargets() {
        struct StubComposerModelRepo: ComposerModelRepository {
            func fetchComposerModels(for target: ComposerModelTarget) async throws -> [ComposerModel] {
                [ComposerModel(accountId: "sub-1", provider: "claude", model: "claude-sonnet", label: "Claude Sonnet")]
            }
        }

        let repo = StubComposerModelRepo()
        var text = "테스트 입력"
        var selected: ComposerModel?
        @FocusState var focused: Bool

        let homeComposer = UnifiedChatComposer(
            text: Binding(get: { text }, set: { text = $0 }),
            placeholder: HomeComposerStateHelper.placeholder,
            isSending: false,
            canSend: true,
            isFocused: $focused,
            quickActions: HomeComposerStateHelper.quickActions(isConnected: true),
            onQuickAction: { _ in },
            modelConfig: UnifiedComposerModelConfig(
                repository: repo,
                target: .session("orch-1"),
                currentModel: "claude-sonnet",
                selection: Binding(get: { selected }, set: { selected = $0 })
            ),
            textFieldIdentifier: "home-composer-field",
            sendButtonIdentifier: "home-composer-send",
            onSubmit: {}
        )
        let projectComposer = UnifiedChatComposer(
            text: Binding(get: { text }, set: { text = $0 }),
            placeholder: "프로젝트 대화에 메시지 보내기",
            isSending: false,
            canSend: true,
            isFocused: $focused,
            modelConfig: UnifiedComposerModelConfig(
                repository: repo,
                target: .session("sess-1"),
                currentModel: nil,
                selection: Binding(get: { selected }, set: { selected = $0 })
            ),
            textFieldIdentifier: "project-composer-field",
            sendButtonIdentifier: "project-composer-send",
            onSubmit: {}
        )
        let botComposer = UnifiedChatComposer(
            text: Binding(get: { text }, set: { text = $0 }),
            placeholder: "리서처에게 말하기",
            isSending: true,
            canSend: false,
            isFocused: $focused,
            modelConfig: UnifiedComposerModelConfig(
                repository: repo,
                target: .bot("bot-1"),
                currentModel: "gpt-5",
                selection: Binding(get: { selected }, set: { selected = $0 }),
                isDisabled: true
            ),
            textFieldIdentifier: "bot-composer-field",
            sendButtonIdentifier: "bot-composer-send",
            onSubmit: {}
        )
        let picker = ComposerModelPicker(
            repository: repo,
            target: .session("orch-1"),
            currentModel: nil,
            selection: Binding(get: { selected }, set: { selected = $0 })
        )

        XCTAssertNotNil(homeComposer.body)
        XCTAssertNotNil(projectComposer.body)
        XCTAssertNotNil(botComposer.body)
        XCTAssertNotNil(picker.body)
    }

    func testComposerModelFormattersGroupProvidersAndResolveEffortLabels() {
        XCTAssertEqual(ComposerModelFormatters.providerDisplayName("agy", providerLabel: "Server Label", providers: knownProviders), "Server Label")
        XCTAssertEqual(ComposerModelFormatters.providerDisplayName("claude", providers: knownProviders), "Claude")
        XCTAssertEqual(ComposerModelFormatters.providerDisplayName("codex", providers: knownProviders), "Codex")
        XCTAssertEqual(ComposerModelFormatters.providerDisplayName("agy", providers: knownProviders), "Antigravity")
        XCTAssertEqual(ComposerModelFormatters.providerDisplayName("antigravity", providers: knownProviders), "Antigravity")

        XCTAssertEqual(ComposerModelFormatters.effortLabelKo(nil), "기본")
        XCTAssertEqual(ComposerModelFormatters.effortLabelKo("low"), "낮음")
        XCTAssertEqual(ComposerModelFormatters.effortLabelKo("medium"), "보통")
        XCTAssertEqual(ComposerModelFormatters.effortLabelKo("high"), "높음")
        XCTAssertEqual(ComposerModelFormatters.effortLabelKo("xhigh"), "매우 높음")
        XCTAssertEqual(ComposerModelFormatters.effortLabelKo("max"), "최대")

        let agy = ComposerModel(accountId: "host:agy", provider: "agy", model: "gemini-4-neon-high", label: "Antigravity · Gemini 4", providerLabel: "Antigravity")
        let codex = ComposerModel(accountId: "host:codex", provider: "codex", model: "gpt-5.4", label: "Codex · GPT-5.4", providerLabel: "Codex", efforts: ["low", "medium", "high"], defaultEffort: "medium")
        let claude = ComposerModel(accountId: "host:claude", provider: "claude", model: "claude-opus-4-1", label: "Claude · Opus 4.1", providerLabel: "Claude", efforts: ["low", "high", "max"], defaultEffort: "high")

        let grouped = ComposerModelFormatters.groupedByProvider([agy, codex, claude], providers: knownProviders)
        XCTAssertEqual(grouped.map(\.provider), ["claude", "codex", "agy"])

        let resolvedDefault = ComposerModelFormatters.resolvedSelection(option: codex, current: nil)
        XCTAssertEqual(resolvedDefault.effort, "medium")
        let resolvedPreserved = ComposerModelFormatters.resolvedSelection(option: codex, current: codex.withEffort("high"))
        XCTAssertEqual(resolvedPreserved.effort, "high")
        XCTAssertTrue(ComposerModelFormatters.matchesModel(resolvedPreserved, codex))
        let resolvedAgy = ComposerModelFormatters.resolvedSelection(option: agy, current: resolvedPreserved)
        XCTAssertNil(resolvedAgy.effort)
        XCTAssertFalse(resolvedAgy.clearEffort)

        let stale = codex.withEffort("xhigh")
        let reconciled = ComposerModelFormatters.reconcileSelection(stale, catalog: [codex])
        XCTAssertNotNil(reconciled)
        XCTAssertNil(reconciled?.effort)
        XCTAssertEqual(reconciled?.clearEffort, true)
    }

    @MainActor
    func testFetchBotMessagesErrorPreservesExistingThreadAndMonotonicRevisionMerge() async throws {
        let existingMsg = BotChatMessage(
            messageId: "m-1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: "최신 확정 응답입니다.",
            contentRevision: 5,
            phase: .done,
            isFinal: true
        )
        let streamingMsg = BotChatMessage(
            messageId: "m-2",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 3,
            role: .assistant,
            content: "스트리밍으로 누적된 충분히 긴 메시지입니다.",
            contentRevision: nil,
            phase: .pass2,
            isFinal: false
        )
        let reducer = BotsReducer()
        let loaded = reducer.reduce(
            state: BotsState(),
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: nil,
                thread: BotChatThread(conversationId: "conv-1", messages: [existingMsg, streamingMsg])
            )
        )
        XCTAssertEqual(loaded.state.chatMessagesByBotId["bot-1"]?.count, 2)

        let staleRev3 = BotChatMessage(
            messageId: "m-1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: "지연된 구 리비전 3 응답입니다. 길어도 덮어쓰면 안 됩니다.",
            contentRevision: 3,
            phase: .done,
            isFinal: true
        )
        let shorterRev0 = BotChatMessage(
            messageId: "m-2",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 3,
            role: .assistant,
            content: "갱신됨",
            contentRevision: 0,
            phase: .pass2,
            isFinal: false
        )
        let afterStale = reducer.reduce(
            state: loaded.state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-1",
                thread: BotChatThread(conversationId: "conv-1", messages: [staleRev3, shorterRev0])
            )
        )
        let mergedM1 = try XCTUnwrap(afterStale.state.chatMessagesByBotId["bot-1"]?.first { $0.messageId == "m-1" })
        let mergedM2 = try XCTUnwrap(afterStale.state.chatMessagesByBotId["bot-1"]?.first { $0.messageId == "m-2" })
        XCTAssertEqual(mergedM1.contentRevision, 5)
        XCTAssertEqual(mergedM1.content, "최신 확정 응답입니다.")
        XCTAssertEqual(mergedM2.content, "갱신됨")

        let newerRev6 = BotChatMessage(
            messageId: "m-1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: "최종 수정본",
            contentRevision: 6,
            phase: .done,
            isFinal: true
        )
        let afterNewer = reducer.reduce(
            state: afterStale.state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-1",
                thread: BotChatThread(conversationId: "conv-1", messages: [newerRev6])
            )
        )
        let updatedM1 = try XCTUnwrap(afterNewer.state.chatMessagesByBotId["bot-1"]?.first { $0.messageId == "m-1" })
        XCTAssertEqual(updatedM1.contentRevision, 6)
        XCTAssertEqual(updatedM1.content, "최종 수정본")

        final class FailingBotMessagesRepo: BotRepository, @unchecked Sendable {
            let errorToThrow: Error
            init(errorToThrow: Error) { self.errorToThrow = errorToThrow }
            func fetchBots() async throws -> [BotSummary] { [] }
            func fetchRooms() async throws -> [RoomSummary] { [] }
            func fetchDeliverables(botId: String) async throws -> [DeliverableReceipt] { [] }
            func fetchRunDiff(runId: String) async throws -> [DiffFile] { [] }
            func sendBotPrompt(botId: String, prompt: String, model: ComposerModel?) async throws -> String? { nil }
            func submitGenUi(botId: String, blockId: String, values: [String: String]) async throws -> GenUiSubmission {
                throw errorToThrow
            }
            func fetchBotMessages(botId: String, conversationId: String?) async throws -> BotChatThread {
                throw errorToThrow
            }
        }

        let store = BotsStore(initialState: afterNewer.state, reducer: BotsReducer()) { _, _ in }
        await AppStores.handleFetchBotMessagesEffect(
            botId: "bot-1",
            conversationId: "conv-1",
            botRepo: FailingBotMessagesRepo(errorToThrow: DomainError.serverRefused(code: "http_404", message: "not found")),
            notifyIfUnauthorized: { _ in },
            dispatch: { store.send($0) }
        )
        XCTAssertEqual(store.state.chatMessagesByBotId["bot-1"]?.count, 2)
        XCTAssertEqual(store.state.chatMessagesByBotId["bot-1"]?.first { $0.messageId == "m-1" }?.content, "최종 수정본")
        XCTAssertNotNil(store.state.chatMessagesErrorByBotId["bot-1"])
        XCTAssertNil(store.state.detailError)

        await AppStores.handleFetchBotMessagesEffect(
            botId: "bot-1",
            conversationId: "conv-1",
            botRepo: FailingBotMessagesRepo(errorToThrow: DomainError.networkFailure("HTTP 500")),
            notifyIfUnauthorized: { _ in },
            dispatch: { store.send($0) }
        )
        XCTAssertEqual(store.state.chatMessagesByBotId["bot-1"]?.count, 2)
        XCTAssertEqual(store.state.chatMessagesErrorByBotId["bot-1"], "서버에서 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요.")
        XCTAssertEqual(store.state.detailError, "서버에서 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요.")

        let conv2Message = BotChatMessage(
            messageId: "m-conv2",
            conversationId: "conv-2",
            botId: "bot-1",
            seq: 1,
            role: .assistant,
            content: "새 대화의 첫 응답입니다.",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        store.send(.selectBotConversation(botId: "bot-1", conversationId: "conv-2"))
        store.send(
            .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-2",
                thread: BotChatThread(conversationId: "conv-2", messages: [conv2Message])
            )
        )
        XCTAssertNil(store.state.chatMessagesErrorByBotId["bot-1"])
        XCTAssertNil(store.state.detailError)
        XCTAssertEqual(store.state.chatConversationIdByBotId["bot-1"], "conv-2")
        XCTAssertEqual(store.state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-conv2"])

        let oldConvRow = BotChatMessage(
            messageId: "m-old",
            conversationId: "conv-old",
            botId: "bot-1",
            seq: 10,
            role: .assistant,
            content: "이전 대화 응답",
            createdAt: Date(timeIntervalSince1970: 2_000),
            contentRevision: 2,
            phase: .done,
            isFinal: true
        )
        let newConvRow = BotChatMessage(
            messageId: "m-new",
            conversationId: "conv-new",
            botId: "bot-1",
            seq: 1,
            role: .assistant,
            content: "새 대화 최신 응답",
            createdAt: Date(timeIntervalSince1970: 5_000),
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        store.send(
            .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: nil,
                thread: BotChatThread(conversationId: nil, messages: [oldConvRow, newConvRow])
            )
        )
        XCTAssertEqual(store.state.chatConversationIdByBotId["bot-1"], "conv-2")
        XCTAssertEqual(store.state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-conv2"])

        store.send(.selectBotConversation(botId: "bot-1", conversationId: "conv-new"))
        store.send(
            .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-new",
                thread: BotChatThread(conversationId: "conv-new", messages: [newConvRow])
            )
        )
        XCTAssertEqual(store.state.chatConversationIdByBotId["bot-1"], "conv-new")
        XCTAssertEqual(store.state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-new"])

        store.send(.botMessagesFailed(botId: "bot-1", requestedConversationId: "conv-new", message: "HTTP 500", isNotFound: false))
        XCTAssertEqual(store.state.detailError, "HTTP 500")
        XCTAssertEqual(store.state.detailErrorBotId, "bot-1")
        store.send(.detailFailed("HTTP 500"))
        XCTAssertEqual(store.state.detailError, "HTTP 500")
        XCTAssertNil(store.state.detailErrorBotId)
        store.send(
            .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-new",
                thread: BotChatThread(conversationId: "conv-new", messages: [newConvRow])
            )
        )
        XCTAssertNil(store.state.chatMessagesErrorByBotId["bot-1"])
        XCTAssertEqual(store.state.detailError, "HTTP 500")
        XCTAssertEqual(UserFacingCopy.roomStateLabelKo("estopped"), "전체 정지")
    }
}
