@testable import AgentFlowAGUI
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
#if os(macOS)
import SwiftUI
#endif
import XCTest

final class NaraQuestionDockAndLayoutTests: XCTestCase {
    func testLayoutTierTransitionsAndRightPanelRestore() {
        var state = NaraLayoutFoldState(width: 1440, height: 900)
        state.resize(width: 1440, height: 900)
        XCTAssertEqual(state.tier, .wide)
        XCTAssertEqual(state.tier.columnCount, 3)

        state.openRightPanel("info")
        XCTAssertEqual(state.activeRightPanel, "info")

        state.resize(width: 960, height: 900)
        XCTAssertEqual(state.tier, .medium)
        XCTAssertEqual(state.tier.columnCount, 2)
        XCTAssertNil(state.activeRightPanel)
        XCTAssertEqual(state.savedRightPanel, "info")

        state.resize(width: 680, height: 900)
        XCTAssertEqual(state.tier, .narrow)
        XCTAssertEqual(state.tier.columnCount, 1)
        XCTAssertNil(state.activeRightPanel)
        XCTAssertEqual(state.savedRightPanel, "info")

        state.setLeftDrawerOpen(true)
        XCTAssertTrue(state.isLeftDrawerOpen)

        state.resize(width: 1440, height: 900)
        XCTAssertEqual(state.tier, .wide)
        XCTAssertFalse(state.isLeftDrawerOpen)
        XCTAssertEqual(state.activeRightPanel, "info")
        XCTAssertNil(state.savedRightPanel)
    }

    func testRightPanelRestoresAfterPassingThroughCompactHeight() {
        var state = NaraLayoutFoldState(width: 1440, height: 900)
        state.resize(width: 1440, height: 900)
        state.openRightPanel("diff")

        state.resize(width: 960, height: 900)
        XCTAssertEqual(state.tier, .medium)
        XCTAssertNil(state.activeRightPanel)
        XCTAssertEqual(state.savedRightPanel, "diff")

        state.resize(width: 960, height: 375)
        XCTAssertTrue(state.isCompactLandscape)
        XCTAssertTrue(state.hidesAuxChrome)
        XCTAssertTrue(state.showsBottomTabs(hasExpandedAskOrQuestion: false))
        XCTAssertFalse(state.showsBottomTabs(hasExpandedAskOrQuestion: true))
        XCTAssertNil(state.activeRightPanel)
        XCTAssertEqual(state.savedRightPanel, "diff")

        state.resize(width: 1440, height: 375)
        XCTAssertTrue(state.isCompactLandscape)
        XCTAssertNil(state.activeRightPanel)
        XCTAssertEqual(state.savedRightPanel, "diff")

        state.resize(width: 1440, height: 900)
        XCTAssertFalse(state.isCompactLandscape)
        XCTAssertEqual(state.tier, .wide)
        XCTAssertEqual(state.activeRightPanel, "diff")
        XCTAssertNil(state.savedRightPanel)
    }

    func testConversationChangeAndManualToggleClearSavedRightPanel() {
        var state = NaraLayoutFoldState(width: 1440, height: 900)
        state.resize(width: 1440, height: 900)
        state.openRightPanel("info")

        state.resize(width: 960, height: 900)
        XCTAssertEqual(state.savedRightPanel, "info")

        state.didChangeConversation()
        XCTAssertNil(state.savedRightPanel)
        state.resize(width: 1440, height: 900)
        XCTAssertNil(state.activeRightPanel)

        state.openRightPanel("files")
        state.resize(width: 960, height: 900)
        state.toggleRightPanel("info")
        XCTAssertNil(state.savedRightPanel)
        XCTAssertEqual(state.activeRightPanel, "info")
    }

    func testCompactLandscapeAndBreakpointBoundaries() {
        XCTAssertEqual(NaraLayoutTier.resolve(width: 599, height: 844), .phone)
        XCTAssertEqual(NaraLayoutTier.resolve(width: 600, height: 1024), .narrow)
        XCTAssertEqual(NaraLayoutTier.resolve(width: 859, height: 1024), .narrow)
        XCTAssertEqual(NaraLayoutTier.resolve(width: 860, height: 900), .medium)
        XCTAssertEqual(NaraLayoutTier.resolve(width: 1179, height: 900), .medium)
        XCTAssertEqual(NaraLayoutTier.resolve(width: 1180, height: 900), .wide)

        XCTAssertFalse(NaraLayoutTier.isCompactLandscape(height: 390, isVerticalSizeCompact: true))
        XCTAssertTrue(NaraLayoutTier.isCompactLandscape(height: 380, isVerticalSizeCompact: false))
        XCTAssertTrue(NaraLayoutTier.isCompactLandscape(height: 375, isVerticalSizeCompact: true))

        var landscape390 = NaraLayoutFoldState(width: 844, height: 390, isVerticalSizeCompact: true)
        landscape390.resize(width: 844, height: 390, isVerticalSizeCompact: true)
        XCTAssertEqual(landscape390.tier, .phone)
        XCTAssertFalse(landscape390.isCompactLandscape)
        XCTAssertTrue(landscape390.showsBottomTabs(hasExpandedAskOrQuestion: true))

        var landscape = NaraLayoutFoldState(width: 667, height: 375)
        landscape.resize(width: 667, height: 375)
        XCTAssertEqual(landscape.tier, .phone)
        XCTAssertTrue(landscape.isCompactLandscape)
        XCTAssertTrue(landscape.showsBottomTabs)
        XCTAssertTrue(landscape.showsBottomTabs(hasExpandedAskOrQuestion: false))
        XCTAssertFalse(landscape.showsBottomTabs(hasExpandedAskOrQuestion: true))
        XCTAssertTrue(landscape.hidesAuxChrome)

        var wide = NaraLayoutFoldState(width: 1440, height: 900)
        wide.resize(width: 1440, height: 900)
        XCTAssertEqual(wide.effectiveRightPanelId, "overview")
        wide.closeRightPanel()
        XCTAssertNil(wide.effectiveRightPanelId)
        wide.toggleOverview()
        XCTAssertEqual(wide.effectiveRightPanelId, "overview")

        let cappedBody = NaraQuestionDockState.maxCardBodyHeight(
            viewportHeight: 375,
            isPhone: true,
            isCompactLandscape: true
        )
        let portraitBody = NaraQuestionDockState.maxCardBodyHeight(
            viewportHeight: 844,
            isPhone: true,
            isCompactLandscape: false
        )
        XCTAssertLessThan(cappedBody, portraitBody)
        XCTAssertLessThanOrEqual(cappedBody, 208)
        XCTAssertLessThanOrEqual(
            cappedBody + NaraQuestionDockState.chromeOverhead(viewportHeight: 375, isCompactLandscape: true),
            375
        )
    }

