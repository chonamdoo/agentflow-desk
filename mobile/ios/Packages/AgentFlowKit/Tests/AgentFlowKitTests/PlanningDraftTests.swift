import AgentFlowDomain
import XCTest
@testable import AgentFlowFeatures

final class PlanningDraftTests: XCTestCase {
    func testWorkflowConversationFollowsSelectedBotAndRejectsRemovedTarget() {
        func bot(_ id: String, _ run: String) -> BotSummary {
            BotSummary(id: id, slug: id, displayName: "Bot", role: "general", state: .working, cardState: .working, autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0, activeRunId: run)
        }
        let jump = WorkflowAction.conversation("b")
        let other = bot("a", "old")
        XCTAssertEqual(jump.route(in: [other, bot("b", "new")]), .botThread(botId: "b", botName: "Bot", runId: "new"))
        XCTAssertNil(jump.route(in: [other]))
        XCTAssertEqual(WorkflowAction.schedules.route(in: []), .schedules)
    }

    func testOutlinePreservesStepsIncludingRepeatedLabelsAndQuotedYAML() throws {
        var draft = try XCTUnwrap(PlanningDraft(name: " Project \"A\" ", text: "Plan\nBuild: demo\n\n Plan "))
        draft.move(0, by: -1)
        draft.move(2, by: 1)
        XCTAssertEqual(draft.steps, ["Plan", "Build: demo", "Plan"])
        draft.move(1, by: -1)
        XCTAssertEqual(draft.outline, "name: \"Project \\\"A\\\"\"\nsteps:\n  - \"Build: demo\"\n  - \"Plan\"\n  - \"Plan\"")
        XCTAssertNil(PlanningDraft(name: "Empty", text: "\t \n"))
    }
}
