#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import XCTest

@MainActor
final class BotDecisionRealServerTests: XCTestCase {
    func testConfirmingOneDecisionKeepsWhatWasAddedAfterTheScreenLoaded() async throws {
        try await LiveDesk.run { desk in
            let phone = try await desk.pair(.standard)
            let stale = try await desk.pair(.readonly, shownAs: .standard)
            let client = LiveBotDashboardMemoryClient(api: phone.api, profileStore: phone.profiles)
            let botId = try await desk.makeBot("decision-bot")
            let preview = try await client.previewDashboard(
                botId: botId, goal: "봄 모집",
                milestones: [BotDashboardMilestone(milestoneId: "m1", title: "문구", status: .inProgress)]
            )
            _ = try await client.confirmDashboard(botId: botId, input: BotDashboardConfirmInput(previewSha256: preview.previewSha256))
            func item(_ title: String) -> [String: Any] {
                ["title": title, "reason": "회의", "status": "open", "evidenceLinks": [String]()]
            }
            func stored() async throws -> [String] {
                try await client.fetchDashboard(botId: botId).decisionItems.map { "\($0.title) \($0.status.rawValue)" }.sorted()
            }
            @MainActor func screen(_ phone: PairedPhone) async -> (BotDashboardMemoryViewModel, LiveBotDashboardMemoryClient) {
                let client = LiveBotDashboardMemoryClient(api: phone.api, profileStore: phone.profiles)
                let model = BotDashboardMemoryViewModel()
                await model.loadAll(
                    botId: botId, hostId: phone.profile.id, canMutate: true, mutationDisabledReason: nil, client: client
                )
                return (model, client)
            }

            try await desk.call("POST", "/api/bots/\(botId)/dashboard/decisions", ["decisionItems": [item("가격"), item("날짜")]])
            let (model, _) = await screen(phone)
            let (refused, refusedClient) = await screen(stale)
            let price = try XCTUnwrap(model.dashboard?.decisionItems.first { $0.title == "가격" })
            let refusedResult = await refused.updateDecisionStatus(item: price, to: .resolved, client: refusedClient)
            XCTAssertFalse(refusedResult)
            XCTAssertEqual(refused.dashboard?.decisionItems.count, 2)
            XCTAssertNotNil(refused.mutationError)
            let untouched = try await stored()
            XCTAssertEqual(untouched, ["가격 open", "날짜 open"])

            let saved = try await client.fetchDashboard(botId: botId).decisionItems.map { existing -> [String: Any] in
                item(existing.title).merging(["itemId": existing.itemId]) { _, new in new }
            }
            try await desk.call("POST", "/api/bots/\(botId)/dashboard/decisions", ["decisionItems": saved + [item("장소")]])
            XCTAssertEqual(model.dashboard?.decisionItems.count, 2)
            let confirmed = await model.updateDecisionStatus(item: price, to: .resolved, client: client)
            XCTAssertTrue(confirmed)
            let after = try await stored()
            XCTAssertEqual(after, ["가격 resolved", "날짜 open", "장소 open"])

            try await desk.call("POST", "/api/bots/\(botId)/dashboard/decisions", ["decisionItems": [item("가격"), item("날짜")]])
            try desk.sql("""
            UPDATE bot_dashboards
            SET decision_items_json = json_set(decision_items_json, '$[0].itemId', 'dec-1', '$[1].itemId', 'dec-1')
            WHERE bot_id = '\(botId)';
            """)
            let storedNumbers = try desk.sql("""
            SELECT json_extract(decision_items_json, '$[0].itemId') || ',' || json_extract(decision_items_json, '$[1].itemId')
            FROM bot_dashboards WHERE bot_id = '\(botId)';
            """)
            XCTAssertEqual(storedNumbers, "dec-1,dec-1")
            let (twins, _) = await screen(phone)
            XCTAssertEqual(twins.dashboard?.decisionItems.map(\.itemId), ["dec-1", "dec-2"])
            let date = try XCTUnwrap(twins.dashboard?.decisionItems.first { $0.title == "날짜" })
            let closed = await twins.updateDecisionStatus(item: date, to: .dismissed, client: client)
            XCTAssertTrue(closed, twins.mutationError ?? "")
            let afterTwins = try await stored()
            XCTAssertEqual(afterTwins, ["가격 open", "날짜 dismissed"])
        }
    }
}
#endif
