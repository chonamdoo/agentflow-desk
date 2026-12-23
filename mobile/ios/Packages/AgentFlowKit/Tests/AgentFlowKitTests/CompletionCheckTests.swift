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
    private func row(_ position: Int, _ turnId: String, _ item: String) -> String {
        """
        {"sessionId":"s-1","threadId":"th-1","turnId":"\(turnId)","position":\(position),"item":\(item),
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
        autoTurnIds: String = #"["t-2"]"#
    ) -> String {
        func quoted(_ value: String?) -> String { value.map { "\"\($0)\"" } ?? "null" }
        return """
        {"id":"cc_1","kind":"completion_check","chainId":"cc_1","sessionId":"s-1","projectId":"proj-1","originTurnId":"t-1",
         "state":"\(state)","status":\(quoted(status)),"reason":\(quoted(reason)),"stoppedBy":null,"stopDetail":null,
         "returnedCount":\(returned),"maxReturns":3,"commandsHash":"aaaa",
         "failures":[{"index":0,"command":"pnpm test","exitCode":1,"timedOut":false,"logTailBytes":8192},
                     {"index":1,"command":"sleep 900","exitCode":null,"timedOut":true,"logTailBytes":0}],
         "autoTurnIds":\(autoTurnIds),"updatedAt":"2026-12-22T04:00:00Z"}
        """
    }

    private func detail(_ items: [String], turns: [String] = []) throws -> ProjectSessionDetail {
        let body = """
        {"session":{"id":"s-1","projectId":"proj-1","title":"대화","status":"idle","provider":"local-llm"},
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

    func testAnAutomaticMessageIsRecognizedByEachServerMarkAlone() throws {
        let plain = userMessage("u-2", "실패 로그")
        let byOrigin = try detail([row(1, "t-2", userMessage("u-2", "실패 로그", origin: "completion_check"))])
        let byTurnKind = try detail([row(1, "t-2", plain)], turns: [turn("t-2", "completion_check")])
        let byAutoTurn = try detail([row(1, "t-2", plain), row(2, "t-1", check("retry_running"))])
        XCTAssertTrue(byOrigin.messages.isEmpty)
        XCTAssertTrue(byTurnKind.messages.isEmpty)
        XCTAssertTrue(byAutoTurn.messages.isEmpty)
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
        XCTAssertEqual(events("agent.item.started", "completion_check"), [.resync(sessionId: "s-1")])
        XCTAssertEqual(events("agent.item.completed", "completion_check"), [.resync(sessionId: "s-1")])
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

        let other = reducer.reduce(
            state: state,
            intent: .open(sessionId: "s-2", projectName: "프로젝트", cachedSession: nil)
        ).state
        XCTAssertTrue(other.completionChecks.isEmpty)
        let back = reducer.reduce(
            state: other,
            intent: .open(sessionId: "s-1", projectName: "프로젝트", cachedSession: nil)
        ).state
        let reopened = reducer.reduce(
            state: back,
            intent: .loaded(try conversation(steps[2]), generation: back.loadGeneration)
        ).state
        XCTAssertEqual(reopened.completionChecks, state.completionChecks)
    }

    func testResultsKeepTheirPlaceAndAClosedFeatureShowsNone() {
        let checks = [
            CompletionCheck(id: "cc_0"),
            CompletionCheck(id: "cc_1", afterMessageId: "a-1"),
            CompletionCheck(id: "cc_2", afterMessageId: "gone")
        ]
        let open = CompletionCheckPlacement(checks: checks, messageIds: ["u-1", "a-1"], isOpen: true)
        XCTAssertEqual(open.leading.map(\.id), ["cc_0"])
        XCTAssertEqual(open.after("u-1"), [])
        XCTAssertEqual(open.after("a-1").map(\.id), ["cc_1"])
        XCTAssertEqual(open.trailing.map(\.id), ["cc_2"])

        let closed = CompletionCheckPlacement(checks: checks, messageIds: ["u-1", "a-1"], isOpen: false)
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

    func testEveryRunningStateHasItsOwnWords() {
        func title(_ state: String, stopDetail: String? = nil) -> String {
            let shown = CompletionCheckPresentation(
                CompletionCheck(id: "cc_1", state: state, stopDetail: stopDetail, returnedCount: 1, maxReturns: 3)
            )
            XCTAssertEqual(shown.tone, .running)
            return shown.title
        }
        XCTAssertEqual(title("check_pending"), "검사를 기다리는 중")
        XCTAssertEqual(title("check_pending", stopDetail: "check_group_unverified"), "앞선 검사가 아직 끝나지 않아 기다리는 중")
        XCTAssertEqual(title("check_running"), "검사하는 중")
        XCTAssertEqual(title("retry_queued"), "실패를 돌려보내는 중 (1/3)")
        XCTAssertEqual(title("retry_running"), "고치는 중 (1/3)")

        let withoutCounts = CompletionCheckPresentation(CompletionCheck(
            id: "cc_1",
            state: "retry_running",
            failures: [CompletionCheckFailure(command: "pnpm test", exitCode: 1)]
        ))
        XCTAssertEqual(withoutCounts.title, "고치는 중")
        XCTAssertEqual(withoutCounts.lines, ["지난번 실패한 명령: pnpm test (종료 코드 1)"])
    }

    func testReportedResultsSayWhatHappened() {
        XCTAssertEqual(reported("passed").lines, [])
        let fixed = reported("passed", returned: 2)
        XCTAssertEqual(fixed.title, "검사 통과")
        XCTAssertEqual(fixed.lines, ["2번 고친 뒤 통과"])
        XCTAssertEqual(fixed.tone, .done)

        let failed = reported("failed", reason: "no_progress", returned: 1, failures: [
            CompletionCheckFailure(command: "pnpm test", exitCode: 1),
            CompletionCheckFailure(command: "sleep 900", timedOut: true),
            CompletionCheckFailure(command: "make")
        ])
        XCTAssertEqual(failed.title, "검사 실패")
        XCTAssertEqual(failed.tone, .failed)
        XCTAssertEqual(failed.lines, [
            "바뀐 것이 없어 멈췄어요",
            "자동 턴 1번",
            "실패한 명령: pnpm test (종료 코드 1)",
            "실패한 명령: sleep 900 (시간 초과)",
            "실패한 명령: make"
        ])
        XCTAssertEqual(reported("failed", reason: "limit_reached", returned: 3).lines, ["3번 고쳤지만 통과하지 못했어요"])
    }

    func testATurnWithoutUnattendedWritesIsNotShownAsAnError() {
        let limited = reported("failed", reason: "retry_unavailable", stopDetail: "unattended_write_unavailable")
        XCTAssertEqual(limited.title, "검사 실패")
        XCTAssertEqual(limited.tone, .idle)
        XCTAssertEqual(limited.lines, ["자동으로 고치지 않았어요. 이어서 말하면 고칠 수 있어요"])
    }

    func testEveryReasonAndEveryStopHasItsOwnWords() {
        let reasons = [
            "interrupted": "중간에 끊겼어요",
            "approval_required": "검사 명령을 다시 승인해야 해요",
            "remote_host": "원격 프로젝트에서는 아직 검사하지 않아요",
            "check_error": "검사를 시작하지 못했어요"
        ]
        for (reason, words) in reasons {
            XCTAssertEqual(reported("not_run", reason: reason).lines, [words], reason)
        }
        let stops = [
            "user_message": "새 메시지를 보내서 멈췄어요",
            "cancel": "취소해서 멈췄어요",
            "estop": "비상 정지로 멈췄어요",
            "project_paused": "프로젝트를 멈춰서 검사도 멈췄어요",
            "provider_disabled": "프로바이더를 꺼서 멈췄어요",
            "usage_limit": "사용량 한도에 닿아 멈췄어요",
            "policy_denied": "권한 규칙 때문에 멈췄어요",
            "approval_changed": "검사 명령이나 승인이 바뀌어 멈췄어요",
            "feature_disabled": "기능이 꺼져서 멈췄어요"
        ]
        for (stop, words) in stops {
            XCTAssertEqual(reported("not_run", reason: "stopped", stoppedBy: stop).lines, [words], stop)
        }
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
            XCTAssertEqual(shown.tone, .idle)
            XCTAssertEqual(shown.lines, [])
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
                rootView: VStack { CompletionCheckList(checks: [check]) }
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
        func height(_ checks: [CompletionCheck]) -> CGFloat {
            NSHostingView(
                rootView: VStack(spacing: 12) {
                    Text("위")
                    CompletionCheckList(checks: checks)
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
        XCTAssertGreaterThan(height([CompletionCheck(id: "cc_1")]), plain)
    }
    #endif
}
