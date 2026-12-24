@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class SessionDefaultModelSelectionTests: XCTestCase {
    func testDtoEncodingSendsProviderDefaultOnlyForExplicitSessionResetAndOmitsWhenUntouched() throws {
        let reset = try XCTUnwrap(ComposerModel.defaultReset(provider: "claude"))

        let untouchedSession = SendSessionMessageRequestDTO(text: "hello", model: nil)
        let untouchedJson = try XCTUnwrap(
            JSONSerialization.jsonObject(with: try JSONEncoder().encode(untouchedSession)) as? [String: Any]
        )
        XCTAssertNil(untouchedJson["modelSelection"])

        let resetSession = SendSessionMessageRequestDTO(text: "back to default", model: reset)
        let resetJson = try XCTUnwrap(
            JSONSerialization.jsonObject(with: try JSONEncoder().encode(resetSession)) as? [String: Any]
        )
        XCTAssertEqual(
            resetJson["modelSelection"] as? [String: String],
            ["provider": "claude", "model": "default"]
        )

        let resetOrchestrator = OrchestratorMessageRequestDTO(
            input: OrchestratorInput(text: "back to default"),
            model: reset
        )
        let orchJson = try XCTUnwrap(
            JSONSerialization.jsonObject(with: try JSONEncoder().encode(resetOrchestrator)) as? [String: Any]
        )
        XCTAssertEqual(
            orchJson["modelSelection"] as? [String: String],
            ["provider": "claude", "model": "default"]
        )

        let createWithReset = CreateSessionRequestDTO(
            input: CreateSessionInput(projectId: "p1", text: "new", model: reset)
        )
        let createJson = try XCTUnwrap(
            JSONSerialization.jsonObject(with: try JSONEncoder().encode(createWithReset)) as? [String: Any]
        )
        XCTAssertNil(createJson["modelSelection"])

        let botSelection = reset.isDefaultReset ? nil : ComposerSelectionDTO(reset)
        XCTAssertNil(botSelection)
    }

    func testOrchestratorSessionLoadedClearsOrRebindsStaleDefaultReset() throws {
        let reducer = OrchestratorReducer()
        let initial = reducer.reduce(state: OrchestratorState(), intent: .load)
        let claudeSession = ProjectSessionSummary(
            id: "orch-1",
            projectId: "",
            title: "홈",
            status: "idle",
            provider: "claude",
            model: "claude-opus-4-6"
        )
        var state = reducer.reduce(
            state: initial.state,
            intent: .sessionLoaded(ProjectSessionDetail(session: claudeSession, messages: []), generation: 1)
        ).state
        let claudeReset = try XCTUnwrap(ComposerModel.defaultReset(provider: "claude"))
        state = reducer.reduce(state: state, intent: .selectModel(claudeReset)).state

        let refreshedCodex = ProjectSessionSummary(
            id: "orch-1",
            projectId: "",
            title: "홈",
            status: "idle",
            provider: "codex",
            model: "gpt-5.4"
        )
        state = reducer.reduce(state: state, intent: .refresh).state
        state = reducer.reduce(
            state: state,
            intent: .sessionLoaded(ProjectSessionDetail(session: refreshedCodex, messages: []), generation: state.loadGeneration)
        ).state
        XCTAssertEqual(state.selectedModel, ComposerModel.defaultReset(provider: "codex"))

        let differentSession = ProjectSessionSummary(
            id: "orch-2",
            projectId: "",
            title: "새 홈",
            status: "idle",
            provider: "claude",
            model: "claude-opus-4-6"
        )
        state = reducer.reduce(state: state, intent: .refresh).state
        state = reducer.reduce(
            state: state,
            intent: .sessionLoaded(ProjectSessionDetail(session: differentSession, messages: []), generation: state.loadGeneration)
        ).state
        XCTAssertNil(state.selectedModel)
    }
}