    func testKeyboardOpenViewportPreservesShellTierAndOrientation() {
        let ipadWideFull = CGSize(width: 1180, height: 820)
        let ipadWideKeyboard = CGSize(width: 1180, height: 410)
        let resolvedWide = NaraViewportKey.preferredSize(ignoringKeyboard: ipadWideFull, fallback: ipadWideKeyboard)
        XCTAssertEqual(NaraLayoutTier.resolve(width: resolvedWide.width, height: resolvedWide.height), .wide)
        XCTAssertFalse(NaraLayoutTier.isCompactLandscape(height: resolvedWide.height))

        let ipadMediumFull = CGSize(width: 1024, height: 768)
        let ipadMediumKeyboard = CGSize(width: 1024, height: 380)
        let resolvedMedium = NaraViewportKey.preferredSize(ignoringKeyboard: ipadMediumFull, fallback: ipadMediumKeyboard)
        XCTAssertEqual(NaraLayoutTier.resolve(width: resolvedMedium.width, height: resolvedMedium.height), .medium)
        XCTAssertFalse(NaraLayoutTier.isCompactLandscape(height: resolvedMedium.height))

        let sePortraitFull = CGSize(width: 375, height: 667)
        let sePortraitKeyboard = CGSize(width: 375, height: 350)
        let resolvedSE = NaraViewportKey.preferredSize(ignoringKeyboard: sePortraitFull, fallback: sePortraitKeyboard)
        XCTAssertEqual(NaraLayoutTier.resolve(width: resolvedSE.width, height: resolvedSE.height), .phone)
        XCTAssertFalse(NaraLayoutTier.isCompactLandscape(height: resolvedSE.height))

        let fallback = NaraViewportKey.preferredSize(ignoringKeyboard: .zero, fallback: ipadWideFull)
        XCTAssertEqual(fallback, ipadWideFull)
    }

    func testTightKeyboardHeightBudgetFitsWithoutClippingAndCollapsesWhenFocused() {
        XCTAssertTrue(NaraQuestionDockState.isTightKeyboard(viewportHeight: 160))
        XCTAssertTrue(NaraQuestionDockState.isTightKeyboard(viewportHeight: 143))
        XCTAssertFalse(NaraQuestionDockState.isTightKeyboard(viewportHeight: 340))
        XCTAssertFalse(NaraQuestionDockState.isTightKeyboard(viewportHeight: 0))

        for (height, compact) in [(160 as CGFloat, true), (143, true), (120, true), (250, false), (340, false)] {
            let body = NaraQuestionDockState.maxCardBodyHeight(
                viewportHeight: height,
                isPhone: true,
                isCompactLandscape: compact
            )
            let overhead = NaraQuestionDockState.chromeOverhead(
                viewportHeight: height,
                isCompactLandscape: compact
            )
            XCTAssertGreaterThanOrEqual(body, 0)
            XCTAssertLessThanOrEqual(body + overhead, height, "height=\(height)")
        }

        XCTAssertTrue(NaraQuestionDockState.shouldCollapseBodyForTightFocus(
            viewportHeight: 130,
            isPhone: true,
            isCompactLandscape: true,
            isTextInputFocused: true
        ))
        XCTAssertFalse(NaraQuestionDockState.shouldCollapseBodyForTightFocus(
            viewportHeight: 130,
            isPhone: true,
            isCompactLandscape: true,
            isTextInputFocused: false
        ))
        XCTAssertFalse(NaraQuestionDockState.shouldCollapseBodyForTightFocus(
            viewportHeight: 160,
            isPhone: true,
            isCompactLandscape: true,
            isTextInputFocused: true
        ))
    }

    @MainActor
    func testBottomTabsRestoreOnRootAndStayHiddenOnPushedTaskRoute() {
        let router = AppRouter()
        let phoneLayout = AgentFlowTabLayout(windowWidth: 375)
        XCTAssertEqual(router.shellVisibility(layout: phoneLayout, keyboardVisible: false), .tabs)
        XCTAssertEqual(router.shellVisibility(layout: phoneLayout, keyboardVisible: true), .hidden)

        var compactState = NaraLayoutFoldState(width: 667, height: 375, isVerticalSizeCompact: true)
        compactState.resize(width: 667, height: 375, isVerticalSizeCompact: true, isOnChat: true)
        XCTAssertFalse(compactState.showsBottomTabs(hasExpandedAskOrQuestion: true))
        XCTAssertTrue(compactState.showsBottomTabs(hasExpandedAskOrQuestion: false))

        router.push(.projectSession(projectId: "p1", sessionId: "s1", projectName: "App", initialTitle: "Chat"))
        XCTAssertEqual(router.shellDepth, .task)
        XCTAssertEqual(router.shellVisibility(layout: phoneLayout, keyboardVisible: false), .hidden)
    }

