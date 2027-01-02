@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

final class RoomOwnerCardsAndParityTests: XCTestCase {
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

    func testRealtimeDecodesHaltedBudgetEvent() {
        let frame = #"{"type":"room.halted_budget","payload":{"roomId":"room-1","chainId":"c1","reason":"토큰 예산 초과"}}"#
        let events = DeskRealtimeFrameParser.parseRoomEvents(from: Data(frame.utf8))
        XCTAssertEqual(
            events,
            [.roomHalted(roomId: "room-1", state: "HALTED_BUDGET", chainId: "c1", reason: "토큰 예산 초과")]
        )
    }
}
