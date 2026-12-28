@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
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

    func testFastModeServiceTiersDecodeEncodePillSwitchResetAndReconcile() throws {
        let catalogJSON = """
        {
          "models": [
            {
              "accountId": "acc-1",
              "provider": "vendor-alpha",
              "model": "alpha-one",
              "label": "Alpha One",
              "efforts": ["low", "medium", "high"],
              "defaultEffort": "medium",
              "serviceTiers": [
                { "id": "fast", "label": "Fast", "description": "2배 속도 · 사용량 증가" },
                { "id": "ultrafast", "label": "Ultra", "description": "가장 빠른 응답" }
              ],
              "serviceTier": "ultrafast"
            },
            {
              "accountId": "acc-1",
              "provider": "vendor-alpha",
              "model": "alpha-two",
              "label": "Alpha Two",
              "serviceTiers": ["standard", "fast"],
              "tierNotes": { "fast": "빠른 응답 · 사용량 증가" }
            },
            {
              "accountId": "acc-2",
              "provider": "vendor-beta",
              "model": "beta-custom",
              "label": "Beta Custom",
              "serviceTiers": [
                { "id": "turbo", "label": "터보", "description": "커스텀 속도" }
              ]
            },
            {
              "accountId": "acc-2",
              "provider": "vendor-beta",
              "model": "beta-plain",
              "label": "Beta Plain",
              "serviceTiers": []
            }
          ]
        }
        """
        let catalog = try JSONDecoder().decode(ComposerCatalogDTO.self, from: Data(catalogJSON.utf8))
        let alphaOne = catalog.models[0]
        let alphaTwo = catalog.models[1]
        let betaCustom = catalog.models[2]
        let betaPlain = catalog.models[3]

        XCTAssertEqual(alphaOne.serviceTiers.map(\.id), ["fast", "ultrafast"])
        XCTAssertEqual(alphaOne.serviceTier, "ultrafast")
        XCTAssertEqual(alphaTwo.serviceTiers.map(\.id), ["fast"])
        XCTAssertEqual(alphaTwo.serviceTiers.first?.description, "빠른 응답 · 사용량 증가")
        XCTAssertNil(alphaTwo.serviceTier)
        XCTAssertEqual(betaPlain.serviceTiers, [])

        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: alphaOne, current: nil), "Alpha One · 초고속")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: alphaOne.withServiceTier("fast"), current: nil), "Alpha One · 빠름")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: alphaOne.withServiceTier(nil), current: nil, currentServiceTier: "ultrafast"), "Alpha One")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: nil, current: "alpha-one", currentServiceTier: "fast"), "alpha-one · 빠름")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: nil, current: "alpha-one", currentServiceTier: "ultrafast"), "alpha-one · 초고속")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: nil, current: "alpha-one", currentServiceTier: "standard"), "alpha-one")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: betaCustom.withServiceTier("turbo"), current: nil), "Beta Custom · 터보")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: betaPlain, current: nil), "Beta Plain")

        let sessionSpeedModel = ComposerModelFormatters.activeModelWithServiceTiers(
            selection: nil,
            currentProvider: "vendor-alpha",
            currentModel: "alpha-one",
            currentServiceTier: "fast",
            models: catalog.models
        )
        XCTAssertEqual(sessionSpeedModel?.model, "alpha-one")
        XCTAssertEqual(sessionSpeedModel?.serviceTier, "fast")

        let switchedDifferentModel = ComposerModelFormatters.resolvedSelection(option: alphaTwo, current: alphaOne)
        XCTAssertNil(switchedDifferentModel.serviceTier)
        XCTAssertTrue(switchedDifferentModel.clearServiceTier)

        let switchedFromFastModel = ComposerModelFormatters.resolvedSelection(option: alphaTwo, current: alphaOne.withServiceTier("fast"))
        XCTAssertNil(switchedFromFastModel.serviceTier)
        XCTAssertTrue(switchedFromFastModel.clearServiceTier)

        let keptSameModel = ComposerModelFormatters.resolvedSelection(option: alphaOne, current: alphaOne.withServiceTier("fast"))
        XCTAssertEqual(keptSameModel.serviceTier, "fast")
        XCTAssertFalse(keptSameModel.clearServiceTier)

        let otherAccountSameModel = ComposerModel(
            accountId: "acc-2",
            provider: "vendor-alpha",
            model: "alpha-one",
            label: "Alpha One (Alt)",
            serviceTiers: alphaOne.serviceTiers
        )
        let switchedAccount = ComposerModelFormatters.resolvedSelection(option: otherAccountSameModel, current: keptSameModel)
        XCTAssertNil(switchedAccount.serviceTier)
        XCTAssertTrue(switchedAccount.clearServiceTier)

        let switchedFromSessionTier = ComposerModelFormatters.resolvedSelection(
            option: alphaTwo,
            current: nil,
            currentProvider: "vendor-alpha",
            currentModel: "alpha-one",
            currentServiceTier: "fast"
        )
        XCTAssertNil(switchedFromSessionTier.serviceTier)
        XCTAssertTrue(switchedFromSessionTier.clearServiceTier)

        let clearedOnUnsupported = ComposerModelFormatters.resolvedSelection(option: betaPlain, current: keptSameModel)
        XCTAssertNil(clearedOnUnsupported.serviceTier)
        XCTAssertTrue(clearedOnUnsupported.clearServiceTier)

        let reconciled = ComposerModelFormatters.reconcileSelection(
            ComposerModel(
                accountId: "acc-1",
                provider: "vendor-alpha",
                model: "alpha-two",
                label: "Alpha Two",
                serviceTiers: [ModelServiceTier(id: "ultrafast", label: "Ultra")],
                serviceTier: "ultrafast"
            ),
            catalog: catalog.models
        )
        XCTAssertNotNil(reconciled)
        XCTAssertNil(reconciled?.serviceTier)
        XCTAssertEqual(reconciled?.clearServiceTier, true)

        let reconciledPlain = ComposerModelFormatters.reconcileSelection(
            ComposerModel(
                accountId: "acc-2",
                provider: "vendor-beta",
                model: "beta-plain",
                label: "Beta Plain",
                serviceTiers: [ModelServiceTier(id: "fast", label: "Fast")],
                serviceTier: "fast"
            ),
            catalog: catalog.models
        )
        XCTAssertNotNil(reconciledPlain)
        XCTAssertNil(reconciledPlain?.serviceTier)
        XCTAssertEqual(reconciledPlain?.clearServiceTier, true)

        let sendFast = SendSessionMessageRequestDTO(text: "hi", model: keptSameModel)
        let fastJson = try XCTUnwrap(JSONSerialization.jsonObject(with: try JSONEncoder().encode(sendFast)) as? [String: Any])
        XCTAssertEqual((fastJson["modelSelection"] as? [String: Any])?["serviceTier"] as? String, "fast")

        let sendReset = SendSessionMessageRequestDTO(text: "normal", model: alphaOne.withServiceTier(nil))
        let resetJson = try XCTUnwrap(JSONSerialization.jsonObject(with: try JSONEncoder().encode(sendReset)) as? [String: Any])
        let resetSelection = try XCTUnwrap(resetJson["modelSelection"] as? [String: Any])
        XCTAssertTrue(resetSelection.keys.contains("serviceTier"))
        XCTAssertTrue(resetSelection["serviceTier"] is NSNull)

        let sendUntouched = SendSessionMessageRequestDTO(text: "plain", model: alphaTwo)
        let untouchedJson = try XCTUnwrap(JSONSerialization.jsonObject(with: try JSONEncoder().encode(sendUntouched)) as? [String: Any])
        let untouchedSelection = try XCTUnwrap(untouchedJson["modelSelection"] as? [String: Any])
        XCTAssertNil(untouchedSelection["serviceTier"])

        let snapshotJSON = """
        {
          "sessions": [
            {"id": "s1", "projectId": "p1", "title": "Fast", "status": "idle", "serviceTier": "fast"},
            {"id": "s2", "projectId": "p1", "title": "Std", "status": "idle", "serviceTier": "standard"},
            {"id": "s3", "projectId": "p1", "title": "None", "status": "idle"}
          ]
        }
        """
        let snap = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(snapshotJSON.utf8))
        let mapped = try XCTUnwrap(snap.sessions).map { DtoMapper.mapProjectSession($0) }
        XCTAssertEqual(mapped[0].serviceTier, "fast")
        XCTAssertNil(mapped[1].serviceTier)
        XCTAssertNil(mapped[2].serviceTier)
    }

    func testFastModePerConversationIsolationMessageSentAndRemoteResync() {
        let reducer = ProjectSessionReducer()
        let fastModel = ComposerModel(
            accountId: "acc-1",
            provider: "vendor-x",
            model: "model-x",
            label: "Model X",
            serviceTiers: [ModelServiceTier(id: "fast", label: "Fast", description: "2배 속도")],
            serviceTier: "fast"
        )
        let s1 = ProjectSessionSummary(id: "s1", projectId: "p1", title: "One", status: "idle", provider: "vendor-x", model: "model-x")
        let s2 = ProjectSessionSummary(id: "s2", projectId: "p1", title: "Two", status: "idle", provider: "vendor-x", model: "model-x")

        var state = reducer.reduce(state: ProjectSessionState(), intent: .open(sessionId: "s1", projectName: "P", cachedSession: s1)).state
        state = reducer.reduce(state: state, intent: .selectModel(fastModel)).state
        XCTAssertEqual(state.selectedModel?.serviceTier, "fast")

        state = reducer.reduce(state: state, intent: .updateComposer("go fast")).state
        let sendFast = reducer.reduce(state: state, intent: .sendMessage)
        let sentFast = reducer.reduce(
            state: sendFast.state,
            intent: .messageSent(sessionId: "s1", sentText: "go fast", sendToken: sendFast.state.activeSendToken ?? 0)
        )
        XCTAssertNil(sentFast.state.selectedModel)
        XCTAssertEqual(sentFast.state.session?.serviceTier, "fast")

        state = reducer.reduce(state: sentFast.state, intent: .selectModel(fastModel.withServiceTier(nil))).state
        state = reducer.reduce(state: state, intent: .updateComposer("go normal")).state
        let sendNormal = reducer.reduce(state: state, intent: .sendMessage)
        let sentNormal = reducer.reduce(
            state: sendNormal.state,
            intent: .messageSent(sessionId: "s1", sentText: "go normal", sendToken: sendNormal.state.activeSendToken ?? 0)
        )
        XCTAssertNil(sentNormal.state.selectedModel)
        XCTAssertNil(sentNormal.state.session?.serviceTier)

        state = reducer.reduce(state: state, intent: .open(sessionId: "s2", projectName: "P", cachedSession: s2)).state
        XCTAssertNil(state.selectedModel)

        state = reducer.reduce(state: state, intent: .selectModel(fastModel)).state
        let remoteTierChanged = s2.withServiceTier("fast")
        state = reducer.reduce(state: state, intent: .refresh).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: remoteTierChanged, messages: []), generation: state.loadGeneration)
        ).state
        XCTAssertNil(state.selectedModel)
        XCTAssertEqual(state.session?.serviceTier, "fast")
    }

    func testMultiStepSwitchAccountMatchAndMessageSentUpdatesModelWithSpeed() {
        let modelA = ComposerModel(
            accountId: "acc-1",
            provider: "vendor-alpha",
            model: "alpha-one",
            label: "Alpha One",
            efforts: ["low", "high"],
            defaultEffort: "high",
            serviceTiers: [ModelServiceTier(id: "fast", label: "Fast")]
        )
        let modelAOtherAccount = ComposerModel(
            accountId: "acc-2",
            provider: "vendor-alpha",
            model: "alpha-one",
            label: "Alpha One Alt",
            efforts: ["low", "high"],
            defaultEffort: "low",
            serviceTiers: [ModelServiceTier(id: "fast", label: "Fast")]
        )
        let modelB = ComposerModel(
            accountId: "acc-1",
            provider: "vendor-alpha",
            model: "alpha-two",
            label: "Alpha Two",
            serviceTiers: [ModelServiceTier(id: "fast", label: "Fast")]
        )
        let modelC = ComposerModel(
            accountId: "acc-2",
            provider: "vendor-beta",
            model: "beta-one",
            label: "Beta One",
            serviceTiers: [ModelServiceTier(id: "fast", label: "Fast")]
        )
        let catalog = [modelA, modelAOtherAccount, modelB, modelC]

        let stepB = ComposerModelFormatters.resolvedSelection(
            option: modelB,
            current: modelA.withServiceTier("fast")
        )
        XCTAssertNil(stepB.serviceTier)
        XCTAssertTrue(stepB.clearServiceTier)
        let stepC = ComposerModelFormatters.resolvedSelection(
            option: modelC,
            current: stepB
        )
        XCTAssertNil(stepC.serviceTier)
        XCTAssertTrue(stepC.clearServiceTier)

        let standardA = modelA.withServiceTier(nil)
        let standardToB = ComposerModelFormatters.resolvedSelection(
            option: modelB,
            current: standardA,
            currentProvider: "vendor-alpha",
            currentAccountId: "acc-1",
            currentModel: "alpha-one",
            currentServiceTier: "fast",
            models: catalog
        )
        XCTAssertNil(standardToB.serviceTier)
        XCTAssertTrue(standardToB.clearServiceTier)

        let standardRepickA = ComposerModelFormatters.resolvedSelection(
            option: modelA,
            current: standardA,
            currentProvider: "vendor-alpha",
            currentAccountId: "acc-1",
            currentModel: "alpha-one",
            currentServiceTier: "fast",
            models: catalog
        )
        XCTAssertNil(standardRepickA.serviceTier)
        XCTAssertTrue(standardRepickA.clearServiceTier)

        let sameAccountReopen = ComposerModelFormatters.resolvedSelection(
            option: modelA,
            current: nil,
            currentProvider: "vendor-alpha",
            currentAccountId: "acc-1",
            currentModel: "alpha-one",
            currentServiceTier: "fast",
            models: catalog
        )
        XCTAssertEqual(sameAccountReopen.serviceTier, "fast")
        XCTAssertFalse(sameAccountReopen.clearServiceTier)

        let otherAccountReopen = ComposerModelFormatters.resolvedSelection(
            option: modelAOtherAccount,
            current: nil,
            currentProvider: "vendor-alpha",
            currentAccountId: "acc-1",
            currentModel: "alpha-one",
            currentServiceTier: "fast",
            models: catalog
        )
        XCTAssertNil(otherAccountReopen.serviceTier)
        XCTAssertTrue(otherAccountReopen.clearServiceTier)

        let ambiguousAccountReopen = ComposerModelFormatters.resolvedSelection(
            option: modelA,
            current: nil,
            currentProvider: "vendor-alpha",
            currentAccountId: nil,
            currentModel: "alpha-one",
            currentServiceTier: "fast",
            models: catalog
        )
        XCTAssertNil(ambiguousAccountReopen.serviceTier)
        XCTAssertTrue(ambiguousAccountReopen.clearServiceTier)

        let ambiguousActiveTierModel = ComposerModelFormatters.activeModelWithServiceTiers(
            selection: nil,
            currentProvider: "vendor-alpha",
            currentAccountId: nil,
            currentModel: "alpha-one",
            currentServiceTier: "fast",
            models: catalog
        )
        XCTAssertNil(ambiguousActiveTierModel)

        let reducer = ProjectSessionReducer()
        let initialSession = ProjectSessionSummary(
            id: "s-switch",
            projectId: "p1",
            title: "Switch",
            status: "idle",
            provider: "vendor-alpha",
            accountId: "acc-1",
            model: "alpha-one",
            effort: "high",
            serviceTier: nil
        )
        let targetFastModel = ComposerModel(
            accountId: "acc-2",
            provider: "vendor-beta",
            model: "beta-one",
            label: "Beta One",
            efforts: ["low", "high"],
            defaultEffort: "low",
            effort: "low",
            serviceTiers: [ModelServiceTier(id: "fast", label: "Fast")],
            serviceTier: "fast"
        )
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s-switch", projectName: "P", cachedSession: initialSession)
        ).state
        state = reducer.reduce(state: state, intent: .selectModel(targetFastModel)).state
        state = reducer.reduce(state: state, intent: .updateComposer("switch fast")).state
        let send = reducer.reduce(state: state, intent: .sendMessage)
        let sent = reducer.reduce(
            state: send.state,
            intent: .messageSent(sessionId: "s-switch", sentText: "switch fast", sendToken: send.state.activeSendToken ?? 0)
        )
        XCTAssertNil(sent.state.selectedModel)
        XCTAssertEqual(sent.state.session?.provider, "vendor-beta")
        XCTAssertEqual(sent.state.session?.accountId, "acc-2")
        XCTAssertEqual(sent.state.session?.model, "beta-one")
        XCTAssertEqual(sent.state.session?.effort, "low")
        XCTAssertEqual(sent.state.session?.serviceTier, "fast")

        let modelNoEffort = ComposerModel(
            accountId: "acc-3",
            provider: "vendor-gamma",
            model: "gamma-plain",
            label: "Gamma Plain",
            clearServiceTier: true
        )
        state = reducer.reduce(state: sent.state, intent: .selectModel(modelNoEffort)).state
        state = reducer.reduce(state: state, intent: .updateComposer("switch plain")).state
        let sendPlain = reducer.reduce(state: state, intent: .sendMessage)
        let sentPlain = reducer.reduce(
            state: sendPlain.state,
            intent: .messageSent(sessionId: "s-switch", sentText: "switch plain", sendToken: sendPlain.state.activeSendToken ?? 0)
        )
        XCTAssertEqual(sentPlain.state.session?.provider, "vendor-gamma")
        XCTAssertEqual(sentPlain.state.session?.accountId, "acc-3")
        XCTAssertEqual(sentPlain.state.session?.model, "gamma-plain")
        XCTAssertNil(sentPlain.state.session?.effort)
        XCTAssertNil(sentPlain.state.session?.serviceTier)
    }

    #if os(macOS)
    @MainActor
    func testFastModePickerSheetShowsSpeedForSelectedAndCurrentSessionModel() {
        let fastModel = ComposerModel(
            accountId: "acc-1",
            provider: "vendor-x",
            model: "x-fast",
            label: "X Fast",
            serviceTiers: [
                ModelServiceTier(id: "fast", label: "Fast", description: "2배 속도 · 사용량 증가"),
                ModelServiceTier(id: "ultrafast", label: "Ultra", description: "가장 빠른 응답")
            ]
        )
        let plainModel = ComposerModel(
            accountId: "acc-1",
            provider: "vendor-x",
            model: "x-plain",
            label: "X Plain",
            serviceTiers: []
        )

        var picked: ComposerModel? = fastModel
        let fastSheet = HostedScreen(
            ComposerModelSheet(
                target: .session("s1"),
                currentProvider: "vendor-x",
                currentModel: "x-fast",
                autonomy: nil,
                selection: Binding(get: { picked }, set: { picked = $0 }),
                models: [fastModel, plainModel],
                error: nil,
                onClose: {}
            ),
            width: 390,
            height: 760
        )
        fastSheet.settle()
        XCTAssertNotNil(fastSheet.element("composer-option-speed"))
        fastSheet.close()

        var reopenedPicked: ComposerModel? = nil
        let reopenedSheet = HostedScreen(
            ComposerModelSheet(
                target: .session("s1"),
                currentProvider: "vendor-x",
                currentModel: "x-fast",
                currentServiceTier: "fast",
                autonomy: nil,
                selection: Binding(get: { reopenedPicked }, set: { reopenedPicked = $0 }),
                models: [fastModel, plainModel],
                error: nil,
                onClose: {}
            ),
            width: 390,
            height: 760
        )
        reopenedSheet.settle()
        XCTAssertNotNil(reopenedSheet.element("composer-option-speed"))
        reopenedSheet.close()

        var plainPicked: ComposerModel? = plainModel
        let plainSheet = HostedScreen(
            ComposerModelSheet(
                target: .session("s1"),
                currentProvider: "vendor-x",
                currentModel: "x-plain",
                autonomy: nil,
                selection: Binding(get: { plainPicked }, set: { plainPicked = $0 }),
                models: [fastModel, plainModel],
                error: nil,
                onClose: {}
            ),
            width: 390,
            height: 760
        )
        plainSheet.settle()
        XCTAssertNil(plainSheet.element("composer-option-speed"))
        plainSheet.close()
    }
    #endif
}
