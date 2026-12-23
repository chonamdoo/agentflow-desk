#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import XCTest

@MainActor
final class BrowserWallRealServerTests: XCTestCase {
    func testEndingCompletesAndGivingUpCancelsTheRunAndReadonlyIsRefused() async throws {
        try await LiveDesk.run { desk in
            let phone = try await desk.pair(.standard).repository()
            let readonly = try await desk.pair(.readonly, shownAs: .standard).repository()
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
            await assertRefused("보기만 하는 휴대폰의 그만두기", codes: ["forbidden"]) {
                try await readonly.resolveBrowserWall(botId: botId, action: "abort", runId: given)
            }
            XCTAssertEqual(try state(given), "WAITING_HUMAN_WALL")
            try await phone.resolveBrowserWall(botId: botId, action: "abort", runId: given)
            XCTAssertEqual(try state(given), "CANCELLED")

            let ended = try await waitingRun()
            try await phone.resolveBrowserWall(botId: botId, action: "finish", runId: ended)
            XCTAssertEqual(try state(ended), "DONE")
        }
    }
}
#endif
