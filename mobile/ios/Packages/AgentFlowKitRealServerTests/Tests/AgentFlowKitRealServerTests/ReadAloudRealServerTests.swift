#if os(macOS)
@testable import AgentFlowAGUI
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import SwiftUI
import XCTest

@MainActor
private final class RealReadAloudDriver: SpeechSynthesizerDriver {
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

private struct RealBotFeedScreen: View {
    let store: BotsStore
    let botId: String

    var body: some View {
        BotLiveRunView(
            botId: botId,
            botName: "읽기 도우미",
            runId: nil,
            activeConversationId: store.state.chatConversationIdByBotId[botId],
            chatMessages: store.state.chatMessagesByBotId[botId] ?? [],
            chatLoads: store.state.chatLoadsByBotId[botId] ?? 0,
            hasPendingApproval: false,
            onSendPrompt: { _, _, _, _ in },
            onSubmitForm: { _, _ in },
            onOpenApproval: { _ in },
            onOpenApprovals: {}
        )
    }
}

private actor DoneNotices {
    private(set) var ids: [String] = []

    func add(_ id: String) { ids.append(id) }
}

@MainActor
final class ReadAloudRealServerTests: XCTestCase {
    private static let spoken = "결과 신청 화면을 고쳤어요."

    private static let providerScript = #"""
    #!/bin/sh
    set -eu
    CLI_ARGS="$*"
    INPUT=$(cat 2>/dev/null || true)
    ANSWER='## 결과\n- **신청 화면**을 고쳤어요.\n```\nrm -rf x\n```'
    case "$CLI_ARGS" in
      *exec*)
        printf '%s\n' '{"type":"thread.started","thread_id":"ios-read-aloud-thread"}'
        printf '%s\n' '{"type":"item.completed","item":{"id":"r1","type":"reasoning","text":"속으로 하는 생각"}}'
        printf '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"%s"}}\n' "$ANSWER"
        printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
        ;;
      *)
        printf '{"type":"result","subtype":"success","session_id":"ios-read-aloud","result":"%s"}\n' "$ANSWER"
        ;;
    esac
    """#

    private static var longProviderScript: String {
        providerScript.replacingOccurrences(
            of: "을 고쳤어요.",
            with: "을 고쳤어요. 둘째 문장이에요. " + String(repeating: "이어지는 설명이에요. ", count: 40)
        )
    }

    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private func startServer(script: String) throws -> sending RealAfDeskServerHandle {
        guard let binary = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: binary) else {
            XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
            throw CocoaError(.fileNoSuchFile)
        }
        return try RealAfDeskServerHandle.start(
            serverBinPath: binary,
            migrationsDir: repoRootFromTestFile()
                .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true),
            providerScriptOverride: script
        )
    }

    private static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    private struct Desk: Sendable {
        let baseURL: URL
        let token: String

        init(_ server: RealAfDeskServerHandle) {
            baseURL = server.baseURL
            token = server.token
        }
    }

    private func pairedToken(_ server: Desk, scope: MobileScope) async throws -> String {
        let (pairStatus, pairBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: server.token,
            body: ["allowLoopback": true, "scope": scope.rawValue]
        )
        XCTAssertEqual(pairStatus, 200)
        let code = try XCTUnwrap(pairBody["code"] as? String)
        let (exchangeStatus, exchangeBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: ["code": code, "scope": scope.rawValue, "deviceName": "iOS RealServer ReadAloud", "platform": "ios"]
        )
        XCTAssertEqual(exchangeStatus, 200)
        return try XCTUnwrap(exchangeBody["sessionToken"] as? String)
    }

    private func signedIn(
        _ server: Desk
    ) async throws -> (RemoteProfileStore, LiveAgentFlowRepository) {
        let (setupStatus, _) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/setup/complete"),
            token: server.token,
            body: [:]
        )
        XCTAssertLessThan(setupStatus, 300)
        let token = try await pairedToken(server, scope: .standard)
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "RealServerReadAloud",
            baseURL: server.baseURL,
            scope: .standard
        )
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        let repository = LiveAgentFlowRepository(
            apiClient: AgentFlowAPIClient(), profileStore: profiles, signer: RealServerStubSigner()
        )
        return (profiles, repository)
    }

    private func hosted(_ view: some View, _ driver: RealReadAloudDriver) throws -> HostedReadAloud {
        let name = "read-aloud-real-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        addTeardownBlock { UserDefaults.standard.removePersistentDomain(forName: name) }
        defaults.set(true, forKey: DevicePreferences.readAloudKey)
        defaults.set(false, forKey: DevicePreferences.quietEnabledKey)
        return HostedReadAloud(
            view
                .environment(\.readAloudReader, SpeechReader(driver: driver))
                .environment(\.readAloudDefaults, defaults)
                .environment(\.scenePhase, .active)
        )
    }

    private func wait(_ message: String, _ condition: () -> Bool) async throws {
        let limit = Date().addingTimeInterval(30)
        while Date() < limit {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    func testAProjectAnswerFromTheServerIsReadOnce() async throws {
        try await readOneProjectAnswer(script: Self.providerScript, expected: Self.spoken)
    }

    func testALongProjectAnswerFromTheServerIsReadAsItsFirstTwoSentences() async throws {
        try await readOneProjectAnswer(script: Self.longProviderScript, expected: Self.spoken + " 둘째 문장이에요.")
    }

    private func readOneProjectAnswer(script: String, expected: String) async throws {
        let server = try startServer(script: script)
        do {
            let (_, repository) = try await signedIn(Desk(server))
            let projectDir = server.rootDir.appendingPathComponent("read-project", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            try "# read\n".write(to: projectDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
            let (_, projectBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((projectBody["project"] as? [String: Any])?["id"] as? String)
            let (_, started) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "provider": "codex",
                    "purpose": "Read aloud ios e2e",
                    "input": ["text": "첫 지시"]
                ]
            )
            let sessionId = try XCTUnwrap(started["sessionId"] as? String)

            let driver = RealReadAloudDriver()
            let store = AppStores.makeProjectSessionStore(projectRepo: repository)
            let screen = try hosted(
                ProjectSessionView(sessionId: sessionId, projectName: "read", initialTitle: "", store: store), driver
            )
            defer { screen.close() }
            try await wait("첫 답") {
                screen.settle()
                return store.state.messages.contains { $0.role == .assistant }
                    && !store.state.isTurnInFlight && !store.state.isFetching
            }
            try await Task.sleep(for: .milliseconds(300))
            screen.settle()
            let spokenBeforeSending = driver.spoken.count
            driver.finish()
            let answersBefore = store.state.messages.filter { $0.role == .assistant }.count

            store.send(.updateComposer("둘째 지시"))
            store.send(.sendMessage)
            try await wait("둘째 답을 읽음") {
                screen.settle()
                return store.state.messages.filter { $0.role == .assistant }.count > answersBefore
                    && driver.spoken.count > spokenBeforeSending
            }
            XCTAssertEqual(Array(driver.spoken.dropFirst(spokenBeforeSending)), [expected])
            store.send(.forceRefresh)
            try await Task.sleep(for: .seconds(1))
            screen.settle()
            XCTAssertEqual(driver.spoken.count, spokenBeforeSending + 1)

            let readonly = try await pairedToken(Desk(server), scope: .readonly)
            let (deniedStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/messages"),
                token: readonly,
                body: ["input": ["text": "읽기 전용"], "whenBusy": "queue"]
            )
            XCTAssertEqual(deniedStatus, 403)

            await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }

    func testABotAnswerAndItsDoneNoticeFromTheServerAreReadOnce() async throws {
        let server = try startServer(script: Self.providerScript)
        do {
            let (profiles, repository) = try await signedIn(Desk(server))
            let (botStatus, botBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/bots"),
                token: server.token,
                body: ["displayName": "읽기 도우미", "role": "helper", "kind": "assistant", "autonomyLevel": 1]
            )
            XCTAssertLessThan(botStatus, 300)
            let botId = try XCTUnwrap(
                (botBody["bot"] as? [String: Any])?["botId"] as? String ?? botBody["botId"] as? String
            )

            let notices = DoneNotices()
            let realtime = LiveDeskRoomRealtimeClient(profileStore: profiles)
            let listening = Task {
                for await event in realtime.streamProgressEvents(botId: botId, runId: nil) {
                    if case .botChatMessage(let message, _) = event, message.phase == .done {
                        await notices.add(message.messageId)
                    }
                }
            }
            defer { listening.cancel() }
            try await Task.sleep(for: .seconds(1))

            let first = try await send(repository, botId: botId, prompt: "첫 지시", conversationId: nil)
            let conversationId = try XCTUnwrap(first.conversationId)
            var thread = try await finished(repository, botId: botId, conversationId: conversationId, count: 1)

            let store = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { effect, dispatch in
                guard case .fetchBotMessages(let targetBotId, let targetConversationId, let generation) = effect else { return }
                Task { @MainActor in
                    do {
                        let fetched = try await repository.fetchBotMessages(
                            botId: targetBotId,
                            conversationId: targetConversationId
                        )
                        dispatch(.botMessagesLoaded(
                            botId: targetBotId,
                            requestedConversationId: targetConversationId,
                            generation: generation,
                            thread: fetched
                        ))
                    } catch {
                        dispatch(.botMessagesFailed(
                            botId: targetBotId,
                            requestedConversationId: targetConversationId,
                            generation: generation,
                            message: error.localizedDescription
                        ))
                    }
                }
            }
            store.send(.selectBotConversation(botId: botId, conversationId: conversationId))
            let driver = RealReadAloudDriver()
            let screen = try hosted(RealBotFeedScreen(store: store, botId: botId), driver)
            defer { screen.close() }
            try await Task.sleep(for: .milliseconds(300))
            screen.settle()
            let initialLoads = store.state.chatLoadsByBotId[botId] ?? 0
            store.send(.loadBotMessages(botId: botId, conversationId: conversationId))
            try await wait("첫 봇 대화 목록") {
                screen.settle()
                return (store.state.chatLoadsByBotId[botId] ?? 0) > initialLoads
            }
            try await Task.sleep(for: .milliseconds(300))
            screen.settle()
            XCTAssertEqual(driver.spoken, [])

            _ = try await send(repository, botId: botId, prompt: "둘째 지시", conversationId: conversationId)
            let midLoads = store.state.chatLoadsByBotId[botId] ?? 0
            store.send(.loadBotMessages(botId: botId, conversationId: conversationId))
            try await wait("중간 봇 대화 목록") {
                screen.settle()
                return (store.state.chatLoadsByBotId[botId] ?? 0) > midLoads
            }
            thread = try await finished(repository, botId: botId, conversationId: conversationId, count: 2)
            let doneLoads = store.state.chatLoadsByBotId[botId] ?? 0
            store.send(.loadBotMessages(botId: botId, conversationId: conversationId))
            try await wait("봇 답을 읽음") {
                screen.settle()
                return (store.state.chatLoadsByBotId[botId] ?? 0) > doneLoads && !driver.spoken.isEmpty
            }
            XCTAssertEqual(driver.spoken, [Self.spoken])
            let repeatLoads = store.state.chatLoadsByBotId[botId] ?? 0
            store.send(.loadBotMessages(botId: botId, conversationId: conversationId))
            try await wait("중복 봇 대화 목록") {
                screen.settle()
                return (store.state.chatLoadsByBotId[botId] ?? 0) > repeatLoads
            }
            try await Task.sleep(for: .milliseconds(300))
            screen.settle()
            XCTAssertEqual(driver.spoken.count, 1)

            let answerId = try XCTUnwrap(SpokenAnswer.all(in: thread.messages).last?.id)
            let limit = Date().addingTimeInterval(10)
            while Date() < limit, await !notices.ids.contains(answerId) {
                try await Task.sleep(for: .milliseconds(50))
            }
            let announced = await notices.ids
            XCTAssertTrue(announced.contains(answerId))

            await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }

    private func send(
        _ repository: LiveAgentFlowRepository, botId: String, prompt: String, conversationId: String?
    ) async throws -> BotChatSendResult {
        try await repository.sendBotChatMessage(
            botId: botId,
            prompt: prompt,
            conversationId: conversationId,
            model: nil,
            attachments: [],
            deepDrill: nil,
            materialRef: nil
        )
    }

    private func finished(
        _ repository: LiveAgentFlowRepository, botId: String, conversationId: String, count: Int
    ) async throws -> BotChatThread {
        let limit = Date().addingTimeInterval(30)
        var thread = try await repository.fetchBotMessages(botId: botId, conversationId: conversationId)
        while Date() < limit {
            if thread.messages.filter({ $0.role == .assistant && $0.phase == .done }).count >= count { return thread }
            try await Task.sleep(for: .milliseconds(50))
            thread = try await repository.fetchBotMessages(botId: botId, conversationId: conversationId)
        }
        XCTFail("봇 답 \(count)개가 끝나지 않았습니다")
        return thread
    }
}

@MainActor
private final class HostedReadAloud {
    private let window: NSWindow

    init(_ view: some View) {
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 390, height: 844),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: AnyView(view))
        settle()
    }

    func settle() {
        window.contentView?.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.02))
    }

    func close() {
        window.close()
    }
}
#endif
