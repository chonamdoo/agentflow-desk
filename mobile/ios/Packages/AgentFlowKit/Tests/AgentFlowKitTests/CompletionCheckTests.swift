import AgentFlowDesignSystem
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

final class CompletionCheckTests: XCTestCase {
    private func row(_ position: Int, _ turnId: String, _ item: String, sessionId: String = "s-1") -> String {
        """
        {"sessionId":"\(sessionId)","threadId":"th-1","turnId":"\(turnId)","position":\(position),"item":\(item),
         "createdAt":"2026-12-22T04:00:00.000Z","updatedAt":"2026-12-22T04:00:00.000Z"}
        """
    }

    private func userMessage(_ id: String, _ text: String, origin: String? = nil) -> String {
        let mark = origin.map { #","origin":"\#($0)""# } ?? ""
        return """
        {"id":"\(id)","kind":"user_message","status":"completed","clientMessageId":"c-\(id)",
         "input":{"text":"\(text)","attachments":[]\(mark)}}
        """
    }

    private func answer(_ id: String, _ text: String) -> String {
        #"{"id":"\#(id)","kind":"assistant_message","status":"completed","text":"\#(text)"}"#
    }

    private func turn(_ id: String, _ kind: String?) -> String {
        let value = kind.map { "\"\($0)\"" } ?? "null"
        return """
        {"sessionId":"s-1","id":"\(id)","threadId":"th-1","status":"completed","startedAt":"2026-12-22T04:00:00.000Z",
         "completedAt":null,"error":null,"forkPoint":null,"kind":\(value)}
        """
    }

    private func check(
        _ state: String,
        status: String? = nil,
        reason: String? = nil,
        returned: Int = 1,
        autoTurnIds: String = #"["t-2"]"#,
        chainId: String = "cc_1",
        itemId: String? = nil
    ) -> String {
        func quoted(_ value: String?) -> String { value.map { "\"\($0)\"" } ?? "null" }
        return """
        {"id":"\(itemId ?? chainId)","kind":"completion_check","chainId":"\(chainId)","sessionId":"s-1","projectId":"proj-1","originTurnId":"t-1",
         "state":"\(state)","status":\(quoted(status)),"reason":\(quoted(reason)),"stoppedBy":null,"stopDetail":null,
         "returnedCount":\(returned),"maxReturns":3,"commandsHash":"aaaa",
         "failures":[{"index":0,"command":"pnpm test","exitCode":1,"timedOut":false,"logTailBytes":8192},
                     {"index":1,"command":"sleep 900","exitCode":null,"timedOut":true,"logTailBytes":0}],
         "autoTurnIds":\(autoTurnIds),"updatedAt":"2026-12-22T04:00:00Z"}
        """
    }

    private func detail(_ items: [String], turns: [String] = [], provider: String = "local-llm") throws -> ProjectSessionDetail {
        let body = """
        {"session":{"id":"s-1","projectId":"proj-1","title":"대화","status":"idle","provider":"\(provider)"},
         "threads":[],"turns":[\(turns.joined(separator: ","))],"items":[\(items.joined(separator: ","))],"queuedMessages":[]}
        """
        let dto = try SessionDetailResponseDTO.isolatingGenuiBlocks(in: Data(body.utf8)) {
            try JSONDecoder().decode(SessionDetailResponseDTO.self, from: $0)
        }
        return DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-1")
    }

    private func conversation(_ check: String) throws -> ProjectSessionDetail {
        try detail([
            row(1, "t-1", userMessage("u-1", "고쳐 줘")),
            row(2, "t-1", answer("a-1", "고쳤어요")),
            row(3, "t-1", check),
            row(4, "t-2", userMessage("u-2", "자동으로 보낸 실패 로그", origin: "completion_check")),
            row(5, "t-2", answer("a-2", "다시 고쳤어요"))
        ])
    }

    func testAStoredCheckIsReadApartFromTheMessages() throws {
        let loaded = try conversation(check("retry_running"))
        XCTAssertEqual(loaded.messages.map(\.id), ["u-1", "a-1", "a-2"])
        let check = try XCTUnwrap(loaded.completionChecks.first)
        XCTAssertEqual(loaded.completionChecks.count, 1)
        XCTAssertEqual(check.id, "cc_1")
        XCTAssertEqual(check.state, "retry_running")
        XCTAssertNil(check.status)
        XCTAssertNil(check.reason)
        XCTAssertEqual(check.returnedCount, 1)
        XCTAssertEqual(check.maxReturns, 3)
        XCTAssertEqual(check.autoTurnIds, ["t-2"])
        XCTAssertEqual(check.afterMessageId, "a-1")
        XCTAssertEqual(check.failures, [
            CompletionCheckFailure(command: "pnpm test", exitCode: 1),
            CompletionCheckFailure(command: "sleep 900", timedOut: true)
        ])
    }

    func testEveryProviderReadsTheSameCheckAndHidesTheSameAutomaticMessage() throws {
        for provider in ["claude", "codex", "agy", "local-llm"] {
            let loaded = try detail([
                row(1, "t-1", userMessage("u-1", "고쳐 줘")),
                row(2, "t-1", check("retry_running")),
                row(3, "t-2", userMessage("u-2", "실패 로그", origin: "completion_check"))
            ], provider: provider)
            XCTAssertEqual(loaded.session.provider, provider, provider)
            XCTAssertEqual(loaded.messages.map(\.id), ["u-1"], provider)
            XCTAssertEqual(loaded.completionChecks.map(\.state), ["retry_running"], provider)
            XCTAssertEqual(loaded.automaticReturns.map(\.id), ["u-2"], provider)
            XCTAssertEqual(loaded.automaticReturns.map(\.number), [1], provider)
        }
    }

    func testAnAutomaticMessageIsRecognizedByEachServerMarkAlone() throws {
        let plain = userMessage("u-2", "실패 로그")
        let byOrigin = try detail([row(1, "t-2", userMessage("u-2", "실패 로그", origin: "completion_check"))])
        let byTurnKind = try detail([row(1, "t-2", plain)], turns: [turn("t-2", "completion_check")])
        let byAutoTurn = try detail([row(1, "t-2", plain), row(2, "t-1", check("retry_running"))])
        XCTAssertTrue(byOrigin.messages.isEmpty)
        XCTAssertTrue(byTurnKind.messages.isEmpty)
        XCTAssertTrue(byAutoTurn.messages.isEmpty)
        for loaded in [byOrigin, byTurnKind, byAutoTurn] {
            XCTAssertEqual(loaded.automaticReturns.map(\.id), ["u-2"])
        }
        XCTAssertNil(byOrigin.automaticReturns[0].number)
        XCTAssertNil(byTurnKind.automaticReturns[0].number)
        XCTAssertEqual(byAutoTurn.automaticReturns[0].number, 1)
    }

    func testAutomaticMessagesAreCountedInTheOrderTheServerGave() throws {
        let sent = "completion_check"
        let loaded = try detail([
            row(1, "t-1", userMessage("u-1", "고쳐 줘")),
            row(2, "t-1", check("retry_running", returned: 2, autoTurnIds: #"["t-2","t-3"]"#)),
            row(3, "t-2", userMessage("u-2", "실패 로그", origin: sent)),
            row(4, "t-2", answer("a-2", "다시 고쳤어요")),
            row(5, "t-3", userMessage("u-3", "실패 로그", origin: sent)),
            row(6, "t-9", userMessage("u-9", "실패 로그", origin: sent))
        ])
        XCTAssertEqual(loaded.automaticReturns, [
            AutomaticReturn(id: "u-2", number: 1, afterMessageId: "u-1"),
            AutomaticReturn(id: "u-3", number: 2, afterMessageId: "a-2"),
            AutomaticReturn(id: "u-9", afterMessageId: "a-2")
        ])
        XCTAssertEqual(loaded.automaticReturns.map(\.words), [
            "검사 결과를 봇에게 저절로 돌려줬어요 · 1번째",
            "검사 결과를 봇에게 저절로 돌려줬어요 · 2번째",
            "검사 결과를 봇에게 저절로 돌려줬어요"
        ])
    }

    func testAPersonsMessageIsNeverHiddenByItsWords() throws {
        let loaded = try detail(
            [
                row(1, "t-1", userMessage("u-1", "completion_check 실패 로그")),
                row(2, "t-3", userMessage("u-3", "실패 로그", origin: "phone")),
                row(3, "t-1", check("check_running", returned: 0, autoTurnIds: "[]"))
            ],
            turns: [turn("t-1", nil), turn("t-3", "work")]
        )
        XCTAssertEqual(loaded.messages.map(\.id), ["u-1", "u-3"])
        XCTAssertTrue(loaded.automaticReturns.isEmpty)
    }

    func testTheSameIdReplacesTheEarlierValueAndMissingFieldsAreSafe() throws {
        let replaced = try detail([row(1, "t-1", check("check_running")), row(2, "t-1", check("retry_running"))])
        XCTAssertEqual(replaced.completionChecks.map(\.state), ["retry_running"])
        XCTAssertNil(replaced.completionChecks.first?.afterMessageId)

        let bare = try detail([
            row(1, "t-1", userMessage("u-1", "안녕")),
            row(2, "t-1", #"{"id":"cc_2","kind":"completion_check","failures":[{}, 3],"autoTurnIds":null}"#)
        ])
        XCTAssertEqual(bare.messages.map(\.id), ["u-1"])
        XCTAssertEqual(bare.completionChecks, [CompletionCheck(id: "cc_2", afterMessageId: "u-1")])
    }

    func testTheSameChainIdReplacesTheEarlierValueUnderAnotherItemId() throws {
        let loaded = try detail([
            row(1, "t-1", check("retry_running", itemId: "item-1")),
            row(2, "t-1", check("reported", status: "passed", itemId: "item-2"))
        ])
        XCTAssertEqual(loaded.completionChecks.map(\.id), ["cc_1"])
        XCTAssertEqual(loaded.completionChecks.map(\.state), ["reported"])
    }

    func testAnotherConversationsResultIsNotShownAndNeitherHidesNorNumbersAMessage() throws {
        let other = check("retry_running", autoTurnIds: #"["t-3","t-2"]"#, chainId: "cc_9")
        let loaded = try detail([
            row(1, "t-1", userMessage("u-1", "고쳐 줘")),
            row(2, "t-1", check("retry_running")),
            row(3, "t-2", userMessage("u-2", "실패 로그", origin: "completion_check")),
            row(4, "t-3", userMessage("u-3", "이어서 해 줘")),
            row(5, "t-9", other, sessionId: "s-9"),
            row(6, "t-9", userMessage("u-9", "다른 대화의 로그", origin: "completion_check"), sessionId: "s-9")
        ])
        XCTAssertEqual(loaded.completionChecks.map(\.id), ["cc_1"])
        XCTAssertEqual(loaded.messages.map(\.id), ["u-1", "u-3"])
        XCTAssertEqual(loaded.automaticReturns, [AutomaticReturn(id: "u-2", number: 1, afterMessageId: "u-1")])
    }

    func testOnlyAnAvailableCapabilityOpensTheResults() throws {
        func isOpen(_ capabilities: String) throws -> Bool {
            let dto = try JSONDecoder().decode(SnapshotResponseDTO.CapabilitiesEnvelopeDTO.self, from: Data(capabilities.utf8))
            return DtoMapper.mapPhaseBCapabilities(dto).supportsCompletionChecks
        }
        XCTAssertTrue(try isOpen(#"{"schema":1,"items":{"sessions.completion_checks":{"state":"available"}}}"#))
        XCTAssertFalse(try isOpen(#"{"schema":1,"items":{"sessions.completion_checks":{"state":"unavailable","reason":"disabled"}}}"#))
        XCTAssertFalse(try isOpen(#"{"schema":1,"items":{}}"#))
        XCTAssertFalse(try isOpen(#"{"schema":2,"items":{"sessions.completion_checks":{"state":"available"}}}"#))
        XCTAssertFalse(DtoMapper.mapPhaseBCapabilities(nil).supportsCompletionChecks)
    }

    func testStartedAndCompletedChecksAskForTheConversationAgain() {
        func events(_ type: String, _ kind: String, session: String = "s-1") -> [DeskSessionEvent] {
            let frame = """
            {"type":"events","events":[{"seq":7,"type":"\(type)","payload":{"type":"\(type)","sessionId":"\(session)",
              "threadId":"th-1","turnId":"t-1","item":{"id":"cc_1","kind":"\(kind)","state":"check_running","status":null}}}]}
            """
            return DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: "s-1")
        }
        XCTAssertEqual(events("agent.item.started", "completion_check"), [.changed(sessionId: "s-1")])
        XCTAssertEqual(events("agent.item.completed", "completion_check"), [.changed(sessionId: "s-1")])
        XCTAssertEqual(events("agent.item.started", "completion_check", session: "s-2"), [])
        XCTAssertEqual(events("agent.item.started", "something_new"), [])
    }

    func testOneResultChangesInPlaceAndIsStillThereAfterReopening() throws {
        let reducer = ProjectSessionReducer()
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s-1", projectName: "프로젝트", cachedSession: nil)
        ).state
        let steps = [
            check("check_running", returned: 0, autoTurnIds: "[]"),
            check("retry_running"),
            check("reported", status: "failed", reason: "no_progress")
        ]
        for (index, step) in steps.enumerated() {
            if index > 0 { state = reducer.reduce(state: state, intent: .realtimeResync).state }
            state = reducer.reduce(
                state: state,
                intent: .loaded(try conversation(step), generation: state.loadGeneration)
            ).state
            XCTAssertEqual(state.completionChecks.map(\.id), ["cc_1"])
        }
        XCTAssertEqual(state.completionChecks.map(\.status), ["failed"])
        XCTAssertEqual(state.messages.map(\.id), ["u-1", "a-1", "a-2"])
        XCTAssertEqual(state.automaticReturns, [AutomaticReturn(id: "u-2", number: 1, afterMessageId: "a-1")])

        let other = reducer.reduce(
            state: state,
            intent: .open(sessionId: "s-2", projectName: "프로젝트", cachedSession: nil)
        ).state
        XCTAssertTrue(other.completionChecks.isEmpty)
        XCTAssertTrue(other.automaticReturns.isEmpty)
        let back = reducer.reduce(
            state: other,
            intent: .open(sessionId: "s-1", projectName: "프로젝트", cachedSession: nil)
        ).state
        let reopened = reducer.reduce(
            state: back,
            intent: .loaded(try conversation(steps[2]), generation: back.loadGeneration)
        ).state
        XCTAssertEqual(reopened.completionChecks, state.completionChecks)
        XCTAssertEqual(reopened.automaticReturns, state.automaticReturns)
    }

    private func liveEvents(origin: String, afterTurnEnds: Bool = false) -> [DeskSessionEvent] {
        let ended = """
        {"seq":7,"type":"agent.turn.completed","payload":{"type":"turn.completed","sessionId":"s-1","turnId":"t-1"}},
        """
        let frame = """
        {"type":"events","events":[\(afterTurnEnds ? ended : "")
         {"seq":8,"type":"agent.item.completed","payload":{"type":"item.completed","sessionId":"s-1","threadId":"th-1",
          "turnId":"t-2","item":{"id":"u-2","kind":"user_message","status":"completed","clientMessageId":"dedup",
          "input":{"text":"자동으로 보낸 실패 로그","attachments":[],"origin":\(origin)}}}},
         {"seq":9,"type":"session.updated","payload":{"session":{"id":"s-1","status":"running"}}}]}
        """
        return DeskRealtimeFrameParser.parseSessionEvents(from: Data(frame.utf8), sessionId: "s-1")
    }

    func testAnAutomaticMessageThatArrivesLiveIsOneThinLineAndNeverABubble() throws {
        let live = liveEvents(origin: #""completion_check""#)
        XCTAssertEqual(live, [.changed(sessionId: "s-1")])
        XCTAssertEqual(
            liveEvents(origin: #""completion_check""#, afterTurnEnds: true),
            [.terminal(sessionId: "s-1", turnId: "t-1")]
        )

        let before = try detail([
            row(1, "t-1", userMessage("u-1", "고쳐 줘")),
            row(2, "t-1", answer("a-1", "고쳤어요")),
            row(3, "t-1", check("check_running", returned: 0, autoTurnIds: "[]"))
        ])
        let after = try conversation(check("retry_running"))
        for signal in [ProjectSessionIntent.realtimeResync, .realtimeTerminal(turnId: "t-1")] {
            let reducer = ProjectSessionReducer()
            var state = reducer.reduce(
                state: ProjectSessionState(),
                intent: .open(sessionId: "s-1", projectName: "프로젝트", cachedSession: nil)
            ).state
            state = reducer.reduce(state: state, intent: .loaded(before, generation: state.loadGeneration)).state

            let asked = reducer.reduce(state: state, intent: signal)
            XCTAssertEqual(asked.effects, [.fetchSession(sessionId: "s-1", generation: asked.state.loadGeneration)])
            XCTAssertEqual(asked.state.messages.map(\.id), ["u-1", "a-1"])
            XCTAssertTrue(asked.state.automaticReturns.isEmpty)
            state = asked.state

            for _ in 1...2 {
                state = reducer.reduce(state: state, intent: .loaded(after, generation: state.loadGeneration)).state
                XCTAssertEqual(state.messages.map(\.id), ["u-1", "a-1", "a-2"])
                XCTAssertEqual(state.automaticReturns, [AutomaticReturn(id: "u-2", number: 1, afterMessageId: "a-1")])
                XCTAssertEqual(state.automaticReturns.map(\.words), ["검사 결과를 봇에게 저절로 돌려줬어요 · 1번째"])
                state = reducer.reduce(state: state, intent: .realtimeResync).state
            }
        }
    }

    func testAnUnknownOriginBreaksNothingAndKeepsTheMessage() throws {
        for origin in [#""a_new_origin""#, #""""#, "null", "7", "true", "{}", "[]"] {
            XCTAssertEqual(liveEvents(origin: origin), [.changed(sessionId: "s-1")], origin)
            let message = """
            {"id":"u-2","kind":"user_message","status":"completed",
             "input":{"text":"이어서 해 줘","attachments":[],"origin":\(origin)}}
            """
            let loaded = try detail([row(1, "t-2", message), row(2, "t-2", answer("a-2", "했어요"))])
            XCTAssertEqual(loaded.messages.map(\.id), ["u-2", "a-2"], origin)
            XCTAssertTrue(loaded.automaticReturns.isEmpty, origin)

            let automatic = try detail([row(1, "t-2", message)], turns: [turn("t-2", "completion_check")])
            XCTAssertTrue(automatic.messages.isEmpty, origin)
            XCTAssertEqual(automatic.automaticReturns.map(\.id), ["u-2"], origin)
        }
    }

    func testResultsKeepTheirPlaceAndAClosedFeatureShowsNone() {
        let checks = [
            CompletionCheck(id: "cc_0"),
            CompletionCheck(id: "cc_1", afterMessageId: "a-1"),
            CompletionCheck(id: "cc_2", afterMessageId: "gone")
        ]
        let returns = [
            AutomaticReturn(id: "u-2", number: 1, afterMessageId: "a-1"),
            AutomaticReturn(id: "u-9")
        ]
        let open = CompletionCheckPlacement(checks: checks, returns: returns, messageIds: ["u-1", "a-1"], isOpen: true)
        XCTAssertEqual(open.leading.map(\.id), ["check-cc_0", "sent-u-9"])
        XCTAssertEqual(open.after("u-1"), [])
        XCTAssertEqual(open.after("a-1").map(\.id), ["check-cc_1", "sent-u-2"])
        XCTAssertEqual(open.trailing.map(\.id), ["check-cc_2"])

        let closed = CompletionCheckPlacement(checks: checks, returns: returns, messageIds: ["u-1", "a-1"], isOpen: false)
        XCTAssertEqual(closed.leading + closed.after("a-1") + closed.trailing, [])
    }

    private func reported(
        _ status: String?,
        reason: String? = nil,
        stoppedBy: String? = nil,
        stopDetail: String? = nil,
        returned: Int = 0,
        failures: [CompletionCheckFailure] = []
    ) -> CompletionCheckPresentation {
        CompletionCheckPresentation(CompletionCheck(
            id: "cc_1",
            state: "reported",
            status: status,
            reason: reason,
            stoppedBy: stoppedBy,
            stopDetail: stopDetail,
            returnedCount: returned,
            maxReturns: 3,
            failures: failures
        ))
    }

    private func cost(_ count: String, _ amount: String) -> [CompletionCheckRow] {
        [
            CompletionCheckRow("저절로 이어 한 횟수", value: count),
            CompletionCheckRow("그동안 쓴 양", note: amount == "모름" ? "이 대화의 합계만 알 수 있어요." : nil, value: amount)
        ]
    }

    func testEveryRunningStateHasItsOwnWords() {
        func shown(_ state: String, stopDetail: String? = nil, returned: Int = 0) -> CompletionCheckPresentation {
            let shown = CompletionCheckPresentation(
                CompletionCheck(id: "cc_1", state: state, stopDetail: stopDetail, returnedCount: returned, maxReturns: 3)
            )
            XCTAssertEqual(shown.tone, .running)
            return shown
        }
        XCTAssertEqual(shown("check_pending").title, "검사를 기다리고 있어요")
        XCTAssertEqual(shown("check_pending").badge, "대기")
        XCTAssertEqual(shown("check_pending", stopDetail: "check_group_unverified").title, "앞선 검사가 끝나기를 기다리고 있어요")

        let first = shown("check_running")
        XCTAssertEqual(first.title, "검사하는 중이에요")
        XCTAssertEqual(first.detail, "답변이 끝나서 정해 둔 명령을 실행해요.")
        XCTAssertEqual(first.badge, "진행 중")
        XCTAssertEqual(first.cost, [])
        XCTAssertEqual(shown("check_running", returned: 1).detail, "봇이 고친 뒤 정해 둔 명령을 다시 실행해요.")

        XCTAssertEqual(shown("retry_queued", returned: 1).title, "실패한 검사를 봇에게 돌려주고 있어요")
        let fixing = shown("retry_running", returned: 1)
        XCTAssertEqual(fixing.title, "실패한 검사를 고치고 있어요")
        XCTAssertEqual(fixing.cost, cost("1번 / 최대 3번", "모름"))

        let withoutCounts = CompletionCheckPresentation(CompletionCheck(
            id: "cc_1",
            state: "retry_running",
            failures: [CompletionCheckFailure(command: "pnpm test", exitCode: 1)]
        ))
        XCTAssertEqual(withoutCounts.detail, "지난번에 1개가 실패했어요. 고친 뒤 다시 검사해요.")
        XCTAssertEqual(withoutCounts.failures, [CompletionCheckRow("pnpm test", note: "지난번 결과 · 종료 코드 1", value: "실패")])
        XCTAssertEqual(withoutCounts.cost, cost("모름", "모름"))
    }

    func testReportedResultsSayWhatHappened() {
        let clean = reported("passed")
        XCTAssertEqual(clean.title, "검사 통과")
        XCTAssertNil(clean.detail)
        XCTAssertEqual(clean.cost, cost("0번", "없음"))

        let fixed = reported("passed", returned: 2)
        XCTAssertEqual(fixed.title, "검사 통과")
        XCTAssertEqual(fixed.detail, "두 번 고친 뒤 통과했어요.")
        XCTAssertEqual(fixed.badge, "통과")
        XCTAssertEqual(fixed.tone, .done)
        XCTAssertEqual(fixed.cost, cost("2번", "모름"))

        let failed = reported("failed", reason: "no_progress", returned: 1, failures: [
            CompletionCheckFailure(command: "pnpm test", exitCode: 1),
            CompletionCheckFailure(command: "sleep 900", timedOut: true),
            CompletionCheckFailure(command: "make")
        ])
        XCTAssertEqual(failed.title, "검사 실패")
        XCTAssertEqual(failed.detail, "바뀐 것이 없어 멈췄어요. 어떻게 할지 말해 주세요.")
        XCTAssertEqual(failed.badge, "실패")
        XCTAssertEqual(failed.tone, .failed)
        XCTAssertEqual(failed.failures, [
            CompletionCheckRow("pnpm test", note: "마지막 결과 · 종료 코드 1", value: "실패"),
            CompletionCheckRow("sleep 900", note: "마지막 결과 · 시간이 넘었어요", value: "실패"),
            CompletionCheckRow("make", note: "마지막 결과", value: "실패")
        ])
        XCTAssertEqual(failed.cost, cost("1번", "모름"))
        XCTAssertEqual(
            failed.spoken,
            """
            검사 실패
            바뀐 것이 없어 멈췄어요. 어떻게 할지 말해 주세요.
            pnpm test, 마지막 결과 · 종료 코드 1, 실패
            sleep 900, 마지막 결과 · 시간이 넘었어요, 실패
            make, 마지막 결과, 실패
            저절로 이어 한 횟수, 1번
            그동안 쓴 양, 이 대화의 합계만 알 수 있어요., 모름
            """
        )
        XCTAssertEqual(
            reported("failed", reason: "limit_reached", returned: 3).detail,
            "세 번 고쳤지만 통과하지 못해서 멈췄어요. 어떻게 할지 말해 주세요."
        )
    }

    func testATurnWithoutUnattendedWritesIsNotShownAsAnError() {
        let limited = reported("failed", reason: "retry_unavailable", stopDetail: "unattended_write_unavailable")
        XCTAssertEqual(limited.title, "검사 실패")
        XCTAssertEqual(limited.tone, .idle)
        XCTAssertEqual(limited.detail, "자동으로 고치지 않았어요. 이어서 말하면 고칠 수 있어요.")
    }

    func testACommandThatFailedStaysMarkedFailedWhenTheCardIsNotRed() {
        let limited = reported(
            "failed",
            reason: "retry_unavailable",
            stopDetail: "unattended_write_unavailable",
            failures: [CompletionCheckFailure(command: "pnpm test", exitCode: 1)]
        )
        XCTAssertEqual(limited.tone, .idle)
        XCTAssertEqual(limited.failures, [CompletionCheckRow("pnpm test", note: "마지막 결과 · 종료 코드 1", value: "실패")])
    }

    func testEveryReasonAndEveryStopHasItsOwnWords() {
        let reasons = [
            "interrupted": "중간에 끊겼어요.",
            "approval_required": "검사 명령이 바뀌어서 멈췄어요. 웹의 프로젝트 설정에서 새 명령을 보고 다시 승인해 주세요.",
            "remote_host": "원격 프로젝트에서는 아직 검사하지 않아요.",
            "check_error": "검사를 시작하지 못했어요."
        ]
        for (reason, words) in reasons {
            XCTAssertEqual(reported("not_run", reason: reason).detail, words, reason)
        }
        let stops = [
            "user_message": "새 메시지를 보내서 멈췄어요.",
            "cancel": "취소해서 멈췄어요.",
            "estop": "비상 정지로 멈췄어요.",
            "project_paused": "프로젝트를 멈춰서 검사도 멈췄어요.",
            "provider_disabled": "프로바이더를 꺼서 멈췄어요.",
            "usage_limit": "사용량 한도에 닿아 멈췄어요.",
            "policy_denied": "권한 규칙 때문에 멈췄어요.",
            "approval_changed": "검사 명령이나 승인이 바뀌어서 멈췄어요. 웹의 프로젝트 설정에서 명령을 보고 다시 승인해 주세요.",
            "feature_disabled": "기능이 꺼져서 멈췄어요."
        ]
        for (stop, words) in stops {
            let stopped = reported("not_run", reason: "stopped", stoppedBy: stop)
            XCTAssertEqual(stopped.detail, words, stop)
            XCTAssertEqual(stopped.cost, [], stop)
        }
        XCTAssertEqual(reported("not_run", reason: "interrupted", returned: 2).cost, cost("2번", "모름"))
    }

    func testUnknownValuesReadAsNotRun() {
        let unknown = [
            CompletionCheckPresentation(CompletionCheck(id: "cc_1")),
            CompletionCheckPresentation(CompletionCheck(id: "cc_1", state: "queued_elsewhere", status: "passed")),
            reported("skipped"),
            reported(nil),
            reported("failed", reason: "new_reason", returned: 1),
            reported("failed", reason: "stopped", stoppedBy: "new_actor", returned: 1)
        ]
        for shown in unknown {
            XCTAssertEqual(shown.title, "실행하지 못함")
            XCTAssertEqual(shown.badge, "안 함")
            XCTAssertEqual(shown.tone, .idle)
            XCTAssertNil(shown.detail)
            XCTAssertEqual(shown.failures + shown.cost, [])
        }
    }

    #if os(macOS)
    @MainActor
    func testALongCommandWrapsInBothThemesAtPhoneWidth() {
        func height(_ command: String, _ scheme: ColorScheme) -> CGFloat {
            let check = CompletionCheck(
                id: "cc_1",
                state: "reported",
                status: "failed",
                reason: "no_progress",
                failures: [CompletionCheckFailure(command: command, exitCode: 1)]
            )
            let size = NSHostingView(
                rootView: VStack { CompletionCheckList(entries: [.check(check)]) }
                    .frame(width: 320)
                    .environment(\.colorScheme, scheme)
            ).fittingSize
            XCTAssertLessThanOrEqual(size.width, 320.5)
            return size.height
        }
        let long = String(repeating: "src/very/long/path/to/a/single/check.test.ts ", count: 6)
        for scheme in [ColorScheme.light, .dark] {
            XCTAssertGreaterThan(height(long, scheme), height("make", scheme) + 60)
        }
    }

    @MainActor
    func testNoResultsTakeNoSpace() {
        func height(_ entries: [CompletionCheckEntry]) -> CGFloat {
            NSHostingView(
                rootView: VStack(spacing: 12) {
                    Text("위")
                    CompletionCheckList(entries: entries)
                    Text("아래")
                }.frame(width: 320)
            ).fittingSize.height
        }
        let plain = NSHostingView(
            rootView: VStack(spacing: 12) {
                Text("위")
                Text("아래")
            }.frame(width: 320)
        ).fittingSize.height
        XCTAssertEqual(height([]), plain, accuracy: 0.5)
        XCTAssertGreaterThan(height([.check(CompletionCheck(id: "cc_1"))]), plain)
        XCTAssertGreaterThan(height([.sent(AutomaticReturn(id: "u-2", number: 1))]), plain)
    }

    @MainActor
    func testTheAutomaticLineIsThinAndWrapsWhenThePhoneIsNarrow() {
        func size(_ width: CGFloat) -> CGSize {
            NSHostingView(
                rootView: AutomaticReturnLine(sent: AutomaticReturn(id: "u-2", number: 1)).frame(width: width)
            ).fittingSize
        }
        let card = NSHostingView(
            rootView: CompletionCheckCard(check: CompletionCheck(id: "cc_1")).frame(width: 400)
        ).fittingSize
        XCTAssertLessThan(size(400).height, card.height)
        XCTAssertGreaterThan(size(160).height, size(400).height)
        XCTAssertLessThanOrEqual(size(160).width, 160.5)
    }

    @MainActor
    func testCaptureCompletionCheckSnapshotsIfRequested() throws {
        guard let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_COMPLETION_CHECK_DIR"],
              !outputDir.isEmpty else {
            return
        }
        let dirURL = URL(fileURLWithPath: outputDir, isDirectory: true)
        try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)

        var failed = CompletionCheck(
            id: "cc_failed",
            state: "reported",
            status: "failed",
            reason: "no_progress",
            returnedCount: 2,
            maxReturns: 3,
            failures: [
                CompletionCheckFailure(command: "pnpm test", exitCode: 1),
                CompletionCheckFailure(command: "sleep 900", timedOut: true)
            ]
        )
        failed.usage = CompletionCheckUsage(turns: 2, totalTokens: 18_400, costUsd: 0.31)
        let approvalNeeded = CompletionCheck(
            id: "cc_approval",
            state: "reported",
            status: "not_run",
            reason: "approval_required"
        )
        let entries: [CompletionCheckEntry] = [
            .sent(AutomaticReturn(id: "u-2", number: 1)),
            .check(failed),
            .check(approvalNeeded)
        ]

        for (schemeName, scheme) in [("light", ColorScheme.light), ("dark", ColorScheme.dark)] {
            let palette = AgentFlowPalette.resolved(for: scheme)
            for width: CGFloat in [320, 375] {
                let view = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    CompletionCheckList(entries: entries)
                }
                .padding(AgentFlowSpace.u3_5)
                .frame(width: width, alignment: .leading)
                .background(palette.bg)
                .environment(\.colorScheme, scheme)

                let renderer = ImageRenderer(content: view)
                renderer.proposedSize = ProposedViewSize(width: width, height: nil)
                renderer.scale = 2.0
                let image = try XCTUnwrap(renderer.cgImage)
                let rep = NSBitmapImageRep(cgImage: image)
                let data = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                let file = dirURL.appendingPathComponent("completion-check-\(schemeName)-\(Int(width)).png")
                try data.write(to: file)
            }
        }
    }
    #endif
}