    func testPhonePanelToggleAndOverviewReturnState() {
        XCTAssertTrue(RootView.showsAdaptiveControlStrip(
            tier: .phone,
            isOnChat: true,
            hidesTabsForCompactQuestion: false,
            rightPanelOpen: false
        ))
        XCTAssertFalse(RootView.showsAdaptiveControlStrip(
            tier: .phone,
            isOnChat: false,
            hidesTabsForCompactQuestion: false,
            rightPanelOpen: false
        ))
        XCTAssertFalse(RootView.showsAdaptiveControlStrip(
            tier: .phone,
            isOnChat: true,
            hidesTabsForCompactQuestion: true,
            rightPanelOpen: false
        ))
        XCTAssertTrue(RootView.showsAdaptiveControlStrip(
            tier: .phone,
            isOnChat: true,
            hidesTabsForCompactQuestion: true,
            rightPanelOpen: true
        ))
        XCTAssertTrue(RootView.showsAdaptiveControlStrip(
            tier: .narrow,
            isOnChat: false,
            hidesTabsForCompactQuestion: true,
            rightPanelOpen: false
        ))
        XCTAssertTrue(RootView.showsPhoneRightPanel(tier: .phone, rightPanelOpen: true))
        XCTAssertFalse(RootView.showsPhoneRightPanel(tier: .phone, rightPanelOpen: false))
        XCTAssertFalse(RootView.showsPhoneRightPanel(tier: .narrow, rightPanelOpen: true))
        XCTAssertFalse(RootView.showsPhoneRightPanel(tier: .medium, rightPanelOpen: true))
        XCTAssertFalse(RootView.showsPhoneRightPanel(tier: .wide, rightPanelOpen: true))

        var phone = NaraLayoutFoldState(width: 390, height: 844)
        phone.resize(width: 390, height: 844, isVerticalSizeCompact: false, isOnChat: true)
        XCTAssertEqual(phone.tier, .phone)
        XCTAssertNil(phone.effectiveRightPanelId)

        phone.toggleOverview()
        XCTAssertEqual(phone.effectiveRightPanelId, "overview")

        phone.resize(width: 844, height: 390, isVerticalSizeCompact: true, isOnChat: true)
        XCTAssertEqual(phone.tier, .phone)
        XCTAssertEqual(phone.effectiveRightPanelId, "overview")

        phone.toggleOverview()
        XCTAssertNil(phone.effectiveRightPanelId)

        phone.toggleOverview()
        XCTAssertEqual(phone.effectiveRightPanelId, "overview")
        phone.didChangeConversation()
        XCTAssertNil(phone.effectiveRightPanelId)
    }

    func testDismissedQuestionSettlesAsClosedInsteadOfSent() {
        let item = SessionUserQuestion(
            id: "u-cancel",
            requestId: "req-cancel",
            status: .pending,
            questions: [SessionQuestion(id: "q0", prompt: "닫을까요?", options: [SessionQuestionOption(id: "a", label: "예")])],
            mcpServer: "docs"
        )
        let reducer = ProjectSessionReducer()
        let initial = ProjectSessionState(sessionId: "s1", userQuestions: [item])
        let dismissed = reducer.reduce(state: initial, intent: .dismissQuestion(requestId: "req-cancel"))
        XCTAssertEqual(dismissed.state.questionPhases["req-cancel"], .sending)
        XCTAssertEqual(
            dismissed.effects,
            [.postQuestionResponse(sessionId: "s1", requestId: "req-cancel", response: .cancel)]
        )
        let settled = reducer.reduce(
            state: dismissed.state,
            intent: .questionSettled(sessionId: "s1", requestId: "req-cancel", cancelled: true)
        )
        XCTAssertEqual(settled.state.questionPhases["req-cancel"], .closed("답하지 않고 닫힌 질문입니다."))
        XCTAssertFalse(settled.state.questionPhases["req-cancel"]?.acceptsInput ?? true)
    }

    @MainActor
    func testQuestionBlockedReasonCoversEstopHostModeAndArchived() {
        XCTAssertNotNil(SessionQuestionCard.blockedReason(
            sessionScope: .standard, isConnected: true, estopActive: true, hostMode: nil, isArchived: false
        ))
        XCTAssertNotNil(SessionQuestionCard.blockedReason(
            sessionScope: .standard, isConnected: true, estopActive: false, hostMode: .quarantine, isArchived: false
        ))
        XCTAssertNotNil(SessionQuestionCard.blockedReason(
            sessionScope: .standard, isConnected: true, estopActive: false, hostMode: .adopting, isArchived: false
        ))
        XCTAssertNotNil(SessionQuestionCard.blockedReason(
            sessionScope: .standard, isConnected: true, estopActive: false, hostMode: nil, isArchived: true
        ))
    }

