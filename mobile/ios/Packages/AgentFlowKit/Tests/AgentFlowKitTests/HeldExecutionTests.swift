@testable import AgentFlowData
import AgentFlowDomain
import XCTest

final class HeldExecutionTests: XCTestCase {
    func testOnlyCorrectedSenderIsActionableAndNoSecondDeliveryIsSent() throws {
        let payload = #"{"messageId":"m","roomId":"r","senderRole":"user","executionHold":{"reason":"sender_corrected","clientMessageId":"c"}}"#
        func decode(_ json: String) throws -> RoomMessage {
            let dto = try JSONDecoder().decode(RoomMessageDTO.self, from: Data(json.utf8))
            return SurfaceMapper.roomMessage(dto, fallbackRoomId: "r")
        }
        XCTAssertNil(try decode(payload.replacingOccurrences(of: "sender_corrected", with: "different")).heldClientMessageId)
        let message = try decode(payload)
        XCTAssertEqual(message.heldClientMessageId, "c")
        let reducer = RoomDetailReducer()
        let context = RoomDeliveryContext(roomId: "r", scope: "scope", slot: "slot")
        let room = RoomSummary(id: "r", name: "A", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 4, messages: [message])
        var state = RoomDetailState(roomId: "r", room: room)
        state.delivery = context
        let lookup = RoomDetailIntent.checkExecution(context, "c", resume: false)
        let resume = RoomDetailIntent.checkExecution(context, "c", resume: true)
        XCTAssertTrue(reducer.reduce(state: state, intent: resume).effects.isEmpty)
        let first = reducer.reduce(state: state, intent: lookup)
        guard case .requestExecution(context, "c", let firstId, nil) = first.effects.first else {
            return XCTFail("상태 확인 이외의 호출")
        }
        XCTAssertTrue(reducer.reduce(state: first.state, intent: lookup).effects.isEmpty)
        let interrupted = reducer.reduce(state: first.state, intent: .executionChecked(context, "c", firstId, .unknown))
        XCTAssertTrue(interrupted.effects.isEmpty)
        XCTAssertEqual(reducer.reduce(state: interrupted.state, intent: lookup).effects.count, 1)
        let answer = RoomDetailIntent.executionChecked(context, "c", firstId, .resumable("ticket"))
        let switched = reducer.reduce(state: first.state, intent: .open(roomId: "other")).state
        XCTAssertTrue(reducer.reduce(state: switched, intent: answer).state.heldExecutions.isEmpty)
        let ready = reducer.reduce(state: first.state, intent: answer)
        XCTAssertTrue(ready.effects.isEmpty)
        let second = reducer.reduce(state: ready.state, intent: resume)
        guard case .requestExecution(context, "c", let secondId, "ticket") = second.effects.first else {
            return XCTFail("재개 요청이 일치하지 않음")
        }
        XCTAssertTrue(reducer.reduce(state: second.state, intent: resume).effects.isEmpty)
        let accepted = reducer.reduce(state: second.state, intent: .executionChecked(context, "c", secondId, .accepted))
        XCTAssertEqual(accepted.effects, [.fetchRoom(roomId: "r")])
        state = accepted.state
        XCTAssertEqual(state.heldExecutions["c"], .accepted)
        XCTAssertTrue(reducer.reduce(state: state, intent: resume).effects.isEmpty)
        XCTAssertTrue(reducer.reduce(state: state, intent: lookup).effects.isEmpty)
    }
}
