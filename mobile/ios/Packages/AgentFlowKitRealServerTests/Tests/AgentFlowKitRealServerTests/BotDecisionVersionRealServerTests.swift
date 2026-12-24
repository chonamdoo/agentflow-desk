#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import XCTest

@MainActor
final class BotDecisionVersionRealServerTests: XCTestCase {
    func testAListReadBeforeAnotherSaveIsRefusedAndNothingIsLost() async throws {
        try await LiveDesk.run { desk in
            let phone = try await desk.pair(.standard)
            let client = LiveBotDashboardMemoryClient(api: phone.api, profileStore: phone.profiles)
            let botId = try await desk.makeBot("decision-version-bot")
            let preview = try await client.previewDashboard(
                botId: botId, goal: "봄 모집",
                milestones: [BotDashboardMilestone(milestoneId: "m1", title: "문구", status: .inProgress)]
            )
            _ = try await client.confirmDashboard(botId: botId, input: BotDashboardConfirmInput(previewSha256: preview.previewSha256))
            try await desk.call("POST", "/api/bots/\(botId)/dashboard/decisions", ["decisionItems": [["title": "가격"]]])

            let read = try await client.fetchDashboard(botId: botId)
            let price = try XCTUnwrap(read.decisionItems.first)
            let version = try XCTUnwrap(read.decisionsVersion)
            try await desk.call("POST", "/api/bots/\(botId)/dashboard/decisions", [
                "decisionItems": [["itemId": price.itemId, "title": "가격"], ["title": "장소"]]
            ])

            do {
                _ = try await client.updateDecisions(botId: botId, items: read.decisionItems, expectedVersion: version)
                XCTFail("Expected 409 dashboard_decisions_conflict")
            } catch {
                XCTAssertTrue(BotDecisionConflict.matches(error), "\(error)")
            }
            let kept = try await client.fetchDashboard(botId: botId)
            XCTAssertEqual(kept.decisionItems.map(\.title).sorted(), ["가격", "장소"])

            let model = BotDashboardMemoryViewModel()
            await model.loadAll(
                botId: botId, hostId: phone.profile.id, canMutate: true, mutationDisabledReason: nil, client: client
            )
            let confirmed = await model.updateDecisionStatus(item: price, to: .resolved, client: client)
            XCTAssertTrue(confirmed, model.mutationError ?? "")
            let after = try await client.fetchDashboard(botId: botId)
            XCTAssertEqual(after.decisionItems.map { "\($0.title) \($0.status.rawValue)" }.sorted(), ["가격 resolved", "장소 open"])
            XCTAssertNotEqual(after.decisionsVersion, kept.decisionsVersion)
        }
    }
}
#endif