    func testDockKeysIsolateReusedBlockIdsAndDraftSyncsMultiSelectAndSingleSelect() {
        let keyA = NaraQuestionDockKey.a2ui(messageId: "msg-1", blockId: "core-fence-0")
        let keyB = NaraQuestionDockKey.a2ui(messageId: "msg-2", blockId: "core-fence-0")
        let respondKey = NaraQuestionDockKey.respond(requestId: "core-fence-0")
        XCTAssertNotEqual(keyA, keyB)
        XCTAssertNotEqual(keyA, respondKey)

        let single = SessionQuestion(
            id: "q0",
            prompt: "어느 앱?",
            options: [
                SessionQuestionOption(id: "web", label: "웹 (추천)"),
                SessionQuestionOption(id: "mac", label: "Mac")
            ],
            multiSelect: false,
            allowsFreeText: true
        )
        let multi = SessionQuestion(
            id: "q1",
            prompt: "어느 화면?",
            options: [
                SessionQuestionOption(id: "chat", label: "대화"),
                SessionQuestionOption(id: "usage", label: "사용량")
            ],
            multiSelect: true,
            allowsFreeText: true
        )
        var draft = SessionQuestionDraft()
        draft.toggle(optionId: "web", in: single)
        draft.setText("직접 답", in: single)
        XCTAssertEqual(draft.answers(for: [single]), ["q0": ["직접 답"]])
        draft.setText("", in: single)
        XCTAssertEqual(draft.answers(for: [single]), ["q0": ["web"]])
        draft.setText("웹", in: single)
        XCTAssertEqual(draft.answers(for: [single]), ["q0": ["web"]])

        draft.toggle(optionId: "chat", in: multi)
        draft.setText("사용량", in: multi)
        XCTAssertEqual(draft.answers(for: [multi]), ["q1": ["chat", "usage"]])
        draft.setText("대화", in: multi)
        XCTAssertEqual(draft.answers(for: [multi]), ["q1": ["chat"]])
    }

    func testRecommendedLabelExtractionStripsOnlyLeadingOrTrailingTags() {
        let trailingKo = NaraRecommendedLabel.parse("초안 저장을 한곳으로 모은 뒤 머지 (추천)")
        XCTAssertEqual(trailingKo.label, "초안 저장을 한곳으로 모은 뒤 머지")
        XCTAssertTrue(trailingKo.isRecommended)

        let leadingKo = NaraRecommendedLabel.parse("(추천) 웹")
        XCTAssertEqual(leadingKo.label, "웹")
        XCTAssertTrue(leadingKo.isRecommended)

        let trailingEn = NaraRecommendedLabel.parse("Run tests first (Recommended)")
        XCTAssertEqual(trailingEn.label, "Run tests first")
        XCTAssertTrue(trailingEn.isRecommended)

        let leadingEn = NaraRecommendedLabel.parse("(recommended) Mac")
        XCTAssertEqual(leadingEn.label, "Mac")
        XCTAssertTrue(leadingEn.isRecommended)

        let middle = NaraRecommendedLabel.parse("이유 (추천) 설명")
        XCTAssertEqual(middle.label, "이유 (추천) 설명")
        XCTAssertFalse(middle.isRecommended)

        let explicit = NaraRecommendedLabel.parse("웹", explicitRecommended: true)
        XCTAssertEqual(explicit.label, "웹")
        XCTAssertTrue(explicit.isRecommended)
    }

    func testSingleSelectFreeTextOverrideToastAndRestoreOnClear() {
        let userQuestion = SessionUserQuestion(
            id: "u1",
            requestId: "toolu_01",
            status: .pending,
            questions: [
                SessionQuestion(
                    id: "q0",
                    prompt: "어떻게 이어 갈까요?",
                    options: [
                        SessionQuestionOption(id: "o0", label: "지금 실행 (추천)", detail: "바로 확인해요"),
                        SessionQuestionOption(id: "o1", label: "나중에 실행")
                    ],
                    multiSelect: false,
                    allowsFreeText: true
                )
            ]
        )
        let payload = NaraQuestionDockPayload.from(userQuestion: userQuestion)
        XCTAssertEqual(payload.questions[0].options[0].label, "지금 실행")
        XCTAssertTrue(payload.questions[0].options[0].isRecommended)
        XCTAssertEqual(payload.questions[0].options[0].description, "바로 확인해요")

        var state = NaraQuestionDockState()
        XCTAssertEqual(state.headerTitle(in: payload), "질문")
        XCTAssertEqual(state.primaryButtonTitle(in: payload), "답변 보내기")
        XCTAssertFalse(state.canAdvanceOrSubmit(in: payload))

        XCTAssertTrue(state.toggleOption("o0", in: payload.questions[0]))
        XCTAssertEqual(state.effectiveAnswerValues(for: payload.questions[0]), ["o0"])

        state.setFreeText("직접 적은 답", in: payload.questions[0])
        XCTAssertTrue(state.isSingleSelectDimmed(for: payload.questions[0]))
        XCTAssertEqual(state.effectiveAnswerValues(for: payload.questions[0]), ["직접 적은 답"])
        XCTAssertFalse(state.toggleOption("o1", in: payload.questions[0]))
        XCTAssertEqual(state.toastMessage, NaraQuestionDockCopy.clearTextToSelectToast)

        state.setFreeText("", in: payload.questions[0])
        XCTAssertFalse(state.isSingleSelectDimmed(for: payload.questions[0]))
        XCTAssertEqual(state.effectiveAnswerValues(for: payload.questions[0]), ["o0"])

        let result = state.advanceOrSubmit(in: payload)
        XCTAssertEqual(result, .submitRespond(answers: ["q0": ["o0"]]))
    }

