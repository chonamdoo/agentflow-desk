import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif

final class SessionWorkTests: XCTestCase {
    private let providers: [String?] = ["claude", "codex", "agy", "never-seen-provider", nil]
    private let question = #"{"kind":"user_message","id":"u1","input":{"text":"해 줘"}}"#
    private let answer = #"{"kind":"assistant_message","id":"a1","text":"끝"}"#

    private func command(_ status: String, extra: String = "") -> String {
        #"{"kind":"tool_call","id":"c1","toolKind":"command","toolName":"run","status":"\#(status)","command":"ls -al"\#(extra)}"#
    }

    private let stoppedAnswer = #"{"kind":"assistant_message","id":"interrupted-files:t1","status":"cancelled","text":"","fileEvidence":{"truncated":false,"files":[{"path":"a.swift","action":"add","state":"applied"}]}}"#

    private func messages(_ items: [String], provider: String? = "claude", turns: [String]? = nil) throws -> [ProjectSessionMessage] {
        try detail(items, provider: provider, turns: turns).messages
    }

    private func detail(_ items: [String], provider: String?, turns: [String]? = nil) throws -> ProjectSessionDetail {
        let providerField = provider.map { #""provider":"\#($0)","# } ?? ""
        let records = items.enumerated().map { index, item in
            #"{"sessionId":"s1","turnId":"\#(turns?[index] ?? "t1")","position":\#(index + 1),"item":\#(item)}"#
        }
        let json = #"{"session":{"id":"s1",\#(providerField)"status":"idle"},"items":[\#(records.joined(separator: ","))]}"#
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        return DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s1")
    }

    func testToolCallsBecomeOneGroupOnTheFollowingAnswerForEveryProvider() throws {
        for provider in providers {
            let mapped = try messages([
                question,
                command("completed", extra: #","exitCode":2,"output":{"text":"없음","truncated":true}"#),
                #"{"kind":"tool_call","id":"f1","toolKind":"file_edit","toolName":"patch","status":"completed","changes":[{"path":"a.swift","diff":"+one"},{"path":"b.swift"}]}"#,
                #"{"kind":"tool_call","id":"m1","toolKind":"mcp","toolName":"x","status":"in_progress","server":"docs","tool":"search"}"#,
                #"{"kind":"tool_call","id":"n1","toolKind":"hologram","toolName":"projector","status":"waiting_on_moon"}"#,
                #"{"kind":"brand_new_kind","id":"z1","status":"completed","message":"새 종류"}"#,
                answer
            ], provider: provider)
            let context = provider ?? "none"
            XCTAssertEqual(mapped.map(\.id), ["u1", "a1"], context)
            let work = try XCTUnwrap(mapped.last?.work, context)
            XCTAssertEqual(work.map(\.id), ["c1", "f1", "m1", "n1", "z1"], context)
            XCTAssertEqual(work.map(\.title), ["명령 실행", "파일 수정", "docs · search", "projector", "brand_new_kind"], context)
            XCTAssertEqual(work.map(\.status), ["실패", "완료", "실행 중", "waiting_on_moon", "완료"], context)
            XCTAssertEqual(work.map(\.summary), ["ls -al", "파일 2개", "", "", "새 종류"], context)
            XCTAssertEqual(work.map(\.isFailed), [true, false, false, false, false], context)
            XCTAssertEqual(work.first?.detail, "ls -al\n\n없음\n\n… 출력 일부만 표시\n\n종료 코드 2", context)
            XCTAssertEqual(work.dropFirst().first?.detail.contains("a.swift\n+one"), true, context)
            XCTAssertEqual(SessionWorkRow.headline(work), "작업 5건 · 실패 1건", context)
        }
    }

    func testStoredFileChangesAreShownOnAnswersAndErrors() throws {
        for provider in providers {
            let mapped = try messages([
                question,
                #"{"kind":"assistant_message","id":"a1","text":"고쳤어요","fileEvidence":{"truncated":true,"files":[{"path":"a.swift","action":"edit","state":"applied","patch":"+one","patchTruncated":true},{"path":"b.swift","action":"teleport","state":"humming","patchTruncated":false}]}}"#,
                #"{"kind":"error","id":"e1","error":{"message":"멈춤"},"fileEvidence":{"truncated":false,"files":[{"path":"c.swift","action":"read","state":"failed"}]}}"#
            ], provider: provider, turns: ["t1", "t1", "t2"])
            let context = provider ?? "none"
            XCTAssertEqual(mapped.map(\.id), ["u1", "a1", "e1"], context)
            XCTAssertEqual(mapped[1].work.map(\.title), ["파일 수정", "teleport", "파일 기록 일부만 표시"], context)
            XCTAssertEqual(mapped[1].work.map(\.status), ["적용됨", "humming", ""], context)
            XCTAssertEqual(mapped[1].work.first?.detail, "a.swift\n\n+one\n\n… 변경 내용 일부만 표시", context)
            XCTAssertEqual(mapped[1].work.map(\.id), ["a1:file:0", "a1:file:1", "a1:file:more"], context)
            XCTAssertEqual(SessionWorkRow.headline(mapped[1].work), "작업 2건", context)
            XCTAssertEqual(mapped[2].work.map(\.title), ["파일 읽기"], context)
            XCTAssertEqual(mapped[2].work.map(\.isFailed), [true], context)
        }
    }

    func testAStoppedAnswerWithOnlyFileChangesStillShowsThem() throws {
        for provider in providers {
            let mapped = try messages([question, stoppedAnswer], provider: provider)
            let context = provider ?? "none"
            XCTAssertEqual(mapped.count, 2, context)
            XCTAssertEqual(mapped.last?.role, .system, context)
            XCTAssertEqual(mapped.last?.content, "", context)
            XCTAssertEqual(mapped.last?.work.map(\.title), ["파일 추가"], context)
        }
    }

    func testAStoppedTurnsFilesStayBeforeTheNextQuestion() throws {
        let next = #"{"kind":"user_message","id":"u2","input":{"text":"그만하고 이거"}}"#
        let mapped = try messages([question, next, stoppedAnswer], turns: ["t1", "t2", "t1"])
        XCTAssertEqual(mapped.map(\.id), ["u1", "work-interrupted-files:t1:file:0", "u2"])
    }

    func testFileEvidenceIsHiddenOnlyWhenTheSameTurnHasAFileEditToolCall() throws {
        let editCall = #"{"id":"tool-t1-tu-1","kind":"tool_call","status":"completed","toolKind":"file_edit","toolName":"Write","title":"Write note.txt","changes":[{"path":"/tmp/work/note.txt","change":"modify"}],"input":{"file_path":"note.txt","content":"hi"},"output":{"text":"ok","truncated":false,"totalBytes":2},"durationMs":12}"#
        let answeredWithBoth = #"{"id":"a1","kind":"assistant_message","status":"completed","text":"done","fileEvidence":{"files":[{"path":"note.txt","action":"edit","state":"applied","patchTruncated":false}],"truncated":false}}"#
        let nextQuestion = #"{"kind":"user_message","id":"u2","input":{"text":"옛 턴"}}"#
        let answeredWithEvidenceOnly = #"{"id":"a2","kind":"assistant_message","status":"completed","text":"done","fileEvidence":{"files":[{"path":"old.txt","action":"edit","state":"applied","patchTruncated":false}],"truncated":false}}"#
        for provider in providers {
            let mapped = try messages(
                [question, editCall, answeredWithBoth, nextQuestion, answeredWithEvidenceOnly],
                provider: provider,
                turns: ["t1", "t1", "t1", "t2", "t2"]
            )
            let context = provider ?? "none"
            XCTAssertEqual(mapped.map(\.id), ["u1", "a1", "u2", "a2"], context)
            XCTAssertEqual(mapped[1].work.map(\.id), ["tool-t1-tu-1"], context)
            XCTAssertEqual(mapped[1].work.map(\.title), ["파일 수정"], context)
            XCTAssertEqual(mapped[1].work.map(\.status), ["완료"], context)
            XCTAssertEqual(mapped[1].work.map(\.summary), ["/tmp/work/note.txt"], context)
            XCTAssertEqual(SessionWorkRow.headline(mapped[1].work), "작업 1건", context)
            XCTAssertEqual(mapped[3].work.map(\.id), ["a2:file:0"], context)
            XCTAssertEqual(mapped[3].work.map(\.title), ["파일 수정"], context)
            XCTAssertEqual(mapped[3].work.map(\.status), ["적용됨"], context)
            XCTAssertEqual(mapped[3].work.map(\.summary), ["old.txt"], context)
            XCTAssertEqual(SessionWorkRow.headline(mapped[3].work), "작업 1건", context)
        }
    }

    func testAMissingFileListIsNamedInTheHeadline() throws {
        for provider in providers {
            let mapped = try messages([
                question,
                #"{"kind":"assistant_message","id":"a1","text":"끝","fileEvidence":{"files":[],"truncated":true}}"#
            ], provider: provider)
            let work = try XCTUnwrap(mapped.last?.work)
            XCTAssertEqual(SessionWorkRow.headline(work), "파일 기록이 일부 빠졌습니다", provider ?? "none")
        }
    }

    func testSeparateEditsStaySeparateRows() throws {
        for provider in providers {
            let mapped = try messages([
                question,
                #"{"kind":"assistant_message","id":"a1","text":"끝","fileEvidence":{"truncated":false,"files":[{"path":"a.swift","action":"edit","state":"applied","patchTruncated":false},{"path":"a.swift","action":"edit","state":"failed","patchTruncated":false},{"path":"b.swift","action":"edit","state":"proposed","patchTruncated":false},{"path":"b.swift","action":"edit","state":"applied","patchTruncated":false},{"path":"c.swift","action":"edit","state":"applied","patch":"+one","patchTruncated":false},{"path":"c.swift","action":"edit","state":"applied","patch":"+one","patchTruncated":false}]}}"#
            ], provider: provider)
            let work = try XCTUnwrap(mapped.last?.work)
            let context = provider ?? "none"
            XCTAssertEqual(work.map(\.id), (0..<6).map { "a1:file:\($0)" }, context)
            XCTAssertEqual(work.map(\.status), ["적용됨", "실패", "제안됨", "적용됨", "적용됨", "적용됨"], context)
            XCTAssertEqual(work.filter(\.isFailed).count, 1, context)
        }
    }

    func testOneEditStoredAsProposedAndAppliedIsOneRow() throws {
        for provider in providers {
            let mapped = try messages([
                question,
                #"{"kind":"assistant_message","id":"a1","text":"끝","fileEvidence":{"truncated":false,"files":[{"path":"a.swift","action":"edit","state":"proposed","patch":"+one","patchTruncated":false},{"path":"b.swift","action":"edit","state":"applied","patch":"+one","patchTruncated":false},{"path":"a.swift","action":"edit","state":"applied","patch":"+one","patchTruncated":false},{"path":"a.swift","action":"edit","state":"applied","patch":"+two","patchTruncated":false}]}}"#
            ], provider: provider)
            let work = try XCTUnwrap(mapped.last?.work)
            let context = provider ?? "none"
            XCTAssertEqual(work.map(\.id), ["a1:file:0", "a1:file:1", "a1:file:3"], context)
            XCTAssertEqual(work.map(\.status), ["적용됨", "적용됨", "적용됨"], context)
            XCTAssertEqual(SessionWorkRow.headline(work), "작업 3건", context)
        }
    }

    func testACompletedCallWithAnErrorReadsAsFailed() throws {
        for provider in providers {
            let mapped = try messages([
                question,
                command("completed", extra: #","error":{"message":"권한 없음"}"#),
                answer
            ], provider: provider)
            let context = provider ?? "none"
            XCTAssertEqual(mapped.last?.work.map(\.status), ["실패"], context)
            XCTAssertEqual(mapped.last?.work.map(\.isFailed), [true], context)
        }
    }

    func testTheHomeConversationKeepsTheStoppedAnswersFiles() throws {
        for provider in providers {
            let stored = try detail([question, stoppedAnswer], provider: provider)
            let loaded = OrchestratorReducer().reduce(
                state: OrchestratorState(loadGeneration: 1),
                intent: .sessionLoaded(stored, generation: 1)
            ).state
            let context = provider ?? "none"
            XCTAssertEqual(loaded.messages.map(\.work.count), [0, 1], context)
            XCTAssertEqual(loaded.messages.last?.work.map(\.title), ["파일 추가"], context)
        }
    }

    func testTheSameItemStaysOneRowFromRunningToAnswered() throws {
        let running = try messages([question, command("in_progress")])
        let answered = try messages([question, command("in_progress"), command("completed"), answer])
        XCTAssertEqual(running.last?.work.map(\.id), ["c1"])
        XCTAssertEqual(running.last?.work.map(\.status), ["실행 중"])
        XCTAssertEqual(answered.count, 2)
        XCTAssertEqual(answered.last?.work.map(\.id), ["c1"])
        XCTAssertEqual(answered.last?.work.map(\.status), ["완료"])
    }

    func testAConversationWithoutToolsIsUnchanged() throws {
        let mapped = try messages([
            question,
            #"{"kind":"todo_list","id":"todo","todos":[]}"#,
            #"{"kind":"subagent","id":"sub","childThreadId":"c"}"#,
            #"{"kind":"followups","id":"f","suggestions":[]}"#,
            answer
        ], provider: "never-seen-provider")
        XCTAssertEqual(mapped.map(\.id), ["u1", "a1"])
        XCTAssertTrue(mapped.allSatisfy { $0.work.isEmpty })
    }

    #if os(macOS)
    @MainActor
    func testTheHomeRowForFilesOnlyIsTheCardAlone() {
        let work = [SessionWorkRow(id: "a1:file:0", title: "파일 추가", status: "적용됨", summary: "a.swift")]
        let message = OrchestratorMessage(id: "work-a1", role: .system, text: "", timestamp: Date(), work: work)
        func height(_ view: some View) -> CGFloat {
            NSHostingView(rootView: view.frame(width: 360)).fittingSize.height
        }
        let row = height(HomeAssistantProse(text: message.text).sessionWork(message))
        let card = height(SessionWorkCardView(rows: work))
        XCTAssertGreaterThanOrEqual(card, 44)
        XCTAssertEqual(row, card, accuracy: 0.5)
    }

    @MainActor
    func testTheWorkCardFitsANarrowPhoneWithLargeTextAndOpens() {
        let rows = [
            SessionWorkRow(id: "c1", title: "명령 실행", status: "실패", summary: String(repeating: "/long/path", count: 12), detail: "긴 출력\n둘째 줄", isFailed: true),
            SessionWorkRow(id: "z1", title: "brand_new_kind", status: "waiting_on_moon")
        ]
        func size(expanded: Bool) -> CGSize {
            NSHostingView(
                rootView: SessionWorkCardView(rows: rows, expanded: expanded)
                    .environment(\.dynamicTypeSize, .accessibility2)
                    .frame(width: 360)
            ).fittingSize
        }
        let folded = size(expanded: false)
        let opened = size(expanded: true)
        XCTAssertGreaterThanOrEqual(folded.height, 44)
        XCTAssertLessThanOrEqual(folded.width, 360.5)
        XCTAssertLessThanOrEqual(opened.width, 360.5)
        XCTAssertGreaterThanOrEqual(opened.height, folded.height + 88)
    }
    #endif
}
