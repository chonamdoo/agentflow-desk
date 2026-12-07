import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class BotMessagePhasePolicyTests: XCTestCase {
    func testA09DonePhaseRowEndingWithRunningSuffixIsFinalAndReleasesStream() throws {
        let json = """
        {
          "ok": true,
          "botId": "bot-1",
          "conversationId": "conv-1",
          "messages": [
            {
              "messageId": "m-ellipsis",
              "conversationId": "conv-1",
              "botId": "bot-1",
              "seq": 1,
              "role": "assistant",
              "content": "배포 점검 보고서를 정리했습니다. 현재 백그라운드 워커는 실행 중…",
              "contentRevision": 4,
              "phase": "done",
              "isFinal": true
            },
            {
              "messageId": "m-dots",
              "conversationId": "conv-1",
              "botId": "bot-1",
              "seq": 2,
              "role": "assistant",
              "content": "서비스 상태 요약: 실행 중...",
              "contentRevision": 2,
              "phase": "done",
              "isFinal": true
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(BotChatMessagesResponseDTO.self, from: Data(json.utf8))
        let thread = DtoMapper.mapBotChatThread(dto, fallbackBotId: "bot-1")

        XCTAssertEqual(thread.conversationId, "conv-1")
        XCTAssertEqual(thread.messages.count, 2)
        for row in thread.messages {
            XCTAssertEqual(row.phase, .done)
            XCTAssertEqual(row.isFinal, true)
            XCTAssertTrue(row.isFinalPhase)
            XCTAssertFalse(row.isInProgress)
            XCTAssertTrue(BotMessageMergePolicy.isFinal(row.phase))
            XCTAssertTrue(
                BotMessageMergePolicy.shouldReleaseStream(
                    streamMessageId: row.messageId,
                    streamConversationId: "conv-1",
                    mergedMessages: thread.messages
                )
            )
        }

        var session = AgUiSessionState(
            isRunning: true,
            messages: [
                AgUiTranscriptMessage(
                    id: "m-ellipsis",
                    role: .assistant,
                    text: "임시",
                    isFinished: false,
                    timestamp: 1000
                )
            ],
            liveProgressLabel: "2단계 실행 중…",
            liveProgressPhase: "pass2",
            activeConversationId: "conv-1",
            activeStreamMessageId: "m-ellipsis"
        )
        session = AgUiStateReducer.reconcileStream(
            with: thread.messages,
            conversationId: "conv-1",
            in: session
        )
        XCTAssertNil(session.liveProgressLabel)
        XCTAssertNil(session.liveProgressPhase)
        XCTAssertNil(session.activeStreamMessageId)
        XCTAssertTrue(session.progressGuard.isMessageTerminal("m-ellipsis"))
        XCTAssertEqual(session.messages.first?.isFinished, true)
    }

    func testA10NonFinalPass2WithHighContentRevisionStaysInProgressAndRetainsStream() throws {
        let json = """
        {
          "ok": true,
          "botId": "bot-1",
          "conversationId": "conv-1",
          "messages": [
            {
              "messageId": "m-pending",
              "conversationId": "conv-1",
              "botId": "bot-1",
              "seq": 1,
              "role": "assistant",
              "content": "생각 중…",
              "contentRevision": 1,
              "phase": "pending",
              "isFinal": false
            },
            {
              "messageId": "m-pass2",
              "conversationId": "conv-1",
              "botId": "bot-1",
              "seq": 2,
              "role": "assistant",
              "content": "중간 분석 결과를 정리한 본문입니다.",
              "contentRevision": 3,
              "phase": "pass2",
              "isFinal": false
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(BotChatMessagesResponseDTO.self, from: Data(json.utf8))
        let thread = DtoMapper.mapBotChatThread(dto, fallbackBotId: "bot-1")

        let pendingRow = try XCTUnwrap(thread.messages.first { $0.messageId == "m-pending" })
        let pass2Row = try XCTUnwrap(thread.messages.first { $0.messageId == "m-pass2" })

        XCTAssertEqual(pendingRow.phase, .pending)
        XCTAssertFalse(pendingRow.isFinalPhase)
        XCTAssertTrue(pendingRow.isInProgress)

        XCTAssertEqual(pass2Row.phase, .pass2)
        XCTAssertEqual(pass2Row.contentRevision, 3)
        XCTAssertEqual(pass2Row.isFinal, false)
        XCTAssertFalse(pass2Row.isFinalPhase)
        XCTAssertTrue(pass2Row.isInProgress)
        XCTAssertFalse(
            BotMessageMergePolicy.shouldReleaseStream(
                streamMessageId: "m-pass2",
                streamConversationId: "conv-1",
                mergedMessages: thread.messages
            )
        )

        var session = AgUiSessionState(
            isRunning: true,
            liveProgressLabel: "2단계 실행 중…",
            liveProgressPhase: "pass2",
            activeConversationId: "conv-1",
            activeStreamMessageId: "m-pass2"
        )
        session = AgUiStateReducer.reconcileStream(
            with: thread.messages,
            conversationId: "conv-1",
            in: session
        )
        XCTAssertEqual(session.liveProgressLabel, "2단계 실행 중…")
        XCTAssertEqual(session.activeStreamMessageId, "m-pass2")
        XCTAssertFalse(session.progressGuard.isMessageTerminal("m-pass2"))

        let nonFinalWsEvent = AgUiEvent.botChatMessage(
            BotChatMessageEvent(
                botId: "bot-1",
                conversationId: "conv-1",
                messageId: "m-pass2",
                phase: .pass2,
                isFinal: false,
                contentRevision: 3
            ),
            timestamp: 2000
        )
        session = AgUiStateReducer.apply(nonFinalWsEvent, to: session)
        XCTAssertEqual(session.botChatRevision, 1)
        XCTAssertEqual(session.liveProgressLabel, "2단계 실행 중…")
        XCTAssertEqual(session.activeStreamMessageId, "m-pass2")
        XCTAssertFalse(session.progressGuard.isMessageTerminal("m-pass2"))
    }

    func testA11HigherRevisionWithShorterContentReplacesLowerRevisionAndPreservesAuxiliaryToolEvents() {
        let localTool = BotToolActivity(kind: .tool, name: "web_search", detail: "swift")
        let incomingTool = BotToolActivity(kind: .tool, name: "bash", detail: "swift test")

        let localLongerLowerRev = BotChatMessage(
            messageId: "m-1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: "매우 긴 중간 초안 본문입니다. 최종본보다 글자 수가 훨씬 많습니다.",
            toolEvents: [localTool],
            contentRevision: 2,
            phase: .pass2,
            isFinal: false
        )
        let incomingShorterHigherRev = BotChatMessage(
            messageId: "m-1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: "완료",
            toolEvents: [],
            contentRevision: 3,
            phase: .done,
            isFinal: true
        )

        let picked = BotMessageMergePolicy.pick(local: localLongerLowerRev, incoming: incomingShorterHigherRev)
        XCTAssertEqual(picked.content, "완료")
        XCTAssertEqual(picked.contentRevision, 3)
        XCTAssertEqual(picked.phase, .done)
        XCTAssertEqual(picked.toolEvents, [localTool])

        let incomingWithOwnTools = BotChatMessage(
            messageId: "m-1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: "재요약",
            toolEvents: [incomingTool],
            contentRevision: 4,
            phase: .done,
            isFinal: true
        )
        let pickedWithTools = BotMessageMergePolicy.pick(local: picked, incoming: incomingWithOwnTools)
        XCTAssertEqual(pickedWithTools.content, "재요약")
        XCTAssertEqual(pickedWithTools.contentRevision, 4)
        XCTAssertEqual(pickedWithTools.toolEvents, [incomingTool])

        let staleLonger = BotChatMessage(
            messageId: "m-1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: String(repeating: "긴 구버전 ", count: 20),
            contentRevision: 3,
            phase: .done,
            isFinal: true
        )
        let keptNewer = BotMessageMergePolicy.pick(local: pickedWithTools, incoming: staleLonger)
        XCTAssertEqual(keptNewer.content, "재요약")
        XCTAssertEqual(keptNewer.contentRevision, 4)

        let equalRevFinal = BotChatMessage(
            messageId: "m-eq",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 3,
            role: .assistant,
            content: "확정본",
            contentRevision: 0,
            phase: .done,
            isFinal: true
        )
        let equalRevNonFinal = BotChatMessage(
            messageId: "m-eq",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 3,
            role: .assistant,
            content: "더 긴 비종결 스냅샷 본문입니다.",
            contentRevision: 0,
            phase: .pass2,
            isFinal: false
        )
        XCTAssertEqual(
            BotMessageMergePolicy.pick(local: equalRevFinal, incoming: equalRevNonFinal).content,
            "확정본"
        )

        let equalRevLegacyLocal = BotChatMessage(
            messageId: "m-legacy",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 4,
            role: .assistant,
            content: "길이가 더 긴 기존 비종결 텍스트입니다.",
            contentRevision: nil,
            phase: .unknown
        )
        let equalRevLegacyIncoming = BotChatMessage(
            messageId: "m-legacy",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 4,
            role: .assistant,
            content: "짧음",
            contentRevision: 0,
            phase: .unknown
        )
        XCTAssertEqual(
            BotMessageMergePolicy.pick(local: equalRevLegacyLocal, incoming: equalRevLegacyIncoming).content,
            "짧음"
        )

        let roomLongerLower = RoomMessage(
            messageId: "rm-1",
            roomId: "room-1",
            senderRole: .assistant,
            senderBotId: "bot-1",
            content: "매우 긴 룸 초안 응답 메시지입니다.",
            turnSeq: 1,
            status: "running",
            toolEvents: [localTool],
            contentRevision: 1
        )
        let roomShorterHigher = RoomMessage(
            messageId: "rm-1",
            roomId: "room-1",
            senderRole: .assistant,
            senderBotId: "bot-1",
            content: "확정",
            turnSeq: 1,
            status: "done",
            toolEvents: [],
            contentRevision: 2
        )
        let room = RoomSummary(
            id: "room-1",
            name: "검토방",
            mode: "coordinator",
            state: "ACTIVE",
            memberCount: 1,
            maxHops: 4,
            members: ["bot-1"],
            messages: [roomShorterHigher]
        ).mergingMessages(from: [roomLongerLower])
        XCTAssertEqual(room.messages.first?.content, "확정")
        XCTAssertEqual(room.messages.first?.contentRevision, 2)
        XCTAssertEqual(room.messages.first?.toolEvents, [localTool])
    }

    func testA12EmptyAndMismatchingConversationIdsAreDroppedOnHttpRowsAndWsEvents() throws {
        let json = """
        {
          "ok": true,
          "botId": "bot-1",
          "conversationId": "conv-1",
          "messages": [
            {
              "messageId": "m-valid",
              "conversationId": "conv-1",
              "botId": "bot-1",
              "seq": 1,
              "role": "assistant",
              "content": "정상 행",
              "phase": "done",
              "isFinal": true
            },
            {
              "messageId": "m-empty",
              "conversationId": "",
              "botId": "bot-1",
              "seq": 2,
              "role": "assistant",
              "content": "빈 대화 ID 행",
              "phase": "done",
              "isFinal": true
            },
            {
              "messageId": "m-blank",
              "conversationId": "   ",
              "botId": "bot-1",
              "seq": 3,
              "role": "assistant",
              "content": "공백 대화 ID 행",
              "phase": "done",
              "isFinal": true
            },
            {
              "messageId": "m-missing",
              "botId": "bot-1",
              "seq": 4,
              "role": "assistant",
              "content": "누락 대화 ID 행",
              "phase": "done",
              "isFinal": true
            },
            {
              "messageId": "m-other",
              "conversationId": "conv-2",
              "botId": "bot-1",
              "seq": 5,
              "role": "assistant",
              "content": "다른 대화 행",
              "phase": "done",
              "isFinal": true
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(BotChatMessagesResponseDTO.self, from: Data(json.utf8))
        let thread = DtoMapper.mapBotChatThread(dto, fallbackBotId: "bot-1")
        XCTAssertEqual(thread.conversationId, "conv-1")
        XCTAssertEqual(thread.messages.map(\.messageId), ["m-valid"])

        XCTAssertTrue(BotMessageMergePolicy.filterMessages(thread.messages, conversationId: nil).isEmpty)
        XCTAssertTrue(BotMessageMergePolicy.filterMessages(thread.messages, conversationId: "").isEmpty)
        XCTAssertTrue(BotMessageMergePolicy.filterMessages(thread.messages, conversationId: "   ").isEmpty)

        let emptyConvWs = AgUiEvent.botChatMessage(
            BotChatMessageEvent(
                botId: "bot-1",
                conversationId: "",
                messageId: "m-stream",
                phase: .done,
                isFinal: true
            ),
            timestamp: 1000
        )
        let otherConvWs = AgUiEvent.botChatMessage(
            BotChatMessageEvent(
                botId: "bot-1",
                conversationId: "conv-2",
                messageId: "m-stream",
                phase: .done,
                isFinal: true
            ),
            timestamp: 1000
        )
        XCTAssertFalse(
            LiveDeskRoomRealtimeClient.matchesBotScope(
                event: emptyConvWs,
                botId: "bot-1",
                runId: nil,
                activeConversationId: "conv-1"
            )
        )
        XCTAssertFalse(
            LiveDeskRoomRealtimeClient.matchesBotScope(
                event: otherConvWs,
                botId: "bot-1",
                runId: nil,
                activeConversationId: "conv-1"
            )
        )

        var session = AgUiSessionState(
            isRunning: true,
            liveProgressLabel: "분석 중…",
            liveProgressPhase: "pass1",
            activeConversationId: "conv-1",
            activeStreamMessageId: "m-stream"
        )
        session = AgUiStateReducer.apply(emptyConvWs, to: session)
        session = AgUiStateReducer.apply(otherConvWs, to: session)
        XCTAssertEqual(session.botChatRevision, 0)
        XCTAssertEqual(session.liveProgressLabel, "분석 중…")
        XCTAssertFalse(session.progressGuard.isMessageTerminal("m-stream"))

        let userInsertFrame = """
        {
          "type": "events",
          "events": [{
            "seq": 10,
            "type": "bot.chat.message",
            "payload": {
              "botId": "bot-1",
              "conversationId": "conv-1",
              "messageId": "m-user-1"
            },
            "ts": 2000
          }]
        }
        """
        let parsedUserInsert = DeskRealtimeFrameParser.parseAgUiEvents(from: Data(userInsertFrame.utf8))
        XCTAssertEqual(parsedUserInsert.count, 1)
        let userEvent = try XCTUnwrap(parsedUserInsert.first)
        if case .botChatMessage(let payload, _) = userEvent {
            XCTAssertEqual(payload.botId, "bot-1")
            XCTAssertEqual(payload.conversationId, "conv-1")
            XCTAssertEqual(payload.messageId, "m-user-1")
            XCTAssertEqual(payload.phase, .unknown)
            XCTAssertNil(payload.isFinal)
            XCTAssertFalse(payload.isPhaseFinal)
        } else {
            XCTFail("Expected .botChatMessage")
        }
        XCTAssertTrue(
            LiveDeskRoomRealtimeClient.matchesBotScope(
                event: userEvent,
                botId: "bot-1",
                runId: nil,
                activeConversationId: "conv-1"
            )
        )
        session = AgUiStateReducer.apply(userEvent, to: session)
        XCTAssertEqual(session.botChatRevision, 1)
        XCTAssertEqual(session.liveProgressLabel, "분석 중…")
        XCTAssertEqual(session.activeStreamMessageId, "m-stream")
        XCTAssertFalse(session.progressGuard.isMessageTerminal("m-user-1"))
    }

    func testA13LateResponseFromOtherConversationOrBotOrStaleGenerationDoesNotMutateActiveConversation() {
        XCTAssertNil(
            BotMessageMergePolicy.resolveTarget(
                activeBotId: "bot-2",
                activeConversationId: "conv-1",
                requestBotId: "bot-1",
                requestConversationId: "conv-1",
                responseConversationId: "conv-1"
            )
        )
        XCTAssertNil(
            BotMessageMergePolicy.resolveTarget(
                activeBotId: nil,
                activeConversationId: nil,
                requestBotId: "bot-1",
                requestConversationId: nil,
                responseConversationId: "conv-1"
            )
        )
        XCTAssertNil(
            BotMessageMergePolicy.resolveTarget(
                activeBotId: "bot-1",
                activeConversationId: "conv-2",
                requestBotId: "bot-1",
                requestConversationId: "conv-1",
                responseConversationId: "conv-1"
            )
        )
        XCTAssertNil(
            BotMessageMergePolicy.resolveTarget(
                activeBotId: "bot-1",
                activeConversationId: "conv-2",
                requestBotId: "bot-1",
                requestConversationId: nil,
                responseConversationId: "conv-1"
            )
        )
        XCTAssertNil(
            BotMessageMergePolicy.resolveTarget(
                activeBotId: "bot-1",
                activeConversationId: "conv-2",
                requestBotId: "bot-1",
                requestConversationId: "conv-2",
                responseConversationId: "conv-1"
            )
        )
        XCTAssertEqual(
            BotMessageMergePolicy.resolveTarget(
                activeBotId: "bot-1",
                activeConversationId: "conv-2",
                requestBotId: "bot-1",
                requestConversationId: "conv-2",
                responseConversationId: nil
            ),
            "conv-2"
        )
        XCTAssertNil(
            BotMessageMergePolicy.resolveTarget(
                activeBotId: "bot-1",
                activeConversationId: nil,
                requestBotId: "bot-1",
                requestConversationId: nil,
                responseConversationId: nil
            )
        )

        let reducer = BotsReducer()
        let conv1Msg = BotChatMessage(
            messageId: "m-c1",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 1,
            role: .assistant,
            content: "대화 1 응답",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let conv2Msg = BotChatMessage(
            messageId: "m-c2",
            conversationId: "conv-2",
            botId: "bot-1",
            seq: 1,
            role: .assistant,
            content: "대화 2 응답",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )

        var state = reducer.reduce(state: BotsState(), intent: .selectBot("bot-1")).state
        let load1 = reducer.reduce(state: state, intent: .loadBotMessages(botId: "bot-1"))
        state = load1.state
        let gen1 = state.chatLoadGenerationByBotId["bot-1"]

        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: nil,
                generation: gen1,
                thread: BotChatThread(conversationId: "conv-1", messages: [conv1Msg])
            )
        ).state
        XCTAssertEqual(state.chatConversationIdByBotId["bot-1"], "conv-1")
        XCTAssertEqual(state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-c1"])

        state = reducer.reduce(
            state: state,
            intent: .selectBotConversation(botId: "bot-1", conversationId: "conv-2")
        ).state
        let load2 = reducer.reduce(state: state, intent: .loadBotMessages(botId: "bot-1"))
        state = load2.state
        let gen2 = state.chatLoadGenerationByBotId["bot-1"]
        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-2",
                generation: gen2,
                thread: BotChatThread(conversationId: "conv-2", messages: [conv2Msg])
            )
        ).state
        XCTAssertEqual(state.chatConversationIdByBotId["bot-1"], "conv-2")
        XCTAssertEqual(state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-c2"])

        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-1",
                generation: gen1,
                thread: BotChatThread(conversationId: "conv-1", messages: [conv1Msg])
            )
        ).state
        XCTAssertEqual(state.chatConversationIdByBotId["bot-1"], "conv-2")
        XCTAssertEqual(state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-c2"])

        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: nil,
                generation: nil,
                thread: BotChatThread(conversationId: nil, messages: [conv1Msg, conv2Msg])
            )
        ).state
        XCTAssertEqual(state.chatConversationIdByBotId["bot-1"], "conv-2")
        XCTAssertEqual(state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-c2"])

        state = reducer.reduce(state: state, intent: .selectBot("bot-2")).state
        let bot1NewMsg = BotChatMessage(
            messageId: "m-c2-late",
            conversationId: "conv-2",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: "다른 봇 늦은 응답",
            contentRevision: 2,
            phase: .done,
            isFinal: true
        )
        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-2",
                generation: gen2,
                thread: BotChatThread(conversationId: "conv-2", messages: [bot1NewMsg])
            )
        ).state
        XCTAssertEqual(state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-c2"])
    }

    func testA17MissingOrUnknownPhaseDecodesAsUnknownDisplaysRowAndPreservesStream() throws {
        let legacyJson = """
        {
          "ok": true,
          "botId": "bot-1",
          "conversationId": "conv-1",
          "futureServerField": "ignored-safely",
          "messages": [
            {
              "messageId": "m-legacy",
              "conversationId": "conv-1",
              "botId": "bot-1",
              "seq": 1,
              "role": "assistant",
              "content": "구 서버 응답 본문",
              "extraFutureKey": 99
            },
            {
              "messageId": "m-unrecognized",
              "conversationId": "conv-1",
              "botId": "bot-1",
              "seq": 2,
              "role": "assistant",
              "content": "미래 phase 값 응답",
              "phase": "pass3_experimental",
              "isFinal": true
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(BotChatMessagesResponseDTO.self, from: Data(legacyJson.utf8))
        let thread = DtoMapper.mapBotChatThread(dto, fallbackBotId: "bot-1")

        XCTAssertEqual(thread.messages.count, 2)
        let legacyRow = thread.messages[0]
        let unrecognizedRow = thread.messages[1]

        XCTAssertEqual(legacyRow.phase, .unknown)
        XCTAssertNil(legacyRow.isFinal)
        XCTAssertFalse(legacyRow.isFinalPhase)
        XCTAssertFalse(legacyRow.isInProgress)

        XCTAssertEqual(unrecognizedRow.phase, .unknown)
        XCTAssertEqual(unrecognizedRow.isFinal, true)
        XCTAssertFalse(unrecognizedRow.isFinalPhase)
        XCTAssertFalse(BotMessageMergePolicy.isFinal(unrecognizedRow.phase))

        let reducer = BotsReducer()
        let reduced = reducer.reduce(
            state: BotsState(selectedBotId: "bot-1"),
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: nil,
                generation: nil,
                thread: thread
            )
        )
        XCTAssertEqual(
            reduced.state.chatMessagesByBotId["bot-1"]?.map(\.messageId),
            ["m-legacy", "m-unrecognized"]
        )

        var session = AgUiSessionState(
            isRunning: true,
            liveProgressLabel: "응답 생성 중…",
            liveProgressPhase: "pass2",
            activeConversationId: "conv-1",
            activeStreamMessageId: "m-legacy"
        )
        session = AgUiStateReducer.reconcileStream(
            with: thread.messages,
            conversationId: "conv-1",
            in: session
        )
        XCTAssertEqual(session.liveProgressLabel, "응답 생성 중…")
        XCTAssertEqual(session.activeStreamMessageId, "m-legacy")
        XCTAssertFalse(
            BotMessageMergePolicy.shouldReleaseStream(
                streamMessageId: "m-unrecognized",
                streamConversationId: "conv-1",
                mergedMessages: thread.messages
            )
        )
    }

    func testWsBotChatMessageEventDecodesAllPhasesAndUnknownFallback() throws {
        let frames: [(String, BotMessagePhase, Bool?, Bool)] = [
            ("pending", .pending, false, false),
            ("pass1", .pass1, false, false),
            ("pass2", .pass2, false, false),
            ("done", .done, true, true),
            ("failed", .failed, true, true),
            ("future_phase", .unknown, false, false)
        ]

        for (rawPhase, expectedPhase, wireIsFinal, expectedIsFinal) in frames {
            let finalField = wireIsFinal.map { ", \"isFinal\": \($0)" } ?? ""
            let json = """
            {
              "seq": 1,
              "type": "bot.chat.message",
              "payload": {
                "botId": "bot-1",
                "conversationId": "conv-1",
                "messageId": "m-\(rawPhase)",
                "phase": "\(rawPhase)"\(finalField),
                "contentRevision": 2,
                "toolEvents": []
              },
              "ts": 3000
            }
            """
            let events = DeskRealtimeFrameParser.parseAgUiEvents(from: Data(json.utf8))
            XCTAssertEqual(events.count, 1)
            guard case .botChatMessage(let payload, _) = events[0] else {
                return XCTFail("Expected .botChatMessage for \(rawPhase)")
            }
            XCTAssertEqual(payload.phase, expectedPhase)
            XCTAssertEqual(payload.isFinal, wireIsFinal)
            XCTAssertEqual(payload.isPhaseFinal, expectedIsFinal)
            XCTAssertEqual(payload.contentRevision, 2)
        }
    }

    func testA18RetractsDeletedTrailingPendingPairAlongsideOlderMessagesOnRefresh() {
        let olderUser = BotChatMessage(
            messageId: "m-old-u",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 1,
            role: .user,
            content: "이전 질문",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let olderDone = BotChatMessage(
            messageId: "m-old-a",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .assistant,
            content: "이전 완료 응답",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let deferredUser = BotChatMessage(
            messageId: "m-defer-u",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 3,
            role: .user,
            content: "자동 루틴 실행",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let deferredPending = BotChatMessage(
            messageId: "m-defer-a",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 4,
            role: .assistant,
            content: "생각 중…",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )

        let reducer = BotsReducer()
        var state = reducer.reduce(state: BotsState(), intent: .selectBot("bot-1")).state
        let initialLoad = reducer.reduce(state: state, intent: .loadBotMessages(botId: "bot-1"))
        state = initialLoad.state
        let gen1 = state.chatLoadGenerationByBotId["bot-1"]

        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: nil,
                generation: gen1,
                thread: BotChatThread(
                    conversationId: "conv-1",
                    messages: [olderUser, olderDone, deferredUser, deferredPending]
                )
            )
        ).state
        XCTAssertEqual(
            state.chatMessagesByBotId["bot-1"]?.map(\.messageId),
            ["m-old-u", "m-old-a", "m-defer-u", "m-defer-a"]
        )

        let refreshLoad = reducer.reduce(state: state, intent: .loadBotMessages(botId: "bot-1"))
        state = refreshLoad.state
        let gen2 = state.chatLoadGenerationByBotId["bot-1"]

        state = reducer.reduce(
            state: state,
            intent: .botMessagesLoaded(
                botId: "bot-1",
                requestedConversationId: "conv-1",
                generation: gen2,
                thread: BotChatThread(
                    conversationId: "conv-1",
                    messages: [olderUser, olderDone]
                )
            )
        ).state
        XCTAssertEqual(state.chatMessagesByBotId["bot-1"]?.map(\.messageId), ["m-old-u", "m-old-a"])
    }

    func testA19PreservesOutOfWindowOlderCompletedAndNewerTurnsDuringRetraction() {
        let archivedOlderPending = BotChatMessage(
            messageId: "m-archived-p",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 1,
            role: .assistant,
            content: "구버전 창 밖 메시지",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )
        let windowDone = BotChatMessage(
            messageId: "m-win-done",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 10,
            role: .assistant,
            content: "창 안의 완료 응답",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let deferredUser = BotChatMessage(
            messageId: "m-defer-u",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 11,
            role: .user,
            content: "회수될 루틴 프롬프트",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let deferredPending = BotChatMessage(
            messageId: "m-defer-a",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 12,
            role: .assistant,
            content: "생각 중…",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )

        let merged = BotMessageMergePolicy.applyPage(
            activeBotId: "bot-1",
            activeConversationId: "conv-1",
            requestBotId: "bot-1",
            requestConversationId: "conv-1",
            response: BotChatThread(conversationId: "conv-1", messages: [windowDone]),
            existingMessages: [archivedOlderPending, windowDone, deferredUser, deferredPending]
        )
        XCTAssertEqual(merged?.messages.map(\.messageId), ["m-archived-p", "m-win-done"])

        let newerFollowupDone = BotChatMessage(
            messageId: "m-new-done",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 13,
            role: .assistant,
            content: "로컬에 이미 도착한 신규 완료 응답",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let staleSkipped = BotMessageMergePolicy.applyPage(
            activeBotId: "bot-1",
            activeConversationId: "conv-1",
            requestBotId: "bot-1",
            requestConversationId: "conv-1",
            response: BotChatThread(conversationId: "conv-1", messages: [windowDone]),
            existingMessages: [windowDone, deferredUser, deferredPending, newerFollowupDone]
        )
        XCTAssertEqual(
            staleSkipped?.messages.map(\.messageId),
            ["m-win-done", "m-defer-u", "m-defer-a", "m-new-done"]
        )

        let survivingDoneFromOtherWindow = BotMessageMergePolicy.applyPage(
            activeBotId: "bot-1",
            activeConversationId: "conv-1",
            requestBotId: "bot-1",
            requestConversationId: "conv-1",
            response: BotChatThread(
                conversationId: "conv-1",
                messages: [
                    BotChatMessage(
                        messageId: "m-other-conv",
                        conversationId: "conv-other",
                        botId: "bot-1",
                        seq: 99,
                        role: .assistant,
                        content: "다른 대화",
                        phase: .done,
                        isFinal: true
                    )
                ]
            ),
            existingMessages: [windowDone, deferredUser, deferredPending]
        )
        XCTAssertEqual(
            survivingDoneFromOtherWindow?.messages.map(\.messageId),
            ["m-win-done", "m-defer-u", "m-defer-a"]
        )

        let middleRetractedNewerSurvives = BotMessageMergePolicy.applyPage(
            activeBotId: "bot-1",
            activeConversationId: "conv-1",
            requestBotId: "bot-1",
            requestConversationId: "conv-1",
            response: BotChatThread(
                conversationId: "conv-1",
                messages: [windowDone, newerFollowupDone]
            ),
            existingMessages: [windowDone, deferredUser, deferredPending, newerFollowupDone]
        )
        XCTAssertEqual(
            middleRetractedNewerSurvives?.messages.map(\.messageId),
            ["m-win-done", "m-new-done"]
        )

        let missingNonPendingPass2 = BotChatMessage(
            messageId: "m-pass2-missing",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 12,
            role: .assistant,
            content: "실행 중인 pass2",
            contentRevision: 2,
            phase: .pass2,
            isFinal: false
        )
        let preservesNonPending = BotMessageMergePolicy.applyPage(
            activeBotId: "bot-1",
            activeConversationId: "conv-1",
            requestBotId: "bot-1",
            requestConversationId: "conv-1",
            response: BotChatThread(conversationId: "conv-1", messages: [windowDone]),
            existingMessages: [windowDone, missingNonPendingPass2]
        )
        XCTAssertEqual(
            preservesNonPending?.messages.map(\.messageId),
            ["m-win-done", "m-pass2-missing"]
        )
    }

    func testA20RealtimePendingFinalRetractionEventReleasesStreamAndRefreshClearsRow() throws {
        let olderDone = BotChatMessage(
            messageId: "m-old",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 1,
            role: .assistant,
            content: "이전 응답",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let deferredUser = BotChatMessage(
            messageId: "m-defer-u",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 2,
            role: .user,
            content: "루틴 실행",
            contentRevision: 1,
            phase: .done,
            isFinal: true
        )
        let deferredPending = BotChatMessage(
            messageId: "m-defer-a",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 3,
            role: .assistant,
            content: "생각 중…",
            contentRevision: 0,
            phase: .pending,
            isFinal: false
        )

        var session = AgUiSessionState(
            isRunning: false,
            liveProgressLabel: "전원 상태 확인 중…",
            liveProgressPhase: "pending",
            activeConversationId: "conv-1",
            activeStreamMessageId: "m-defer-a"
        )
        session = AgUiStateReducer.reconcileStream(
            with: [olderDone, deferredUser, deferredPending],
            conversationId: "conv-1",
            in: session
        )
        XCTAssertEqual(session.activeChatMessageIds, ["m-defer-a"])
        XCTAssertEqual(BotChatPollPolicy.activeMessageIds(in: [olderDone, deferredUser, deferredPending]), ["m-defer-a"])

        let retractFrame = """
        {
          "seq": 2,
          "type": "bot.chat.message",
          "payload": {
            "botId": "bot-1",
            "conversationId": "conv-1",
            "messageId": "m-defer-a",
            "phase": "pending",
            "isFinal": true,
            "toolEvents": []
          },
          "ts": 4000
        }
        """
        let events = DeskRealtimeFrameParser.parseAgUiEvents(from: Data(retractFrame.utf8))
        XCTAssertEqual(events.count, 1)
        session = AgUiStateReducer.apply(events[0], to: session)
        XCTAssertEqual(session.botChatRevision, 1)
        XCTAssertTrue(session.activeChatMessageIds.isEmpty)
        XCTAssertNil(session.activeStreamMessageId)
        XCTAssertNil(session.liveProgressLabel)
        XCTAssertNotNil(session.lastTerminalBotChatMessage)

        let merged = try XCTUnwrap(
            BotMessageMergePolicy.applyPage(
                activeBotId: "bot-1",
                activeConversationId: "conv-1",
                requestBotId: "bot-1",
                requestConversationId: "conv-1",
                response: BotChatThread(conversationId: "conv-1", messages: [olderDone]),
                existingMessages: [olderDone, deferredUser, deferredPending],
                activeStreamMessageId: "m-defer-a",
                terminalEvent: session.lastTerminalBotChatMessage
            )
        )
        XCTAssertEqual(merged.messages.map(\.messageId), ["m-old"])
        XCTAssertTrue(merged.shouldReleaseActiveStream)
        XCTAssertTrue(BotChatPollPolicy.activeMessageIds(in: merged.messages).isEmpty)

        session = AgUiStateReducer.reconcileStream(
            with: merged.messages,
            conversationId: "conv-1",
            in: session
        )
        XCTAssertTrue(session.activeChatMessageIds.isEmpty)
        XCTAssertNil(session.activeStreamMessageId)

        let soleTurnCleared = BotMessageMergePolicy.applyPage(
            activeBotId: "bot-1",
            activeConversationId: "conv-1",
            requestBotId: "bot-1",
            requestConversationId: "conv-1",
            response: BotChatThread(conversationId: "conv-1", messages: []),
            existingMessages: [deferredUser, deferredPending]
        )
        XCTAssertEqual(soleTurnCleared?.messages, [])

        XCTAssertFalse(
            BotMessageMergePolicy.isTerminalEvent(
                BotChatMessageEvent(botId: "bot-1", conversationId: "conv-1", messageId: "m-p", phase: .pending, isFinal: false)
            )
        )
        XCTAssertFalse(
            BotMessageMergePolicy.isTerminalEvent(
                BotChatMessageEvent(botId: "bot-1", conversationId: "conv-1", messageId: "m-p2", phase: .pending, isFinal: nil)
            )
        )
        XCTAssertFalse(
            BotMessageMergePolicy.isTerminalEvent(
                BotChatMessageEvent(botId: "bot-1", conversationId: "conv-1", messageId: "m-u", phase: .unknown, isFinal: true)
            )
        )
        let sameSeqUser = BotChatMessage(
            messageId: "m-same-u",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 5,
            role: .user,
            content: "동일 seq 유저",
            phase: .done,
            isFinal: true
        )
        let sameSeqPending = BotChatMessage(
            messageId: "m-same-a",
            conversationId: "conv-1",
            botId: "bot-1",
            seq: 5,
            role: .assistant,
            content: "생각 중…",
            phase: .pending,
            isFinal: false
        )
        let sameSeqResult = BotMessageMergePolicy.applyPage(
            activeBotId: "bot-1",
            activeConversationId: "conv-1",
            requestBotId: "bot-1",
            requestConversationId: "conv-1",
            response: BotChatThread(conversationId: "conv-1", messages: [olderDone]),
            existingMessages: [olderDone, sameSeqUser, sameSeqPending]
        )
        XCTAssertEqual(sameSeqResult?.messages.map(\.messageId), ["m-old", "m-same-a", "m-same-u"])

        let sameSeqUserInIncoming = BotMessageMergePolicy.applyPage(
            activeBotId: "bot-1",
            activeConversationId: "conv-1",
            requestBotId: "bot-1",
            requestConversationId: "conv-1",
            response: BotChatThread(conversationId: "conv-1", messages: [olderDone, sameSeqUser]),
            existingMessages: [olderDone, sameSeqUser, sameSeqPending]
        )
        XCTAssertEqual(sameSeqUserInIncoming?.messages.map(\.messageId), ["m-old", "m-same-u"])
    }
}
