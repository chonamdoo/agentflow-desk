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
        guard untouchedSend.effects.count == 1,
              case .postMessage(let uSid, let uText, let uToken, let uModel, let uAtts, let uClientId)? = untouchedSend.effects.first else {
            return XCTFail("Expected single postMessage for untouched turn")
        }
        XCTAssertEqual(uSid, "s1")
        XCTAssertEqual(uText, "untouched turn")
        XCTAssertEqual(uToken, 1)
        XCTAssertNil(uModel)
        XCTAssertTrue(uAtts.isEmpty)
        XCTAssertFalse(uClientId.isEmpty)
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
        guard failedSend.effects.count == 1,
              case .postMessage(let fSid, let fText, let fToken, let fModel, let fAtts, let fClientId)? = failedSend.effects.first else {
            return XCTFail("Expected single postMessage for reset to default")
        }
        XCTAssertEqual(fSid, "s1")
        XCTAssertEqual(fText, "reset to default")
        XCTAssertEqual(fToken, 2)
        XCTAssertEqual(fModel, explicitReset)
        XCTAssertTrue(fAtts.isEmpty)
        XCTAssertFalse(fClientId.isEmpty)
        XCTAssertNotEqual(fClientId, uClientId)

        state = reducer.reduce(
            state: failedSend.state,
            intent: .sendFailed(sessionId: "s1", message: "network", sendToken: 2)
        ).state
        XCTAssertEqual(state.selectedModel, explicitReset)

        let retrySend = reducer.reduce(state: state, intent: .sendMessage)
        guard retrySend.effects.count == 1,
              case .postMessage(let rSid, let rText, let rToken, let rModel, let rAtts, let rClientId)? = retrySend.effects.first else {
            return XCTFail("Expected single postMessage for retry")
        }
        XCTAssertEqual(rSid, "s1")
        XCTAssertEqual(rText, "reset to default")
        XCTAssertEqual(rToken, 3)
        XCTAssertEqual(rModel, explicitReset)
        XCTAssertTrue(rAtts.isEmpty)
        XCTAssertEqual(rClientId, fClientId)

        state = reducer.reduce(
            state: retrySend.state,
            intent: .messageSent(sessionId: "s1", sentText: "reset to default", sendToken: 3)
        ).state
        XCTAssertNil(state.selectedModel)
        XCTAssertEqual(state.session?.model, "default")

        state = reducer.reduce(state: state, intent: .updateComposer("next turn untouched")).state
        let nextSend = reducer.reduce(state: state, intent: .sendMessage)
        guard nextSend.effects.count == 1,
              case .postMessage(let nSid, let nText, let nToken, let nModel, let nAtts, let nClientId)? = nextSend.effects.first else {
            return XCTFail("Expected single postMessage for next turn")
        }
        XCTAssertEqual(nSid, "s1")
        XCTAssertEqual(nText, "next turn untouched")
        XCTAssertEqual(nToken, 4)
        XCTAssertNil(nModel)
        XCTAssertTrue(nAtts.isEmpty)
        XCTAssertFalse(nClientId.isEmpty)
        XCTAssertNotEqual(nClientId, rClientId)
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
        guard firstSend.effects.count == 1,
              case .postMessage(let firstSid, let firstText, let firstToken, let firstModel, let firstAtts, let firstClientId)? = firstSend.effects.first else {
            return XCTFail("Expected single postMessage for first send")
        }
        XCTAssertEqual(firstSid, "s-a")
        XCTAssertEqual(firstText, "in-flight untouched")
        XCTAssertEqual(firstToken, 1)
        XCTAssertNil(firstModel)
        XCTAssertTrue(firstAtts.isEmpty)
        XCTAssertFalse(firstClientId.isEmpty)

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
        guard secondSend.effects.count == 1,
              case .postMessage(let secondSid, let secondText, let secondToken, let secondModel, let secondAtts, let secondClientId)? = secondSend.effects.first else {
            return XCTFail("Expected single postMessage for second send")
        }
        XCTAssertEqual(secondSid, "s-a")
        XCTAssertEqual(secondText, "now send default reset")
        XCTAssertEqual(secondToken, 2)
        XCTAssertEqual(secondModel, explicitReset)
        XCTAssertTrue(secondAtts.isEmpty)
        XCTAssertFalse(secondClientId.isEmpty)
        XCTAssertNotEqual(secondClientId, firstClientId)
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
        XCTAssertEqual(send.effects.count, 1)
        if case .postMessage(let sid, let text, let token, let model, let attachments, let clientMessageId) = send.effects.first {
            XCTAssertEqual(sid, "s-sync")
            XCTAssertEqual(text, "hello")
            XCTAssertEqual(token, 1)
            XCTAssertEqual(model, sendPick)
            XCTAssertEqual(attachments, [])
            XCTAssertFalse(clientMessageId.isEmpty)
        } else {
            XCTFail("Expected postMessage effect, got \(send.effects)")
        }
        let sent = reducer.reduce(
            state: send.state,
            intent: .messageSent(sessionId: "s-sync", sentText: "hello", sendToken: 1)
        )
        XCTAssertNil(sent.state.selectedModel)
    }
}
