#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
private final class ReadAloudDriver: SpeechSynthesizerDriver {
    private(set) var spoken: [String] = []
    private(set) var isSpeaking = false
    private var token: UInt64 = 0
    var onFinished: (@MainActor (UInt64) -> Void)?

    func speak(_ text: String, language: String, token: UInt64) {
        spoken.append(text)
        isSpeaking = true
        self.token = token
    }

    func stopImmediate() {
        isSpeaking = false
    }

    func finish() {
        isSpeaking = false
        onFinished?(token)
    }
}

@MainActor
@Observable
private final class SessionSlot {
    var shown = true
}

private struct SessionSlotScreen: View {
    let slot: SessionSlot
    let store: ProjectSessionStore

    var body: some View {
        if slot.shown {
            ProjectSessionView(sessionId: "s", projectName: "", initialTitle: "", store: store)
        }
    }
}

@MainActor
@Observable
private final class BotFeed {
    var shown = true
    var conversationId = "c"
    var messages: [BotChatMessage] = []
    var loads = 0
    var phase = ScenePhase.active
}

private struct BotFeedScreen: View {
    let feed: BotFeed

    var body: some View {
        if feed.shown {
            BotLiveRunView(
                botId: "bot",
                botName: "도우미",
                runId: nil,
                activeConversationId: feed.conversationId,
                chatMessages: feed.messages,
                chatLoads: feed.loads,
                hasPendingApproval: false,
                onSendPrompt: { _, _, _, _ in },
                onSubmitForm: { _, _ in },
                onOpenApproval: { _ in },
                onOpenApprovals: {}
            )
            .environment(\.scenePhase, feed.phase)
        }
    }
}

@MainActor
final class ReadAloudScreenTests: XCTestCase {
    private let detailRoute = "GET /api/sessions/s"
    private let sendRoute = "POST /api/sessions/s/messages"
    private let heldSend = "desk.tail.ts.net POST /api/sessions/s/messages"
    private let stopRoute = "POST /api/sessions/s/interrupt"
    private let heldStop = "desk.tail.ts.net POST /api/sessions/s/interrupt"

    private struct Voice {
        let driver: ReadAloudDriver
        let reader: SpeechReader
        let defaults: UserDefaults
    }

    private struct Opened {
        let desk: ScreenActionDesk
        let store: ProjectSessionStore
        let screen: HostedScreen
        let slot: SessionSlot
    }

    private func makeVoice(quiet: Bool = false) throws -> Voice {
        let name = "read-aloud-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        addTeardownBlock { UserDefaults.standard.removePersistentDomain(forName: name) }
        defaults.set(true, forKey: DevicePreferences.readAloudKey)
        defaults.set(quiet, forKey: DevicePreferences.quietEnabledKey)
        let parts = Calendar.current.dateComponents([.hour, .minute], from: Date())
        let now = (parts.hour ?? 0) * 60 + (parts.minute ?? 0)
        defaults.set((now + 1380) % 1440, forKey: DevicePreferences.quietStartKey)
        defaults.set((now + 60) % 1440, forKey: DevicePreferences.quietEndKey)
        let driver = ReadAloudDriver()
        return Voice(driver: driver, reader: SpeechReader(driver: driver), defaults: defaults)
    }

    private func hosted(_ view: some View, _ voice: Voice) -> HostedScreen {
        HostedScreen(
            view
                .environment(\.readAloudReader, voice.reader)
                .environment(\.readAloudDefaults, voice.defaults)
                .environment(\.scenePhase, .active),
            width: 360
        )
    }

    private func draw(_ screen: HostedScreen) async {
        try? await Task.sleep(for: .milliseconds(100))
        screen.settle()
    }

    private func item(_ position: Int, _ body: String, turn: Int? = nil) -> String {
        #"{"turnId":"turn-\#(turn ?? position / 10)","position":\#(position),"item":\#(body)}"#
    }

