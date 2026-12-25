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

    func testProjectSessionReducerEmitsExplicitDefaultResetOnceAndPreservesUntouchedSession() throws {
        let reducer = ProjectSessionReducer()
        let initialSession = ProjectSessionSummary(
            id: "s1",
            projectId: "p1",
            title: "세션",
            status: "idle",
            provider: "claude",
            model: "claude-opus-4-6"
        )
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s1", projectName: "P1", cachedSession: initialSession)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: initialSession, messages: []), generation: state.loadGeneration)
        ).state

        state = reducer.reduce(state: state, intent: .updateComposer("untouched turn")).state
        let untouchedSend = reducer.reduce(state: state, intent: .sendMessage)
        XCTAssertEqual(
            untouchedSend.effects,
            [.postMessage(sessionId: "s1", text: "untouched turn", sendToken: 1, model: nil, attachments: [])]
        )
        state = reducer.reduce(
            state: untouchedSend.state,
            intent: .messageSent(sessionId: "s1", sentText: "untouched turn", sendToken: 1)
        ).state

        let explicitReset = try XCTUnwrap(
            ComposerModelFormatters.defaultOptionSelection(target: .session("s1"), currentProvider: state.session?.provider)
        )
        state = reducer.reduce(state: state, intent: .selectModel(explicitReset)).state
        state = reducer.reduce(state: state, intent: .updateComposer("reset to default")).state
        let failedSend = reducer.reduce(state: state, intent: .sendMessage)
        XCTAssertEqual(
            failedSend.effects,
            [.postMessage(sessionId: "s1", text: "reset to default", sendToken: 2, model: explicitReset, attachments: [])]
        )

        state = reducer.reduce(
            state: failedSend.state,
            intent: .sendFailed(sessionId: "s1", message: "network", sendToken: 2)
        ).state
        XCTAssertEqual(state.selectedModel, explicitReset)

        let retrySend = reducer.reduce(state: state, intent: .sendMessage)
        XCTAssertEqual(
            retrySend.effects,
            [.postMessage(sessionId: "s1", text: "reset to default", sendToken: 3, model: explicitReset, attachments: [])]
        )

        state = reducer.reduce(
            state: retrySend.state,
            intent: .messageSent(sessionId: "s1", sentText: "reset to default", sendToken: 3)
        ).state
        XCTAssertNil(state.selectedModel)
        XCTAssertEqual(state.session?.model, "default")

        state = reducer.reduce(state: state, intent: .updateComposer("next turn untouched")).state
        let nextSend = reducer.reduce(state: state, intent: .sendMessage)
        XCTAssertEqual(
            nextSend.effects,
            [.postMessage(sessionId: "s1", text: "next turn untouched", sendToken: 4, model: nil, attachments: [])]
        )
    }

    func testOrchestratorReducerCapturesProviderEmitsDefaultResetOnceAndRetriesOnFailure() throws {
        let reducer = OrchestratorReducer()
        let initial = reducer.reduce(state: OrchestratorState(), intent: .load)
        let session = ProjectSessionSummary(
            id: "orch-1",
            projectId: "",
            title: "홈 대화",
            status: "idle",
            provider: "claude",
            model: "claude-opus-4-6"
        )
        var state = reducer.reduce(
            state: initial.state,
            intent: .sessionLoaded(ProjectSessionDetail(session: session, messages: []), generation: 1)
        ).state
        XCTAssertEqual(state.currentProvider, "claude")
        XCTAssertEqual(state.currentModel, "claude-opus-4-6")

        let explicitReset = try XCTUnwrap(
            ComposerModelFormatters.defaultOptionSelection(target: .session("orch-1"), currentProvider: state.currentProvider)
        )
        state = reducer.reduce(state: state, intent: .selectModel(explicitReset)).state
        state = reducer.reduce(state: state, intent: .updateComposer("기본 모델로 전환")).state
        let firstAttempt = reducer.reduce(state: state, intent: .submitPrompt)
        XCTAssertEqual(
            firstAttempt.effects,
            [.sendPrompt(text: "기본 모델로 전환", attachments: [], model: explicitReset, sendToken: 1, materialRef: nil)]
        )

        state = reducer.reduce(
            state: firstAttempt.state,
            intent: .sendFailed(message: "offline", sentText: "기본 모델로 전환", sendToken: 1)
        ).state
        XCTAssertEqual(state.selectedModel, explicitReset)

        let retryAttempt = reducer.reduce(state: state, intent: .submitPrompt)
        XCTAssertEqual(
            retryAttempt.effects,
            [.sendPrompt(text: "기본 모델로 전환", attachments: [], model: explicitReset, sendToken: 2, materialRef: nil)]
        )

        state = reducer.reduce(
            state: retryAttempt.state,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: "기본 모델로 전환", sendToken: 2)
        ).state
        XCTAssertNil(state.selectedModel)
        XCTAssertEqual(state.currentModel, "default")

        state = reducer.reduce(state: state, intent: .updateComposer("다음 질문")).state
        let subsequent = reducer.reduce(state: state, intent: .submitPrompt)
        XCTAssertEqual(
            subsequent.effects,
            [.sendPrompt(text: "다음 질문", attachments: [], model: nil, sendToken: 3, materialRef: nil)]
        )
    }

    func testMidSendReturnUntouchedCompletionDoesNotWipeNewlySelectedDefaultReset() throws {
        let reducer = ProjectSessionReducer()
        let sessionA = ProjectSessionSummary(
            id: "s-a",
            projectId: "p1",
            title: "세션 A",
            status: "idle",
            provider: "claude",
            model: "claude-opus-4-6"
        )
        let sessionB = ProjectSessionSummary(
            id: "s-b",
            projectId: "p1",
            title: "세션 B",
            status: "idle",
            provider: "codex",
            model: "gpt-5.4"
        )
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s-a", projectName: "P1", cachedSession: sessionA)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: sessionA, messages: []), generation: state.loadGeneration)
        ).state

        state = reducer.reduce(state: state, intent: .updateComposer("in-flight untouched")).state
        let firstSend = reducer.reduce(state: state, intent: .sendMessage)
        XCTAssertEqual(
            firstSend.effects,
            [.postMessage(sessionId: "s-a", text: "in-flight untouched", sendToken: 1, model: nil, attachments: [])]
        )

        state = reducer.reduce(
            state: firstSend.state,
            intent: .open(sessionId: "s-b", projectName: "P1", cachedSession: sessionB)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .open(sessionId: "s-a", projectName: "P1", cachedSession: sessionA)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: sessionA, messages: []), generation: state.loadGeneration)
        ).state

        let explicitReset = try XCTUnwrap(
            ComposerModelFormatters.defaultOptionSelection(target: .session("s-a"), currentProvider: state.session?.provider)
        )
        state = reducer.reduce(state: state, intent: .selectModel(explicitReset)).state

        state = reducer.reduce(
            state: state,
            intent: .messageSent(sessionId: "s-a", sentText: "in-flight untouched", sendToken: 1)
        ).state
        XCTAssertEqual(state.selectedModel, explicitReset)
        XCTAssertEqual(state.session?.model, "claude-opus-4-6")

        state = reducer.reduce(state: state, intent: .updateComposer("now send default reset")).state
        let secondSend = reducer.reduce(state: state, intent: .sendMessage)
        XCTAssertEqual(
            secondSend.effects,
            [.postMessage(sessionId: "s-a", text: "now send default reset", sendToken: 2, model: explicitReset, attachments: [])]
        )
        state = reducer.reduce(
            state: secondSend.state,
            intent: .messageSent(sessionId: "s-a", sentText: "now send default reset", sendToken: 2)
        ).state
        XCTAssertNil(state.selectedModel)
        XCTAssertEqual(state.session?.model, "default")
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

    func testProjectSessionReducerSyncsRemoteModelChangeAndClearsSentModel() {
        let reducer = ProjectSessionReducer()
        let initial = ProjectSessionSummary(
            id: "s-sync",
            projectId: "p1",
            title: "동기화",
            status: "idle",
            provider: "custom-provider-a",
            model: "model-alpha"
        )
        let localPick = ComposerModel(
            accountId: "acc-1",
            provider: "custom-provider-a",
            model: "model-beta",
            label: "Model Beta"
        )
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s-sync", projectName: "P1", cachedSession: initial)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: initial, messages: []), generation: state.loadGeneration)
        ).state
        state = reducer.reduce(state: state, intent: .selectModel(localPick)).state

        state = reducer.reduce(state: state, intent: .refresh).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: initial, messages: []), generation: state.loadGeneration)
        ).state
        XCTAssertEqual(state.selectedModel, localPick)

        let remotelyChanged = ProjectSessionSummary(
            id: "s-sync",
            projectId: "p1",
            title: "동기화",
            status: "idle",
            provider: "custom-provider-b",
            model: "model-gamma"
        )
        state = reducer.reduce(state: state, intent: .refresh).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: remotelyChanged, messages: []), generation: state.loadGeneration)
        ).state
        XCTAssertNil(state.selectedModel)
        XCTAssertEqual(state.session?.provider, "custom-provider-b")
        XCTAssertEqual(state.session?.model, "model-gamma")

        let sendPick = ComposerModel(
            accountId: "acc-2",
            provider: "custom-provider-b",
            model: "model-delta",
            label: "Model Delta"
        )
        state = reducer.reduce(state: state, intent: .selectModel(sendPick)).state
        state = reducer.reduce(state: state, intent: .updateComposer("hello")).state
        let send = reducer.reduce(state: state, intent: .sendMessage)
        XCTAssertEqual(
            send.effects,
            [.postMessage(sessionId: "s-sync", text: "hello", sendToken: 1, model: sendPick, attachments: [])]
        )
        let sent = reducer.reduce(
            state: send.state,
            intent: .messageSent(sessionId: "s-sync", sentText: "hello", sendToken: 1)
        )
        XCTAssertNil(sent.state.selectedModel)
    }
}
