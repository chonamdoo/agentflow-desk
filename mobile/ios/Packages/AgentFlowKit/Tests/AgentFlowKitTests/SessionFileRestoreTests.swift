import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

private actor FakeFileRestore: FileRestoreService {
    private var timelines: [Result<FileRestoreTimeline, DomainError>]
    private var result: Result<FileRestoreResult, DomainError>
    private var holds = false
    private var gate: CheckedContinuation<Void, Never>?
    private(set) var sent: [String] = []

    init(
        _ timelines: [Result<FileRestoreTimeline, DomainError>],
        result: Result<FileRestoreResult, DomainError> = .success(.done(restored: 3, deleted: 1))
    ) {
        self.timelines = timelines
        self.result = result
    }

    var isHolding: Bool { gate != nil }

    func hold() { holds = true }
    func answer(_ next: Result<FileRestoreResult, DomainError>) { result = next }

    func release() {
        holds = false
        gate?.resume()
        gate = nil
    }

    func timeline(sessionID: String) async throws -> FileRestoreTimeline {
        try (timelines.count > 1 ? timelines.removeFirst() : timelines[0]).get()
    }

    func restore(sessionID: String, turnID: String) async throws -> FileRestoreResult {
        sent.append("\(sessionID) \(turnID)")
        if holds { await withCheckedContinuation { gate = $0 } }
        return try result.get()
    }
}

@MainActor
private final class Endings {
    var count = 0
}

@MainActor
final class SessionFileRestoreTests: XCTestCase {
    private let latest = FileRestorePoint(turnID: "t2", title: "마감일도 넣어 줘", date: nil)
    private let earlier = FileRestorePoint(turnID: "t1", title: "신청 날짜를 화면에 넣어 줘", date: nil)

    private var ready: Result<FileRestoreTimeline, DomainError> {
        .success(FileRestoreTimeline(points: [latest, earlier], block: nil))
    }

    private func makeWork(_ files: FakeFileRestore, viewOnly: Bool = false) -> SessionFileRestore {
        SessionFileRestore(sessionID: "s", viewOnly: viewOnly, service: { files })
    }

    private func ask(_ work: SessionFileRestore, for point: FileRestorePoint) async {
        await work.open()?.value
        work.choose(point)
        work.ask()
        work.sheetClosed()
    }

