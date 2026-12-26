#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import XCTest

@MainActor
final class BrowserWallRealServerTests: XCTestCase {
    private func makeStores(for phone: PairedPhone) -> AppStores {
        Container.shared.manager.reset()
        Scope.singleton.reset()
        Container.shared.apiClient.register { phone.api }
        Container.shared.remoteProfileStore.register { phone.profiles }
        Container.shared.biometricSigner.register { RealServerStubSigner() }
        return AppStores(receivesSystemNotifications: false)
    }

    private func resetContainer() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    func testEndingCompletesAndGivingUpCancelsTheRunAndReadonlyIsRefused() async throws {
        defer { resetContainer() }
        try await LiveDesk.run { desk in
            let readonly = try await desk.pair(.readonly, shownAs: .standard)
            let botId = try await desk.makeBot("wall-bot")
            @MainActor func state(_ runId: String) throws -> String { try desk.sql("SELECT state FROM bot_runs WHERE run_id = '\(runId)';") }
            @MainActor func waitingRun() async throws -> String {
                let made = try await desk.call("POST", "/api/bots/\(botId)/runs", ["prompt": "HOLD_TURN_MARKER"])
                let runId = try XCTUnwrap(made["runId"] as? String)
                try await desk.wait("실행 시작") { try state(runId) == "RUNNING" }
                try desk.sql("UPDATE bot_runs SET state = 'WAITING_HUMAN_WALL' WHERE run_id = '\(runId)';")
                return runId
            }

            let given = try await waitingRun()
            let readonlyStores = makeStores(for: readonly)
            readonlyStores.bots.send(.resolveBrowserWall(botId: botId, action: "abort", runId: given, wallAt: "t-ro"))
            try await desk.wait("보기 전용 그만두기 거절") {
                guard let req = readonlyStores.bots.state.browserWallRequestByBotId[botId],
                      req.answers(runId: given, wallAt: "t-ro") else {
                    return false
                }
                if case .failed = req.phase { return true }
                return false
            }
            let failureMessage = try XCTUnwrap(readonlyStores.bots.state.browserWallRequestByBotId[botId]?.failureMessage)
            let expectedForbidden = UserFacingCopy.refusalMessageKo(code: "forbidden", fallback: "")
            let expectedReadonly = UserFacingCopy.refusalMessageKo(code: "mobile_readonly", fallback: "")
            XCTAssertTrue(
                failureMessage == expectedForbidden
                    || failureMessage == expectedReadonly
                    || failureMessage.contains("보기 전용"),
                "권한 거절 문구와 다릅니다: \(failureMessage)"
            )
            await assertRefused("보기 전용 기기 그만두기 권한 거절", codes: ["forbidden", "mobile_readonly"]) {
                try await readonly.repository().resolveBrowserWall(botId: botId, action: "abort", runId: given)
            }
            XCTAssertEqual(try state(given), "WAITING_HUMAN_WALL")

            let phone = try await desk.pair(.standard)
            let stores = makeStores(for: phone)
            stores.bots.send(.resolveBrowserWall(botId: botId, action: "abort", runId: given, wallAt: "t-abort"))
            try await desk.wait("그만두기 수락") {
                stores.bots.state.browserWallRequestByBotId[botId]?.answers(runId: given, wallAt: "t-abort") == true
                    && stores.bots.state.browserWallRequestByBotId[botId]?.phase == .accepted
            }
            XCTAssertEqual(try state(given), "CANCELLED")

            let ended = try await waitingRun()
            stores.bots.send(.resolveBrowserWall(botId: botId, action: "finish", runId: ended, wallAt: "t-finish"))
            try await desk.wait("작업 끝내기 수락") {
                stores.bots.state.browserWallRequestByBotId[botId]?.answers(runId: ended, wallAt: "t-finish") == true
                    && stores.bots.state.browserWallRequestByBotId[botId]?.phase == .accepted
            }
            XCTAssertEqual(try state(ended), "DONE")
        }
    }
}
#endif
