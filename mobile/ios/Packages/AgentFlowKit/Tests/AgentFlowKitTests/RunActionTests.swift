@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AgentFlowAGUI
import XCTest

private actor HeldEvidenceRepository: EvidenceRepository {
    private let actions: [RunAction]
    private var held: CheckedContinuation<Void, Never>?

    init(actions: [RunAction]) { self.actions = actions }

    var isHolding: Bool { held != nil }

    func release() {
        held?.resume()
        held = nil
    }

    func fetchEvidence(
        project: String, run: String, state: CardState, title: String, pullRequests: [RunPullRequest]
    ) async throws -> RunEvidence {
        RunEvidence(
            runId: run, projectId: project, title: title, cardState: state,
            diffFiles: [], visualItems: [], pullRequest: nil, actions: actions
        )
    }

    func performAction(
        project: String, run: String, action: RunAction, answer: RunActionAnswer
    ) async throws -> ActionResult {
        await withCheckedContinuation { held = $0 }
        return ActionResult(exitCode: 0, stderr: "")
    }

    func fetchEvidenceImage(_ item: VisualEvidenceItem) async throws -> Data { Data() }
}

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

    private let approve = RunAction(index: 0, op: "approve", label: "승인", actionKey: "k-approve")

    private func write(at index: Int) -> RunAction {
        RunAction(index: index, op: "decide", label: "쓰기", actionKey: "k-write", takesText: true)
    }

    private func evidence(_ run: String = "r1", state: CardState = .needsYou, actions: [RunAction] = []) -> RunEvidence {
        RunEvidence(
            runId: run, projectId: "p1", title: "t", cardState: state,
            diffFiles: [], visualItems: [], pullRequest: nil, actions: actions
        )
    }

    private func card(_ run: String) -> BoardCard {
        BoardCard(
            id: "run:\(run)", title: "t", cardState: .needsYou, waitingKind: .human,
            origin: .afRun(project: "p1", run: run), characterSeed: run
        )
    }

    private func reduce(_ state: EvidenceState, _ intent: EvidenceIntent) -> ReduceResult<EvidenceState, EvidenceEffect> {
        EvidenceReducer().reduce(state: state, intent: intent)
    }

    private func sent(_ actions: [RunAction]) -> EvidenceState {
        let opened = reduce(EvidenceState(), .open(card("r1"))).state
        let shown = reduce(opened, .loaded(evidence(actions: actions), generation: opened.generation)).state
        return reduce(shown, .perform(actions[0])).state
    }

    private func read(_ state: EvidenceState, delaySeconds: Int = 0) -> [EvidenceEffect] {
        [.fetchEvidence(
            project: "p1", run: "r1", state: .needsYou, title: "t",
            generation: state.generation, delaySeconds: delaySeconds
        )]
    }

    func testTheRunIsReadAgainAfterAnAnswerAndAfterARefusal() {
        let sent = self.sent([approve])
        let done = reduce(sent, .performed(run: "r1", ActionResult(exitCode: 0, stderr: "")))
        XCTAssertEqual(done.effects, read(done.state))
        XCTAssertTrue(done.state.isLoading)
        XCTAssertNotNil(done.state.lastResult)
        let refused = reduce(sent, .performFailed(run: "r1", message: "작업 상태가 바뀌었어요", awaitsChange: false, isOutcomeUnknown: false))
        XCTAssertEqual(refused.effects, read(refused.state))
        let loaded = reduce(refused.state, .loaded(evidence(), generation: refused.state.generation))
        XCTAssertFalse(loaded.state.isLoading)
        XCTAssertEqual(loaded.state.actionError, "작업 상태가 바뀌었어요")
    }

    func testASentActionStaysOffUntilTheServerShowsTheChange() {
        let before = [approve, write(at: 1)]
        let answered = reduce(sent(before), .performed(run: "r1", ActionResult(exitCode: 0, stderr: ""))).state
        let early = reduce(answered, .loaded(evidence(actions: before), generation: answered.generation))
        XCTAssertEqual(early.state.attempt?.isWaiting, true)
        XCTAssertEqual(early.effects, read(early.state, delaySeconds: RunActionAttempt.secondsBetweenReads))
        XCTAssertTrue(reduce(early.state, .perform(before[1])).effects.isEmpty)

        let after = [write(at: 0)]
        let fresh = reduce(early.state, .loaded(evidence(actions: after), generation: early.state.generation))
        XCTAssertTrue(fresh.effects.isEmpty)
        XCTAssertEqual(fresh.state.attempt?.isWaiting, false)
        XCTAssertEqual(
            reduce(fresh.state, .perform(after[0])).effects,
            [.runAction(project: "p1", run: "r1", action: after[0])]
        )

        let moved = reduce(answered, .loaded(evidence(state: .working, actions: before), generation: answered.generation))
        XCTAssertEqual(moved.state.attempt?.isWaiting, false)
        XCTAssertEqual(moved.state.evidence?.cardState, .working)
    }

    func testAnUnchangedRunStopsReadingAndAPersonCanReadAgain() {
        var state = reduce(sent([approve]), .performed(run: "r1", ActionResult(exitCode: 0, stderr: ""))).state
        var reads = 1
        while state.isLoading {
            let intent: EvidenceIntent = reads % 2 == 0
                ? .loadFailed("끊김", generation: state.generation)
                : .loaded(evidence(actions: [approve]), generation: state.generation)
            let result = reduce(state, intent)
            state = result.state
            reads += result.effects.count
            XCTAssertLessThanOrEqual(reads, RunActionAttempt.confirmReads + 1)
        }
        XCTAssertEqual(reads, RunActionAttempt.confirmReads + 1)
        XCTAssertEqual(state.attempt?.phase, .unconfirmed)
        XCTAssertTrue(reduce(state, .perform(approve)).effects.isEmpty)

        let asked = reduce(state, .reread)
        XCTAssertEqual(asked.effects, read(asked.state))
        XCTAssertTrue(reduce(asked.state, .reread).effects.isEmpty)
        let failed = reduce(asked.state, .loadFailed("끊김", generation: asked.state.generation)).state
        XCTAssertEqual(failed.attempt?.phase, .unconfirmed)
        let again = reduce(failed, .reread).state
        let shown = reduce(again, .loaded(evidence(actions: [approve]), generation: again.generation)).state
        XCTAssertFalse(reduce(shown, .perform(approve)).effects.isEmpty)
    }

    func testAnUnknownOutcomeWaitsWhileARefusalOpensTheButtons() {
        let sent = self.sent([approve])
        for unknown in [
            EvidenceIntent.performFailed(run: "r1", message: "HTTP 504", awaitsChange: true, isOutcomeUnknown: true),
            .performed(run: "r1", ActionResult(exitCode: 75, stderr: "")),
            .performed(run: "r1", ActionResult(exitCode: 4, stderr: ""))
        ] {
            XCTAssertEqual(reduce(sent, unknown).state.attempt?.isWaiting, true)
        }
        for refusal in [
            EvidenceIntent.performFailed(run: "r1", message: "거절", awaitsChange: false, isOutcomeUnknown: false),
            .performed(run: "r1", ActionResult(exitCode: 3, stderr: ""))
        ] {
            XCTAssertEqual(reduce(sent, refusal).state.attempt?.isWaiting, false)
        }
        XCTAssertTrue(RunActionGate.awaitsChange(after: DomainError.networkFailure("HTTP 504")))
        XCTAssertTrue(RunActionGate.isOutcomeUnknown(after: DomainError.networkFailure("HTTP 504")))
        XCTAssertTrue(RunActionGate.awaitsChange(after: DomainError.serverRefused(code: "action_unavailable", message: "")))
        XCTAssertFalse(RunActionGate.isOutcomeUnknown(after: DomainError.serverRefused(code: "action_unavailable", message: "")))
        XCTAssertFalse(RunActionGate.awaitsChange(after: DomainError.noActiveProfile))
        XCTAssertFalse(RunActionGate.isOutcomeUnknown(after: DomainError.noActiveProfile))
        XCTAssertFalse(RunActionGate.awaitsChange(after: DomainError.serverRefused(code: "owner_approval_required", message: "")))
        XCTAssertFalse(RunActionGate.isOutcomeUnknown(after: DomainError.serverRefused(code: "owner_approval_required", message: "")))
        XCTAssertFalse(RunActionGate.awaitsChange(after: DomainError.unauthorized))
        XCTAssertFalse(RunActionGate.isOutcomeUnknown(after: DomainError.unauthorized))
    }

    func testLateAnswersOfOneRunDoNotTouchTheRunOnTheScreen() {
        let sent = self.sent([approve])
        let other = reduce(sent, .open(card("r2"))).state
        XCTAssertNil(other.attempt)
        for late in [
            EvidenceIntent.loaded(evidence(actions: [approve]), generation: sent.generation),
            .loaded(evidence(actions: [approve]), generation: other.generation),
            .loadFailed("끊김", generation: sent.generation)
        ] {
            let result = reduce(other, late)
            XCTAssertEqual(result.state, other)
            XCTAssertTrue(result.effects.isEmpty)
        }
        for late in [
            EvidenceIntent.performed(run: "r1", ActionResult(exitCode: 0, stderr: "x")),
            .performFailed(run: "r1", message: "HTTP 504", awaitsChange: true, isOutcomeUnknown: true)
        ] {
            let result = reduce(other, late)
            XCTAssertTrue(result.effects.isEmpty)
            XCTAssertNil(result.state.lastResult)
            XCTAssertNil(result.state.actionError)
            XCTAssertEqual(result.state.isLoading, other.isLoading)

            let back = reduce(result.state, .open(card("r1"))).state
            XCTAssertEqual(back.attempt?.isWaiting, true)
            let stale = reduce(back, .loaded(evidence(actions: [approve]), generation: back.generation))
            XCTAssertEqual(stale.effects.count, 1)
            XCTAssertTrue(reduce(stale.state, .perform(approve)).effects.isEmpty)
        }
        let returned = reduce(other, .open(card("r1"))).state
        XCTAssertEqual(returned.attempt?.phase, .sending)
        XCTAssertEqual(
            reduce(returned, .performed(run: "r2", ActionResult(exitCode: 0, stderr: ""))).state, returned
        )
    }

    @MainActor
    func testTheStoreKeepsALateAnswerOffTheOtherRun() async throws {
        let repository = HeldEvidenceRepository(actions: [approve])
        let store = makeEvidenceStore(repository: repository) { [] }
        store.send(.open(card("r1")))
        try await waitUntil { store.state.evidence?.runId == "r1" }
        store.send(.perform(approve))
        try await waitUntil { await repository.isHolding }
        store.send(.open(card("r2")))
        try await waitUntil { store.state.evidence?.runId == "r2" }
        await repository.release()
        try await waitUntil { store.state.attempts["r1"]?.phase != .sending }
        XCTAssertEqual(store.state.evidence?.runId, "r2")
        XCTAssertNil(store.state.lastResult)
        XCTAssertFalse(store.state.isLoading)
        XCTAssertEqual(store.state.attempts["r1"]?.isWaiting, true)
    }

    @MainActor
    private func waitUntil(_ condition: @MainActor () async -> Bool) async throws {
        for _ in 0..<500 {
            if await condition() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("condition never became true")
        throw CancellationError()
    }

    func testTheNextApprovalWithTheSameIdIsNotTakenAsTheOneAlreadySent() throws {
        func approval(_ key: String) throws -> ApprovalRequest {
            DtoMapper.mapInboxApproval(try JSONDecoder().decode(InboxItemDTO.self, from: Data("""
            {"id":"af:p1:c1:approval:0","kind":"approval","status":"open","title":"승인","requestId":"q1","createdAt":1000,
             "resolution":{"af":{"op":"act","body":{"project":"p1","run":"r1","op":"approve","index":0,"action_key":"\(key)"}}}}
            """.utf8)))
        }
        let reducer = InboxReducer()
        func loaded(_ state: InboxState, _ item: ApprovalRequest) -> InboxState {
            let loading = reducer.reduce(state: state, intent: .load).state
            return reducer.reduce(state: loading, intent: .loaded([item], generation: loading.loadGeneration)).state
        }
        let first = try approval("tok-1")
        let second = try approval("tok-2")
        XCTAssertEqual(first.id, second.id)
        let pending = reducer.reduce(state: loaded(InboxState(), first), intent: .decide(approvalId: first.id, decision: .approve)).state
        let answer = InboxIntent.decisionSubmitted(
            ApprovalOutcome(approvalId: first.id, decision: .approve, acceptedByServer: true, message: "접수했습니다."),
            key: ApprovalDraftKey(approval: first), connection: pending.connectionGeneration, attempt: pending.decisionAttempt
        )
        let accepted = reducer.reduce(state: pending, intent: answer).state
        let stale = loaded(accepted, first)
        XCTAssertEqual(stale.acceptedMessages[first.id], "접수했습니다.")
        XCTAssertTrue(reducer.reduce(state: stale, intent: .decide(approvalId: first.id, decision: .approve)).effects.isEmpty)

        for next in [loaded(stale, second), reducer.reduce(state: loaded(pending, second), intent: answer).state] {
            XCTAssertNil(next.acceptedMessages[second.id])
            guard case .executeDecision(let approval, _, _, _, _)? = reducer.reduce(
                state: next, intent: .decide(approvalId: second.id, decision: .approve)
            ).effects.first else { return XCTFail("the next approval is blocked") }
            XCTAssertEqual(approval.runAction?.action.actionKey, "tok-2")
        }
    }

    func testARefusalIsKeptApartFromLoadingErrorsAndAReadonlyDeviceIsTold() {
        let choice = RunActionChoice(label: "안전하게", choiceKey: "k1")
        let action = RunAction(index: 1, op: "decide", label: "고르기", actionKey: "k", choices: [choice])
        let answer = RunActionAnswer(choice: choice)
        let sent = EvidenceReducer().reduce(state: EvidenceState(evidence: evidence()), intent: .perform(action, answer: answer))
        XCTAssertEqual(sent.effects, [.runAction(project: "p1", run: "r1", action: action, answer: answer)])
        let failed = EvidenceReducer().reduce(state: sent.state, intent: .performFailed(run: "r1", message: "작업 상태가 바뀌었어요", awaitsChange: false, isOutcomeUnknown: false))
        XCTAssertEqual(failed.state.actionError, "작업 상태가 바뀌었어요")
        XCTAssertNil(failed.state.errorMessage)
        XCTAssertEqual(failed.state.attempt?.isWaiting, false)

        XCTAssertNil(RunActionGate.blockedReason(scope: .standard))
        XCTAssertNotNil(RunActionGate.blockedReason(scope: .readonly))
        XCTAssertEqual(RunActionGate.blockedReason(scope: nil), "연결된 컴퓨터가 없어 지금은 실행할 수 없어요. 다시 연결해 주세요.")
    }

    func testSettledEvidenceClearsStaleErrorAndExit75StaysUnknown() {
        let sending = sent([approve])
        XCTAssertEqual(sending.attempt?.isOutcomeUnknown, false)

        let unknownFailed = reduce(sending, .performFailed(run: "r1", message: "서버에서 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요.", awaitsChange: true, isOutcomeUnknown: true)).state
        XCTAssertEqual(unknownFailed.attempt?.isOutcomeUnknown, true)

        let settledUnknown = reduce(unknownFailed, .loaded(evidence(state: .idle, actions: []), generation: unknownFailed.generation)).state
        XCTAssertEqual(settledUnknown.attempt?.phase, .finished)
        XCTAssertNil(settledUnknown.actionError)
        XCTAssertEqual(settledUnknown.attempt?.isOutcomeUnknown, false)

        let unavailable = reduce(sending, .performFailed(run: "r1", message: "지금은 이 조치를 실행할 수 없어요.", awaitsChange: true, isOutcomeUnknown: false)).state
        XCTAssertEqual(unavailable.attempt?.isOutcomeUnknown, false)
        XCTAssertEqual(unavailable.attempt?.isWaiting, true)

        let settledUnavailable = reduce(unavailable, .loaded(evidence(state: .idle, actions: []), generation: unavailable.generation)).state
        XCTAssertEqual(settledUnavailable.attempt?.phase, .finished)
        XCTAssertEqual(settledUnavailable.actionError, "지금은 이 조치를 실행할 수 없어요.")

        let exit75 = reduce(sending, .performed(run: "r1", ActionResult(exitCode: 75, stderr: ""))).state
        XCTAssertEqual(exit75.attempt?.result?.afExit, .remoteUnreachable)
        XCTAssertEqual(exit75.attempt?.isOutcomeUnknown, true)
    }

    func testStaleGenerationForSameRunDoesNotOverwriteNewerEvidence() {
        let opened = reduce(EvidenceState(), .open(card("r1"))).state
        let firstGen = opened.generation
        let firstShown = reduce(opened, .loaded(evidence("r1", actions: [approve]), generation: firstGen)).state
        let reread = reduce(firstShown, .reread).state
        let secondGen = reread.generation
        XCTAssertGreaterThan(secondGen, firstGen)

        let newer = evidence("r1", state: .working, actions: [write(at: 0)])
        let updated = reduce(reread, .loaded(newer, generation: secondGen)).state
        let stale = reduce(updated, .loaded(evidence("r1", state: .needsYou, actions: [approve]), generation: firstGen)).state
        XCTAssertEqual(stale.evidence, newer)
        XCTAssertEqual(stale.generation, secondGen)
    }

    func testResetForConnectionChangeIncrementsGenerationMonotonically() {
        let opened = reduce(EvidenceState(), .open(card("r1"))).state
        let oldGen = opened.generation
        XCTAssertGreaterThan(oldGen, 0)

        let reset = reduce(opened, .resetForConnectionChange).state
        XCTAssertGreaterThan(reset.generation, oldGen)

        let stale = reduce(reset, .loaded(evidence(actions: [approve]), generation: oldGen)).state
        XCTAssertNil(stale.evidence)
        XCTAssertEqual(stale.generation, reset.generation)
    }
}
