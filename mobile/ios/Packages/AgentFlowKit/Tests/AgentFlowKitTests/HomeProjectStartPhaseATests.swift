import AgentFlowAGUI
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
        XCTAssertEqual(HomeStartCopy.title, "무엇을 도와드릴까요?")
        XCTAssertEqual(HomeStartCopy.subtitle, "한 줄의 메모부터 함께 시작해요.")
        XCTAssertEqual(HomeStartCopy.editBeforeSendHint, "보내기 전에 내용을 고칠 수 있어요.")

        let items = HomeStarterItem.defaultItems
        XCTAssertEqual(items.count, 3)
        XCTAssertEqual(items.map(\.title), ["글 다듬기", "할 일 정리하기", "프로젝트 이어가기"])
        if case .fillPrompt(let writePrompt) = items[0].action {
            XCTAssertFalse(writePrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            XCTAssertTrue(writePrompt.hasSuffix("\n\n"))
            XCTAssertTrue(writePrompt.contains("아래 초안을"))
        } else {
            XCTFail("Expected fillPrompt for first starter")
        }
        if case .fillPrompt(let todoPrompt) = items[1].action {
            XCTAssertFalse(todoPrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            XCTAssertTrue(todoPrompt.hasSuffix("\n\n"))
            XCTAssertTrue(todoPrompt.contains("아래 메모에서"))
        } else {
            XCTFail("Expected fillPrompt for second starter")
        }
        XCTAssertEqual(items[2].action, .openProjectPicker)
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

        let prompt = "아래 메모에서 해야 할 일을 순서와 우선순위로 정리해 줘.\n\n"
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
        let starterPrompt = "아래 초안을 읽는 사람이 바로 이해할 수 있게 문장을 다듬어 줘.\n\n"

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
        XCTAssertNil(oState.selectedProjectId)
        XCTAssertEqual(oState.composerText, "홈 초안")
        XCTAssertEqual(oState.attachments, [homeAtt])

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
        let choiceSubmitted = reducer.reduce(state: withDraft, intent: .submitChoice("초안 문장 다듬기"))
        XCTAssertEqual(choiceSubmitted.state.composerText, "미리 쓰던 메모")
        XCTAssertTrue(choiceSubmitted.state.activeSendIsChoice)
        XCTAssertEqual(
            choiceSubmitted.effects,
            [.sendPrompt(text: "초안 문장 다듬기", model: nil, sendToken: 1)]
        )

        let accepted = reducer.reduce(
            state: choiceSubmitted.state,
            intent: .promptAccepted(sessionId: "orch-1", status: "running", sentText: "초안 문장 다듬기", sendToken: 1)
        )
        XCTAssertEqual(accepted.state.confirmedChoiceCount, 1)
        XCTAssertFalse(accepted.state.activeSendIsChoice)
        XCTAssertEqual(accepted.state.composerText, "미리 쓰던 메모")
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
        let loadingView = HomeConversationLoadingView()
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
}
