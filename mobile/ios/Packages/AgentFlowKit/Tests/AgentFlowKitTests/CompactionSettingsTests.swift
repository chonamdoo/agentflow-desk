#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class CompactionSettingsTests: XCTestCase {
    private let read = "GET /api/settings"
    private let write = "PATCH /api/settings"

    private func settings(auto: String = "null", idle: String = "") -> String {
        #"{"compaction":{"autoCompactThresholdPercent":\#(auto)\#(idle)}}"#
    }

    private func idle(_ enabled: Bool, _ percent: Int = 50) -> String {
        #","idleCompactEnabled":\#(enabled),"idleCompactMinUsedPercent":\#(percent)"#
    }

    private func client(_ desk: ScreenActionDesk) -> WorkspaceClient {
        WorkspaceClient(api: desk.api, profiles: desk.profiles, host: desk.profile)
    }

    private func screen(
        _ desk: ScreenActionDesk, canWrite: Bool = true, isReadOnly: Bool = false, colorScheme: ColorScheme = .light
    ) async -> HostedScreen {
        let screen = HostedScreen(
            CompactionSettings(client: client(desk), canWrite: canWrite, isReadOnly: isReadOnly),
            colorScheme: colorScheme, width: 320, height: 800
        )
        await waitForScreen("압축 설정") {
            screen.settle()
            return screen.element("compaction-auto") != nil
        }
        return screen
    }

    private func body(_ request: ScreenActionRequest?) throws -> NSDictionary? {
        try JSONSerialization.jsonObject(with: Data(XCTUnwrap(request).body.utf8)) as? NSDictionary
    }

    func testEachChangeSendsOneFieldAndIsReadBack() async throws {
        let desk = try await ScreenActionDesk()
        let client = client(desk)
        desk.server.reply(write, "{}")
        desk.server.reply(read, settings(auto: "75", idle: idle(true, 60)))
        let changes: [(CompactionChange, NSDictionary)] = [
            (.auto(75), ["compaction": ["autoCompactThresholdPercent": 75]]),
            (.idleEnabled(true), ["compaction": ["idleCompactEnabled": true]]),
            (.idlePercent(60), ["compaction": ["idleCompactMinUsedPercent": 60]])
        ]
        for (change, expected) in changes {
            let saved = try await client.changeCompaction(change)
            XCTAssertEqual(saved.autoPercent, 75)
            XCTAssertEqual(try body(desk.server.requests(write).last), expected)
        }
        do {
            _ = try await client.changeCompaction(.auto(nil))
            XCTFail("저장되지 않은 값을 저장됐다고 했습니다")
        } catch {
            XCTAssertEqual(try body(desk.server.requests(write).last), ["compaction": ["autoCompactThresholdPercent": NSNull()]])
        }
    }

    func testAServerWithoutIdleCompactionShowsOnlyTheAutomaticOne() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(read, settings())
        let old = await screen(desk)
        XCTAssertNil(old.element("compaction-idle-switch"))
        XCTAssertNil(old.element("compaction-read-only"))
        old.close()

        desk.server.reply(read, settings(idle: idle(false)))
        let off = await screen(desk, colorScheme: .dark)
        XCTAssertNotNil(off.element("compaction-idle-switch"))
        XCTAssertNil(off.element("compaction-idle"))
        off.close()

        desk.server.reply(read, settings(idle: idle(true)))
        let on = await screen(desk)
        XCTAssertNotNil(on.element("compaction-idle"))
        on.close()
    }

    func testTheSwitchKeepsItsNameAndTurnsIdleCompactionOnOnce() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(read, settings(idle: idle(false)))
        desk.server.reply(write, "{}")
        let screen = await screen(desk)
        defer { screen.close() }
        XCTAssertTrue(screen.isEnabled("compaction-idle-switch"))
        desk.server.reply(read, settings(idle: idle(true)))
        XCTAssertTrue(screen.press("compaction-idle-switch"))
        await waitForScreen("켜기") {
            screen.settle()
            return screen.element("compaction-idle") != nil
        }
        XCTAssertEqual(desk.server.requests(write).count, 1)
        XCTAssertEqual(try body(desk.server.requests(write).last), ["compaction": ["idleCompactEnabled": true]])
    }

    func testAReadonlyPhoneSeesTheValueAndIsToldWhy() async throws {
        let desk = try await ScreenActionDesk(scope: .readonly)
        desk.server.reply(read, settings(auto: "75", idle: idle(true)))
        let screen = await screen(desk, canWrite: false, isReadOnly: true)
        defer { screen.close() }
        XCTAssertFalse(screen.press("compaction-auto"))
        XCTAssertFalse(screen.isEnabled("compaction-idle-switch"))
        XCTAssertNotNil(screen.element("compaction-read-only"))
        do {
            _ = try await client(desk).changeCompaction(.auto(50))
            XCTFail("보기만 권한으로 저장했습니다")
        } catch {}
        XCTAssertTrue(desk.server.requests(write).isEmpty)
    }

    func testAConnectionProblemIsNotCalledReadOnly() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(read, settings(auto: "75", idle: idle(true)))
        let screen = await screen(desk, canWrite: false)
        defer { screen.close() }
        XCTAssertFalse(screen.press("compaction-auto"))
        XCTAssertNotNil(screen.element("compaction-disconnected"))
        XCTAssertNil(screen.element("compaction-read-only"))
    }

    func testRetryWaitsUntilTheSaveFinishes() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(read, settings(idle: idle(false)))
        desk.server.reply(write, status: 500, #"{"error":{"code":"internal","message":"오류"}}"#)
        let screen = await screen(desk)
        defer { screen.close() }
        XCTAssertTrue(screen.press("compaction-idle-switch"))
        await waitForScreen("저장 실패") {
            screen.settle()
            return screen.isEnabled("compaction-retry")
        }
        let held = "desk.tail.ts.net \(write)"
        desk.server.hold(held)
        XCTAssertTrue(screen.press("compaction-idle-switch"))
        await waitForScreen("보내는 중") { desk.server.waiting(held) == 1 }
        screen.settle()
        XCTAssertFalse(screen.press("compaction-retry"))
        desk.server.release(held)
        await waitForScreen("다시 누를 수 있음") {
            screen.settle()
            return screen.isEnabled("compaction-retry")
        }
    }

    func testTheSameSettingWorksWithAnyProvider() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(write, "{}")
        for provider in ["claude", "codex", "agy", "local-llm"] {
            desk.server.reply(read, #"{"defaultProvider":"\#(provider)","compaction":{"autoCompactThresholdPercent":75\#(idle(true))}}"#)
            let loaded = try await client(desk).compactionPolicy()
            XCTAssertEqual(loaded.autoPercent, 75, provider)
            XCTAssertEqual(loaded.idle?.enabled, true, provider)
            _ = try await client(desk).changeCompaction(.auto(75))
            XCTAssertEqual(
                try body(desk.server.requests(write).last), ["compaction": ["autoCompactThresholdPercent": 75]], provider
            )
        }
    }

    func testARefusedChangeKeepsTheSavedValueAndSaysWhy() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(read, settings(auto: "75"))
        desk.server.reply(write, status: 403, #"{"error":{"code":"readonly_forbidden","message":"denied"}}"#)
        let model = CompactionSettingsModel()
        await model.load(client(desk))
        let saved = await model.apply(.auto(50), client(desk))
        XCTAssertFalse(saved)
        XCTAssertEqual(model.policy?.autoPercent, 75)
        XCTAssertEqual(model.failure?.contains("승인·검토 권한으로 다시 연결해 주세요."), true)
    }

    func testTheEditorSavesAPresetOnceAndCloses() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(read, settings(auto: "75"))
        let model = CompactionSettingsModel()
        await model.load(client(desk))
        var closed = 0
        let screen = HostedScreen(
            CompactionPercentEditor(editor: .auto, policy: model.policy, model: model, client: client(desk)) { closed += 1 },
            width: 320, height: 700
        )
        defer { screen.close() }
        await waitForScreen("고르기") {
            screen.settle()
            return screen.element("compaction-percent-50") != nil
        }
        desk.server.reply(write, "{}")
        desk.server.reply(read, settings(auto: "50"))
        XCTAssertTrue(screen.press("compaction-percent-50"))
        XCTAssertTrue(screen.press("compaction-percent-save"))
        await waitForScreen("저장") { closed == 1 }
        XCTAssertEqual(desk.server.requests(write).count, 1)
        XCTAssertEqual(model.policy?.autoPercent, 50)
    }

    func testTheComposerKeepsThePerConversationThresholdAndCompactsNow() async throws {
        let desk = try await ScreenActionDesk()
        let usage = ComposerUsage(
            usageStatus: "observed", usedTokens: 10, remainingTokens: 90, contextWindowTokens: 100, usedPercent: 10,
            compaction: SessionCompactionPolicy(source: "session_override", thresholdPercent: 70)
        )
        func panel(_ sessionID: String, canMutate: Bool = true, busy: Bool = false) -> HostedScreen {
            HostedScreen(ContextUsageDetailPanel(
                scope: ComposerUsageScope(profile: desk.profile, sessionID: sessionID), usage: usage, busy: busy,
                canMutate: canMutate, compactionRepository: desk.repository
            ), width: 320)
        }
        let compact = "context-compaction-compact-now-button"
        for (canMutate, busy, enabled) in [(true, false, true), (false, false, false), (true, true, false)] {
            let screen = panel("s1", canMutate: canMutate, busy: busy)
            XCTAssertEqual(screen.isEnabled(compact), enabled, "\(canMutate) \(busy)")
            XCTAssertNotNil(screen.element("context-compaction-threshold-field"))
            XCTAssertEqual(screen.isEnabled("context-compaction-provider-button"), canMutate, "\(canMutate) \(busy)")
            screen.close()
        }
        let bot = panel("bot:b1")
        XCTAssertNil(bot.element(compact))
        XCTAssertNotNil(bot.element("context-compaction-counts"))
        bot.close()
        XCTAssertTrue(desk.server.requests("POST /api/sessions/s1/compact").isEmpty)
    }
}
#endif