    func testMultiQuestionStepperUnansweredJumpCollapseAndDraftRestore() {
        let q1 = NaraQuestionItem(
            id: "order",
            prompt: "어느 앱부터 맞출까요?",
            options: [
                NaraQuestionOption(id: "web", label: "웹", description: "바로 확인할 수 있어요", isRecommended: true),
                NaraQuestionOption(id: "mac", label: "Mac")
            ],
            multiSelect: false
        )
        let q2 = NaraQuestionItem(
            id: "screens",
            prompt: "어느 화면을 넣을까요?",
            options: [
                NaraQuestionOption(id: "chat", label: "대화", isRecommended: true),
                NaraQuestionOption(id: "usage", label: "사용량")
            ],
            multiSelect: true
        )
        let payload = NaraQuestionDockPayload(
            id: "express-0",
            source: .a2uiMessages(blockId: "express-0", title: "앱 화면 맞추기"),
            title: "앱 화면 맞추기",
            questions: [q1, q2]
        )

        var state = NaraQuestionDockState()
        state.captureComposerDraftIfNeeded("원래 쓰던 초안")
        XCTAssertEqual(state.headerTitle(in: payload), "질문 1 / 2")
        XCTAssertEqual(state.primaryButtonTitle(in: payload), "다음")

        state.toggleCollapsed()
        XCTAssertEqual(state.collapsedSummary(in: payload), "질문 2개 남음")
        state.toggleCollapsed()

        state.step(by: 1, in: payload)
        XCTAssertEqual(state.headerTitle(in: payload), "질문 2 / 2")
        XCTAssertEqual(state.primaryButtonTitle(in: payload), "답변 보내기")
        XCTAssertTrue(state.toggleOption("chat", in: q2))
        state.setFreeText("사용량", in: q2)
        XCTAssertEqual(state.effectiveAnswerValues(for: q2), ["chat", "usage"])
        state.setFreeText("설정 추가", in: q2)
        XCTAssertEqual(state.effectiveAnswerValues(for: q2), ["chat", "설정 추가"])

        let jump = state.advanceOrSubmit(in: payload)
        XCTAssertEqual(jump, .jumpToUnanswered(index: 0, toast: "1번 질문에 아직 답하지 않았어요"))
        XCTAssertEqual(state.stepIndex, 0)

        XCTAssertTrue(state.toggleOption("web", in: q1))
        state.toggleCollapsed()
        XCTAssertEqual(state.collapsedSummary(in: payload), "답 2개 고름")
        state.toggleCollapsed()

        XCTAssertEqual(state.advanceOrSubmit(in: payload), .moved(to: 1))
        let submit = state.advanceOrSubmit(in: payload)
        XCTAssertEqual(
            submit,
            .submitMessages(text: "앱 화면 맞추기\n어느 앱부터 맞출까요?: 웹\n어느 화면을 넣을까요?: 대화, 설정 추가")
        )
        XCTAssertEqual(state.takeSavedComposerDraft(), "원래 쓰던 초안")
    }

    func testFormatSideChatFollowUpIncludesOnlyOriginalQuestionOptionsAndFollowUp() {
        let q1 = NaraQuestionItem(
            id: "order",
            prompt: "어느 앱부터 맞출까요?",
            options: [
                NaraQuestionOption(id: "web", label: "웹"),
                NaraQuestionOption(id: "ios", label: "iPhone")
            ],
            multiSelect: false
        )
        let payload = NaraQuestionDockPayload(
            id: "express-1",
            source: .a2uiMessages(blockId: "express-1", title: "앱 화면 맞추기"),
            title: "앱 화면 맞추기",
            questions: [q1]
        )
        let formatted = payload.formatSideChatFollowUp(questionIndex: 0, followUpText: "  추가 질문\n둘째 줄  ")
        XCTAssertTrue(formatted.contains("[원래 질문]"))
        XCTAssertTrue(formatted.contains("앱 화면 맞추기"))
        XCTAssertTrue(formatted.contains("어느 앱부터 맞출까요?"))
        XCTAssertTrue(formatted.contains("선택지: 웹 / iPhone"))
        XCTAssertTrue(formatted.contains("[추가 질문]\n추가 질문\n둘째 줄"))
        XCTAssertFalse(formatted.contains("기타 답변"))
    }