    private func asked(_ position: Int, _ text: String) -> String {
        item(position, #"{"id":"u\#(position)","kind":"user_message","input":{"text":"\#(text)"}}"#)
    }

    private func answered(_ position: Int, _ text: String, turn: Int? = nil) -> String {
        item(position, #"{"id":"a\#(position)","kind":"assistant_message","text":"\#(text)"}"#, turn: turn)
    }

    private func detail(_ items: [String], status: String = "idle") -> String {
        #"{"session":{"id":"s","projectId":"p","title":"회의","status":"\#(status)","role":"pm","provider":"zeta-local"},"items":[\#(items.joined(separator: ","))]}"#
    }

    private func open(_ voice: Voice, items: [String], status: String = "idle") async throws -> Opened {
        let desk = try await ScreenActionDesk()
        desk.server.reply(detailRoute, detail(items, status: status))
        desk.server.reply(sendRoute, #"{"ok":true,"sessionId":"s","status":"running"}"#)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let slot = SessionSlot()
        let screen = hosted(SessionSlotScreen(slot: slot, store: store), voice)
        await waitForScreen("열린 대화") {
            screen.settle()
            return store.state.sessionId == "s" && !store.state.messages.isEmpty && !store.state.isFetching
        }
        await draw(screen)
        return Opened(desk: desk, store: store, screen: screen, slot: slot)
    }

    private func load(_ opened: Opened, _ items: [String], status: String = "idle") async {
        opened.desk.server.reply(detailRoute, detail(items, status: status))
        let before = opened.store.state.loads
        opened.store.send(.forceRefresh)
        await waitForScreen("새로 받음") {
            opened.screen.settle()
            return opened.store.state.loads > before && !opened.store.state.isFetching
        }
        await draw(opened.screen)
    }

    private func ask(_ opened: Opened, then items: [String], lastId: String) async {
        opened.desk.server.hold(heldSend)
        opened.store.send(.updateComposer("다음 지시"))
        opened.store.send(.sendMessage)
        await waitForScreen("보내는 중") { opened.desk.server.waiting(self.heldSend) == 1 }
        await draw(opened.screen)
        opened.desk.server.reply(detailRoute, detail(items))
        opened.desk.server.release(heldSend)
        await waitForScreen("보냄") { !opened.store.state.isSending }
        opened.store.send(.forceRefresh)
        await waitForScreen("새 답") {
            opened.screen.settle()
            return opened.store.state.messages.last?.id == lastId && !opened.store.state.isFetching
        }
        await draw(opened.screen)
    }

    private var before: [String] {
        [asked(0, "첫 지시"), answered(1, "전에 받은 답이에요.")]
    }

    func testTheFinishedConversationStaysSilentAndTheNextAnswerIsReadOnce() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        XCTAssertEqual(voice.driver.spoken, [])
        let after = before + [
            asked(10, "다음 지시"),
            item(11, #"{"id":"r11","kind":"reasoning","text":"속으로 하는 생각"}"#),
            item(12, #"{"id":"c12","kind":"command_execution","command":"cat x","output":"도구 출력"}"#),
            answered(13, "## 결과\\n- **신청 화면**을 고쳤어요.\\n```\\nrm -rf x\\n```")
        ]
        await ask(opened, then: after, lastId: "a13")
        XCTAssertEqual(voice.driver.spoken, ["결과 신청 화면을 고쳤어요."])
        opened.store.send(.forceRefresh)
        await draw(opened.screen)
        XCTAssertEqual(voice.driver.spoken.count, 1)
    }

    func testAFailedTurnReadsNothingAndTheNextAnswerIsStillRead() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        let failed = before + [
            asked(10, "다음 지시"),
            item(11, #"{"id":"e11","kind":"error","error":{"message":"실행이 중단됐어요"}}"#)
        ]
        await ask(opened, then: failed, lastId: "e11")
        XCTAssertEqual(voice.driver.spoken, [])
        XCTAssertFalse(voice.reader.isSpeaking)
        await ask(opened, then: failed + [asked(20, "다음 지시"), answered(21, "다시 됐어요.")], lastId: "a21")
        XCTAssertEqual(voice.driver.spoken, ["다시 됐어요."])
    }

    func testTheAnswerThatEndsWhileTheNextQuestionWaitsIsRead() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        let waiting = before + [asked(10, "질문1"), asked(20, "질문2")]
        await load(opened, waiting, status: "running")
        XCTAssertEqual(voice.driver.spoken, [])
        let first = waiting + [answered(21, "답1이에요.", turn: 1)]
        await load(opened, first, status: "running")
        XCTAssertEqual(voice.driver.spoken, ["답1이에요."])
        voice.driver.finish()
        await load(opened, first + [answered(22, "답2예요.", turn: 2)])
        XCTAssertEqual(voice.driver.spoken, ["답1이에요.", "답2예요."])
    }

    func testAnswersSavedTogetherAreReadInOrderOnceWithoutCuttingEachOther() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        let both = before + [asked(10, "질문1"), answered(11, "답1이에요."), asked(20, "질문2"), answered(21, "답2예요.")]
        await load(opened, both)
        XCTAssertEqual(voice.driver.spoken, ["답1이에요."])
        voice.driver.finish()
        XCTAssertEqual(voice.driver.spoken, ["답1이에요.", "답2예요."])
        voice.driver.finish()
        await load(opened, both)
        XCTAssertEqual(voice.driver.spoken, ["답1이에요.", "답2예요."])
    }

    func testAnAnswerThatEndedWhileTheChatWasClosedIsNotReadWhenItIsOpenedAgain() async throws {
        let voice = try makeVoice()
        let waiting = before + [asked(10, "다음 지시")]
        let opened = try await open(voice, items: waiting, status: "running")
        defer { opened.screen.close() }
        opened.slot.shown = false
        await draw(opened.screen)
        opened.desk.server.reply(detailRoute, detail(waiting + [answered(11, "나가 있을 때 끝난 답이에요.")]))
        let loads = opened.store.state.loads
        opened.slot.shown = true
        await waitForScreen("다시 연 대화") {
            opened.screen.settle()
            return opened.store.state.loads > loads && opened.store.state.messages.last?.id == "a11"
        }
        await draw(opened.screen)
        XCTAssertEqual(voice.driver.spoken, [])
    }

    func testAnAnswerSavedRightAfterStoppingIsNotReadButTheNextOneIs() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before + [asked(10, "다음 지시")], status: "running")
        defer { opened.screen.close() }
        let stopped = before + [asked(10, "다음 지시"), answered(11, "멈추기 직전에 끝난 답이에요.")]
        opened.desk.server.reply(stopRoute, #"{"ok":true,"sessionId":"s","status":"idle"}"#)
        opened.desk.server.hold(heldStop)
        opened.store.send(.interruptSession)
        await waitForScreen("멈추는 중") { opened.desk.server.waiting(self.heldStop) == 1 }
        await draw(opened.screen)
        let loads = opened.store.state.loads
        opened.desk.server.reply(detailRoute, detail(stopped))
        opened.desk.server.release(heldStop)
        await waitForScreen("멈춤") {
            opened.screen.settle()
            return opened.store.state.loads > loads && !opened.store.state.isInterrupting
                && !opened.store.state.isFetching
        }
        await draw(opened.screen)
        XCTAssertEqual(voice.driver.spoken, [])
        await load(opened, stopped + [asked(20, "대기 지시"), answered(21, "대기하던 답이에요.")])
        XCTAssertEqual(voice.driver.spoken, ["대기하던 답이에요."])
    }

    func testTurningTheSettingOffStopsReadingAndReadsNothingMore() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        let second = before + [asked(10, "다음 지시"), answered(11, "새 답이에요.")]
        await ask(opened, then: second, lastId: "a11")
        XCTAssertTrue(voice.reader.isSpeaking)
        voice.defaults.set(false, forKey: DevicePreferences.readAloudKey)
        await draw(opened.screen)
        XCTAssertFalse(voice.reader.isSpeaking)
        XCTAssertFalse(voice.driver.isSpeaking)
        await ask(opened, then: second + [asked(20, "다음 지시"), answered(21, "또 새 답이에요.")], lastId: "a21")
        XCTAssertEqual(voice.driver.spoken, ["새 답이에요."])
    }