    private func waitUntilHolding(_ files: FakeFileRestore) async {
        for _ in 0..<500 {
            if await files.isHolding { return }
            try? await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("the request was never sent")
    }

    func testChoosingAnAnswerClosesTheSheetThenAsksThenRestoresOnce() async {
        let files = FakeFileRestore([ready])
        await files.hold()
        let work = makeWork(files)
        await work.open()?.value
        XCTAssertEqual(work.reading, .loaded(FileRestoreTimeline(points: [latest, earlier], block: nil)))
        work.ask()
        XCTAssertTrue(work.isOpen)
        work.choose(latest)
        work.ask()
        XCTAssertFalse(work.isOpen)
        XCTAssertNil(work.confirming)
        work.sheetClosed()
        XCTAssertEqual(work.confirming, latest)
        XCTAssertEqual(
            FileRestoreWords.confirm(latest),
            "‘마감일도 넣어 줘’ 앞의 상태로 돌아가요. 그 뒤에 직접 고친 파일도 함께 되돌아가요. 새로 만든 파일은 지워져요."
        )
        let before = await files.sent
        XCTAssertEqual(before, [])
        work.alertClosed()
        let first = work.confirm()
        XCTAssertNotNil(first)
        XCTAssertNil(work.confirm())
        XCTAssertNil(work.open())
        XCTAssertTrue(work.isRunning)
        XCTAssertFalse(work.isOpen)
        await waitUntilHolding(files)
        await files.release()
        await first?.value
        XCTAssertNil(work.confirm())
        let sent = await files.sent
        XCTAssertEqual(sent, ["s t2"])
        XCTAssertFalse(work.isRunning)
        XCTAssertEqual(
            FileRestoreWords.done(work.outcome),
            "‘마감일도 넣어 줘’ 앞으로 되돌렸어요. 파일 3개를 되돌리고, 새로 만든 파일 1개를 지웠어요. 대화 내용은 그대로 남아 있어요."
        )
        XCTAssertNil(FileRestoreWords.problem(work.outcome))
        work.acknowledge()
        XCTAssertTrue(work.isIdle)
    }

    func testCancellingOrLeavingSendsNothing() async {
        let files = FakeFileRestore([ready])
        let work = makeWork(files)
        await ask(work, for: earlier)
        work.cancel()
        XCTAssertNil(work.confirming)
        XCTAssertNil(work.confirm())
        await ask(work, for: earlier)
        work.leave()
        XCTAssertNil(work.confirming)
        XCTAssertNil(work.confirm())
        await work.open()?.value
        work.choose(latest)
        work.close()
        work.sheetClosed()
        XCTAssertNil(work.confirming)
        let sent = await files.sent
        XCTAssertEqual(sent, [])
    }

    func testTheResultSaysWhatReallyChanged() async throws {
        let files = FakeFileRestore([ready])
        let work = makeWork(files)
        let cases: [(FileRestoreResult, String)] = [
            (.done(restored: 2, deleted: 0), "파일 2개를 되돌렸어요."),
            (.done(restored: 0, deleted: 4), "새로 만든 파일 4개를 지웠어요."),
            (.done(restored: 0, deleted: 0), "바뀐 파일은 없어요.")
        ]
        for (result, words) in cases {
            await files.answer(.success(result))
            await ask(work, for: latest)
            await work.confirm()?.value
            let shown = try XCTUnwrap(FileRestoreWords.done(work.outcome))
            XCTAssertTrue(shown.contains(words), shown)
        }
    }

    func testARefusalOrALostAnswerStaysAndIsNotSentAgain() async {
        let files = FakeFileRestore([ready], result: .success(.refused("답변이 진행 중이라 되돌리지 않았어요.")))
        let work = makeWork(files)
        await ask(work, for: latest)
        await work.confirm()?.value
        XCTAssertEqual(FileRestoreWords.problem(work.outcome)?.title, "되돌리지 못했어요")
        XCTAssertEqual(FileRestoreWords.problem(work.outcome)?.detail, "답변이 진행 중이라 되돌리지 않았어요.")
        for lost in [Result<FileRestoreResult, DomainError>.success(.unknown), .failure(.networkFailure("lost"))] {
            await files.answer(lost)
            await ask(work, for: latest)
            await work.confirm()?.value
            XCTAssertEqual(FileRestoreWords.problem(work.outcome)?.title, "되돌아갔는지 알 수 없어요")
            XCTAssertNil(FileRestoreWords.done(work.outcome))
        }
        let sent = await files.sent
        XCTAssertEqual(sent.count, 3)
    }

    func testAViewOnlyPhoneSeesThePointsButCannotAsk() async {
        let files = FakeFileRestore([ready])
        let work = makeWork(files, viewOnly: true)
        await ask(work, for: latest)
        XCTAssertEqual(work.reading, .loaded(FileRestoreTimeline(points: [latest, earlier], block: nil)))
        XCTAssertEqual(work.chosen, latest)
        XCTAssertTrue(work.isOpen)
        XCTAssertNil(work.confirming)
        XCTAssertNil(work.confirm())
        let sent = await files.sent
        XCTAssertEqual(sent, [])
    }

    func testAFailedReadCanBeTriedAgain() async {
        let files = FakeFileRestore([.failure(.transportFailure(.connectionLost, "lost")), ready])
        let work = makeWork(files)
        await work.open()?.value
        XCTAssertEqual(work.reading, .failed("연결이 끊겨 시점을 불러오지 못했어요. 다시 시도해 주세요."))
        await work.open()?.value
        XCTAssertEqual(work.reading, .loaded(FileRestoreTimeline(points: [latest, earlier], block: nil)))
    }

    func testAnEndedPairingIsHandedToTheConnection() async {
        let files = FakeFileRestore([.failure(.unauthorized)], result: .failure(.unauthorized))
        let endings = Endings()
        let work = SessionFileRestore(sessionID: "s", viewOnly: false, service: { files }, onSignedOut: { endings.count += 1 })
        await ask(work, for: latest)
        XCTAssertEqual(endings.count, 1)
        await work.confirm()?.value
        XCTAssertEqual(endings.count, 2)
        XCTAssertEqual(FileRestoreWords.problem(work.outcome)?.title, "되돌리지 못했어요")
    }

    private func profile(_ id: String, scope: MobileScope = .standard) throws -> RemoteHostProfile {
        RemoteHostProfile(
            id: id, label: id, baseURL: try XCTUnwrap(URL(string: "https://\(id).tail.ts.net")), scope: scope
        )
    }

    private func connection(_ profile: RemoteHostProfile) -> ConnectionStore {
        ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id), reducer: ConnectionReducer()
        ) { _, _ in }
    }

    func testAResultStaysWithItsOwnConversationAndComputer() async throws {
        let files = FakeFileRestore([ready], result: .success(.refused("보관한 대화라 되돌리지 않았어요.")))
        await files.hold()
        let works = FileRestoreWorks()
        let desk = connection(try profile("desk"))
        func work(_ session: String) throws -> SessionFileRestore {
            try XCTUnwrap(works.work(for: desk, sessionID: session, service: { files }))
        }
        let first = try work("s")
        await ask(first, for: latest)
        let request = first.confirm()
        await waitUntilHolding(files)
        XCTAssertFalse(try work("other") === first)
        XCTAssertFalse(try work("other").isRunning)
        desk.send(.pairingSucceeded(try profile("second"), attemptId: 0))
        XCTAssertEqual(desk.state.activeProfile?.id, "second")
        let second = try work("s")
        XCTAssertFalse(second === first)
        await files.release()
        await request?.value
        XCTAssertNil(second.outcome)
        XCTAssertTrue(second.isIdle)
        XCTAssertEqual(FileRestoreWords.problem(first.outcome)?.detail, "보관한 대화라 되돌리지 않았어요.")
        await first.open()?.value
        XCTAssertEqual(first.reading, .failed("연결이 풀렸어요. 컴퓨터와 다시 연결해 주세요."))
        let sent = await files.sent
        XCTAssertEqual(sent, ["s t2"])
    }

    func testTheSameConversationKeepsItsWorkAndViewOnlyFollowsTheConnection() throws {
        let works = FileRestoreWorks()
        let desk = connection(try profile("desk"))
        let viewer = connection(try profile("desk", scope: .readonly))
        let first = try XCTUnwrap(works.work(for: desk, sessionID: "s"))
        XCTAssertTrue(works.work(for: desk, sessionID: "s") === first)
        XCTAssertFalse(first.viewOnly)
        XCTAssertEqual(works.work(for: viewer, sessionID: "s")?.viewOnly, true)
        let nobody = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        XCTAssertNil(works.work(for: nobody, sessionID: "s"))
    }

    func testEveryBlockHasItsOwnReason() {
        let words = FileRestoreBlock.allCases.map(FileRestoreWords.block)
        XCTAssertEqual(Set(words.map(\.body)).count, FileRestoreBlock.allCases.count)
        XCTAssertEqual(FileRestoreWords.block(.notAvailable).title, "이 대화에서는 되돌릴 수 없어요")
        XCTAssertEqual(FileRestoreWords.block(.busy).title, "지금은 되돌릴 수 없어요")
        XCTAssertTrue(words.allSatisfy { !$0.badge.isEmpty })
    }

    func testTheTimeNamesTheDayAndALongTitleIsShortened() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let clock = ISO8601DateFormatter()
        let now = try XCTUnwrap(clock.date(from: "2026-12-03T10:30:00Z"))
        func label(_ text: String) -> String {
            FileRestoreWords.time(clock.date(from: text), now: now, calendar: calendar)
        }
        XCTAssertEqual(label("2026-12-03T10:24:00Z"), "오늘 10:24")
        XCTAssertEqual(label("2026-12-02T23:05:00Z"), "어제 23:05")
        XCTAssertEqual(label("2026-11-30T09:00:00Z"), "11월 30일 09:00")
        XCTAssertEqual(FileRestoreWords.time(nil, now: now, calendar: calendar), "시각 모름")
        let long = FileRestorePoint(turnID: "t", title: String(repeating: "가", count: 60), date: nil)
        XCTAssertTrue(FileRestoreWords.confirm(long).hasPrefix("‘" + String(repeating: "가", count: 40) + "…’"))
        XCTAssertEqual(FileRestoreWords.title(FileRestorePoint(turnID: "t", title: "", date: nil)), "글 없이 보낸 말")
    }

    #if canImport(AppKit)
    private func size<Content: View>(_ view: Content, width: CGFloat) -> CGSize {
        let measured = NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: width, height: 8_000))
        XCTAssertLessThanOrEqual(measured.width, width + 0.5)
        return measured
    }

    func testEveryStateFitsANarrowPhoneAndLongTextWraps() async {
        let now = Date()
        let blocks: [FileRestoreBlock?] = [nil] + FileRestoreBlock.allCases.map { Optional($0) }
        for block in blocks {
            let shown = makeWork(FakeFileRestore([.success(FileRestoreTimeline(points: [latest, earlier], block: block))]))
            await shown.open()?.value
            let points = block == nil ? [latest, earlier] : []
            let height = size(FileRestoreChoices(work: shown, points: points, now: now), width: 288).height
            XCTAssertGreaterThan(height, block == nil ? 48 * 2 : 48)
        }
        let standard = makeWork(FakeFileRestore([ready]))
        let viewer = makeWork(FakeFileRestore([ready]), viewOnly: true)
        XCTAssertGreaterThanOrEqual(size(FileRestoreAsk(work: standard), width: 320).height, 48)
        XCTAssertGreaterThan(
            size(FileRestoreAsk(work: viewer), width: 320).height, size(FileRestoreAsk(work: standard), width: 320).height
        )
        XCTAssertGreaterThanOrEqual(size(FileRestoreEntry(work: standard), width: 320).height, 48)
        XCTAssertGreaterThan(
            size(FileRestoreEntry(work: standard), width: 90).height, size(FileRestoreEntry(work: standard), width: 320).height
        )
    }

    func testARefusalIsShownUnderTheButton() async {
        let files = FakeFileRestore([ready], result: .success(.refused("보관한 대화라 되돌리지 않았어요.")))
        let shown = makeWork(files)
        let before = size(FileRestoreEntry(work: shown), width: 320).height
        await ask(shown, for: latest)
        await shown.confirm()?.value
        XCTAssertGreaterThan(size(FileRestoreEntry(work: shown), width: 320).height, before)
    }

    private func contentHeight(_ connection: ConnectionStore?) throws -> CGFloat {
        let session = ProjectSessionSummary(id: "s", projectId: "p1", title: "대화", status: "idle")
        let message = ProjectSessionMessage(
            id: "m-1", role: .assistant, content: Array(repeating: "긴 답변이에요.", count: 40).joined(separator: "\n\n")
        )
        let store = ProjectSessionStore(
            initialState: ProjectSessionState(sessionId: "s", session: session, messages: [message]),
            reducer: ProjectSessionReducer()
        ) { _, _ in }
        let view = ProjectSessionView(
            sessionId: "s", projectName: "", initialTitle: "", store: store, connectionStore: connection
        )
        let frame = NSRect(x: 0, y: 0, width: 390, height: 240)
        let host = NSHostingView(rootView: view.frame(width: frame.width, height: frame.height))
        host.frame = frame
        let window = NSWindow(contentRect: frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer {
            window.contentView = nil
            window.close()
        }
        host.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.1))
        host.layoutSubtreeIfNeeded()
        return try XCTUnwrap(documentHeights(in: host).max())
    }

    private func documentHeights(in view: NSView) -> [CGFloat] {
        let own = (view as? NSScrollView)?.documentView.map { [$0.frame.height] } ?? []
        return own + view.subviews.flatMap { documentHeights(in: $0) }
    }

    func testTheConversationScreenHasTheEntryOnlyWithAComputer() throws {
        let without = try contentHeight(nil)
        let with = try contentHeight(connection(try profile("desk")))
        XCTAssertGreaterThanOrEqual(with, without + 48)
    }
    #endif
}