    func testFlatA2UiExpressQuestionCardDecodesRecommendedAndDescription() throws {
        let json = #"""
        [{
          "blockId": "express-0",
          "fenceIndex": 0,
          "a2ui": {
            "version": "1.0",
            "surfaceId": "express-0",
            "catalogId": "agentflow.a2ui.v1",
            "root": "root",
            "components": [
              {"id": "root", "component": "Card", "child": "c1"},
              {"id": "c1", "component": "Column", "children": ["title", "order", "screens", "send"]},
              {"id": "title", "component": "Text", "text": "앱 화면 맞추기", "variant": "h3"},
              {"id": "order", "component": "ChoicePicker", "label": "어느 앱부터 맞출까요?", "options": [
                {"id": "web", "label": "웹", "description": "바로 확인할 수 있어요", "recommended": true},
                {"id": "mac", "label": "Mac"}
              ], "value": {"@path": "/order"}},
              {"id": "screens", "component": "ChoicePicker", "label": "어느 화면을 넣을까요?", "options": [
                {"id": "chat", "label": "대화", "recommended": true},
                {"id": "usage", "label": "사용량"}
              ], "value": {"@path": "/screens"}, "variant": "multipleSelection"},
              {"id": "send", "component": "Button", "label": "보내기", "action": {"event": {"name": "choice.submit", "context": {"order": {"@path": "/order"}, "screens": {"@path": "/screens"}}}}}
            ],
            "dataModel": {"order": "", "screens": []}
          }
        }]
        """#
        let blocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "어시스턴트")
        let core = try XCTUnwrap(blocks.first)
        let surface = try XCTUnwrap(core.block.card)
        let payload = try XCTUnwrap(NaraQuestionDockPayload.from(surface: surface, blockId: core.block.id))

        XCTAssertEqual(payload.title, "앱 화면 맞추기")
        XCTAssertEqual(payload.questions.count, 2)
        XCTAssertFalse(payload.questions[0].multiSelect)
        XCTAssertTrue(payload.questions[0].options[0].isRecommended)
        XCTAssertEqual(payload.questions[0].options[0].description, "바로 확인할 수 있어요")
        XCTAssertFalse(payload.questions[0].options[1].isRecommended)
        XCTAssertNil(payload.questions[0].options[1].description)
        XCTAssertTrue(payload.questions[1].multiSelect)
        XCTAssertTrue(payload.questions[1].options[0].isRecommended)
    }

    func testMixedA2UiCardWithTextFieldIsNotDockedAsQuestion() throws {
        let json = #"""
        [{
          "blockId": "mixed-0",
          "fenceIndex": 0,
          "a2ui": {
            "version": "1.0",
            "surfaceId": "mixed-0",
            "catalogId": "agentflow.a2ui.v1",
            "root": "root",
            "components": [
              {"id": "root", "component": "Card", "child": "c1"},
              {"id": "c1", "component": "Column", "children": ["order", "note", "send"]},
              {"id": "order", "component": "ChoicePicker", "label": "하나 고르기", "options": [{"id": "a", "label": "A"}], "value": {"@path": "/order"}},
              {"id": "note", "component": "TextField", "label": "메모", "value": {"@path": "/note"}},
              {"id": "send", "component": "Button", "label": "보내기", "action": {"event": {"name": "choice.submit", "context": {}}}}
            ],
            "dataModel": {"order": "", "note": ""}
          }
        }]
        """#
        let blocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "어시스턴트")
        let surface = try XCTUnwrap(blocks.first?.block.card)
        XCTAssertNil(NaraQuestionDockPayload.from(surface: surface, blockId: "mixed-0"))
    }

    func testRespondRefusal409ClosesGracefully() {
        let settled = SessionQuestionPhase.refusal(code: "request_already_settled", message: "settled")
        let inactive = SessionQuestionPhase.refusal(code: "turn_not_active", message: "inactive")
        XCTAssertFalse(settled.acceptsInput)
        XCTAssertFalse(inactive.acceptsInput)
        if case .closed = settled {} else { XCTFail("Expected .closed for request_already_settled") }
        if case .closed = inactive {} else { XCTFail("Expected .closed for turn_not_active") }
    }

    #if os(macOS)
    @MainActor
    func testDualDockAndComposerLayoutAndTwoDraftsAcrossSplitWidths() throws {
        struct DualHost: View {
            let payload: NaraQuestionDockPayload
            @State var dockState: NaraQuestionDockState
            @State var composerText: String
            @State private var composerBarHeight: CGFloat = 0
            @FocusState private var composerFocused: Bool
            let width: CGFloat
            let viewportHeight: CGFloat
            let isCompactLandscape: Bool
            let showsDismiss: Bool
            let hasStop: Bool
            let onComposerTextObserved: (String) -> Void
            let onDockSubmit: (NaraQuestionAdvanceResult) -> Void

            var body: some View {
                let tier = NaraLayoutTier.resolve(width: width, height: viewportHeight)
                let dockViewportHeight: CGFloat = {
                    guard viewportHeight > 0 else { return 0 }
                    let reserved = composerBarHeight > 0 ? composerBarHeight : AgentFlowComponentSize.composerMinHeight
                    return max(0, viewportHeight - reserved)
                }()
                VStack(spacing: 0) {
                    NaraQuestionDock(
                        payload: payload,
                        state: $dockState,
                        showsDismiss: showsDismiss,
                        isCompactLandscape: isCompactLandscape,
                        viewportHeight: dockViewportHeight,
                        onSubmit: onDockSubmit,
                        onStop: hasStop ? {} : nil,
                        onDismiss: showsDismiss ? {} : nil
                    )
                    .frame(maxWidth: tier == .phone ? .infinity : AgentFlowComponentSize.composerMaxWidth)
                    .frame(maxWidth: .infinity)

                    UnifiedChatComposer(
                        text: Binding(
                            get: { composerText },
                            set: {
                                composerText = $0
                                onComposerTextObserved($0)
                            }
                        ),
                        placeholder: "이어서 시키기",
                        compactPlaceholder: "메시지 입력",
                        isSending: false,
                        canSend: !composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                        isFocused: $composerFocused,
                        textFieldIdentifier: "project-composer-field",
                        sendButtonIdentifier: "project-composer-send",
                        onSubmit: {}
                    )
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                        if abs(composerBarHeight - height) > 0.5 {
                            composerBarHeight = height
                        }
                    }
                }
                .frame(width: width)
                .environment(\.naraLayoutTier, tier)
                .environment(\.naraIsCompactLandscape, isCompactLandscape)
            }
        }

        let widths: [CGFloat] = [280, 320, 375, 390, 512, 600, 720, 840]
        let longText = String(repeating: "긴 한국어 직접 입력 초안 테스트 문장입니다. ", count: 6)
        let q1 = NaraQuestionItem(
            id: "q1",
            prompt: "어느 방향부터 보완할까요?",
            options: [
                NaraQuestionOption(id: "a", label: "좁은 분할 창 레이아웃", description: "280~390pt 확인", isRecommended: true),
                NaraQuestionOption(id: "b", label: "두 창 전환 및 초안 유지", description: "한글 초점과 입력창"),
                NaraQuestionOption(id: "c", label: "미러 화면 점검", description: "입력창 너비 확인")
            ],
            multiSelect: false,
            allowsFreeText: true
        )
        let q2 = NaraQuestionItem(
            id: "q2",
            prompt: "두 번째 질문에서도 긴 한국어 직접 입력과 이전/다음/답변 보내기가 겹치지 않는지 확인합니다.",
            options: [
                NaraQuestionOption(id: "x", label: "모두 확인"),
                NaraQuestionOption(id: "y", label: "일부 확인")
            ],
            multiSelect: false,
            allowsFreeText: true
        )
        let payload = NaraQuestionDockPayload(
            id: "split-q",
            source: .respond(requestId: "split-q"),
            title: "레이아웃 실측",
            questions: [q1, q2],
            mcpServer: "docs"
        )

        XCTAssertFalse(NaraQuestionDockState.shouldUseSideBySideTightLayout(viewportHeight: 160, availableWidth: 390))
        XCTAssertTrue(NaraQuestionDockState.shouldUseSideBySideTightLayout(viewportHeight: 200, availableWidth: 472))

        for w in widths {
            var ds = NaraQuestionDockState(stepIndex: 1)
            ds.setFreeText(longText, in: q2)
            let screen = HostedScreen(
                DualHost(
                    payload: payload,
                    dockState: ds,
                    composerText: "추가 질문 초안도 유지됩니다",
                    width: w,
                    viewportHeight: 667,
                    isCompactLandscape: false,
                    showsDismiss: true,
                    hasStop: true,
                    onComposerTextObserved: { _ in },
                    onDockSubmit: { _ in }
                ),
                width: w,
                height: 800
            )
            defer { screen.close() }
            let prev = try XCTUnwrap(screen.frame("nara-question-dock-prev"), "w=\(w)")
            let dismiss = try XCTUnwrap(screen.frame("session-question-dismiss"), "w=\(w)")
            let stop = try XCTUnwrap(screen.frame("session-question-stop"), "w=\(w)")
            let send = try XCTUnwrap(screen.frame("session-question-send"), "w=\(w)")
            let cField = try XCTUnwrap(screen.frame("project-composer-field"), "w=\(w)")
            let cSend = try XCTUnwrap(screen.frame("project-composer-send"), "w=\(w)")
            XCTAssertGreaterThanOrEqual(prev.width, 44, "w=\(w)")
            XCTAssertGreaterThanOrEqual(dismiss.width, 44, "w=\(w)")
            XCTAssertGreaterThanOrEqual(stop.width, 44, "w=\(w)")
            XCTAssertGreaterThanOrEqual(send.width, 95, "w=\(w)")
            XCTAssertLessThanOrEqual(prev.maxX, dismiss.minX + 0.5, "w=\(w)")
            XCTAssertLessThanOrEqual(dismiss.maxX, stop.minX + 0.5, "w=\(w)")
            XCTAssertLessThanOrEqual(stop.maxX, send.minX + 0.5, "w=\(w)")
            XCTAssertLessThanOrEqual(send.maxX, screen.contentFrame.maxX + 0.5, "w=\(w)")
            XCTAssertGreaterThanOrEqual(cField.width, 200, "w=\(w)")
            XCTAssertGreaterThanOrEqual(cSend.width, 44, "w=\(w)")
        }

        let singlePayload = NaraQuestionDockPayload(
            id: "split-q0",
            source: .respond(requestId: "split-q0"),
            questions: [q1],
            mcpServer: "docs"
        )
        for w in [CGFloat(280), 320, 375, 390, 512, 600] {
            var ds = NaraQuestionDockState(stepIndex: 0)
            ds.setFreeText(longText, in: q1)
            let screen = HostedScreen(
                DualHost(
                    payload: singlePayload,
                    dockState: ds,
                    composerText: "초안",
                    width: w,
                    viewportHeight: 667,
                    isCompactLandscape: false,
                    showsDismiss: true,
                    hasStop: false,
                    onComposerTextObserved: { _ in },
                    onDockSubmit: { _ in }
                ),
                width: w,
                height: 800
            )
            defer { screen.close() }
            let dismiss = try XCTUnwrap(screen.frame("session-question-dismiss"), "w=\(w)")
            let send = try XCTUnwrap(screen.frame("session-question-send"), "w=\(w)")
            XCTAssertLessThanOrEqual(dismiss.height, 46, "w=\(w) dismiss wrapped")
            XCTAssertGreaterThanOrEqual(send.width, 95, "w=\(w)")
            XCTAssertLessThanOrEqual(send.maxX, screen.contentFrame.maxX + 0.5, "w=\(w)")
        }

        for (w, h) in [(CGFloat(280), CGFloat(160)), (320, 160), (375, 160), (390, 160), (512, 200), (600, 200), (720, 200), (840, 200)] {
            var ds = NaraQuestionDockState(stepIndex: 1)
            ds.setFreeText("긴 한글 입력 테스트", in: q2)
            let screen = HostedScreen(
                DualHost(
                    payload: payload,
                    dockState: ds,
                    composerText: "추가 질문",
                    width: w,
                    viewportHeight: h,
                    isCompactLandscape: true,
                    showsDismiss: true,
                    hasStop: true,
                    onComposerTextObserved: { _ in },
                    onDockSubmit: { _ in }
                ),
                width: w,
                height: max(h, 400)
            )
            defer { screen.close() }
            let tf = try XCTUnwrap(screen.frame("session-question-text-q2"), "w=\(w) h=\(h)")
            let send = try XCTUnwrap(screen.frame("session-question-send"), "w=\(w) h=\(h)")
            XCTAssertGreaterThanOrEqual(tf.width, 180, "w=\(w) h=\(h) textfield crushed")
            XCTAssertGreaterThanOrEqual(tf.height, AgentFlowComponentSize.controlMd, "w=\(w) h=\(h) textfield touch height")
            XCTAssertGreaterThanOrEqual(send.width, 95, "w=\(w) h=\(h)")
        }

        for (label, w, h, compact) in [
            ("390x844 +kbd", CGFloat(390), CGFloat(460), false),
            ("375x667 +kbd", 375, 350, false),
            ("844x390 landscape", 844, 340, false),
            ("667x375 landscape", 667, 325, true),
            ("512x320 split+kbd", 512, 320, true),
            ("720x500 split", 720, 440, false),
            ("840x500 split", 840, 440, false),
            ("280x500 narrow", 280, 440, false),
            ("320x350 narrow+kbd", 320, 350, false)
        ] {
            var ds = NaraQuestionDockState(stepIndex: 0)
            ds.setFreeText("한글 초안 입력", in: q1)
            let screen = HostedScreen(
                DualHost(
                    payload: payload,
                    dockState: ds,
                    composerText: "별도 입력창 초안\n둘째 줄",
                    width: w,
                    viewportHeight: h,
                    isCompactLandscape: compact,
                    showsDismiss: true,
                    hasStop: false,
                    onComposerTextObserved: { _ in },
                    onDockSubmit: { _ in }
                ),
                width: w,
                height: max(h, 520)
            )
            defer { screen.close() }
            screen.settle()
            let dockF = try XCTUnwrap(screen.frame("session-question-split-q"), label)
            let compF = try XCTUnwrap(screen.frame("composer-container"), label)
            let totalH = dockF.height + compF.height + 12
            XCTAssertLessThanOrEqual(totalH, h, "\(label) overflowed: totalH=\(totalH) > h=\(h)")
        }

        var observedComposerUpdates: [String] = []
        var submitted: [NaraQuestionAdvanceResult] = []
        var dualState = NaraQuestionDockState(stepIndex: 0)
        dualState.setFreeText("첫째 질문 한글 초안", in: q1)
        dualState.setFreeText("둘째 질문 한글 초안", in: q2)
        let interactive = HostedScreen(
            DualHost(
                payload: payload,
                dockState: dualState,
                composerText: "별도 입력창 한글 초안",
                width: 320,
                viewportHeight: 667,
                isCompactLandscape: false,
                showsDismiss: true,
                hasStop: true,
                onComposerTextObserved: { observedComposerUpdates.append($0) },
                onDockSubmit: { submitted.append($0) }
            ),
            width: 320,
            height: 800
        )
        defer { interactive.close() }
        XCTAssertTrue(interactive.press("session-question-send"))
        XCTAssertEqual(submitted.first, .moved(to: 1))
        XCTAssertTrue(interactive.press("nara-question-dock-prev"))
        XCTAssertTrue(interactive.press("session-question-send"))
        XCTAssertEqual(submitted.last, .moved(to: 1))
        XCTAssertTrue(interactive.press("session-question-send"))
        XCTAssertEqual(
            submitted.last,
            .submitRespond(answers: ["q1": ["첫째 질문 한글 초안"], "q2": ["둘째 질문 한글 초안"]])
        )
        XCTAssertTrue(observedComposerUpdates.isEmpty)
        XCTAssertNotNil(interactive.element("project-composer-field"))
    }

    func testLightPhoneQuestionInputWellStylePreservesDarkAndDesktop() {
        let light = AgentFlowPalette.light
        let dark = AgentFlowPalette.dark

        let lightPhoneResting = NaraQuestionInputWellStyle.resolve(
            palette: light,
            colorScheme: .light,
            isPhone: true,
            isEditable: true,
            isFocused: false
        )
        XCTAssertEqual(lightPhoneResting.fill, light.bg)
        XCTAssertEqual(lightPhoneResting.border, light.line2)
        XCTAssertEqual(lightPhoneResting.borderWidth, AgentFlowBorder.hairline)
        XCTAssertEqual(lightPhoneResting.promptColor, light.fg4)

        let lightPhoneFocused = NaraQuestionInputWellStyle.resolve(
            palette: light,
            colorScheme: .light,
            isPhone: true,
            isEditable: true,
            isFocused: true
        )
        XCTAssertEqual(lightPhoneFocused.fill, light.bg)
        XCTAssertEqual(lightPhoneFocused.border, light.ring)
        XCTAssertEqual(lightPhoneFocused.borderWidth, AgentFlowBorder.focus)
        XCTAssertEqual(lightPhoneFocused.promptColor, light.fg4)

        let lightPhoneDisabled = NaraQuestionInputWellStyle.resolve(
            palette: light,
            colorScheme: .light,
            isPhone: true,
            isEditable: false,
            isFocused: false
        )
        XCTAssertEqual(lightPhoneDisabled.fill, light.bg)
        XCTAssertEqual(lightPhoneDisabled.border, light.line)
        XCTAssertEqual(lightPhoneDisabled.borderWidth, AgentFlowBorder.hairline)
        XCTAssertEqual(lightPhoneDisabled.promptColor, light.fg4)

        for focused in [false, true] {
            let darkPhone = NaraQuestionInputWellStyle.resolve(
                palette: dark,
                colorScheme: .dark,
                isPhone: true,
                isEditable: true,
                isFocused: focused
            )
            XCTAssertEqual(darkPhone.fill, dark.sunk)
            XCTAssertNil(darkPhone.border)
            XCTAssertEqual(darkPhone.borderWidth, 0)
            XCTAssertNil(darkPhone.promptColor)

            let lightDesktop = NaraQuestionInputWellStyle.resolve(
                palette: light,
                colorScheme: .light,
                isPhone: false,
                isEditable: true,
                isFocused: focused
            )
            XCTAssertEqual(lightDesktop.fill, light.bg)
            XCTAssertNil(lightDesktop.border)
            XCTAssertEqual(lightDesktop.borderWidth, 0)
            XCTAssertNil(lightDesktop.promptColor)

            let darkDesktop = NaraQuestionInputWellStyle.resolve(
                palette: dark,
                colorScheme: .dark,
                isPhone: false,
                isEditable: true,
                isFocused: focused
            )
            XCTAssertEqual(darkDesktop.fill, dark.sunk)
            XCTAssertNil(darkDesktop.border)
            XCTAssertEqual(darkDesktop.borderWidth, 0)
            XCTAssertNil(darkDesktop.promptColor)
        }
    }
    #endif
}
