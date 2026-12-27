@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

final class SessionQueuedCancelledTests: XCTestCase {
    func testDtoMapperPreservesQueuedAndCancelledStatesOrdersQueuedLastAndTracksAttachments() throws {
        let json = #"""
        {
          "session": { "id": "s-1", "projectId": "p-1", "title": "대화", "status": "running", "role": "agent" },
          "turns": [
            { "id": "t-sent", "status": "completed", "kind": "messages" },
            { "id": "t-queued", "status": "queued", "kind": "messages" },
            { "id": "t-cancelled", "status": "cancelled", "kind": "messages", "stopReason": "user_interrupt" }
          ],
          "items": [
            { "turnId": "t-queued", "position": 1, "item": { "id": "m-q", "kind": "user_message", "input": { "text": "줄 선 질문" } } },
            { "turnId": "t-sent", "position": 2, "item": { "id": "m-a", "kind": "assistant_message", "text": "이전 답변" } },
            {
              "turnId": "t-cancelled",
              "position": 3,
              "item": {
                "id": "m-c",
                "kind": "user_message",
                "input": {
                  "text": "취소된 질문",
                  "attachments": [{ "name": "shot.png", "mimeType": "image/png" }]
                }
              }
            },
            {
              "turnId": "t-cancelled",
              "position": 4,
              "item": {
                "id": "m-c-att-only",
                "kind": "user_message",
                "input": {
                  "text": "",
                  "attachments": [{ "name": "only.png" }]
                }
              }
            }
          ],
          "queuedMessages": []
        }
        """#
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-1")

        XCTAssertEqual(detail.messages.map(\.id), ["m-a", "m-c", "m-c-att-only", "m-q"])
        XCTAssertEqual(detail.messages[0].turnState, .sent)
        XCTAssertFalse(detail.messages[0].hasAttachments)

        XCTAssertEqual(detail.messages[1].turnState, .cancelled)
        XCTAssertTrue(detail.messages[1].hasAttachments)
        XCTAssertEqual(detail.messages[1].rawText, "취소된 질문")
        XCTAssertEqual(detail.messages[1].restorableUnsentText, "취소된 질문")

        XCTAssertEqual(detail.messages[2].turnState, .cancelled)
        XCTAssertTrue(detail.messages[2].hasAttachments)
        XCTAssertEqual(detail.messages[2].rawText, "")
        XCTAssertNil(detail.messages[2].restorableUnsentText)

        XCTAssertEqual(detail.messages[3].turnState, .queued)
        XCTAssertFalse(detail.messages[3].hasAttachments)
    }

    func testDtoMapperMarksItemStatusCancelledEvenWhenTurnIsCompleted() throws {
        let json = #"""
        {
          "session": { "id": "s-item", "projectId": "p-1", "title": "취소", "status": "idle", "role": "agent" },
          "turns": [
            { "id": "t-done", "status": "completed", "kind": "messages" }
          ],
          "items": [
            {
              "turnId": "t-done",
              "position": 1,
              "item": { "id": "m-item-cancel", "kind": "user_message", "status": "cancelled", "input": { "text": "중단된 질문" } }
            }
          ],
          "queuedMessages": []
        }
        """#
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-item")

        XCTAssertEqual(detail.messages.count, 1)
        XCTAssertEqual(detail.messages[0].turnState, .cancelled)
        XCTAssertFalse(detail.messages[0].hasAttachments)
        XCTAssertEqual(detail.messages[0].restorableUnsentText, "중단된 질문")
    }

    func testTurnStateCaptionsCoverRunningIdleArchivedAndCancelledAttachments() {
        let sent = ProjectSessionMessage(id: "m-s", role: .user, content: "보낸 말", turnState: .sent)
        let queued = ProjectSessionMessage(id: "m-q", role: .user, content: "줄 선 말", turnState: .queued)
        let cancelledPlain = ProjectSessionMessage(
            id: "m-cp",
            role: .user,
            content: "취소 말",
            turnState: .cancelled,
            hasAttachments: false
        )
        let cancelledWithAttachment = ProjectSessionMessage(
            id: "m-ca",
            role: .user,
            content: "취소 말\n\n첨부 파일: a.png",
            rawText: "취소 말",
            turnState: .cancelled,
            hasAttachments: true
        )
        let assistantCancelled = ProjectSessionMessage(
            id: "m-ac",
            role: .assistant,
            content: "부분 답",
            turnState: .cancelled
        )

        XCTAssertNil(ProjectSessionView.turnStateCaption(for: sent, isSessionActive: true))
        XCTAssertEqual(
            ProjectSessionView.turnStateCaption(for: queued, isSessionActive: true),
            "답변이 끝나면 이어서 볼게요"
        )
        XCTAssertEqual(
            ProjectSessionView.turnStateCaption(for: queued, isSessionActive: false),
            "아직 보내지 않았어요"
        )
        XCTAssertEqual(
            ProjectSessionView.turnStateCaption(for: cancelledPlain, isSessionActive: false),
            "보내지 않은 말이에요."
        )
        XCTAssertEqual(
            ProjectSessionView.turnStateCaption(for: cancelledWithAttachment, isSessionActive: false),
            "보내지 않은 말이에요. 첨부는 다시 골라 주세요."
        )
        XCTAssertNil(ProjectSessionView.turnStateCaption(for: assistantCancelled, isSessionActive: false))

        let archivedRunning = ProjectSessionSummary(
            id: "s-arch",
            projectId: "p-1",
            title: "보관 대화",
            status: "running",
            archivedAt: "2026-12-26T00:00:00Z"
        )
        let archivedState = ProjectSessionState(sessionId: "s-arch", session: archivedRunning)
        XCTAssertFalse(
            ProjectSessionView.isSessionActiveForQueue(state: archivedState, session: archivedRunning)
        )
    }

    func testAppendUnsentTextPreservesDraftWithoutServerRequest() {
        XCTAssertEqual(SessionUnsentDraftPolicy.appendUnsentText("새 말", to: ""), "새 말")
        XCTAssertEqual(SessionUnsentDraftPolicy.appendUnsentText("새 말", to: "   \n"), "새 말")
        XCTAssertEqual(SessionUnsentDraftPolicy.appendUnsentText("새 말", to: "쓰던 글"), "쓰던 글\n새 말")
        XCTAssertEqual(SessionUnsentDraftPolicy.appendUnsentText("새 말", to: "쓰던 글  \n"), "쓰던 글\n새 말")
        XCTAssertEqual(SessionUnsentDraftPolicy.appendUnsentText("   ", to: "쓰던 글"), "쓰던 글")

        let reducer = ProjectSessionReducer()
        let session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "대화", status: "idle")
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s-1", projectName: "P", cachedSession: session)
        ).state
        state = reducer.reduce(state: state, intent: .updateComposer("기존 초안")).state
        let appended = SessionUnsentDraftPolicy.appendUnsentText("취소된 말", to: state.composerText)
        let restored = reducer.reduce(state: state, intent: .updateComposer(appended))
        XCTAssertEqual(restored.state.composerText, "기존 초안\n취소된 말")
        XCTAssertTrue(restored.effects.isEmpty)
        XCTAssertEqual(restored.state.draftsBySessionId["s-1"]?.text, "기존 초안\n취소된 말")
    }

    func testCanRestoreUnsentHidesButtonForReadonlyArchivedDeletedOfflineAndUnavailable() {
        let activeSession = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "대화", status: "idle")
        let archivedSession = ProjectSessionSummary(
            id: "s-1",
            projectId: "p-1",
            title: "대화",
            status: "idle",
            archivedAt: "2026-12-26T00:00:00Z"
        )
        let normalState = ProjectSessionState(sessionId: "s-1", session: activeSession)
        var deletedState = normalState
        deletedState.isDeleted = true
        var unavailableState = normalState
        unavailableState.accessState = .unavailable(statusCode: 404, code: "session_not_found")

        XCTAssertTrue(
            ProjectSessionView.canRestoreUnsent(
                canCompose: true,
                sessionScope: .standard,
                disconnected: false,
                state: normalState,
                session: activeSession
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canRestoreUnsent(
                canCompose: false,
                sessionScope: .readonly,
                disconnected: false,
                state: normalState,
                session: activeSession
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canRestoreUnsent(
                canCompose: true,
                sessionScope: .readonly,
                disconnected: false,
                state: normalState,
                session: activeSession
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canRestoreUnsent(
                canCompose: true,
                sessionScope: .standard,
                disconnected: false,
                state: normalState,
                session: archivedSession
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canRestoreUnsent(
                canCompose: true,
                sessionScope: .standard,
                disconnected: true,
                state: normalState,
                session: activeSession
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canRestoreUnsent(
                canCompose: true,
                sessionScope: .standard,
                disconnected: false,
                state: deletedState,
                session: activeSession
            )
        )
        XCTAssertFalse(
            ProjectSessionView.canRestoreUnsent(
                canCompose: true,
                sessionScope: .standard,
                disconnected: false,
                state: unavailableState,
                session: activeSession
            )
        )
    }

    @MainActor
    func testChoicesLimitAnchorAndReadAloudUseLastSentMessageOnly() throws {
        let genuiChoiceJson = #"""
            [{"blockId":"item:0","fenceIndex":0,"block":{"catalogId":"agentflow.a2ui.v1","dataModel":{"selected":""},"root":"root","surfaceId":"express-0","version":"1.0","components":[
            {"child":"c1","component":"Card","id":"root"},
            {"children":["c2","c4","c5"],"component":"Column","id":"c1"},
            {"component":"Text","id":"c2","text":"선택","variant":"h2"},
            {"component":"ChoicePicker","id":"c4","options":[{"id":"a","label":"옵션 A"},{"id":"b","label":"옵션 B"}],"value":{"@path":"/selected"}},
            {"action":{"event":{"context":{"selected":{"@path":"/selected"}},"name":"choice.submit"}},"child":"c6","component":"Button","id":"c5"},
            {"component":"Text","id":"c6","text":"계속"}
            ]}}]
            """#
        let assistantSent = ProjectSessionMessage(
            id: "m-assistant",
            turnId: "t-1",
            role: .assistant,
            content: "골라 주세요",
            genuiBlocksJson: genuiChoiceJson,
            turnState: .sent
        )
        let cancelledUser = ProjectSessionMessage(
            id: "m-cancelled",
            turnId: "t-2",
            role: .user,
            content: "취소된 말",
            turnState: .cancelled
        )
        let queuedUser = ProjectSessionMessage(
            id: "m-queued",
            turnId: "t-3",
            role: .user,
            content: "줄 선 말",
            turnState: .queued
        )
        let cancelledAssistant = ProjectSessionMessage(
            id: "m-cancelled-assistant",
            turnId: "t-2",
            role: .assistant,
            content: "취소된 답변",
            turnState: .cancelled
        )
        let messages = [assistantSent, cancelledUser, cancelledAssistant, queuedUser]

        XCTAssertEqual(ProjectSessionState.latestChoiceMessageId(in: messages), "m-assistant")
        XCTAssertTrue(
            ProjectSessionView.hasActiveDecisionCard(
                messages: messages,
                submittedChoiceBlockIds: []
            )
        )

        let spoken = SpokenAnswer.all(in: messages)
        XCTAssertEqual(spoken, [SpokenAnswer(id: "m-assistant", markdown: "골라 주세요")])

        let reducer = ProjectSessionReducer()
        let session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "대화", status: "idle")
        var state = ProjectSessionState(sessionId: "s-1", session: session, messages: messages)
        XCTAssertEqual(state.lastSentMessageIndex, 0)
        XCTAssertEqual(state.lastSentMessage?.id, "m-assistant")

        let submitted = reducer.reduce(state: state, intent: .submitChoice("옵션 A"))
        XCTAssertEqual(submitted.state.choiceClientMessageIds.keys.first?.anchorMessageId, "m-assistant")

        let sentFollowupUser = ProjectSessionMessage(
            id: "m-user-sent",
            turnId: "t-4",
            role: .user,
            content: "실제 후속 질문",
            turnState: .sent
        )
        XCTAssertNil(ProjectSessionState.latestChoiceMessageId(in: [assistantSent, sentFollowupUser]))

        let limitDtoJson = #"""
        {
          "session": { "id": "s-limit", "projectId": "p-1", "title": "한도", "status": "idle", "role": "agent" },
          "turns": [
            { "id": "t-1", "status": "completed", "kind": "messages" },
            { "id": "t-2", "status": "cancelled", "kind": "messages" }
          ],
          "items": [
            { "turnId": "t-1", "position": 1, "item": { "id": "m-a1", "kind": "assistant_message", "text": "답변" } },
            { "turnId": "t-2", "position": 2, "item": { "id": "m-u-cancel", "kind": "user_message", "input": { "text": "취소 질문" } } },
            {
              "turnId": "t-1",
              "position": 3,
              "item": { "id": "cc-limit", "kind": "completion_check", "state": "stopped", "reason": "usage_limit" }
            }
          ],
          "queuedMessages": []
        }
        """#
        let limitDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(limitDtoJson.utf8))
        let limitDetail = DtoMapper.mapSessionDetail(limitDto, fallbackSessionId: "s-limit")
        XCTAssertEqual(limitDetail.completionChecks.first?.afterMessageId, "m-a1")

        state.queuedMessages = [QueuedSessionMessage(id: "q-1", sessionId: "s-1", text: "대기 말")]
        let cancelledQueue = reducer.reduce(
            state: state,
            intent: .queuedMessageCancelled(sessionId: "s-1", messageId: "q-1", restoredText: "대기 말", attachmentCount: 0, remaining: [])
        )
        XCTAssertEqual(
            cancelledQueue.effects,
            [.fetchSession(sessionId: "s-1", generation: cancelledQueue.state.loadGeneration)]
        )
    }

    @MainActor
    func testProjectSessionViewRendersQueuedCancelledCaptionsRestoreAndReadonlyHidden() {
        #if os(macOS)
        let idleSession = ProjectSessionSummary(id: "s-ui", projectId: "p-1", title: "UI", status: "idle")
        let messages = [
            ProjectSessionMessage(id: "m-a", role: .assistant, content: "완료된 답변"),
            ProjectSessionMessage(
                id: "m-c-plain",
                role: .user,
                content: "단순 취소",
                rawText: "단순 취소",
                turnState: .cancelled,
                hasAttachments: false
            ),
            ProjectSessionMessage(
                id: "m-c-att",
                role: .user,
                content: "첨부 취소\n\n첨부 파일: shot.png",
                rawText: "첨부 취소",
                turnState: .cancelled,
                hasAttachments: true
            ),
            ProjectSessionMessage(
                id: "m-q",
                role: .user,
                content: "대기 질문",
                turnState: .queued
            )
        ]
        var postEffects = 0
        let standardStore = ProjectSessionStore(
            initialState: ProjectSessionState(
                sessionId: "s-ui",
                projectName: "P",
                session: idleSession,
                messages: messages,
                composerText: "쓰던 글"
            ),
            reducer: ProjectSessionReducer()
        ) { effect, _ in
            if case .postMessage = effect { postEffects += 1 }
        }
        let standardScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-ui",
                projectName: "P",
                initialTitle: "UI",
                store: standardStore,
                cachedSession: idleSession,
                sessionScope: .standard
            ),
            width: 390,
            height: 1600
        )
        defer { standardScreen.close() }
        XCTAssertTrue(standardScreen.shows("아직 보내지 않았어요"))
        XCTAssertTrue(standardScreen.shows("보내지 않은 말이에요."))
        XCTAssertTrue(standardScreen.shows("보내지 않은 말이에요. 첨부는 다시 골라 주세요."))
        XCTAssertNotNil(standardScreen.element("session-msg-restore-button"))
        XCTAssertTrue(standardScreen.press("session-msg-restore-button"))
        XCTAssertEqual(standardStore.state.composerText, "쓰던 글\n단순 취소")
        XCTAssertEqual(postEffects, 0)

        let runningSession = ProjectSessionSummary(id: "s-ro", projectId: "p-1", title: "RO", status: "running")
        let roMessages = [
            ProjectSessionMessage(
                id: "m-ro-c",
                role: .user,
                content: "취소 말",
                rawText: "취소 말",
                turnState: .cancelled,
                hasAttachments: false
            ),
            ProjectSessionMessage(
                id: "m-ro-q",
                role: .user,
                content: "줄 선 말",
                turnState: .queued
            )
        ]
        let roStore = ProjectSessionStore(
            initialState: ProjectSessionState(
                sessionId: "s-ro",
                projectName: "P",
                session: runningSession,
                messages: roMessages
            ),
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let roScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-ro",
                projectName: "P",
                initialTitle: "RO",
                store: roStore,
                cachedSession: runningSession,
                sessionScope: .readonly
            ),
            width: 390,
            height: 1600
        )
        defer { roScreen.close() }
        XCTAssertTrue(roScreen.shows("답변이 끝나면 이어서 볼게요"))
        XCTAssertTrue(roScreen.shows("보내지 않은 말이에요."))
        XCTAssertNil(roScreen.element("session-msg-restore-button"))
        #endif
    }

    @MainActor
    func testQueuedMessagesDeduplicateRenderedQueuedTurnIdsAndKeepUnrenderedEntries() throws {
        let json = #"""
        {
          "session": { "id": "s-dedup", "projectId": "p-1", "title": "중복", "status": "running", "role": "agent" },
          "turns": [
            { "id": "t-done", "status": "completed", "kind": "messages" },
            { "id": "t-q1", "status": "queued", "kind": "messages" }
          ],
          "items": [
            { "turnId": "t-done", "position": 1, "item": { "id": "m-a", "kind": "assistant_message", "text": "진행 답변" } },
            { "turnId": "t-q1", "position": 2, "item": { "id": "m-q1", "kind": "user_message", "input": { "text": "중복 방지 대기 말" } } }
          ],
          "queuedMessages": [
            { "id": "turn-t-q1", "sessionId": "s-dedup", "input": { "text": "중복 방지 대기 말" }, "sender": "user" },
            { "id": "qm-only", "sessionId": "s-dedup", "input": { "text": "별도 대기열 항목" }, "sender": "user" }
          ]
        }
        """#
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-dedup")

        XCTAssertEqual(detail.queuedMessages.map(\.id), ["turn-t-q1", "qm-only"])
        XCTAssertEqual(detail.queuedMessages.first?.resolvedTurnId, "t-q1")
        XCTAssertNil(detail.queuedMessages.last?.resolvedTurnId)

        let visibleBoth = ProjectSessionView.visibleQueuedMessages(
            queuedMessages: detail.queuedMessages,
            messages: detail.messages
        )
        XCTAssertEqual(visibleBoth.map(\.id), ["qm-only"])

        let visibleOnlyDuplicate = ProjectSessionView.visibleQueuedMessages(
            queuedMessages: [try XCTUnwrap(detail.queuedMessages.first)],
            messages: detail.messages
        )
        XCTAssertTrue(visibleOnlyDuplicate.isEmpty)

        let queuedMessageBubble = try XCTUnwrap(detail.messages.first { $0.id == "m-q1" })
        XCTAssertEqual(
            ProjectSessionView.matchedQueuedMessage(for: queuedMessageBubble, in: detail.queuedMessages)?.id,
            "turn-t-q1"
        )
        let assistantMessage = try XCTUnwrap(detail.messages.first { $0.id == "m-a" })
        XCTAssertNil(
            ProjectSessionView.matchedQueuedMessage(for: assistantMessage, in: detail.queuedMessages)
        )

        #if os(macOS)
        let runningSession = detail.session
        var duplicateOnlyState = ProjectSessionState(
            sessionId: "s-dedup",
            projectName: "P",
            session: runningSession,
            messages: detail.messages
        )
        duplicateOnlyState.queuedMessages = [try XCTUnwrap(detail.queuedMessages.first)]
        var sentNowIds: [String] = []
        let duplicateOnlyStore = ProjectSessionStore(
            initialState: duplicateOnlyState,
            reducer: ProjectSessionReducer()
        ) { effect, _ in
            if case .postSendQueuedNow(let sessionId, let messageId) = effect {
                XCTAssertEqual(sessionId, "s-dedup")
                sentNowIds.append(messageId)
            }
        }
        let duplicateOnlyScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-dedup",
                projectName: "P",
                initialTitle: "중복",
                store: duplicateOnlyStore,
                cachedSession: runningSession,
                sessionScope: .standard
            ),
            width: 390,
            height: 1200
        )
        defer { duplicateOnlyScreen.close() }
        XCTAssertEqual(
            duplicateOnlyScreen.texts().filter { $0 == "중복 방지 대기 말" }.count,
            1
        )
        XCTAssertTrue(duplicateOnlyScreen.shows("답변이 끝나면 이어서 볼게요"))
        XCTAssertNil(duplicateOnlyScreen.element("session-queued-message-bubble"))
        XCTAssertNotNil(duplicateOnlyScreen.element("session-queue-send-now"))
        XCTAssertNotNil(duplicateOnlyScreen.element("session-queue-hold"))
        XCTAssertNotNil(duplicateOnlyScreen.element("session-queue-cancel"))
        XCTAssertNotNil(duplicateOnlyScreen.element("session-queue-stop-warning"))

        XCTAssertTrue(duplicateOnlyScreen.press("session-queue-hold"))
        XCTAssertEqual(duplicateOnlyStore.state.heldQueuedMessageIds, ["turn-t-q1"])

        XCTAssertTrue(duplicateOnlyScreen.press("session-queue-send-now"))
        XCTAssertEqual(sentNowIds, ["turn-t-q1"])
        XCTAssertEqual(duplicateOnlyStore.state.queueActionMessageId, "turn-t-q1")
        XCTAssertFalse(duplicateOnlyScreen.isEnabled("session-queue-send-now"))
        XCTAssertFalse(duplicateOnlyScreen.isEnabled("session-queue-hold"))
        XCTAssertFalse(duplicateOnlyScreen.isEnabled("session-queue-cancel"))

        var cancelledIds: [String] = []
        let cancelStore = ProjectSessionStore(
            initialState: duplicateOnlyState,
            reducer: ProjectSessionReducer()
        ) { effect, _ in
            if case .deleteQueuedMessage(let sessionId, let messageId, let restoredText, _) = effect {
                XCTAssertEqual(sessionId, "s-dedup")
                XCTAssertEqual(restoredText, "중복 방지 대기 말")
                cancelledIds.append(messageId)
            }
        }
        let cancelScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-dedup",
                projectName: "P",
                initialTitle: "중복",
                store: cancelStore,
                cachedSession: runningSession,
                sessionScope: .standard
            ),
            width: 390,
            height: 1200
        )
        defer { cancelScreen.close() }
        XCTAssertTrue(cancelScreen.press("session-queue-cancel"))
        XCTAssertEqual(cancelledIds, ["turn-t-q1"])

        let roDuplicateStore = ProjectSessionStore(
            initialState: duplicateOnlyState,
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let roDuplicateScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-dedup",
                projectName: "P",
                initialTitle: "중복",
                store: roDuplicateStore,
                cachedSession: runningSession,
                sessionScope: .readonly
            ),
            width: 390,
            height: 1200
        )
        defer { roDuplicateScreen.close() }
        XCTAssertEqual(
            roDuplicateScreen.texts().filter { $0 == "중복 방지 대기 말" }.count,
            1
        )
        XCTAssertTrue(roDuplicateScreen.shows("답변이 끝나면 이어서 볼게요"))
        XCTAssertNil(roDuplicateScreen.element("session-queue-send-now"))
        XCTAssertNil(roDuplicateScreen.element("session-queue-hold"))
        XCTAssertNil(roDuplicateScreen.element("session-queue-cancel"))
        XCTAssertNil(roDuplicateScreen.element("session-queue-stop-warning"))

        var mixedState = ProjectSessionState(
            sessionId: "s-dedup",
            projectName: "P",
            session: runningSession,
            messages: detail.messages
        )
        mixedState.queuedMessages = detail.queuedMessages
        let mixedStore = ProjectSessionStore(
            initialState: mixedState,
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let mixedScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-dedup",
                projectName: "P",
                initialTitle: "중복",
                store: mixedStore,
                cachedSession: runningSession,
                sessionScope: .standard
            ),
            width: 390,
            height: 1200
        )
        defer { mixedScreen.close() }
        XCTAssertEqual(
            mixedScreen.texts().filter { $0 == "중복 방지 대기 말" }.count,
            1
        )
        XCTAssertEqual(
            mixedScreen.texts().filter { $0 == "별도 대기열 항목" }.count,
            1
        )
        XCTAssertNotNil(mixedScreen.element("session-queued-message-bubble"))
        XCTAssertNil(mixedScreen.element("session-queue-earlier-toggle"))
        #endif
    }

    func testRunningTurnCountsFromItsRealStartNotFromWhenItWasQueued() throws {
        let json = #"""
        {
          "session": { "id": "s-time", "projectId": "p-1", "title": "시간", "status": "running", "role": "agent" },
          "turns": [
            { "id": "t-1", "threadId": "th", "status": "completed", "startedAt": "2026-12-27T01:00:00Z", "completedAt": "2026-12-27T03:00:00Z" },
            { "id": "t-x", "threadId": "th", "status": "cancelled", "startedAt": "2026-12-27T01:05:00Z", "completedAt": "2026-12-27T04:00:00Z" },
            { "id": "t-other", "threadId": "th-child", "status": "completed", "startedAt": "2026-12-27T03:10:00Z", "completedAt": "2026-12-27T05:00:00Z" },
            { "id": "t-2", "threadId": "th", "status": "running", "startedAt": "2026-12-27T01:10:00Z", "completedAt": null },
            { "id": "t-3", "threadId": "th", "status": "queued", "startedAt": "2026-12-27T01:20:00Z", "completedAt": null }
          ],
          "items": []
        }
        """#
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-time")
        let startedAt = try XCTUnwrap(ISO8601DateFormatter().date(from: "2026-12-27T03:00:00Z"))
        XCTAssertEqual(detail.activeTurnStartedAt, startedAt)

        var state = ProjectSessionState(sessionId: "s-time", session: detail.session, turnStartedAt: Date())
        state.observedSubagents = [SessionObservedSubagent(id: "i-1", childThreadId: "c-1", status: .running)]
        let loaded = ProjectSessionReducer().reduce(state: state, intent: .loaded(detail, generation: state.loadGeneration)).state
        XCTAssertEqual(loaded.turnStartedAt, startedAt)

        state.turnStartedAt = startedAt
        let run = ProjectSessionView.deckEntries(state: state, isTurnInFlight: true, now: startedAt.addingTimeInterval(20_820)).first
        XCTAssertEqual(run?.detail, "5시간 47분 · 하위 작업 1")

        state.observedSubagents = [
            SessionObservedSubagent(id: "old", turnId: "t-1", childThreadId: "c-0", status: .completed),
            SessionObservedSubagent(id: "done", turnId: "t-2", childThreadId: "c-1", status: .completed),
            SessionObservedSubagent(id: "live", turnId: "t-2", childThreadId: "c-2", status: .running, startedAt: startedAt)
        ]
        let update = SessionObservedSubagent(id: "live", turnId: "t-2", childThreadId: "c-2", status: .running)
        state = ProjectSessionReducer().reduce(state: state, intent: .realtimeSubagentUpdated(sessionId: "s-time", subagent: update)).state
        XCTAssertEqual(ProjectSessionView.currentSubagents(state: state).map(\.id), ["done", "live"])
        XCTAssertEqual(state.observedSubagents.last?.elapsedSeconds(at: startedAt.addingTimeInterval(40)), 40)

        state.observedSubagents = [
            SessionObservedSubagent(id: "done-1", turnId: "t-2", childThreadId: "c-1", status: .completed, description: "첫 작업"),
            SessionObservedSubagent(id: "done-2", turnId: "t-2", childThreadId: "c-2", status: .completed, description: "둘째 작업")
        ]
        state.activeTurnId = "t-2"
        let completedDeck = ProjectSessionView.deckEntries(state: state, isTurnInFlight: true, now: startedAt.addingTimeInterval(20_820))
        XCTAssertEqual(completedDeck.first?.detail, "5시간 47분 · 하위 작업 2")
        XCTAssertEqual(completedDeck.last?.id, "subagents")
        XCTAssertEqual(completedDeck.last?.title, "하위 작업 2")

        state.observedSubagents = [
            SessionObservedSubagent(id: "old-done", turnId: "t-1", childThreadId: "c-old", status: .completed, description: "이전 턴")
        ]
        state.activeTurnId = "t-3"
        XCTAssertTrue(ProjectSessionView.currentSubagents(state: state).isEmpty)
        let newTurnDeck = ProjectSessionView.deckEntries(state: state, isTurnInFlight: true, now: startedAt.addingTimeInterval(40))
        XCTAssertEqual(newTurnDeck.count, 1)
        XCTAssertEqual(newTurnDeck.first?.detail, "40초")
        state.activeTurnId = nil
        XCTAssertTrue(ProjectSessionView.currentSubagents(state: state).isEmpty)

        var mixedTurn = ProjectSessionState(sessionId: "s-time", session: detail.session)
        mixedTurn.activeTurnId = "t-2"
        mixedTurn.queuedMessages = [QueuedSessionMessage(id: "q-next", sessionId: "s-time", text: "바로 보냄")]
        mixedTurn.observedSubagents = [
            SessionObservedSubagent(id: "old-done", turnId: "t-2", childThreadId: "c-1", status: .completed),
            SessionObservedSubagent(id: "old-run", turnId: "t-2", childThreadId: "c-2", status: .running)
        ]
        let afterSendNow = ProjectSessionReducer().reduce(
            state: mixedTurn,
            intent: .queuedMessageSentNow(sessionId: "s-time", messageId: "q-next", remaining: [])
        ).state
        XCTAssertNil(afterSendNow.activeTurnId)
        XCTAssertTrue(afterSendNow.observedSubagents.isEmpty)
        XCTAssertTrue(ProjectSessionView.currentSubagents(state: afterSendNow).isEmpty)
    }

    func testActiveStartIgnoresQueuedTurnInterruptedAfterRunningStarted() throws {
        let base = Date(timeIntervalSince1970: 1_766_739_600)
        func ts(_ offset: TimeInterval) throws -> FlexibleTimestamp {
            let quoted = "\"\(ISO8601DateFormatter().string(from: base.addingTimeInterval(offset)))\""
            return try JSONDecoder().decode(FlexibleTimestamp.self, from: Data(quoted.utf8))
        }
        let turns = [
            SessionTurnDTO(id: "t-1", status: "completed", threadId: "th", startedAt: try ts(0), completedAt: try ts(100)),
            SessionTurnDTO(id: "t-2", status: "running", threadId: "th", startedAt: try ts(50), completedAt: nil),
            SessionTurnDTO(id: "t-q", status: "interrupted", threadId: "th", startedAt: try ts(60), completedAt: try ts(200))
        ]
        XCTAssertEqual(SessionTurnDTO.activeStart(in: turns), base.addingTimeInterval(100), "activeStart expected 100")
    }

    #if os(macOS)
    @MainActor
    func testQueueLineAndSubagentRowOpenSheetsAndRowsActOnTheirOwnMessage() throws {
        let session = ProjectSessionSummary(id: "s-sheet", projectId: "p-1", title: "시트", status: "running", provider: "claude")
        var state = ProjectSessionState(sessionId: "s-sheet", projectName: "P", session: session)
        state.queuedMessages = ["q-1", "q-2"].map { QueuedSessionMessage(id: $0, sessionId: "s-sheet", text: "말 \($0)") }
        state.observedSubagents = [SessionObservedSubagent(id: "i-1", childThreadId: "c-1", status: .running)]
        let coordinator = NaraSheetCoordinator()
        let store = ProjectSessionStore(initialState: state, reducer: ProjectSessionReducer()) { _, _ in }
        let screen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-sheet",
                projectName: "P",
                initialTitle: "시트",
                store: store,
                cachedSession: session,
                sessionScope: .standard
            )
            .environment(\.naraSheetCoordinator, coordinator)
        )
        defer { screen.close() }
        XCTAssertTrue(screen.press("session-queue-earlier-toggle"))
        XCTAssertEqual(coordinator.activeSheetId, "session-queue")
        coordinator.dismissSheet()
        XCTAssertTrue(screen.press("session-card-deck-summary"))
        XCTAssertTrue(screen.press("session-card-deck-subagents"))
        XCTAssertEqual(coordinator.activeSheetId, "session-subagents")
        coordinator.dismissSheet()
        XCTAssertTrue(screen.press("session-card-deck-run"))
        XCTAssertEqual(coordinator.activeSheetId, "session-subagents")

        var sent: [String] = []
        var cancelled: [String] = []
        func sheet(showsActions: Bool, canAct: Bool) -> HostedScreen {
            HostedScreen(
                SessionQueueSheet(
                    messages: state.queuedMessages,
                    showsActions: showsActions,
                    canAct: canAct,
                    onSendNow: { sent.append($0) },
                    onCancel: { cancelled.append($0) },
                    onClose: {}
                )
            )
        }
        let writable = sheet(showsActions: true, canAct: true)
        defer { writable.close() }
        XCTAssertEqual(writable.texts().filter { $0 == SessionQueueSheet.stopWarning }.count, 1)
        XCTAssertTrue(writable.press("session-queue-sheet-send-now-q-2"))
        XCTAssertTrue(writable.press("session-queue-sheet-cancel-q-1"))
        XCTAssertEqual(sent, ["q-2"])
        XCTAssertEqual(cancelled, ["q-1"])

        let blocked = sheet(showsActions: true, canAct: false)
        defer { blocked.close() }
        XCTAssertFalse(blocked.press("session-queue-sheet-send-now-q-1"))
        let readonly = sheet(showsActions: false, canAct: false)
        defer { readonly.close() }
        XCTAssertTrue(readonly.shows("말 q-1"))
        XCTAssertNil(readonly.element("session-queue-sheet-send-now-q-1"))
        XCTAssertNil(readonly.element("session-queue-sheet-cancel-q-1"))

        let pausedStartedAt = Date().addingTimeInterval(-760)
        var pausedState = state
        pausedState.turnStartedAt = pausedStartedAt
        let pausedStore = ProjectSessionStore(initialState: pausedState, reducer: ProjectSessionReducer()) { _, _ in }
        let paused = HostedScreen(
            ProjectSessionView(
                sessionId: "s-sheet",
                projectName: "P",
                initialTitle: "시트",
                store: pausedStore,
                cachedSession: session,
                sessionScope: .standard
            )
            .environment(\.naraMotionPausedAt, pausedStartedAt.addingTimeInterval(40))
            .environment(\.naraSheetCoordinator, coordinator)
        )
        defer { paused.close() }
        XCTAssertTrue(paused.shows("글은 남겨 두고, 이어지면 보낼 수 있어요"))
        XCTAssertNil(paused.element("composer-stop-button"))
        XCTAssertFalse(paused.press("project-composer-send"))
        XCTAssertNotNil(paused.element("session-card-deck"))
        XCTAssertTrue(paused.texts().contains { $0.contains("40초 · 하위 작업 1") })
        XCTAssertFalse(paused.press("session-card-deck-summary"))

        let idleSheet = HostedScreen(
            SessionQueueSheet(
                messages: state.queuedMessages,
                isSessionActive: false,
                showsActions: true,
                canAct: true,
                onSendNow: { _ in },
                onCancel: { _ in },
                onClose: {}
            )
        )
        defer { idleSheet.close() }
        XCTAssertEqual(idleSheet.texts().filter { $0 == SessionQueueSheet.idleHint }.count, 1)
        XCTAssertFalse(idleSheet.texts().contains(SessionQueueSheet.stopWarning))
    }
    #endif

    func testUnarchiveWithQueuedMessagesSetsIdleNoticeAndNeverAutoSends() {
        let reducer = ProjectSessionReducer()
        let archived = ProjectSessionSummary(
            id: "s-unarch",
            projectId: "p-1",
            title: "보관됨",
            status: "idle",
            archivedAt: "2026-12-27T00:00:00Z"
        )
        let unarchived = ProjectSessionSummary(
            id: "s-unarch",
            projectId: "p-1",
            title: "보관됨",
            status: "idle",
            archivedAt: nil
        )
        let openQueue = [QueuedSessionMessage(id: "q-open", sessionId: "s-unarch", text: "남은 말")]
        var state = ProjectSessionState(sessionId: "s-unarch", projectName: "P", session: archived, loadGeneration: 2)
        state.isFetching = true

        let openResult = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: unarchived, queuedMessages: openQueue), generation: 2)
        )
        XCTAssertTrue(openResult.effects.isEmpty)
        XCTAssertEqual(
            openResult.state.queueNotice,
            "보관을 해제했어요. 기다리는 말 1개는 자동으로 보내지 않아요. 하나씩 보내거나 지울 수 있어요."
        )

        let parkedQueue = [QueuedSessionMessage(id: "q-held", sessionId: "s-unarch", text: "멈춘 말", state: "held")]
        let parkedResult = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: unarchived, queuedMessages: parkedQueue), generation: 2)
        )
        XCTAssertTrue(parkedResult.effects.isEmpty)
        XCTAssertEqual(
            parkedResult.state.queueNotice,
            "보관을 해제했어요. 기다리는 말 1개는 휴대폰 권한이 바뀌어 멈춰 있어요. 컴퓨터에서 보내거나 지워 주세요."
        )

        let mixedQueue = [
            QueuedSessionMessage(id: "q-open", sessionId: "s-unarch", text: "남은 말"),
            QueuedSessionMessage(id: "q-held", sessionId: "s-unarch", text: "멈춘 말", state: "held")
        ]
        let mixedResult = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: unarchived, queuedMessages: mixedQueue), generation: 2)
        )
        XCTAssertTrue(mixedResult.effects.isEmpty)
        XCTAssertEqual(
            mixedResult.state.queueNotice,
            "보관을 해제했어요. 기다리는 말 2개는 자동으로 보내지 않아요. 이 중 1개는 휴대폰 권한이 바뀌어 멈춰 있어 컴퓨터에서 보내거나 지워 주세요."
        )
        XCTAssertEqual(
            QueuedMessageUnarchiveNotice.archiveBannerKo(sessionTitle: "작업", messages: nil),
            "작업 대화의 보관을 해제했어요. 기다리는 말이 있는지 확인하지 못했어요."
        )
        XCTAssertEqual(
            QueuedMessageUnarchiveNotice.archiveBannerKo(sessionTitle: "작업", messages: []),
            "작업 대화의 보관을 해제했어요."
        )

        let tappedIdle = reducer.reduce(
            state: openResult.state,
            intent: .sendQueuedMessageNow(messageId: "q-open")
        )
        var flippedActive = tappedIdle.state
        flippedActive.session = ProjectSessionSummary(id: "s-unarch", projectId: "p-1", title: "실행 중", status: "running")
        let sentIdle = reducer.reduce(
            state: flippedActive,
            intent: .queuedMessageSentNow(sessionId: "s-unarch", messageId: "q-open", remaining: [])
        )
        XCTAssertEqual(sentIdle.state.queueNotice, "지금 보냈어요")

        var activeState = openResult.state
        activeState.session = ProjectSessionSummary(id: "s-unarch", projectId: "p-1", title: "실행 중", status: "running")
        let tappedActive = reducer.reduce(
            state: activeState,
            intent: .sendQueuedMessageNow(messageId: "q-open")
        )
        var flippedIdle = tappedActive.state
        flippedIdle.session = unarchived
        let sentActive = reducer.reduce(
            state: flippedIdle,
            intent: .queuedMessageSentNow(sessionId: "s-unarch", messageId: "q-open", remaining: [])
        )
        XCTAssertEqual(sentActive.state.queueNotice, "하던 답을 멈추고 보냈어요")
    }

    func testPromoteAndRestoreGatesEnforceCapabilitiesReadonlyAndMode() {
        let caps = PhaseBServerCapabilities.allAvailable
        let everyday = ProjectSessionSummary(
            id: "s-ev",
            projectId: "",
            title: "생각",
            status: "idle",
            sessionMode: "ideation"
        )
        let projectSession = ProjectSessionSummary(
            id: "s-proj",
            projectId: "p-1",
            title: "코딩",
            status: "idle"
        )
        let runningSession = ProjectSessionSummary(
            id: "s-run",
            projectId: "p-1",
            title: "실행 중",
            status: "running"
        )
        let readOnlySession = ProjectSessionSummary(
            id: "s-ro",
            projectId: "p-1",
            title: "읽기",
            status: "idle",
            autonomy: SessionAutonomy(requested: "read_only", effective: "read_only")
        )
        let afRunSession = ProjectSessionSummary(
            id: "s-af",
            projectId: "p-1",
            title: "실행 관리",
            status: "idle",
            afRun: "run-1"
        )
        let sideChatSession = ProjectSessionSummary(
            id: "s-side",
            projectId: "p-1",
            title: "곁가지",
            status: "idle",
            isSideChat: true
        )

        XCTAssertTrue(SessionPromoteGate.canPromote(scope: .standard, capabilities: caps, isDisconnected: false, session: everyday))
        XCTAssertNotNil(SessionPromoteGate.blockReasonKo(scope: .readonly, capabilities: caps, isDisconnected: false, session: everyday))
        XCTAssertNotNil(SessionPromoteGate.blockReasonKo(scope: .standard, capabilities: .unavailable, isDisconnected: false, session: everyday))
        XCTAssertNotNil(SessionPromoteGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: true, session: everyday))
        XCTAssertNotNil(SessionPromoteGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: false, session: projectSession))

        XCTAssertNil(SessionRestoreGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: false, session: projectSession))
        XCTAssertNotNil(SessionRestoreGate.blockReasonKo(scope: .readonly, capabilities: caps, isDisconnected: false, session: projectSession))
        XCTAssertNotNil(SessionRestoreGate.blockReasonKo(scope: .standard, capabilities: .unavailable, isDisconnected: false, session: projectSession))
        XCTAssertNotNil(SessionRestoreGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: true, session: projectSession))
        XCTAssertNotNil(SessionRestoreGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: false, session: runningSession))
        XCTAssertNotNil(SessionRestoreGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: false, session: readOnlySession))
        XCTAssertNotNil(SessionRestoreGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: false, session: afRunSession))
        XCTAssertNotNil(SessionRestoreGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: false, session: sideChatSession))
        XCTAssertNotNil(SessionRestoreGate.blockReasonKo(scope: .standard, capabilities: caps, isDisconnected: false, session: everyday))
        XCTAssertEqual(
            SessionPromoteGate.errorMessageKo(for: DomainError.serverRefused(code: "invalid_session_mode", message: "English raw error")),
            "일반·아이디어·문서 대화만 서버 노트나 PRD로 저장할 수 있어요."
        )
        XCTAssertEqual(
            SessionRestoreGate.errorMessageKo(for: DomainError.serverRefused(code: "checkpoint_not_found", message: "English raw error")),
            "선택한 체크포인트를 찾지 못했어요."
        )
        XCTAssertTrue(SessionRestoreRequest(index: 0).isValid)
        XCTAssertTrue(SessionRestoreRequest(turnId: "turn-1").isValid)
        XCTAssertFalse(SessionRestoreRequest(index: -1).isValid)
        XCTAssertEqual(
            SessionRestoreGate.successMessageKo(for: SessionRestoreOutcome(index: 0, restored: ["a.txt"], deleted: ["b.txt"])),
            "파일 2개를 되돌렸어요"
        )
    }

    func testSnapshotMapperExtractsUnlinkedEverydaySessionsForPromote() throws {
        let json = """
        {
          "projects": [{"id": "p-1", "path": "/tmp/p1", "name": "P1"}],
          "sessions": [
            {"id": "s-ev-live", "projectId": "", "title": "아이디어", "status": "idle", "role": "agent", "sessionMode": "ideation"},
            {"id": "s-ev-arch", "projectId": "", "title": "보관됨", "status": "idle", "role": "agent", "sessionMode": "doc", "archivedAt": "2026-12-27T00:00:00Z"},
            {"id": "s-proj", "projectId": "p-1", "title": "코딩", "status": "idle", "role": "agent"}
          ]
        }
        """
        let snapshot = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(json.utf8))
        let projects = DtoMapper.mapRegisteredProjects(snapshot)
        let everyday = DtoMapper.mapEverydaySessions(snapshot)
        XCTAssertEqual(projects.first?.sessions.map(\.id), ["s-proj"])
        XCTAssertEqual(everyday.map(\.id), ["s-ev-live"])
        XCTAssertTrue(
            SessionPromoteGate.canPromote(
                scope: .standard,
                capabilities: .allAvailable,
                isDisconnected: false,
                session: everyday.first
            )
        )
    }

    #if os(macOS)
    @MainActor
    func testIdleSessionHidesHoldButtonInQueueControls() throws {
        let idle = ProjectSessionSummary(id: "s-idle", projectId: "p-1", title: "유휴", status: "idle", provider: "codex")
        var state = ProjectSessionState(sessionId: "s-idle", projectName: "P", session: idle)
        state.queuedMessages = [QueuedSessionMessage(id: "q-1", sessionId: "s-idle", text: "남은 말")]
        let store = ProjectSessionStore(initialState: state, reducer: ProjectSessionReducer()) { _, _ in }
        let idleScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-idle",
                projectName: "P",
                initialTitle: "유휴",
                store: store,
                cachedSession: idle,
                sessionScope: .standard
            )
        )
        defer { idleScreen.close() }
        XCTAssertNotNil(idleScreen.element("session-queue-send-now"))
        XCTAssertNotNil(idleScreen.element("session-queue-cancel"))
        XCTAssertNil(idleScreen.element("session-queue-hold"))
        XCTAssertTrue(idleScreen.shows(SessionQueueSheet.idleHint))

        let active = ProjectSessionSummary(id: "s-run", projectId: "p-1", title: "실행", status: "running", provider: "codex")
        var activeState = ProjectSessionState(sessionId: "s-run", projectName: "P", session: active)
        activeState.queuedMessages = [QueuedSessionMessage(id: "q-2", sessionId: "s-run", text: "대기 말")]
        let activeStore = ProjectSessionStore(initialState: activeState, reducer: ProjectSessionReducer()) { _, _ in }
        let activeScreen = HostedScreen(
            ProjectSessionView(
                sessionId: "s-run",
                projectName: "P",
                initialTitle: "실행",
                store: activeStore,
                cachedSession: active,
                sessionScope: .standard
            )
        )
        defer { activeScreen.close() }
        XCTAssertNotNil(activeScreen.element("session-queue-hold"))
        XCTAssertTrue(activeScreen.shows(SessionQueueSheet.stopWarning))
    }
    #endif
}
