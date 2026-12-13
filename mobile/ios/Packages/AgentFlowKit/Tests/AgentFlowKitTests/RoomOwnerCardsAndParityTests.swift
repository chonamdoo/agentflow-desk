@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class RoomParityMockURLProtocol: URLProtocol, @unchecked Sendable {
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

private final class RoomParityTokenStore: SecureTokenStore, @unchecked Sendable {
    private var storage: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws { storage[key] = token }
    func loadToken(forKey key: String) -> String? { storage[key] }
    func deleteToken(forKey key: String) { storage.removeValue(forKey: key) }
}

private final class RoomParitySigner: BiometricSigner, @unchecked Sendable {
    func existingPublicKey() -> String? { "pub" }
    func createKeyIfNeeded() throws -> String { "pub" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

final class RoomOwnerCardsAndParityTests: XCTestCase {
    private func makeRepo(scope: MobileScope = .standard) async throws -> LiveAgentFlowRepository {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [RoomParityMockURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let profileStore = RemoteProfileStore(tokenStore: RoomParityTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok_room_parity")
        _ = try await profileStore.selectProfile(id: profile.id)
        return LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: RoomParitySigner())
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

    func testDecodesOwnerCardsTokenBudgetAndBackwardCompatibleLegacySnapshot() throws {
        let fullJson = #"""
        {
          "roomId": "room-1",
          "name": "기획 룸",
          "mode": "pipeline",
          "state": "HALTED_BUDGET",
          "activeChainStatus": "halted",
          "activeChainTokensUsed": 650,
          "activeChainTokenBudget": 500,
          "maxHops": 6,
          "members": ["bot-a", "bot-b"],
          "ownerCards": [
            {
              "cardId": "card-prop-1",
              "kind": "action_proposal",
              "roomId": "room-1",
              "chainId": "chain-1",
              "reason": "리서치 완료",
              "botId": "bot-a",
              "prompt": "다음 작업을 선택하세요.",
              "status": "pending",
              "optionsJson": "[{\"optionId\":\"save-doc\",\"actionKind\":\"save_research_artifact\",\"label\":\"리서치 문서 저장\",\"params\":{\"title\":\"Q4 Market\"}}]",
              "expiresAt": 1796300000000,
              "committedAction": null,
              "committedRef": null,
              "createdAt": 1796213600000,
              "seqOrder": 2
            },
            {
              "cardId": "card-ask-1",
              "kind": "ask_owner",
              "roomId": "room-1",
              "chainId": "chain-1",
              "reason": "우선순위 확인",
              "botId": "bot-b",
              "prompt": "모바일 우선으로 진행할까요?",
              "status": "committed",
              "committedAction": "continue_with_bot",
              "committedRef": "conv_9",
              "createdAt": 1796213500000,
              "seqOrder": 1
            }
          ],
          "messages": [
            {
              "messageId": "m-pass",
              "roomId": "room-1",
              "senderRole": "assistant",
              "senderBotId": "bot-b",
              "content": "(pass)",
              "status": "done"
            }
          ]
        }
        """#

        let envelope = try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(fullJson.utf8))
        let room = SurfaceMapper.room(envelope.room)

        XCTAssertEqual(room.activeChainTokensUsed, 650)
        XCTAssertEqual(room.activeChainTokenBudget, 500)
        XCTAssertTrue(room.hasTokenBudget)
        XCTAssertTrue(room.isHaltedBudget)
        XCTAssertTrue(room.canResume)
        XCTAssertEqual(UserFacingCopy.roomStateLabelKo(room.state), "예산 중단")
        XCTAssertEqual(room.ownerCards.count, 2)
        XCTAssertEqual(room.ownerCards[0].cardId, "card-ask-1")
        XCTAssertEqual(room.ownerCards[0].kind, .askOwner)
        XCTAssertEqual(room.ownerCards[0].status, .committed)
        XCTAssertEqual(room.ownerCards[0].committedRef, "conv_9")
        XCTAssertEqual(room.ownerCards[1].cardId, "card-prop-1")
        XCTAssertEqual(room.ownerCards[1].kind, .actionProposal)
        XCTAssertEqual(room.ownerCards[1].options.count, 1)
        XCTAssertEqual(room.ownerCards[1].options[0].optionId, "save-doc")
        XCTAssertEqual(room.ownerCards[1].options[0].actionKind, .saveResearchArtifact)
        XCTAssertEqual(room.ownerCards[1].options[0].params["title"], "Q4 Market")
        XCTAssertEqual(room.messages.first?.isPassSignal, true)

        let legacyJson = #"{"roomId":"room-old","name":"구형 룸","mode":"coordinator","state":"IDLE","maxHops":4,"members":["bot-a","bot-b"]}"#
        let legacyEnvelope = try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(legacyJson.utf8))
        let legacyRoom = SurfaceMapper.room(legacyEnvelope.room)
        XCTAssertEqual(legacyRoom.activeChainTokensUsed, 0)
        XCTAssertEqual(legacyRoom.activeChainTokenBudget, 0)
        XCTAssertTrue(legacyRoom.ownerCards.isEmpty)
    }

    func testReducerHandlesSendModeResumeStopBotAndCardCommitLocking() {
        let reducer = RoomDetailReducer()
        let t0 = Date(timeIntervalSince1970: 1_796_214_000)
        let expiredDate = Date(timeIntervalSince1970: 1_796_213_000)
        let futureDate = Date(timeIntervalSince1970: 1_796_220_000)

        let pendingCard = RoomOwnerCard(
            cardId: "card-pending",
            kind: .actionProposal,
            roomId: "room-1",
            chainId: "chain-1",
            reason: "완료",
            status: .pending,
            expiresAt: futureDate
        )
        let expiredCard = RoomOwnerCard(
            cardId: "card-expired",
            kind: .actionProposal,
            roomId: "room-1",
            chainId: "chain-1",
            reason: "만료",
            status: .pending,
            expiresAt: expiredDate
        )
        let committedCard = RoomOwnerCard(
            cardId: "card-done",
            kind: .actionProposal,
            roomId: "room-1",
            chainId: "chain-1",
            reason: "완료",
            status: .committed
        )

        let activeRoom = RoomSummary(
            id: "room-1",
            name: "기획 룸",
            mode: "coordinator",
            state: "TURN_ACTIVE",
            memberCount: 2,
            maxHops: 6,
            turnOwner: "bot-a",
            turnSeq: 2,
            ownerCards: [pendingCard, expiredCard, committedCard]
        )

        var state = RoomDetailState(roomId: "room-1", room: activeRoom, composerText: "방향 수정해 주세요")
        state = reducer.reduce(state: state, intent: .selectSendMode(.stopAndSend)).state
        XCTAssertEqual(state.selectedSendMode, .stopAndSend)

        let sendRes = reducer.reduce(state: state, intent: .sendMessage(now: t0))
        state = sendRes.state
        XCTAssertEqual(
            sendRes.effects,
            [.postMessage(roomId: "room-1", content: "방향 수정해 주세요", turnSeq: 2, targetBotId: nil, attachments: [], sendMode: .stopAndSend, resume: false)]
        )

        let stopBotRes = reducer.reduce(state: state, intent: .stopBot(botId: "bot-a"))
        XCTAssertEqual(stopBotRes.effects, [.postStopBot(roomId: "room-1", botId: "bot-a")])

        let firstCommit = reducer.reduce(
            state: state,
            intent: .commitOwnerCard(cardId: "card-pending", actionKind: .saveResearchArtifact, optionId: "opt-1", params: ["title": "Doc"], now: t0)
        )
        state = firstCommit.state
        XCTAssertTrue(state.committingCardIds.contains("card-pending"))
        XCTAssertEqual(
            firstCommit.effects,
            [.postCommitCard(roomId: "room-1", cardId: "card-pending", actionKind: .saveResearchArtifact, optionId: "opt-1", params: ["title": "Doc"])]
        )

        let duplicateCommit = reducer.reduce(
            state: state,
            intent: .commitOwnerCard(cardId: "card-pending", actionKind: .saveResearchArtifact, optionId: "opt-1", params: nil, now: t0)
        )
        XCTAssertTrue(duplicateCommit.effects.isEmpty)

        let expiredCommit = reducer.reduce(
            state: state,
            intent: .commitOwnerCard(cardId: "card-expired", actionKind: .saveResearchArtifact, optionId: nil, params: nil, now: t0)
        )
        XCTAssertTrue(expiredCommit.effects.isEmpty)

        let settledCommit = reducer.reduce(
            state: state,
            intent: .commitOwnerCard(cardId: "card-done", actionKind: .dismiss, optionId: nil, params: nil, now: t0)
        )
        XCTAssertTrue(settledCommit.effects.isEmpty)

        let haltedRoom = RoomSummary(
            id: "room-1",
            name: "기획 룸",
            mode: "coordinator",
            state: "HALTED_BUDGET",
            memberCount: 2,
            maxHops: 6
        )
        let haltedState = RoomDetailState(roomId: "room-1", room: haltedRoom)
        let resumeRes = reducer.reduce(state: haltedState, intent: .resumeRoom(prompt: nil, now: t0))
        XCTAssertEqual(
            resumeRes.effects,
            [.postMessage(roomId: "room-1", content: "계속 진행해 주세요.", turnSeq: 0, targetBotId: nil, attachments: [], sendMode: nil, resume: true)]
        )

        let handoffResult = RoomCardCommitResult(
            room: activeRoom,
            execution: RoomCardCommitExecution(
                actionKind: .continueWithBot,
                targetSurface: "bot_chat",
                prefill: RoomCardCommitPrefill(botId: "bot-b", displayName: "설계 봇", prompt: "이어서 검토"),
                committedRef: "bot:bot-b"
            )
        )
        let committedState = reducer.reduce(
            state: state,
            intent: .ownerCardCommitted(cardId: "card-pending", result: handoffResult)
        ).state
        XCTAssertEqual(committedState.pendingBotHandoff?.botId, "bot-b")
        XCTAssertEqual(committedState.pendingBotHandoff?.prompt, "이어서 검토")
        XCTAssertEqual(committedState.commitStatusBanner, "담당 봇과의 1:1 대화로 이동합니다.")

        let remoteSettled = reducer.reduce(
            state: state,
            intent: .ownerCardCommitSettledRemotely(cardId: "card-pending", status: .expired, message: "만료된 카드입니다.")
        )
        XCTAssertEqual(remoteSettled.state.room?.ownerCards.first { $0.cardId == "card-pending" }?.status, .expired)
        XCTAssertEqual(remoteSettled.effects, [.fetchRoom(roomId: "room-1")])

        let dismissedBannerState = reducer.reduce(state: committedState, intent: .dismissCommitStatusBanner).state
        XCTAssertNil(dismissedBannerState.commitStatusBanner)

        let switchedState = reducer.reduce(state: committedState, intent: .open(roomId: "room-2")).state
        XCTAssertNil(switchedState.pendingBotHandoff)
        XCTAssertNil(switchedState.pendingCommitHandoff)
        XCTAssertNil(switchedState.commitStatusBanner)
        XCTAssertTrue(switchedState.committingCardIds.isEmpty)

        let estoppedRoom = RoomSummary(
            id: "room-1",
            name: "기획 룸",
            mode: "coordinator",
            state: "ESTOPPED",
            memberCount: 2,
            maxHops: 6
        )
        XCTAssertTrue(estoppedRoom.isEstopped)
        XCTAssertFalse(estoppedRoom.canResume)

        let botsReducer = BotsReducer()
        var botsState = BotsState()
        botsState = botsReducer.reduce(
            state: botsState,
            intent: .stageHandoffDraft(botId: "bot-b", prompt: "  그룹 토론 결과 이어가기  ")
        ).state
        botsState = botsReducer.reduce(state: botsState, intent: .selectBot("bot-b")).state
        XCTAssertEqual(botsState.handoffDraftsByBotId["bot-b"], "그룹 토론 결과 이어가기")
        XCTAssertEqual(BotLiveRunView.resolvedInitialDraft(botsState.handoffDraftsByBotId["bot-b"]), "그룹 토론 결과 이어가기")
        botsState = botsReducer.reduce(state: botsState, intent: .consumeHandoffDraft(botId: "bot-b")).state
        XCTAssertNil(botsState.handoffDraftsByBotId["bot-b"])
    }

    func testRepositoryWiresSendModeResumeHaltBotCommitAndEnforcesReadonlyScope() async throws {
        let repo = try await makeRepo(scope: .standard)
        RoomParityMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            if request.httpMethod == "GET" && path == "/api/bots/rooms/room-1" {
                let json = #"{"roomId":"room-1","roomSendScope":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","maxHops":6}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any])
            if path == "/api/bots/rooms/room-1/messages" {
                let isResume = body["resume"] as? Bool ?? false
                if !isResume {
                    XCTAssertEqual(body["sendMode"] as? String, "steer")
                } else {
                    XCTAssertEqual(body["resume"] as? Bool, true)
                }
                let json = #"{"roomId":"room-1","name":"기획 룸","mode":"coordinator","state":"TURN_ACTIVE","maxHops":6,"members":["bot-a","bot-b"]}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if path == "/api/bots/rooms/room-1/halt" {
                XCTAssertEqual(body["botId"] as? String, "bot-a")
                let json = #"{"roomId":"room-1","name":"기획 룸","mode":"coordinator","state":"HALTED","maxHops":6,"members":["bot-a","bot-b"]}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if path == "/api/bots/rooms/room-1/cards/card-1/commit" {
                XCTAssertEqual(body["actionKind"] as? String, "save_research_artifact")
                XCTAssertEqual(body["optionId"] as? String, "opt-save")
                let params = body["params"] as? [String: String]
                XCTAssertEqual(params?["title"], "Q4")
                let json = #"{"ok":true,"provenance":"user","card":{"cardId":"card-1","kind":"action_proposal","roomId":"room-1","chainId":"c1","reason":"done","status":"committed","committedAction":"save_research_artifact","committedRef":"rooms/room-1/q4.md","createdAt":1796213600000,"seqOrder":0},"execution":{"actionKind":"save_research_artifact","provenance":"user","artifactPath":"rooms/room-1/q4.md","title":"Q4"},"room":{"roomId":"room-1","name":"기획 룸","mode":"coordinator","state":"COMPLETED","maxHops":6,"members":["bot-a","bot-b"],"ownerCards":[{"cardId":"card-1","kind":"action_proposal","roomId":"room-1","chainId":"c1","reason":"done","status":"committed","committedAction":"save_research_artifact","committedRef":"rooms/room-1/q4.md","createdAt":1796213600000,"seqOrder":0}]}}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if path == "/api/bots/rooms/room-1/cards/card-2/commit" {
                let json = #"{"ok":true,"provenance":"user","card":{"cardId":"card-2","kind":"action_proposal","roomId":"room-1","chainId":"c1","reason":"done","status":"committed","committedAction":"start_coding_new_branch","committedRef":"session_start:p1:feat/next","createdAt":1796213600000,"seqOrder":1},"execution":{"actionKind":"start_coding_new_branch","provenance":"user","requiresHumanConfirmation":true,"targetSurface":"session_start","prefill":{"projectId":"p1","projectName":"desk","branchName":"feat/next","task":"구현 초안"}},"room":{"roomId":"room-1","name":"기획 룸","mode":"coordinator","state":"COMPLETED","maxHops":6,"members":["bot-a","bot-b"],"ownerCards":[]}}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        _ = try await repo.sendRoomMessage(
            roomId: "room-1",
            content: "조향 메시지",
            turnSeq: 1,
            targetBotId: nil,
            attachments: [],
            sendMode: .steer,
            resume: false
        )
        _ = try await repo.sendRoomMessage(
            roomId: "room-1",
            content: "재개",
            turnSeq: nil,
            targetBotId: nil,
            attachments: [],
            sendMode: nil,
            resume: true
        )
        _ = try await repo.stopRoom(roomId: "room-1", botId: "bot-a")
        let commitResult = try await repo.commitRoomCard(
            roomId: "room-1",
            cardId: "card-1",
            actionKind: .saveResearchArtifact,
            optionId: "opt-save",
            params: ["title": "Q4"]
        )
        XCTAssertEqual(commitResult.room.ownerCards.first?.status, .committed)
        XCTAssertEqual(commitResult.execution?.artifactPath, "rooms/room-1/q4.md")
        XCTAssertEqual(commitResult.execution?.settledFeedbackKo, "리서치 문서를 저장했습니다.")

        let codingResult = try await repo.commitRoomCard(
            roomId: "room-1",
            cardId: "card-2",
            actionKind: .startCodingNewBranch,
            optionId: "opt-code",
            params: nil
        )
        XCTAssertEqual(codingResult.execution?.requiresHumanConfirmation, true)
        XCTAssertEqual(codingResult.execution?.prefill?.branchName, "feat/next")
        XCTAssertEqual(codingResult.execution?.prefill?.task, "구현 초안")

        let readonlyRepo = try await makeRepo(scope: .readonly)
        RoomParityMockURLProtocol.configure { _ in
            XCTFail("Readonly session must not send network requests for commitRoomCard")
            throw URLError(.cancelled)
        }
        do {
            _ = try await readonlyRepo.commitRoomCard(
                roomId: "room-1",
                cardId: "card-1",
                actionKind: .startCodingNewBranch,
                optionId: nil,
                params: nil
            )
            XCTFail("Expected readonly refusal")
        } catch let error as DomainError {
            guard case .serverRefused(let code, _) = error else {
                return XCTFail("Unexpected error: \(error)")
            }
            XCTAssertEqual(code, "mobile_readonly")
        }
    }

    func testRealtimeDecodesHaltedBudgetEvent() {
        let frame = #"{"type":"room.halted_budget","payload":{"roomId":"room-1","chainId":"c1","reason":"토큰 예산 초과"}}"#
        let events = DeskRealtimeFrameParser.parseRoomEvents(from: Data(frame.utf8))
        XCTAssertEqual(
            events,
            [.roomHalted(roomId: "room-1", state: "HALTED_BUDGET", chainId: "c1", reason: "토큰 예산 초과")]
        )
    }

    @MainActor
    func testBotsStoreAndBotLiveRunViewConsumeHandoffDraftOnce() {
        let store = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { _, _ in }
        var consumeCalls = 0

        store.send(.stageHandoffDraft(botId: "bot-b", prompt: "  그룹 토론 결과 이어가기  "))
        store.send(.selectBot("bot-b"))
        XCTAssertEqual(store.state.handoffDraftsByBotId["bot-b"], "그룹 토론 결과 이어가기")

        let firstDraft = BotLiveRunView.applyStagedInitialDraft(
            currentDraft: "",
            stagedInitialDraft: store.state.handoffDraftsByBotId["bot-b"],
            consume: {
                consumeCalls += 1
                store.send(.consumeHandoffDraft(botId: "bot-b"))
            }
        )
        XCTAssertEqual(firstDraft, "그룹 토론 결과 이어가기")
        XCTAssertEqual(consumeCalls, 1)
        XCTAssertNil(store.state.handoffDraftsByBotId["bot-b"])

        let secondDraftAfterSendOrReentry = BotLiveRunView.applyStagedInitialDraft(
            currentDraft: "",
            stagedInitialDraft: store.state.handoffDraftsByBotId["bot-b"],
            consume: {
                consumeCalls += 1
                store.send(.consumeHandoffDraft(botId: "bot-b"))
            }
        )
        XCTAssertEqual(secondDraftAfterSendOrReentry, "")
        XCTAssertEqual(consumeCalls, 1)
        store.send(.consumeHandoffDraft(botId: "bot-b"))
        XCTAssertTrue(store.state.handoffDraftsByBotId.isEmpty)

        store.send(.stageHandoffDraft(botId: "bot-b", prompt: "덮어쓰면 안 되는 프롬프트"))
        let preservedExistingDraft = BotLiveRunView.applyStagedInitialDraft(
            currentDraft: "직접 입력 중",
            stagedInitialDraft: store.state.handoffDraftsByBotId["bot-b"],
            consume: {
                consumeCalls += 1
                store.send(.consumeHandoffDraft(botId: "bot-b"))
            }
        )
        XCTAssertEqual(preservedExistingDraft, "직접 입력 중")
        XCTAssertEqual(consumeCalls, 2)
        XCTAssertTrue(store.state.handoffDraftsByBotId.isEmpty)
    }
}
