@testable import AgentFlowData
@testable import AgentFlowDomain
import AgentFlowAGUI
import XCTest

final class RunActionTests: XCTestCase {
    private func object(_ raw: String) throws -> [String: JsonValue] {
        try JSONDecoder().decode([String: JsonValue].self, from: Data(raw.utf8))
    }

    private func key(_ raw: String) throws -> String? { RunActionMapper.actionKey(try object(raw)) }

    func testTheKeyIsTheServersIdentityOfTheAction() throws {
        XCTAssertEqual(
            try key(#"{"op":"approve","label":"승인","approval_id":"tok-1","argv":["continue","--run","r1","--approve","tok-1"]}"#),
            #"["approve","tok-1",null,null,null,["continue","--run","r1","--approve","tok-1"]]"#
        )
        XCTAssertEqual(
            try key(#"{"op":"spec_approve","token":"t","rev":3,"argv":["spec","approve","--worktree","/작업/a \"b\"\\c"]}"#),
            #"["spec_approve",null,"t",3,null,["spec","approve","--worktree","/작업/a \"b\"\\c"]]"#
        )
        XCTAssertEqual(try key(#"{"op":"decide","decision":"d1","choices":[]}"#), #"["decide",null,null,null,"d1",null]"#)
        XCTAssertEqual(
            try key(#"{"op":"decide","decision":"d1","input":"text","argv":["decision","answer","--worktree","w","--run","r1","--id","d1","--text-stdin"]}"#),
            #"["decide",null,null,null,"d1",["decision","answer","--worktree","w","--run","r1","--id","d1","--text-stdin"],"text"]"#
        )
    }

    func testActionsTheServerWouldRefuseHaveNoKey() throws {
        for raw in [
            #"{"op":"merge","argv":["merge"]}"#,
            #"{"op":"approve"}"#,
            #"{"op":"approve","argv":[]}"#,
            #"{"op":"approve","argv":["continue",""]}"#,
            #"{"op":"approve","argv":["continue"],"approval_id":7}"#,
            #"{"op":"approve","argv":["continue"],"rev":"3"}"#,
            #"{"op":"decide"}"#,
            #"{"op":"decide","decision":""}"#,
            #"{"op":"decide","decision":"d1","input":"file"}"#,
            #"{"op":"decide","decision":"d1","input":"text","argv":["decision","answer"]}"#,
            #"{"op":"approve","input":"text","argv":["continue"]}"#
        ] {
            XCTAssertNil(try key(raw), raw)
        }
    }

    func testTheIndexStaysTheServersPositionAndChoicesCarryTheirKeys() throws {
        let actions = RunActionMapper.map([
            try object(#"{"op":"merge","argv":["merge"]}"#),
            try object(#"{"op":"decide","label":"고르기","decision":"d1","question":"어느 쪽?","choices":[{"label":"안전하게","argv":["decision","answer"]},{"label":"빠르게","value":"fast","argv":["decision","answer"]},{"label":"","argv":["x"]},{"label":"argv 없음"}]}"#)
        ])
        XCTAssertEqual(actions.map(\.index), [0, 1])
        XCTAssertNil(actions[0].actionKey)
        XCTAssertFalse(actions[0].isSendable)
        XCTAssertFalse(RunAction(index: 0, op: "decide", label: "고르기", actionKey: "k").isSendable)
        let decide = try XCTUnwrap(actions.last)
        XCTAssertTrue(decide.isSendable)
        XCTAssertEqual(decide.index, 1)
        XCTAssertEqual(decide.question, "어느 쪽?")
        XCTAssertEqual(decide.choices, [
            RunActionChoice(label: "안전하게", choiceKey: #"["안전하게",null,["decision","answer"]]"#),
            RunActionChoice(label: "빠르게", choiceKey: #"["빠르게","fast",["decision","answer"]]"#)
        ])
        XCTAssertFalse(decide.takesText)
    }

    func testAnInboxApprovalOfARunCarriesTheServersOwnRequestBody() throws {
        let item = try JSONDecoder().decode(InboxItemDTO.self, from: Data(#"""
        {"id":"af:p1:c1:approval:0","kind":"approval","status":"open","title":"승인","createdAt":1000,
         "resolution":{"af":{"op":"act","endpoint":"/api/af/act","body":{"project":"p1","run":"r1","op":"approve","index":0,"action_key":"k"},"action":{"op":"approve","label":"병합 승인"}}}}
        """#.utf8))
        XCTAssertEqual(
            DtoMapper.mapInboxApproval(item).runAction,
            RunActionTarget(project: "p1", run: "r1", action: RunAction(index: 0, op: "approve", label: "병합 승인", actionKey: "k"))
        )
        let plain = try JSONDecoder().decode(InboxItemDTO.self, from: Data(#"{"id":"i","kind":"approval","status":"open","title":"t"}"#.utf8))
        XCTAssertNil(DtoMapper.mapInboxApproval(plain).runAction)
        XCTAssertFalse(DtoMapper.mapInboxApproval(plain).needsRunScreen)
        XCTAssertTrue(DtoMapper.mapInboxApproval(plain).isExpired(at: .distantFuture))
    }

    func testARunThatWaitedLongerThanAnHourCanStillBeApproved() async throws {
        let item = try JSONDecoder().decode(InboxItemDTO.self, from: Data(#"""
        {"id":"af:p1:c1:approval:0","kind":"approval","status":"open","title":"승인","createdAt":"1970-01-01T00:00:00Z",
         "resolution":{"af":{"op":"act","body":{"project":"p1","run":"r1","op":"approve","index":0,"action_key":"k"}}}}
        """#.utf8))
        let approval = DtoMapper.mapInboxApproval(item)
        XCTAssertFalse(approval.isExpired(at: Date()))
        XCTAssertFalse(approval.needsRunScreen)
    }

    func testARunApprovalWithoutARequestBodyIsSentToTheRunScreen() throws {
        let item = try JSONDecoder().decode(InboxItemDTO.self, from: Data(#"""
        {"id":"af:p1:c1:approval","kind":"approval","status":"open","title":"승인","resolution":{"af":{"op":"act","body":null,"run":"r1"}}}
        """#.utf8))
        let approval = DtoMapper.mapInboxApproval(item)
        XCTAssertNil(approval.runAction)
        XCTAssertTrue(approval.needsRunScreen)
    }

    func testTheRunIsReadAgainAfterAnAnswerAndAfterARefusal() {
        let evidence = RunEvidence(
            runId: "r1", projectId: "p1", title: "t", cardState: .needsYou,
            diffFiles: [], visualItems: [], pullRequest: nil, actions: []
        )
        let read = EvidenceEffect.fetchEvidence(project: "p1", run: "r1", state: .needsYou, title: "t")
        let sent = EvidenceState(evidence: evidence, pendingActionIndex: 0)
        let done = EvidenceReducer().reduce(state: sent, intent: .performed(ActionResult(exitCode: 0, stderr: "")))
        XCTAssertEqual(done.effects, [read])
        XCTAssertTrue(done.state.isLoading)
        XCTAssertNotNil(done.state.lastResult)
        let refused = EvidenceReducer().reduce(state: sent, intent: .performFailed("작업 상태가 바뀌었어요"))
        XCTAssertEqual(refused.effects, [read])
        let loaded = EvidenceReducer().reduce(state: refused.state, intent: .loaded(evidence))
        XCTAssertFalse(loaded.state.isLoading)
        XCTAssertEqual(loaded.state.actionError, "작업 상태가 바뀌었어요")
    }

    func testARefusalIsKeptApartFromLoadingErrorsAndAReadonlyDeviceIsTold() {
        let evidence = RunEvidence(
            runId: "r1", projectId: "p1", title: "t", cardState: .needsYou,
            diffFiles: [], visualItems: [], pullRequest: nil, actions: []
        )
        let choice = RunActionChoice(label: "안전하게", choiceKey: "k1")
        let action = RunAction(index: 1, op: "decide", label: "고르기", actionKey: "k", choices: [choice])
        let answer = RunActionAnswer(choice: choice)
        let sent = EvidenceReducer().reduce(state: EvidenceState(evidence: evidence), intent: .perform(action, answer: answer))
        XCTAssertEqual(sent.effects, [.runAction(project: "p1", run: "r1", action: action, answer: answer)])
        let failed = EvidenceReducer().reduce(state: sent.state, intent: .performFailed("작업 상태가 바뀌었어요"))
        XCTAssertEqual(failed.state.actionError, "작업 상태가 바뀌었어요")
        XCTAssertNil(failed.state.errorMessage)
        XCTAssertNil(failed.state.pendingActionIndex)

        XCTAssertNil(RunActionGate.blockedReason(scope: .standard))
        XCTAssertNotNil(RunActionGate.blockedReason(scope: .readonly))
        XCTAssertEqual(RunActionGate.blockedReason(scope: nil), "연결된 컴퓨터가 없어 지금은 실행할 수 없어요. 다시 연결해 주세요.")
    }
}
