import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures

final class HomeProjectStartPhaseATests: XCTestCase {
    private func sampleAttachment(id: String, name: String) -> ChatAttachmentDraft {
        ChatAttachmentDraft(
            id: id,
            name: name,
            mimeType: "text/plain",
            dataBase64: Data("hello".utf8).base64EncodedString(),
            sizeBytes: 5
        )
    }

    func testHomeStartCopyAndThreeSingleColumnStarterItemsMatchDOption() {
        XCTAssertEqual(HomeStartCopy.title, "무엇을 할까요?")

        let items = HomeStarterItem.defaultItems
        XCTAssertEqual(items.count, 3)
        XCTAssertEqual(items.map(\.title), ["저장할 때 앱이 죽는 원인 찾기", "이번 주 미납 정리하기", "10분 영상으로 줄이기"])
        for palette in [AgentFlowPalette.light, AgentFlowPalette.dark] {
            let tiles = items.map { $0.iconTone.colors(in: palette) }
            XCTAssertEqual(tiles.map { $0.background }, [palette.tileBg, palette.mintSoft, palette.s2])
            XCTAssertEqual(tiles.map { $0.foreground }, [palette.tileFg, palette.mintInk, palette.quietInk])
        }
        for item in items {
            if case .fillPrompt(let prompt) = item.action {
                XCTAssertFalse(prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                XCTAssertFalse(prompt.hasSuffix("\n"))
            } else {
                XCTFail("Expected fillPrompt for starter \(item.id)")
            }
        }
    }

    func testStarterTapGuaranteesZeroSendEvenWhenLegacyImmediatePreferenceIsEnabled() {
        let defaults = UserDefaults.standard
        let previous = defaults.object(forKey: "home.sendSuggestion")
        defaults.set(true, forKey: "home.sendSuggestion")
        defer {
            if let previous {
                defaults.set(previous, forKey: "home.sendSuggestion")
            } else {
                defaults.removeObject(forKey: "home.sendSuggestion")
            }
        }

        let prompt = "아래 메모에서 해야 할 일을 순서와 우선순위로 정리해 줘."
        let resolution = HomeStarterDraftEngine.evaluateTap(
            prompt: prompt,
            target: .home,
            currentDraft: .empty,
            legacyAutoSendPreference: true
        )
        switch resolution {
        case .applied(let application):
            XCTAssertEqual(application.nextDraft.text, prompt)
            XCTAssertEqual(application.cursorOffset, prompt.count)
            XCTAssertFalse(application.triggersSend)
        case .needsConfirmation:
            XCTFail("Empty draft should apply directly without confirmation")
        }

        let reducer = OrchestratorReducer()
        let result = reducer.reduce(state: OrchestratorState(), intent: .requestStarterPrompt(prompt))
        XCTAssertTrue(result.effects.isEmpty)
        XCTAssertFalse(result.state.isSending)
        XCTAssertFalse(result.state.isAwaitingReply)
        XCTAssertTrue(result.state.messages.isEmpty)
        XCTAssertEqual(result.state.composerText, prompt)
        XCTAssertEqual(result.state.cursorEndRequestToken, 1)
    }

    func testStarterAppendPreservesWhitespaceLineBreaksSingleNewlineCursorEndAndAttachments() {
        let reducer = OrchestratorReducer()
        let attachment = sampleAttachment(id: "att-1", name: "memo.txt")
        let originalText = "  앞 공백 유지\n둘째 줄  "
        let starterPrompt = "아래 초안을 읽는 사람이 바로 이해할 수 있게 문장을 다듬어 줘."

        var state = OrchestratorState()
        state = reducer.reduce(state: state, intent: .updateComposer(originalText)).state
        state = reducer.reduce(state: state, intent: .updateAttachments([attachment])).state

        let tap = reducer.reduce(state: state, intent: .requestStarterPrompt(starterPrompt))
        XCTAssertTrue(tap.effects.isEmpty)
        let confirmation = try? XCTUnwrap(tap.state.pendingStarterConfirmation)
        XCTAssertEqual(confirmation?.previewText, originalText)
        XCTAssertEqual(confirmation?.hasText, true)
        XCTAssertEqual(confirmation?.attachmentCount, 1)

        let appended = reducer.reduce(state: tap.state, intent: .applyPendingStarter(.append))
        XCTAssertTrue(appended.effects.isEmpty)
        XCTAssertNil(appended.state.pendingStarterPrompt)
        let expectedText = "\(originalText)\n\(starterPrompt)"
        XCTAssertEqual(appended.state.composerText, expectedText)
        XCTAssertEqual(appended.state.attachments, [attachment])
        XCTAssertEqual(appended.state.cursorEndRequestToken, 1)
        XCTAssertTrue(appended.state.canUndoStarter)

        let directApply = HomeStarterDraftEngine.applyText(
            existingText: originalText,
            prompt: starterPrompt,
            mode: .append
        )
        XCTAssertEqual(directApply.text, expectedText)
        XCTAssertEqual(directApply.cursorOffset, expectedText.count)

        let undone = reducer.reduce(state: appended.state, intent: .undoStarterDraft)
        XCTAssertTrue(undone.effects.isEmpty)
        XCTAssertEqual(undone.state.composerText, originalText)
        XCTAssertEqual(undone.state.attachments, [attachment])
        XCTAssertFalse(undone.state.canUndoStarter)
        XCTAssertEqual(undone.state.cursorEndRequestToken, 2)
    }

    func testStarterOverwriteCancelAndUndoPreserveAttachmentsAndHandleAttachmentOnlyDraft() {
        let reducer = OrchestratorReducer()
        let att1 = sampleAttachment(id: "att-1", name: "draft.md")
        let att2 = sampleAttachment(id: "att-2", name: "agenda.pdf")
        let starterPrompt = "할 일을 정리해 줘."

        let withAttachmentsOnly = reducer.reduce(
            state: OrchestratorState(),
            intent: .updateAttachments([att1, att2])
        ).state
        let tapAttachmentsOnly = reducer.reduce(
            state: withAttachmentsOnly,
            intent: .requestStarterPrompt(starterPrompt)
        )
        XCTAssertTrue(tapAttachmentsOnly.effects.isEmpty)
        XCTAssertEqual(tapAttachmentsOnly.state.pendingStarterConfirmation?.hasText, false)
        XCTAssertEqual(tapAttachmentsOnly.state.pendingStarterConfirmation?.attachmentCount, 2)

        let cancelled = reducer.reduce(state: tapAttachmentsOnly.state, intent: .cancelPendingStarter)
        XCTAssertTrue(cancelled.effects.isEmpty)
        XCTAssertNil(cancelled.state.pendingStarterPrompt)
        XCTAssertEqual(cancelled.state.composerText, "")
        XCTAssertEqual(cancelled.state.attachments, [att1, att2])

        let reTap = reducer.reduce(state: cancelled.state, intent: .requestStarterPrompt(starterPrompt)).state
        let replaced = reducer.reduce(state: reTap, intent: .applyPendingStarter(.replace))
        XCTAssertTrue(replaced.effects.isEmpty)
        XCTAssertEqual(replaced.state.composerText, starterPrompt)
        XCTAssertEqual(replaced.state.attachments, [att1, att2])
        XCTAssertTrue(replaced.state.canUndoStarter)

        let undone = reducer.reduce(state: replaced.state, intent: .undoStarterDraft)
        XCTAssertTrue(undone.effects.isEmpty)
        XCTAssertEqual(undone.state.composerText, "")
        XCTAssertEqual(undone.state.attachments, [att1, att2])
        XCTAssertFalse(undone.state.canUndoStarter)

        let longText = String(repeating: "가", count: 160)
        let preview = HomeStarterDraftEngine.previewText(for: longText)
        XCTAssertEqual(preview.count, HomeStarterDraftEngine.previewMaxCharacters + 1)
        XCTAssertTrue(preview.hasSuffix("…"))
    }

    func testManualEditAfterStarterApplyInvalidatesUndo() {
        let reducer = OrchestratorReducer()
        var state = reducer.reduce(state: OrchestratorState(), intent: .updateComposer("원본")).state
        state = reducer.reduce(state: state, intent: .requestStarterPrompt("예시")).state
        state = reducer.reduce(state: state, intent: .applyPendingStarter(.replace)).state
        XCTAssertTrue(state.canUndoStarter)

        let edited = reducer.reduce(state: state, intent: .updateComposer("예시 직접 수정")).state
        XCTAssertFalse(edited.canUndoStarter)
        let undoNoOp = reducer.reduce(state: edited, intent: .undoStarterDraft)
        XCTAssertEqual(undoNoOp.state.composerText, "예시 직접 수정")
    }

    func testPerTargetDraftIsolationAcrossHomeProjectsSessionsAndBots() {
        let homeAtt = sampleAttachment(id: "home-att", name: "home.txt")
        let alphaAtt = sampleAttachment(id: "alpha-att", name: "alpha.md")
        let sessionAtt = sampleAttachment(id: "sess-att", name: "session.md")
        let botAtt = sampleAttachment(id: "bot-att", name: "bot.txt")

        let orch = OrchestratorReducer()
        var oState = OrchestratorState()
        oState = orch.reduce(state: oState, intent: .updateComposer("홈 초안")).state
        oState = orch.reduce(state: oState, intent: .updateAttachments([homeAtt])).state

        oState = orch.reduce(state: oState, intent: .selectProjectTarget(id: "p-alpha", name: "Alpha")).state
        XCTAssertEqual(oState.composerText, "")
        XCTAssertTrue(oState.attachments.isEmpty)

        oState = orch.reduce(state: oState, intent: .updateComposer("Alpha 초안")).state
        oState = orch.reduce(state: oState, intent: .updateAttachments([alphaAtt])).state

        oState = orch.reduce(state: oState, intent: .selectProjectTarget(id: "p-beta", name: "Beta")).state
        XCTAssertEqual(oState.composerText, "")
        XCTAssertTrue(oState.attachments.isEmpty)
        oState = orch.reduce(state: oState, intent: .updateComposer("Beta 초안")).state

        oState = orch.reduce(state: oState, intent: .selectProjectTarget(id: nil, name: nil)).state
        XCTAssertEqual(oState.composerText, "홈 초안")
        XCTAssertEqual(oState.attachments, [homeAtt])

        oState = orch.reduce(state: oState, intent: .selectProjectTarget(id: "p-alpha", name: "Alpha")).state
        XCTAssertEqual(oState.composerText, "Alpha 초안")
        XCTAssertEqual(oState.attachments, [alphaAtt])

        oState = orch.reduce(state: oState, intent: .syncAvailableProjects([])).state
        XCTAssertEqual(oState.selectedProjectId, "p-alpha")
        XCTAssertEqual(oState.composerText, "Alpha 초안")
        XCTAssertEqual(oState.attachments, [alphaAtt])
        XCTAssertTrue(oState.needsTargetReselection)
        XCTAssertEqual(oState.errorMessage, "선택한 프로젝트가 목록에 없습니다. 받는 곳을 다시 선택하세요.")

        let sessionReducer = ProjectSessionReducer()
        var sState = sessionReducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s-1", projectName: "Alpha", cachedSession: nil)
        ).state
        sState = sessionReducer.reduce(state: sState, intent: .updateComposer("세션 1 초안")).state
        sState = sessionReducer.reduce(state: sState, intent: .updateAttachments([sessionAtt])).state

        sState = sessionReducer.reduce(
            state: sState,
            intent: .open(sessionId: "s-2", projectName: "Beta", cachedSession: nil)
        ).state
        XCTAssertEqual(sState.composerText, "")
        XCTAssertTrue(sState.attachments.isEmpty)
        sState = sessionReducer.reduce(state: sState, intent: .updateComposer("세션 2 초안")).state

        sState = sessionReducer.reduce(
            state: sState,
            intent: .open(sessionId: "s-1", projectName: "Alpha", cachedSession: nil)
        ).state
        XCTAssertEqual(sState.composerText, "세션 1 초안")
        XCTAssertEqual(sState.attachments, [sessionAtt])

        let botsReducer = BotsReducer()
        var bState = BotsState()
        bState = botsReducer.reduce(
            state: bState,
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: "봇 1 초안", attachments: [botAtt]))
        ).state
        bState = botsReducer.reduce(
            state: bState,
            intent: .updateBotDraft(botId: "bot-2", draft: ComposerDraftSnapshot(text: "봇 2 초안"))
        ).state
        XCTAssertEqual(bState.draftsByBotId["bot-1"]?.text, "봇 1 초안")
        XCTAssertEqual(bState.draftsByBotId["bot-1"]?.attachments, [botAtt])
        XCTAssertEqual(bState.draftsByBotId["bot-2"]?.text, "봇 2 초안")
        XCTAssertTrue(bState.draftsByBotId["bot-2"]?.attachments.isEmpty == true)

        bState = botsReducer.reduce(state: bState, intent: .botDeleted(botId: "bot-1")).state
        XCTAssertNil(bState.draftsByBotId["bot-1"])
        XCTAssertEqual(bState.draftsByBotId["bot-2"]?.text, "봇 2 초안")
    }

    func testHomeVoiceOverFooterOmitsWorkspacePrefixWhenNoProjectIsSelected() {
        let homeLabel = HomeComposerStateHelper.footerAccessibilityLabel(
            footerText: "홈 에이전트 · 읽기 전용 · 파일이 바뀌지 않습니다.",
            selectedProjectName: nil,
            hasDirective: false,
            needsTarget: false,
            estopActive: false,
            canEditWorkspace: true
        )
        XCTAssertEqual(homeLabel, "홈 에이전트 · 읽기 전용 · 파일이 바뀌지 않습니다.")
        XCTAssertFalse(homeLabel.contains("작업 폴더"))

        let estopLabel = HomeComposerStateHelper.footerAccessibilityLabel(
            footerText: "긴급 중지 중입니다.",
            selectedProjectName: "Alpha",
            hasDirective: false,
            needsTarget: false,
            estopActive: true,
            canEditWorkspace: true
        )
        XCTAssertEqual(estopLabel, "긴급 중지 중입니다.")
        XCTAssertFalse(estopLabel.contains("작업 폴더"))

        let projectLabel = HomeComposerStateHelper.footerAccessibilityLabel(
            footerText: "Alpha · 담당 PM에게 요청",
            selectedProjectName: "Alpha",
            hasDirective: false,
            needsTarget: false,
            estopActive: false,
            canEditWorkspace: true
        )
        XCTAssertEqual(projectLabel, "작업 폴더 Alpha · 담당 PM에게 요청")

        XCTAssertFalse(TargetSheetDismissPolicy.shouldFocusComposer(didSelectTarget: false))
        XCTAssertTrue(TargetSheetDismissPolicy.shouldFocusComposer(didSelectTarget: true))
    }

    func testOrchestratorReducerPreservesGenUiBlocksAndSubmitsChoiceWithoutClearingDraft() throws {
        let reducer = OrchestratorReducer()
        let genuiJson = #"""
        [{"blockId":"home-choice-1","fenceIndex":0,"block":{"kind":"choice_list","title":"다음 단계 선택","options":[{"id":"opt-1","title":"초안 문장 다듬기"},{"id":"opt-2","title":"할 일 목록 만들기"}]}}]
        """#
        let loadedStart = reducer.reduce(state: OrchestratorState(), intent: .load).state
        let detail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "idle"),
            messages: [
                ProjectSessionMessage(
                    id: "m-1",
                    role: .assistant,
                    content: "원하는 항목을 골라 주세요.\n```a2ui\n{}\n```",
                    genuiBlocksJson: genuiJson
                )
            ]
        )
        let loaded = reducer.reduce(
            state: loadedStart,
            intent: .sessionLoaded(detail, generation: loadedStart.loadGeneration)
        ).state
        let message = try XCTUnwrap(loaded.messages.first)
        XCTAssertEqual(message.genuiBlocksJson, genuiJson)

        let blocks = GenUiActivityMapper.blocks(
            fromCoreGenuiBlocksJson: message.genuiBlocksJson,
            agentName: UserFacingCopy.homeAssistantName
        )
        XCTAssertEqual(blocks.count, 1)
        XCTAssertEqual(blocks[0].block.id, "home-choice-1")
        XCTAssertEqual(blocks[0].block.options.map(\.title), ["초안 문장 다듬기", "할 일 목록 만들기"])

        let withDraft = reducer.reduce(state: loaded, intent: .updateComposer("미리 쓰던 메모")).state
        let choiceSubmitted = reducer.reduce(
            state: withDraft,
            intent: .submitChoice("초안 문장 다듬기", blockId: "home-choice-1")
        )
        XCTAssertEqual(choiceSubmitted.state.composerText, "미리 쓰던 메모")
        XCTAssertTrue(choiceSubmitted.state.activeSendIsChoice)
        XCTAssertEqual(choiceSubmitted.state.pendingChoiceBlockId, "home-choice-1")
        XCTAssertEqual(
            choiceSubmitted.effects,
            [.sendPrompt(text: "초안 문장 다듬기", attachments: [], model: nil, sendToken: 1)]
        )

        let accepted = reducer.reduce(
            state: choiceSubmitted.state,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: "초안 문장 다듬기", sendToken: 1)
        )
        XCTAssertEqual(accepted.state.confirmedChoiceCount, 1)
        XCTAssertFalse(accepted.state.activeSendIsChoice)
        XCTAssertNil(accepted.state.pendingChoiceBlockId)
        XCTAssertTrue(accepted.state.submittedChoiceBlockIds.contains("home-choice-1"))
        XCTAssertEqual(accepted.state.composerText, "미리 쓰던 메모")
    }

    func testHomeAttachmentsTransmitClearOnSuccessRestoreOnFailureAndBlockOnProjectPm() {
        let reducer = OrchestratorReducer()
        let att1 = sampleAttachment(id: "att-1", name: "spec.md")
        let att2 = sampleAttachment(id: "att-2", name: "followup.txt")

        var state = OrchestratorState()
        state = reducer.reduce(state: state, intent: .updateComposer("첨부 문서 검토해 줘")).state
        state = reducer.reduce(state: state, intent: .updateAttachments([att1])).state
        XCTAssertTrue(HomeComposerStateHelper.canSend(text: "", attachments: [att1], isConnected: true, isSending: false))

        let submitted = reducer.reduce(state: state, intent: .submitPrompt)
        XCTAssertTrue(submitted.state.isSending)
        XCTAssertEqual(submitted.state.composerText, "")
        XCTAssertTrue(submitted.state.attachments.isEmpty)
        XCTAssertEqual(submitted.state.pendingSentAttachments, [att1])
        XCTAssertEqual(
            submitted.effects,
            [.sendPrompt(text: "첨부 문서 검토해 줘", attachments: [att1], model: nil, sendToken: 1)]
        )

        let addedInFlight = reducer.reduce(state: submitted.state, intent: .updateAttachments([att2])).state
        XCTAssertEqual(addedInFlight.attachments, [att2])

        let succeeded = reducer.reduce(
            state: addedInFlight,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: "첨부 문서 검토해 줘", sendToken: 1)
        )
        XCTAssertTrue(succeeded.state.pendingSentAttachments.isEmpty)
        XCTAssertEqual(succeeded.state.attachments, [att2])
        XCTAssertEqual(succeeded.state.draftsByTarget.draft(for: .home).attachments, [att2])

        let failed = reducer.reduce(
            state: addedInFlight,
            intent: .sendFailed(message: "네트워크 오류", sentText: "첨부 문서 검토해 줘", sendToken: 1)
        )
        XCTAssertTrue(failed.state.pendingSentAttachments.isEmpty)
        XCTAssertEqual(failed.state.composerText, "첨부 문서 검토해 줘")
        XCTAssertEqual(failed.state.attachments, [att1, att2])
        XCTAssertEqual(failed.state.draftsByTarget.draft(for: .home).attachments, [att1, att2])

        var targeted = reducer.reduce(state: OrchestratorState(), intent: .selectProjectTarget(id: "p-alpha", name: "Alpha")).state
        targeted = reducer.reduce(state: targeted, intent: .updateComposer("이슈 확인해 줘")).state
        targeted = reducer.reduce(state: targeted, intent: .updateAttachments([att1])).state
        let blockedSelected = reducer.reduce(state: targeted, intent: .submitPrompt)
        XCTAssertTrue(blockedSelected.effects.isEmpty)
        XCTAssertFalse(blockedSelected.state.isSending)
        XCTAssertEqual(blockedSelected.state.composerText, "이슈 확인해 줘")
        XCTAssertEqual(blockedSelected.state.attachments, [att1])
        XCTAssertEqual(
            blockedSelected.state.errorMessage,
            "프로젝트 담당자에게는 첨부 파일을 함께 보낼 수 없어요. 첨부를 빼거나 받는 곳을 ‘프로젝트 없이’로 바꿔 보내 주세요."
        )

        var directiveState = reducer.reduce(state: OrchestratorState(), intent: .updateComposer("/pm Alpha 이슈 확인해 줘")).state
        directiveState = reducer.reduce(state: directiveState, intent: .updateAttachments([att1])).state
        let blockedDirective = reducer.reduce(state: directiveState, intent: .submitPrompt)
        XCTAssertTrue(blockedDirective.effects.isEmpty)
        XCTAssertFalse(blockedDirective.state.isSending)
        XCTAssertEqual(blockedDirective.state.composerText, "/pm Alpha 이슈 확인해 줘")
        XCTAssertEqual(blockedDirective.state.attachments, [att1])
        XCTAssertEqual(
            blockedDirective.state.errorMessage,
            "프로젝트 담당자에게는 첨부 파일을 함께 보낼 수 없어요. 첨부를 빼거나 받는 곳을 ‘프로젝트 없이’로 바꿔 보내 주세요."
        )

        XCTAssertTrue(
            HomeComposerStateHelper.allowsHomeAttachments(
                selectedProjectId: nil,
                composerText: "일반 질문",
                attachments: []
            )
        )
        XCTAssertFalse(
            HomeComposerStateHelper.allowsHomeAttachments(
                selectedProjectId: "p-alpha",
                composerText: "이슈 확인해 줘",
                attachments: []
            )
        )
        XCTAssertFalse(
            HomeComposerStateHelper.allowsHomeAttachments(
                selectedProjectId: nil,
                composerText: "/pm Alpha 이슈 확인해 줘",
                attachments: []
            )
        )
        XCTAssertTrue(
            HomeComposerStateHelper.allowsHomeAttachments(
                selectedProjectId: "p-alpha",
                composerText: "이슈 확인해 줘",
                attachments: [att1]
            )
        )

        let encodedWithAttachment = try? JSONEncoder().encode(
            OrchestratorMessageRequestDTO(
                input: OrchestratorInput(text: "첨부 확인", attachments: [att1]),
                whenBusy: "queue",
                model: nil
            )
        )
        let decodedObj = encodedWithAttachment.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        let encodedInput = decodedObj?["input"] as? [String: Any]
        let encodedAttachments = encodedInput?["attachments"] as? [[String: Any]]
        XCTAssertEqual(encodedAttachments?.count, 1)
        XCTAssertEqual(encodedAttachments?.first?["name"] as? String, "spec.md")
        XCTAssertEqual(encodedAttachments?.first?["mimeType"] as? String, "text/plain")
        XCTAssertEqual(encodedAttachments?.first?["dataBase64"] as? String, att1.dataBase64)

        let encodedWithoutAttachment = try? JSONEncoder().encode(
            OrchestratorMessageRequestDTO(
                input: OrchestratorInput(text: "텍스트만", attachments: []),
                whenBusy: "queue",
                model: nil
            )
        )
        let decodedEmptyObj = encodedWithoutAttachment.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        let encodedEmptyInput = decodedEmptyObj?["input"] as? [String: Any]
        XCTAssertNil(encodedEmptyInput?["attachments"])
    }

    func testBotsResetForConnectionChangePurgesDraftsAndPerHostState() {
        let reducer = BotsReducer()
        let att = sampleAttachment(id: "bot-att", name: "log.txt")
        var state = BotsState()
        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: "호스트 A 초안", attachments: [att]))
        ).state
        state = reducer.reduce(
            state: state,
            intent: .stageHandoffDraft(botId: "bot-2", prompt: "호스트 A 인계")
        ).state
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.text, "호스트 A 초안")
        XCTAssertEqual(state.handoffDraftsByBotId["bot-2"], "호스트 A 인계")

        let reset = reducer.reduce(state: state, intent: .resetForConnectionChange)
        XCTAssertTrue(reset.effects.isEmpty)
        XCTAssertTrue(reset.state.draftsByBotId.isEmpty)
        XCTAssertTrue(reset.state.handoffDraftsByBotId.isEmpty)
        XCTAssertTrue(reset.state.bots.isEmpty)
        XCTAssertTrue(reset.state.chatMessagesByBotId.isEmpty)
    }

    func testSyncAvailableProjectsHandlesEmptyDraftNonEmptyDraftAndInFlightSend() {
        let reducer = OrchestratorReducer()
        let homeAtt = sampleAttachment(id: "home-att", name: "home.txt")
        let projectAtt = sampleAttachment(id: "proj-att", name: "proj.txt")

        var emptyDraftState = reducer.reduce(state: OrchestratorState(), intent: .updateComposer("홈 초안")).state
        emptyDraftState = reducer.reduce(state: emptyDraftState, intent: .updateAttachments([homeAtt])).state
        emptyDraftState = reducer.reduce(state: emptyDraftState, intent: .selectProjectTarget(id: "p-empty", name: "EmptyProj")).state
        XCTAssertEqual(emptyDraftState.composerText, "")
        XCTAssertTrue(emptyDraftState.attachments.isEmpty)

        let switchedToHome = reducer.reduce(state: emptyDraftState, intent: .syncAvailableProjects([])).state
        XCTAssertNil(switchedToHome.selectedProjectId)
        XCTAssertNil(switchedToHome.selectedProjectName)
        XCTAssertFalse(switchedToHome.needsTargetReselection)
        XCTAssertEqual(switchedToHome.composerText, "홈 초안")
        XCTAssertEqual(switchedToHome.attachments, [homeAtt])

        var nonEmptyState = reducer.reduce(state: OrchestratorState(), intent: .selectProjectTarget(id: "p-alpha", name: "Alpha")).state
        nonEmptyState = reducer.reduce(state: nonEmptyState, intent: .updateComposer("작성 중인 요청")).state
        nonEmptyState = reducer.reduce(state: nonEmptyState, intent: .updateAttachments([projectAtt])).state

        let keptDraft = reducer.reduce(state: nonEmptyState, intent: .syncAvailableProjects([])).state
        XCTAssertEqual(keptDraft.selectedProjectId, "p-alpha")
        XCTAssertEqual(keptDraft.composerText, "작성 중인 요청")
        XCTAssertEqual(keptDraft.attachments, [projectAtt])
        XCTAssertTrue(keptDraft.needsTargetReselection)
        XCTAssertEqual(keptDraft.errorMessage, "선택한 프로젝트가 목록에 없습니다. 받는 곳을 다시 선택하세요.")

        let blockedWhileNeedsTarget = reducer.reduce(state: keptDraft, intent: .submitPrompt)
        XCTAssertTrue(blockedWhileNeedsTarget.effects.isEmpty)
        XCTAssertFalse(blockedWhileNeedsTarget.state.isSending)

        let reselected = reducer.reduce(state: keptDraft, intent: .selectProjectTarget(id: nil, name: nil)).state
        XCTAssertNil(reselected.selectedProjectId)
        XCTAssertFalse(reselected.needsTargetReselection)
        XCTAssertNil(reselected.errorMessage)

        var sendingState = reducer.reduce(state: OrchestratorState(), intent: .selectProjectTarget(id: "p-send", name: "SendingProj")).state
        sendingState = reducer.reduce(state: sendingState, intent: .updateComposer("전송 중 요청")).state
        sendingState = reducer.reduce(state: sendingState, intent: .submitPrompt).state
        XCTAssertTrue(sendingState.isSending)
        let duringSend = reducer.reduce(state: sendingState, intent: .syncAvailableProjects([])).state
        XCTAssertEqual(duringSend.selectedProjectId, "p-send")
        XCTAssertFalse(duringSend.needsTargetReselection)
        XCTAssertTrue(duringSend.isSending)
    }

    func testPendingChoiceBlockIdClearsOnSendFailedAndConnectionReset() {
        let reducer = OrchestratorReducer()
        let submitted = reducer.reduce(
            state: OrchestratorState(),
            intent: .submitChoice("첫 번째 선택", blockId: "choice-1")
        ).state
        XCTAssertEqual(submitted.pendingChoiceBlockId, "choice-1")

        let failed = reducer.reduce(
            state: submitted,
            intent: .sendFailed(message: "전송 실패", sentText: "첫 번째 선택", sendToken: 1)
        ).state
        XCTAssertNil(failed.pendingChoiceBlockId)
        XCTAssertTrue(failed.submittedChoiceBlockIds.isEmpty)

        let secondSubmitted = reducer.reduce(
            state: failed,
            intent: .submitChoice("두 번째 선택", blockId: "choice-2")
        ).state
        let accepted = reducer.reduce(
            state: secondSubmitted,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: "두 번째 선택", sendToken: 2)
        ).state
        XCTAssertNil(accepted.pendingChoiceBlockId)
        XCTAssertEqual(accepted.submittedChoiceBlockIds, ["choice-2"])

        let reset = reducer.reduce(state: accepted, intent: .resetForConnectionChange).state
        XCTAssertNil(reset.pendingChoiceBlockId)
        XCTAssertTrue(reset.submittedChoiceBlockIds.isEmpty)
    }

    func testSessionSwitchMidSendReconcilesCachedDraftAndPreservesNewerEdits() {
        let reducer = ProjectSessionReducer()
        let att1 = sampleAttachment(id: "sess-att-1", name: "first.md")
        let att2 = sampleAttachment(id: "sess-att-2", name: "second.md")

        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s-1", projectName: "Alpha", cachedSession: nil)
        ).state
        state = reducer.reduce(state: state, intent: .updateComposer("세션 1 전송")).state
        state = reducer.reduce(state: state, intent: .updateAttachments([att1])).state
        let send1 = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token1, _, _, _)? = send1.effects.first else {
            return XCTFail("Expected postMessage effect for s-1")
        }

        state = reducer.reduce(
            state: send1.state,
            intent: .open(sessionId: "s-2", projectName: "Beta", cachedSession: nil)
        ).state
        XCTAssertEqual(state.draftsBySessionId["s-1"]?.text, "세션 1 전송")
        XCTAssertEqual(state.draftsBySessionId["s-1"]?.attachments, [att1])

        state = reducer.reduce(
            state: state,
            intent: .messageSent(sessionId: "s-1", sentText: "세션 1 전송", sendToken: token1)
        ).state
        XCTAssertNil(state.draftsBySessionId["s-1"])
        XCTAssertTrue(state.pendingSubmissionsBySessionId.isEmpty)

        state = reducer.reduce(
            state: state,
            intent: .open(sessionId: "s-1", projectName: "Alpha", cachedSession: nil)
        ).state
        XCTAssertEqual(state.composerText, "")
        XCTAssertTrue(state.attachments.isEmpty)

        state = reducer.reduce(state: state, intent: .updateComposer("첫 요청")).state
        state = reducer.reduce(state: state, intent: .updateAttachments([att1])).state
        let send2 = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token2, _, _, _)? = send2.effects.first else {
            return XCTFail("Expected second postMessage effect for s-1")
        }
        state = reducer.reduce(state: send2.state, intent: .updateComposer("후속 메모")).state
        state = reducer.reduce(state: state, intent: .updateAttachments([att1, att2])).state
        state = reducer.reduce(
            state: state,
            intent: .open(sessionId: "s-2", projectName: "Beta", cachedSession: nil)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .messageSent(sessionId: "s-1", sentText: "첫 요청", sendToken: token2)
        ).state
        XCTAssertEqual(state.draftsBySessionId["s-1"]?.text, "후속 메모")
        XCTAssertEqual(state.draftsBySessionId["s-1"]?.attachments, [att2])

        state = reducer.reduce(
            state: state,
            intent: .open(sessionId: "s-1", projectName: "Alpha", cachedSession: nil)
        ).state
        XCTAssertEqual(state.composerText, "후속 메모")
        XCTAssertEqual(state.attachments, [att2])

        let send3 = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token3, _, _, _)? = send3.effects.first else {
            return XCTFail("Expected third postMessage effect for s-1")
        }
        state = reducer.reduce(
            state: send3.state,
            intent: .open(sessionId: "s-2", projectName: "Beta", cachedSession: nil)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sendFailed(sessionId: "s-1", message: "전송 실패", sendToken: token3)
        ).state
        XCTAssertEqual(state.draftsBySessionId["s-1"]?.text, "후속 메모")
        XCTAssertEqual(state.draftsBySessionId["s-1"]?.attachments, [att2])
        XCTAssertTrue(state.pendingSubmissionsBySessionId.isEmpty)

        state = reducer.reduce(
            state: state,
            intent: .open(sessionId: "s-1", projectName: "Alpha", cachedSession: nil)
        ).state
        let send4 = reducer.reduce(state: state, intent: .sendMessage)
        guard case .postMessage(_, _, let token4, _, _, _)? = send4.effects.first else {
            return XCTFail("Expected fourth postMessage effect for s-1")
        }
        state = reducer.reduce(
            state: send4.state,
            intent: .open(sessionId: "s-2", projectName: "Beta", cachedSession: nil)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .open(sessionId: "s-1", projectName: "Alpha", cachedSession: nil)
        ).state
        XCTAssertNil(state.activeSendToken)
        XCTAssertEqual(state.composerText, "후속 메모")
        XCTAssertEqual(state.attachments, [att2])

        let returnedAccept = reducer.reduce(
            state: state,
            intent: .messageSent(sessionId: "s-1", sentText: "후속 메모", sendToken: token4)
        )
        XCTAssertEqual(returnedAccept.state.composerText, "")
        XCTAssertTrue(returnedAccept.state.attachments.isEmpty)
        XCTAssertNil(returnedAccept.state.draftsBySessionId["s-1"])
        XCTAssertTrue(returnedAccept.state.isAwaitingReply)
        XCTAssertTrue(returnedAccept.effects.contains { effect in
            if case .fetchSession(sessionId: "s-1", generation: _) = effect { return true }
            return false
        })
    }

    func testBotSwitchMidSendReconcilesCachedDraftWithoutMountedViewAndPreservesNewerEdits() {
        let reducer = BotsReducer()
        let att1 = sampleAttachment(id: "bot-att-1", name: "trace.log")
        let att2 = sampleAttachment(id: "bot-att-2", name: "extra.log")

        var state = BotsState()
        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(
                botId: "bot-1",
                draft: ComposerDraftSnapshot(text: "봇 1 전송", attachments: [att1])
            )
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sendPrompt(botId: "bot-1", prompt: "봇 1 전송", attachments: [att1])
        ).state
        XCTAssertNotNil(state.pendingSubmissionsByBotId["bot-1"])

        state = reducer.reduce(
            state: state,
            intent: .promptAccepted(
                botId: "bot-1",
                result: BotChatSendResult(conversationId: "conv-1", linkedRunId: "run-1")
            )
        ).state
        XCTAssertNil(state.draftsByBotId["bot-1"])
        XCTAssertNil(state.pendingSubmissionsByBotId["bot-1"])

        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(
                botId: "bot-1",
                draft: ComposerDraftSnapshot(text: "첫 지시", attachments: [att1])
            )
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sendPrompt(botId: "bot-1", prompt: "첫 지시", attachments: [att1])
        ).state
        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(
                botId: "bot-1",
                draft: ComposerDraftSnapshot(text: "후속 지시", attachments: [att1, att2])
            )
        ).state
        state = reducer.reduce(
            state: state,
            intent: .promptQueued(botId: "bot-1", runId: "run-2")
        ).state
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.text, "후속 지시")
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.attachments, [att2])
        XCTAssertNil(state.pendingSubmissionsByBotId["bot-1"])

        state = reducer.reduce(
            state: state,
            intent: .sendPrompt(botId: "bot-1", prompt: "후속 지시", attachments: [att2])
        ).state
        state = reducer.reduce(
            state: state,
            intent: .promptFailed(botId: "bot-1", message: "실패")
        ).state
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.text, "후속 지시")
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.attachments, [att2])
        XCTAssertNil(state.pendingSubmissionsByBotId["bot-1"])

        let remountCleared = BotLiveRunView.reconciledDraftAfterSend(
            currentDraft: "봇 1 전송",
            currentAttachments: [att1],
            storedDraft: .empty,
            usesStoredDraft: true,
            lastSubmittedPrompt: "",
            lastSubmittedAttachments: []
        )
        XCTAssertEqual(remountCleared, .empty)

        let remountPreserved = BotLiveRunView.reconciledDraftAfterSend(
            currentDraft: "후속 지시",
            currentAttachments: [att1, att2],
            storedDraft: ComposerDraftSnapshot(text: "후속 지시", attachments: [att2]),
            usesStoredDraft: true,
            lastSubmittedPrompt: "",
            lastSubmittedAttachments: []
        )
        XCTAssertEqual(remountPreserved.text, "후속 지시")
        XCTAssertEqual(remountPreserved.attachments, [att2])
    }

    func testBotsReducerReconcilesQuotedDraftOnBackgroundSuccessAndFailure() {
        let reducer = BotsReducer()
        var state = BotsState()

        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: "이유는?"))
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sendPrompt(botId: "bot-1", prompt: "> 원문\n\n이유는?")
        ).state
        state = reducer.reduce(
            state: state,
            intent: .promptAccepted(
                botId: "bot-1",
                result: BotChatSendResult(conversationId: "conv-1", linkedRunId: "run-1")
            )
        ).state
        XCTAssertNil(state.draftsByBotId["bot-1"])

        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: "이유는?"))
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sendPrompt(botId: "bot-1", prompt: "> 원문\n\n이유는?")
        ).state
        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: "새 질문"))
        ).state
        state = reducer.reduce(
            state: state,
            intent: .promptQueued(botId: "bot-1", runId: "run-2")
        ).state
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.text, "새 질문")

        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: "이유는?"))
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sendPrompt(botId: "bot-1", prompt: "> 원문\n\n이유는?")
        ).state
        state = reducer.reduce(
            state: state,
            intent: .promptFailed(botId: "bot-1", message: "네트워크 오류")
        ).state
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.text, "> 원문\n\n이유는?")

        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(botId: "bot-1", draft: .empty)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sendPrompt(botId: "bot-1", prompt: "> 단독 인용")
        ).state
        state = reducer.reduce(
            state: state,
            intent: .promptFailed(botId: "bot-1", message: "실패")
        ).state
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.text, "> 단독 인용")

        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: "이유는?"))
        ).state
        state = reducer.reduce(
            state: state,
            intent: .sendPrompt(botId: "bot-1", prompt: "> 원문\n\n이유는?")
        ).state
        state = reducer.reduce(
            state: state,
            intent: .updateBotDraft(botId: "bot-1", draft: ComposerDraftSnapshot(text: "수정한 질문"))
        ).state
        state = reducer.reduce(
            state: state,
            intent: .promptFailed(botId: "bot-1", message: "실패")
        ).state
        XCTAssertEqual(state.draftsByBotId["bot-1"]?.text, "> 원문\n\n수정한 질문")
    }

    func testA2UiRejectedCatalogComponentsEnforceSixComponentParityFailClosed() {
        let expected: Set<String> = ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"]
        XCTAssertEqual(A2UiSpec.rejectedCatalogComponents, expected)
        for name in expected.sorted() {
            let surface = A2UiSurface(
                surfaceId: "reject-\(name.lowercased())",
                root: "root",
                components: [
                    A2UiComponentNode(id: "root", component: name, child: "body"),
                    A2UiComponentNode(id: "body", component: "Text", props: ["text": .string("차단됨 \(name)")])
                ]
            )
            let result = A2UiSurfaceValidator.validate(surface, agentName: "Home")
            if case .rejected(let code, _, let fallback) = result {
                XCTAssertEqual(code, "rejected_catalog_component")
                XCTAssertEqual(fallback, "차단됨 \(name)")
            } else {
                XCTFail("Expected \(name) to fail closed")
            }
        }
    }

    @MainActor
    func testPhaseAHomeViewsConstructCleanly() {
        let startSection = HomeStartSection(
            items: HomeStarterItem.defaultItems,
            showStarters: true,
            idlePill: .resolveIdleBanner(isConnected: false, pendingConfirmations: 0),
            onTapPill: { _ in },
            onSelectStarter: { _ in }
        )
        let loadingView = ConversationLoadingSkeleton()
        let draftSheet = HomeStarterDraftProtectionSheet(
            confirmation: StarterDraftConfirmation(
                pendingPrompt: "예시",
                previewText: "기존 글",
                hasText: true,
                attachmentCount: 2
            ),
            onAppend: {},
            onReplace: {},
            onCancel: {}
        )
        let undoStrip = HomeStarterUndoStrip(attachmentCount: 1, onUndo: {})
        let proseWithGenUi = HomeAssistantProse(
            text: "선택해 주세요.\n```a2ui\n{}\n```",
            genuiBlocksJson: #"[{"blockId":"b1","fenceIndex":0,"block":{"kind":"choice_list","title":"선택","options":[{"id":"o1","title":"항목 1"}]}}]"#,
            canChoose: true,
            submittedBlockIds: [],
            isSendingChoice: false,
            onSelectChoice: { _, _ in }
        )

        XCTAssertNotNil(startSection.body)
        XCTAssertNotNil(loadingView.body)
        XCTAssertNotNil(draftSheet.body)
        XCTAssertNotNil(undoStrip.body)
        XCTAssertNotNil(proseWithGenUi.body)
    }

    func testHomePhotoAndKoreanTextReconcilesToSingleBubbleAndClearsWaitingViaDtoMapping() throws {
        let reducer = OrchestratorReducer()
        let photoData = Data(repeating: 0xAB, count: 1234)
        let photo = ChatAttachmentDraft(
            id: "att-photo-1",
            name: "photo_1700_1.jpg",
            mimeType: "image/jpeg",
            dataBase64: photoData.base64EncodedString(),
            sizeBytes: photoData.count
        )
        let koreanPrompt = "이 사진 속 메모를 핵심만 정리해 줘"

        let receiptJson = Data(#"""
        {"ok":true,"sessionId":"orch-1","turnId":"turn-1","itemId":"item-1","status":"running"}
        """#.utf8)
        let receiptDto = try JSONDecoder().decode(OrchestratorMessageResponseDTO.self, from: receiptJson)
        XCTAssertEqual(receiptDto.sessionId, "orch-1")
        XCTAssertEqual(receiptDto.turnId, "turn-1")
        XCTAssertEqual(receiptDto.itemId, "item-1")

        let detailJson = Data(#"""
        {
          "session": {
            "id": "orch-1",
            "projectId": "",
            "title": "홈 대화",
            "status": "idle",
            "role": "orchestrator"
          },
          "items": [
            {
              "sessionId": "orch-1",
              "turnId": "turn-1",
              "position": 0,
              "item": {
                "id": "item-1",
                "kind": "user_message",
                "status": "completed",
                "input": {
                  "text": "이 사진 속 메모를 핵심만 정리해 줘",
                  "attachments": [
                    {
                      "id": "art-1",
                      "type": "image",
                      "kind": "image",
                      "name": "photo_1700_1.jpg",
                      "mimeType": "image/jpeg",
                      "mediaType": "image/jpeg",
                      "sizeBytes": 1234,
                      "path": "/tmp/chat-attachments/sessions/orch-1/photo_1700_1.jpg"
                    }
                  ]
                }
              }
            },
            {
              "sessionId": "orch-1",
              "turnId": "turn-1",
              "position": 1,
              "item": {
                "id": "item-2",
                "kind": "assistant_message",
                "text": "핵심 3가지를 정리했어요."
              }
            }
          ]
        }
        """#.utf8)
        let detailDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: detailJson)
        let detail = DtoMapper.mapSessionDetail(detailDto, fallbackSessionId: "orch-1")
        let mappedUser = try XCTUnwrap(detail.messages.first)
        XCTAssertEqual(mappedUser.id, "item-1")
        XCTAssertEqual(mappedUser.turnId, "turn-1")
        XCTAssertEqual(mappedUser.rawText, koreanPrompt)
        XCTAssertTrue(mappedUser.content.contains("첨부 파일: photo_1700_1.jpg"))
        XCTAssertEqual(mappedUser.attachments.count, 1)
        XCTAssertEqual(mappedUser.attachments[0].name, "photo_1700_1.jpg")
        XCTAssertEqual(mappedUser.attachments[0].mimeType, "image/jpeg")
        XCTAssertEqual(mappedUser.attachments[0].sizeBytes, 1234)

        var state = OrchestratorState(sessionId: "orch-1", sessionStatus: "idle")
        state = reducer.reduce(state: state, intent: .updateComposer(koreanPrompt)).state
        state = reducer.reduce(state: state, intent: .updateAttachments([photo])).state
        state = reducer.reduce(state: state, intent: .submitPrompt).state
        XCTAssertEqual(state.pendingMessages.count, 1)
        XCTAssertTrue(state.showsThinkingIndicator)

        let accepted = reducer.reduce(
            state: state,
            intent: .promptAccepted(
                sessionId: receiptDto.sessionId,
                status: receiptDto.status,
                sentText: koreanPrompt,
                sendToken: 1,
                turnId: receiptDto.turnId,
                itemId: receiptDto.itemId
            )
        ).state
        XCTAssertEqual(accepted.pendingMessages.first?.serverItemId, "item-1")
        XCTAssertEqual(accepted.pendingMessages.first?.serverTurnId, "turn-1")

        let settledById = reducer.reduce(
            state: accepted,
            intent: .sessionLoaded(detail, generation: accepted.loadGeneration)
        ).state
        XCTAssertTrue(settledById.pendingMessages.isEmpty)
        XCTAssertEqual(settledById.messages.filter { $0.role == .user }.count, 1)
        XCTAssertEqual(settledById.messages.count, 2)
        XCTAssertFalse(settledById.isAwaitingReply)
        XCTAssertFalse(settledById.showsThinkingIndicator)

        let heicPhoto = ChatAttachmentDraft(
            id: "att-heic-1",
            name: "photo_1700_1.heic",
            mimeType: "image/heic",
            dataBase64: Data(repeating: 0xCD, count: 2048).base64EncodedString(),
            sizeBytes: 2048
        )
        var preAcceptState = OrchestratorState(sessionId: "orch-1", sessionStatus: "idle")
        preAcceptState = reducer.reduce(state: preAcceptState, intent: .updateComposer(koreanPrompt)).state
        preAcceptState = reducer.reduce(state: preAcceptState, intent: .updateAttachments([heicPhoto])).state
        preAcceptState = reducer.reduce(state: preAcceptState, intent: .submitPrompt).state
        preAcceptState = reducer.reduce(
            state: preAcceptState,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: koreanPrompt, sendToken: 1)
        ).state
        let settledStructured = reducer.reduce(
            state: preAcceptState,
            intent: .sessionLoaded(detail, generation: preAcceptState.loadGeneration)
        ).state
        XCTAssertTrue(settledStructured.pendingMessages.isEmpty)
        XCTAssertEqual(settledStructured.messages.filter { $0.role == .user }.count, 1)
        XCTAssertFalse(settledStructured.showsThinkingIndicator)
    }

    func testHomeAttachmentOnlyPendingNeverMatchesUnrelatedTextOrDifferentAttachment() {
        let reducer = OrchestratorReducer()
        let photoA = ChatAttachmentDraft(
            id: "att-a",
            name: "photo_a.jpg",
            mimeType: "image/jpeg",
            dataBase64: Data(repeating: 0x11, count: 32).base64EncodedString(),
            sizeBytes: 32
        )

        var state = OrchestratorState(sessionId: "orch-1", sessionStatus: "idle")
        state = reducer.reduce(state: state, intent: .updateAttachments([photoA])).state
        state = reducer.reduce(state: state, intent: .submitPrompt).state
        state = reducer.reduce(
            state: state,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: "", sendToken: 1)
        ).state

        let unrelatedTextDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "running"),
            messages: [
                ProjectSessionMessage(
                    id: "u-text-only",
                    role: .user,
                    content: "관련 없는 텍스트 메시지",
                    rawText: "관련 없는 텍스트 메시지",
                    attachments: []
                )
            ]
        )
        let afterTextOnly = reducer.reduce(
            state: state,
            intent: .sessionLoaded(unrelatedTextDetail, generation: state.loadGeneration)
        ).state
        XCTAssertEqual(afterTextOnly.pendingMessages.count, 1)
        XCTAssertEqual(afterTextOnly.messages.count, 2)

        let refreshedForDiffAtt = reducer.reduce(state: afterTextOnly, intent: .refresh).state
        let differentAttachmentDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "running"),
            messages: [
                ProjectSessionMessage(
                    id: "u-text-only",
                    role: .user,
                    content: "관련 없는 텍스트 메시지",
                    rawText: "관련 없는 텍스트 메시지",
                    attachments: []
                ),
                ProjectSessionMessage(
                    id: "u-other-pdf",
                    role: .user,
                    content: "첨부 파일: report.pdf",
                    rawText: "",
                    attachments: [SessionMessageAttachment(name: "report.pdf", mimeType: "application/pdf", sizeBytes: 90, kind: "file")]
                )
            ]
        )
        let afterDiffAtt = reducer.reduce(
            state: refreshedForDiffAtt,
            intent: .sessionLoaded(differentAttachmentDetail, generation: refreshedForDiffAtt.loadGeneration)
        ).state
        XCTAssertEqual(afterDiffAtt.pendingMessages.count, 1)
        XCTAssertEqual(afterDiffAtt.messages.count, 3)

        let refreshedForMatch = reducer.reduce(state: afterDiffAtt, intent: .refresh).state
        let matchingDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "idle"),
            messages: differentAttachmentDetail.messages + [
                ProjectSessionMessage(
                    id: "u-photo-a",
                    role: .user,
                    content: "첨부 파일: photo_a.jpg",
                    rawText: "",
                    attachments: [SessionMessageAttachment(name: "photo_a.jpg", mimeType: "image/jpeg", sizeBytes: 32, kind: "image")]
                )
            ]
        )
        let afterMatch = reducer.reduce(
            state: refreshedForMatch,
            intent: .sessionLoaded(matchingDetail, generation: refreshedForMatch.loadGeneration)
        ).state
        XCTAssertTrue(afterMatch.pendingMessages.isEmpty)
        XCTAssertEqual(afterMatch.messages.count, 3)
        XCTAssertFalse(afterMatch.showsThinkingIndicator)
    }

    func testHomeIdenticalBodySentTwiceMatchesOneToOneWithoutCollapsingSecondSend() {
        let reducer = OrchestratorReducer()
        let repeatedText = "현재 상태 다시 확인해 줘"

        var state = OrchestratorState(sessionId: "orch-1", sessionStatus: "idle")
        state = reducer.reduce(state: state, intent: .updateComposer(repeatedText)).state
        state = reducer.reduce(state: state, intent: .submitPrompt).state
        state = reducer.reduce(
            state: state,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: repeatedText, sendToken: 1)
        ).state

        state = reducer.reduce(state: state, intent: .updateComposer(repeatedText)).state
        state = reducer.reduce(state: state, intent: .submitPrompt).state
        state = reducer.reduce(
            state: state,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: repeatedText, sendToken: 2)
        ).state
        XCTAssertEqual(state.pendingMessages.count, 2)
        XCTAssertEqual(state.pendingMessages.map(\.baselineCount), [0, 1])

        let onlyFirstPersisted = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "running"),
            messages: [
                ProjectSessionMessage(id: "u-1", role: .user, content: repeatedText, rawText: repeatedText)
            ]
        )
        let afterPoll1 = reducer.reduce(
            state: state,
            intent: .sessionLoaded(onlyFirstPersisted, generation: state.loadGeneration)
        ).state
        XCTAssertEqual(afterPoll1.pendingMessages.count, 1)
        XCTAssertEqual(afterPoll1.pendingMessages.first?.sendToken, 2)
        XCTAssertEqual(afterPoll1.messages.count, 2)

        let poll2 = reducer.reduce(state: afterPoll1, intent: .refresh).state
        let stillOnlyFirst = reducer.reduce(
            state: poll2,
            intent: .sessionLoaded(onlyFirstPersisted, generation: poll2.loadGeneration)
        ).state
        XCTAssertEqual(stillOnlyFirst.pendingMessages.count, 1)
        XCTAssertEqual(stillOnlyFirst.pendingMessages.first?.sendToken, 2)
        XCTAssertEqual(stillOnlyFirst.messages.count, 2)

        let poll3 = reducer.reduce(state: stillOnlyFirst, intent: .refresh).state
        let bothPersisted = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "idle"),
            messages: [
                ProjectSessionMessage(id: "u-1", role: .user, content: repeatedText, rawText: repeatedText),
                ProjectSessionMessage(id: "u-2", role: .user, content: repeatedText, rawText: repeatedText)
            ]
        )
        let afterBoth = reducer.reduce(
            state: poll3,
            intent: .sessionLoaded(bothPersisted, generation: poll3.loadGeneration)
        ).state
        XCTAssertTrue(afterBoth.pendingMessages.isEmpty)
        XCTAssertEqual(afterBoth.messages.count, 2)
        XCTAssertFalse(afterBoth.showsThinkingIndicator)
    }

    func testHomePendingPromptIsolatedAcrossOtherSessionLoads() {
        let reducer = OrchestratorReducer()
        let att = sampleAttachment(id: "iso-att", name: "notes.txt")
        let body = "동일한 요청 문구"

        var state = OrchestratorState(sessionId: "orch-1", sessionStatus: "idle")
        state = reducer.reduce(state: state, intent: .updateComposer(body)).state
        state = reducer.reduce(state: state, intent: .updateAttachments([att])).state
        state = reducer.reduce(state: state, intent: .submitPrompt).state
        state = reducer.reduce(
            state: state,
            intent: .promptAccepted(
                sessionId: "orch-1",
                status: "running",
                sentText: body,
                sendToken: 1,
                turnId: "turn-orch-1",
                itemId: "item-orch-1"
            )
        ).state

        let otherSessionDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-2", projectId: "", title: "다른 세션", status: "idle"),
            messages: [
                ProjectSessionMessage(
                    id: "item-orch-2",
                    turnId: "turn-orch-2",
                    role: .user,
                    content: "\(body)\n\n첨부 파일: notes.txt",
                    rawText: body,
                    attachments: [SessionMessageAttachment(name: "notes.txt", mimeType: "text/plain", sizeBytes: 5, kind: "file")]
                )
            ]
        )
        let afterOtherSession = reducer.reduce(
            state: state,
            intent: .sessionLoaded(otherSessionDetail, generation: state.loadGeneration)
        ).state
        XCTAssertEqual(afterOtherSession.pendingMessages.count, 1)
        XCTAssertEqual(afterOtherSession.pendingMessages.first?.sessionId, "orch-1")
        XCTAssertEqual(afterOtherSession.messages.count, 1)
        XCTAssertEqual(afterOtherSession.messages.first?.id, "item-orch-2")
        XCTAssertFalse(afterOtherSession.showsThinkingIndicator)

        let reloadOriginal = reducer.reduce(state: afterOtherSession, intent: .refresh).state
        let originalSessionDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "idle"),
            messages: [
                ProjectSessionMessage(
                    id: "item-orch-1",
                    turnId: "turn-orch-1",
                    role: .user,
                    content: "\(body)\n\n첨부 파일: notes.txt",
                    rawText: body,
                    attachments: [SessionMessageAttachment(name: "notes.txt", mimeType: "text/plain", sizeBytes: 5, kind: "file")]
                )
            ]
        )
        let afterOriginal = reducer.reduce(
            state: reloadOriginal,
            intent: .sessionLoaded(originalSessionDetail, generation: reloadOriginal.loadGeneration)
        ).state
        XCTAssertTrue(afterOriginal.pendingMessages.isEmpty)
        XCTAssertEqual(afterOriginal.messages.count, 1)
        XCTAssertEqual(afterOriginal.messages.first?.id, "item-orch-1")
        XCTAssertFalse(afterOriginal.showsThinkingIndicator)
    }

    func testHomeDelayedResponseAndSendFailurePreservePendingWithoutGhostWaitingState() {
        let reducer = OrchestratorReducer()
        let att = sampleAttachment(id: "delay-att", name: "photo.jpg")
        let prompt = "지연 응답 테스트"

        var state = OrchestratorState(sessionId: "orch-1", sessionStatus: "idle")
        state = reducer.reduce(state: state, intent: .updateComposer(prompt)).state
        state = reducer.reduce(state: state, intent: .updateAttachments([att])).state
        state = reducer.reduce(state: state, intent: .submitPrompt).state
        state = reducer.reduce(
            state: state,
            intent: .promptAccepted(
                sessionId: "orch-1",
                status: "running",
                sentText: prompt,
                sendToken: 1,
                turnId: "turn-delayed",
                itemId: "item-delayed"
            )
        ).state

        let emptyPoll = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "idle"),
            messages: []
        )
        let whileDelayed = reducer.reduce(
            state: state,
            intent: .sessionLoaded(emptyPoll, generation: state.loadGeneration)
        ).state
        XCTAssertEqual(whileDelayed.pendingMessages.count, 1)
        XCTAssertEqual(whileDelayed.messages.count, 1)
        XCTAssertTrue(whileDelayed.showsThinkingIndicator)

        let nextPoll = reducer.reduce(state: whileDelayed, intent: .refresh).state
        let arrivedDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-1", projectId: "", title: "홈", status: "idle"),
            messages: [
                ProjectSessionMessage(
                    id: "item-delayed",
                    turnId: "turn-delayed",
                    role: .user,
                    content: "\(prompt)\n\n첨부 파일: photo.jpg",
                    rawText: prompt,
                    attachments: [SessionMessageAttachment(name: "photo.jpg", mimeType: "text/plain", sizeBytes: 5, kind: "file")]
                ),
                ProjectSessionMessage(id: "reply-1", turnId: "turn-delayed", role: .assistant, content: "확인했어요.")
            ]
        )
        let settled = reducer.reduce(
            state: nextPoll,
            intent: .sessionLoaded(arrivedDetail, generation: nextPoll.loadGeneration)
        ).state
        XCTAssertTrue(settled.pendingMessages.isEmpty)
        XCTAssertEqual(settled.messages.count, 2)
        XCTAssertFalse(settled.showsThinkingIndicator)

        var failState = OrchestratorState(sessionId: "orch-1", sessionStatus: "idle")
        failState = reducer.reduce(state: failState, intent: .updateComposer("실패 복구 테스트")).state
        failState = reducer.reduce(state: failState, intent: .updateAttachments([att])).state
        failState = reducer.reduce(state: failState, intent: .submitPrompt).state
        XCTAssertEqual(failState.pendingMessages.count, 1)
        XCTAssertTrue(failState.showsThinkingIndicator)

        let failed = reducer.reduce(
            state: failState,
            intent: .sendFailed(message: "서버 오류", sentText: "실패 복구 테스트", sendToken: 1)
        ).state
        XCTAssertTrue(failed.pendingMessages.isEmpty)
        XCTAssertTrue(failed.messages.isEmpty)
        XCTAssertEqual(failed.composerText, "실패 복구 테스트")
        XCTAssertEqual(failed.attachments, [att])
        XCTAssertFalse(failed.isAwaitingReply)
        XCTAssertFalse(failed.showsThinkingIndicator)
        XCTAssertEqual(failed.errorMessage, "서버 오류")
    }

    @MainActor
    func testOrchestratorReducerAndBriefingViewPreserveTurnStateAndUseSentMessagesForChoices() throws {
        let reducer = OrchestratorReducer()
        let genuiJson = #"""
        [{"blockId":"home-choice-sent","fenceIndex":0,"block":{"kind":"choice_list","title":"진행 방향","options":[{"id":"opt-1","title":"첫째 안"},{"id":"opt-2","title":"둘째 안"}]}}]
        """#
        let loadStart = reducer.reduce(state: OrchestratorState(), intent: .load).state
        let detail = ProjectSessionDetail(
            session: ProjectSessionSummary(id: "orch-turn-state", projectId: "", title: "홈", status: "idle"),
            messages: [
                ProjectSessionMessage(
                    id: "m-assistant-sent",
                    turnId: "t-1",
                    role: .assistant,
                    content: "골라 주세요.\n```a2ui\n{}\n```",
                    genuiBlocksJson: genuiJson,
                    turnState: .sent
                ),
                ProjectSessionMessage(
                    id: "m-user-cancelled",
                    turnId: "t-2",
                    role: .user,
                    content: "취소한 홈 질문\n\n첨부 파일: spec.png",
                    rawText: "취소한 홈 질문",
                    turnState: .cancelled,
                    hasAttachments: true
                ),
                ProjectSessionMessage(
                    id: "m-assistant-cancelled",
                    turnId: "t-2",
                    role: .assistant,
                    content: "취소된 부분 답변",
                    turnState: .cancelled
                ),
                ProjectSessionMessage(
                    id: "m-user-queued",
                    turnId: "t-3",
                    role: .user,
                    content: "줄 선 홈 질문",
                    rawText: "줄 선 홈 질문",
                    turnState: .queued,
                    hasAttachments: false
                )
            ]
        )
        let loaded = reducer.reduce(
            state: loadStart,
            intent: .sessionLoaded(detail, generation: loadStart.loadGeneration)
        ).state

        XCTAssertEqual(loaded.messages.map(\.turnState), [.sent, .cancelled, .cancelled, .queued])
        XCTAssertEqual(loaded.messages[1].hasAttachments, true)
        XCTAssertEqual(loaded.messages[1].restorableUnsentText, "취소한 홈 질문")
        XCTAssertEqual(loaded.messages[3].hasAttachments, false)
        XCTAssertEqual(loaded.messages[3].restorableUnsentText, "줄 선 홈 질문")

        XCTAssertEqual(OrchestratorState.latestChoiceMessageId(in: loaded.messages), "m-assistant-sent")
        let withSentFollowup = loaded.messages + [
            OrchestratorMessage(
                id: "m-user-sent",
                turnId: "t-4",
                role: .user,
                text: "실제 보낸 말",
                timestamp: Date(),
                turnState: .sent
            )
        ]
        XCTAssertNil(OrchestratorState.latestChoiceMessageId(in: withSentFollowup))

        XCTAssertEqual(
            BriefingView.turnStateCaption(for: loaded.messages[1], isSessionActive: false),
            "보내지 않은 말이에요. 첨부는 다시 골라 주세요."
        )
        XCTAssertEqual(
            BriefingView.turnStateCaption(for: loaded.messages[3], isSessionActive: true),
            "답변이 끝나면 이어서 볼게요"
        )
        XCTAssertEqual(
            BriefingView.turnStateCaption(for: loaded.messages[3], isSessionActive: false),
            "아직 보내지 않았어요"
        )
        XCTAssertFalse(
            BriefingView.canRestoreUnsent(
                canEditWorkspace: false,
                isConnected: true,
                isUnreachable: false,
                estopActive: false
            )
        )
        XCTAssertTrue(
            BriefingView.canRestoreUnsent(
                canEditWorkspace: true,
                isConnected: true,
                isUnreachable: false,
                estopActive: false
            )
        )

        #if os(macOS)
        let stdProfile = RemoteHostProfile(
            id: "https://home-std.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://home-std.tail.ts.net")),
            scope: .standard
        )
        let stdConnection = ConnectionStore(
            initialState: ConnectionState(
                profiles: [stdProfile],
                activeProfileId: stdProfile.id
            ),
            reducer: ConnectionReducer()
        ) { _, _ in }
        var stdInitial = loaded
        stdInitial.composerText = "기존 홈 초안"
        var sentPrompts = 0
        let stdOrchestrator = OrchestratorStore(
            initialState: stdInitial,
            reducer: OrchestratorReducer()
        ) { effect, _ in
            if case .sendPrompt = effect { sentPrompts += 1 }
        }
        let boardStore = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let stdScreen = HostedScreen(
            BriefingView(
                board: boardStore,
                orchestrator: stdOrchestrator,
                connection: stdConnection,
                unreadCount: 0,
                qaPendingCount: 0,
                estopActive: false
            ),
            width: 390,
            height: 1600
        )
        defer { stdScreen.close() }
        XCTAssertTrue(stdScreen.shows("보내지 않은 말이에요. 첨부는 다시 골라 주세요."))
        XCTAssertTrue(stdScreen.shows("아직 보내지 않았어요"))
        XCTAssertNotNil(stdScreen.element("home-msg-restore-button"))
        XCTAssertTrue(stdScreen.press("home-msg-restore-button"))
        XCTAssertEqual(stdOrchestrator.state.composerText, "기존 홈 초안\n취소한 홈 질문")
        XCTAssertEqual(sentPrompts, 0)

        let roProfile = RemoteHostProfile(
            id: "https://home-ro.tail.ts.net",
            label: "Desk RO",
            baseURL: try XCTUnwrap(URL(string: "https://home-ro.tail.ts.net")),
            scope: .readonly
        )
        let roConnection = ConnectionStore(
            initialState: ConnectionState(
                profiles: [roProfile],
                activeProfileId: roProfile.id
            ),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let roOrchestrator = OrchestratorStore(
            initialState: loaded,
            reducer: OrchestratorReducer()
        ) { _, _ in }
        let roScreen = HostedScreen(
            BriefingView(
                board: boardStore,
                orchestrator: roOrchestrator,
                connection: roConnection,
                unreadCount: 0,
                qaPendingCount: 0,
                estopActive: false
            ),
            width: 390,
            height: 1600
        )
        defer { roScreen.close() }
        XCTAssertTrue(roScreen.shows("보내지 않은 말이에요. 첨부는 다시 골라 주세요."))
        XCTAssertNil(roScreen.element("home-msg-restore-button"))
        #endif
    }

    @MainActor
    func testBriefingViewHidesRestoreUnsentButtonWhenConnectionIsUnreachable() throws {
        XCTAssertFalse(
            BriefingView.canRestoreUnsent(
                canEditWorkspace: true,
                isConnected: true,
                isUnreachable: true,
                estopActive: false
            )
        )

        #if os(macOS)
        let profile = RemoteHostProfile(
            id: "https://home-unreachable.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://home-unreachable.tail.ts.net")),
            scope: .standard
        )
        var connectionState = ConnectionState(
            profiles: [profile],
            activeProfileId: profile.id
        )
        connectionState.requiresRepair = false
        connectionState.health = nil
        connectionState.isCheckingHealth = false
        connectionState.errorMessage = "서버에 연결할 수 없어요"
        XCTAssertTrue(connectionState.canEditWorkspace)

        let connection = ConnectionStore(
            initialState: connectionState,
            reducer: ConnectionReducer()
        ) { _, _ in }
        let orchestrator = OrchestratorStore(
            initialState: OrchestratorState(
                sessionId: "orch-unreachable",
                messages: [
                    OrchestratorMessage(
                        id: "m-user-cancelled",
                        turnId: "t-1",
                        role: .user,
                        text: "연결 끊김 취소 말",
                        rawText: "연결 끊김 취소 말",
                        timestamp: Date(),
                        turnState: .cancelled,
                        hasAttachments: false
                    )
                ]
            ),
            reducer: OrchestratorReducer()
        ) { _, _ in }
        let boardStore = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let screen = HostedScreen(
            BriefingView(
                board: boardStore,
                orchestrator: orchestrator,
                connection: connection,
                unreadCount: 0,
                qaPendingCount: 0,
                estopActive: false
            ),
            width: 390,
            height: 1600
        )
        defer { screen.close() }
        XCTAssertTrue(screen.shows("보내지 않은 말이에요."))
        XCTAssertNil(screen.element("home-msg-restore-button"))
        #endif
    }
}