    func testALongAnswerIsReadToTheEndAndVoiceInputStopsTheRest() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        voice.defaults.set(ReadAloudScope.full.rawValue, forKey: ReadAloudScope.key)
        let long = String(repeating: "이어지는 설명이에요. ", count: 100) + "마지막 문장이에요."
        await ask(opened, then: before + [asked(10, "다음 지시"), answered(11, long)], lastId: "a11")
        XCTAssertEqual(voice.driver.spoken, [long])
        XCTAssertTrue(voice.driver.isSpeaking)
        voice.reader.setRecordingActive(true)
        XCTAssertFalse(voice.driver.isSpeaking)
    }

    private let firstTwo = "첫 문장이에요. 둘째 문장이에요."

    private var longAnswer: String {
        firstTwo + " " + String(repeating: "이어지는 설명이에요. ", count: 40) + "마지막 문장이에요."
    }

    private func settings(_ voice: Voice, _ desk: ScreenActionDesk) -> HostedScreen {
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [desk.profile], activeProfileId: desk.profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let view = SettingsView(
            connection: connection,
            onOpenUsage: {},
            onOpenIncidents: {},
            onOpenCapabilities: {},
            onOpenResultCodes: {},
            onOpenDesignReference: { _ in },
            onPair: {}
        )
        return HostedScreen(view.defaultAppStorage(voice.defaults), width: 360, height: 4000)
    }

    func testALongAnswerFromAnUnknownProviderIsReadAsItsFirstTwoSentences() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        let answer = "<think>몰래 따져 봄. 더 따져 봄.</think>" + longAnswer
        await ask(opened, then: before + [asked(10, "다음 지시"), answered(11, answer)], lastId: "a11")
        XCTAssertEqual(voice.driver.spoken, [firstTwo])
    }

    func testTheScopeRowShowsOnlyWhileReadingIsOn() async throws {
        let voice = try makeVoice()
        voice.defaults.set(false, forKey: DevicePreferences.readAloudKey)
        let desk = try await ScreenActionDesk()
        let screen = settings(voice, desk)
        defer { screen.close() }
        await draw(screen)
        XCTAssertNil(screen.element("read-aloud-scope-summary"))
        XCTAssertNil(screen.element("read-aloud-scope-full"))
        XCTAssertTrue(screen.press("read-aloud-toggle"))
        await draw(screen)
        XCTAssertTrue(DevicePreferences.readAloud(voice.defaults))
        XCTAssertNotNil(screen.element("read-aloud-scope-summary"))
        XCTAssertNotNil(screen.element("read-aloud-scope-full"))
        XCTAssertEqual(ReadAloudScope.saved(in: voice.defaults), .summary)
    }

    func testAScopeChosenWhileReadingIsKeptAndUsedFromTheNextAnswer() async throws {
        let voice = try makeVoice()
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        let second = before + [asked(10, "다음 지시"), answered(11, longAnswer)]
        await ask(opened, then: second, lastId: "a11")
        XCTAssertEqual(voice.driver.spoken, [firstTwo])
        let chooser = settings(voice, opened.desk)
        await draw(chooser)
        XCTAssertTrue(chooser.press("read-aloud-scope-full"))
        await draw(chooser)
        chooser.close()
        await draw(opened.screen)
        XCTAssertEqual(ReadAloudScope.saved(in: voice.defaults), .full)
        XCTAssertTrue(voice.driver.isSpeaking)
        XCTAssertEqual(voice.driver.spoken, [firstTwo])
        voice.driver.finish()
        await ask(opened, then: second + [asked(20, "다음 지시"), answered(21, longAnswer)], lastId: "a21")
        XCTAssertEqual(voice.driver.spoken, [firstTwo, longAnswer])
    }

    func testQuietHoursReadNothing() async throws {
        let voice = try makeVoice(quiet: true)
        let opened = try await open(voice, items: before)
        defer { opened.screen.close() }
        await ask(opened, then: before + [asked(10, "다음 지시"), answered(11, "새 답이에요.")], lastId: "a11")
        XCTAssertEqual(voice.driver.spoken, [])
    }

    private func said(_ id: String, _ role: BotChatRole, _ content: String, _ phase: BotMessagePhase = .done) -> BotChatMessage {
        BotChatMessage(messageId: id, botId: "bot", role: role, content: content, phase: phase)
    }

    private func loaded(_ feed: BotFeed, _ screen: HostedScreen, _ messages: [BotChatMessage]) async {
        feed.messages = messages
        feed.loads += 1
        await draw(screen)
    }

    private func exchange(
        _ feed: BotFeed, _ screen: HostedScreen, _ number: Int, _ text: String, ending: BotMessagePhase = .done
    ) async {
        feed.messages += [said("u\(number)", .user, "지시"), said("a\(number)", .assistant, "", .pending)]
        await draw(screen)
        var messages = feed.messages
        messages[messages.count - 1] = said("a\(number)", .assistant, text, ending)
        await loaded(feed, screen, messages)
    }

    func testTheBotChatReadsOnceAndStopsForRecordingAnotherConversationAndLeaving() async throws {
        let voice = try makeVoice()
        let feed = BotFeed()
        let screen = hosted(BotFeedScreen(feed: feed), voice)
        defer { screen.close() }
        await draw(screen)
        await loaded(feed, screen, [said("u1", .user, "지시"), said("a1", .assistant, "전에 받은 답")])
        XCTAssertEqual(voice.driver.spoken, [])

        await exchange(feed, screen, 2, "새 답이에요.")
        await draw(screen)
        XCTAssertEqual(voice.driver.spoken, ["새 답이에요."])

        voice.reader.setRecordingActive(true)
        XCTAssertFalse(voice.driver.isSpeaking)
        await exchange(feed, screen, 3, "녹음 중에 온 답이에요.")
        voice.reader.setRecordingActive(false)
        await draw(screen)
        XCTAssertEqual(voice.driver.spoken.count, 1)

        await exchange(feed, screen, 4, "실패했어요.", ending: .failed)
        XCTAssertEqual(voice.driver.spoken.count, 1)
        XCTAssertFalse(voice.reader.isSpeaking)

        await exchange(feed, screen, 5, "다음 답이에요.")
        XCTAssertTrue(voice.reader.isSpeaking)
        feed.conversationId = "other"
        feed.messages = []
        await draw(screen)
        XCTAssertFalse(voice.driver.isSpeaking)
        await loaded(feed, screen, [said("o1", .user, "지시"), said("o2", .assistant, "다른 대화의 옛 답")])
        XCTAssertEqual(voice.driver.spoken, ["새 답이에요.", "다음 답이에요."])

        await exchange(feed, screen, 6, "다른 대화의 새 답이에요.")
        XCTAssertTrue(voice.driver.isSpeaking)
        feed.shown = false
        await draw(screen)
        XCTAssertFalse(voice.driver.isSpeaking)
    }

    func testABotAnswerThatEndedWhileTheChatWasClosedIsNotReadWhenItIsOpenedAgain() async throws {
        let voice = try makeVoice()
        let feed = BotFeed()
        let screen = hosted(BotFeedScreen(feed: feed), voice)
        defer { screen.close() }
        await draw(screen)
        await loaded(feed, screen, [said("u1", .user, "지시"), said("a1", .assistant, "", .pending)])
        feed.shown = false
        await draw(screen)
        feed.shown = true
        await draw(screen)
        await loaded(feed, screen, [said("u1", .user, "지시"), said("a1", .assistant, "나가 있을 때 끝난 답")])
        XCTAssertEqual(voice.driver.spoken, [])
    }

    func testAnAnswerThatEndedWhileTheAppWasAwayIsNotReadOnReturn() async throws {
        let voice = try makeVoice()
        let feed = BotFeed()
        let screen = hosted(BotFeedScreen(feed: feed), voice)
        defer { screen.close() }
        await draw(screen)
        await loaded(feed, screen, [said("u1", .user, "지시"), said("a1", .assistant, "", .pending)])
        feed.phase = .background
        await draw(screen)
        await loaded(feed, screen, [said("u1", .user, "지시"), said("a1", .assistant, "자리를 비운 새 끝난 답")])
        feed.phase = .active
        await draw(screen)
        await loaded(feed, screen, [said("u1", .user, "지시"), said("a1", .assistant, "자리를 비운 새 끝난 답")])
        XCTAssertEqual(voice.driver.spoken, [])
    }
}
#endif
