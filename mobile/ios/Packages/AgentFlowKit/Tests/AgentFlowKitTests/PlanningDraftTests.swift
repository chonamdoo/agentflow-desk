import AgentFlowDomain
import XCTest
@testable import AgentFlowFeatures

final class PlanningDraftTests: XCTestCase {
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
