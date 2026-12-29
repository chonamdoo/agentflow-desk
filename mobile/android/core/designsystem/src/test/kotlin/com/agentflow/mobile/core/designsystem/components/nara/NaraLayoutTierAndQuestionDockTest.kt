package com.agentflow.mobile.core.designsystem.components.nara

import com.agentflow.mobile.core.model.A2UiExpressBlockKey
import com.agentflow.mobile.core.model.A2UiExpressQuestionParser
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiSelectOption
import com.agentflow.mobile.core.model.NaraQuestionVia
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.core.model.parseQuestionRecommendedLabel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NaraLayoutTierAndQuestionDockTest {

    @Test
    fun widthFoldRestoresRightPanelAfterVisitingMediumAndNarrow() {
        val wide = NaraLayoutFoldState.initial(1440, 900)
        assertEquals(NaraLayoutTier.WIDE, wide.tier)
        assertTrue(wide.tier.showsPersistentLeftList)
        assertTrue(wide.tier.showsPersistentRightPanel)
        assertFalse(wide.tier.showsBottomTabs)
        assertTrue(wide.showsDockedRightPanel)
        assertFalse(wide.showsOverlayRightPanel)

        val medium = wide.onResize(960, 900)
        assertEquals(NaraLayoutTier.MEDIUM, medium.tier)
        assertTrue(medium.tier.showsPersistentLeftList)
        assertFalse(medium.tier.showsPersistentRightPanel)
        assertTrue(medium.tier.showsRightPanelToggle)
        assertFalse(medium.tier.showsNavToggle)
        assertFalse(medium.isRightPanelOpen)
        assertEquals("overview", medium.savedRightPanel)

        val narrow = medium.onResize(680, 900)
        assertEquals(NaraLayoutTier.NARROW, narrow.tier)
        assertFalse(narrow.tier.showsPersistentLeftList)
        assertFalse(narrow.tier.showsPersistentRightPanel)
        assertTrue(narrow.tier.showsNavToggle)
        assertTrue(narrow.tier.showsRightPanelToggle)
        assertFalse(narrow.isRightPanelOpen)
        assertEquals("overview", narrow.savedRightPanel)

        val backWide = narrow.onResize(1440, 900)
        assertEquals(NaraLayoutTier.WIDE, backWide.tier)
        assertTrue(backWide.showsDockedRightPanel)
        assertEquals("overview", backWide.activeRightPanel)
        assertNull(backWide.savedRightPanel)
    }

    @Test
    fun unfoldingToWideAutoOpensUnlessExplicitlyClosedAndNarrowingAlwaysCollapses() {
        val unfolded = NaraLayoutFoldState.initial(960, 900).onResize(1440, 900)
        assertEquals(NaraLayoutTier.WIDE, unfolded.tier)
        assertTrue(unfolded.showsDockedRightPanel)
        assertEquals("overview", unfolded.activeRightPanel)

        val mediumOpened = NaraLayoutFoldState.initial(960, 900).openRightPanel("host")
        assertTrue(mediumOpened.showsOverlayRightPanel)
        val mediumToNarrow = mediumOpened.onResize(680, 900)
        assertEquals(NaraLayoutTier.NARROW, mediumToNarrow.tier)
        assertNull(mediumToNarrow.activeRightPanel)
        assertEquals("host", mediumToNarrow.savedRightPanel)

        val narrowOpened = mediumToNarrow.openRightPanel("side")
        assertTrue(narrowOpened.showsOverlayRightPanel)
        val narrowToPhone = narrowOpened.onResize(390, 844)
        assertEquals(NaraLayoutTier.PHONE, narrowToPhone.tier)
        assertNull(narrowToPhone.activeRightPanel)
        assertEquals("side", narrowToPhone.savedRightPanel)

        val explicitlyClosed = unfolded.closeRightPanel()
            .onResize(960, 900)
            .onResize(1440, 900)
        assertEquals(NaraLayoutTier.WIDE, explicitlyClosed.tier)
        assertNull(explicitlyClosed.activeRightPanel)
        assertFalse(explicitlyClosed.showsDockedRightPanel)
    }

    @Test
    fun genUiExpressKeysIncludeStructuredMessageIdAndBlockIdWithoutCollisions() {
        val block = GenUiGateResult.Allowed(
            id = "shared-id",
            botDisplayName = "Nara",
            kind = GenUiAllowedKind.SELECT_LIST,
            title = "하나 고르기",
            blockId = "b1",
            payload = GenUiPayload(
                sessionInput = true,
                options = persistentListOf(GenUiSelectOption("a", "선택 A")),
            ),
        )
        val first = A2UiExpressQuestionParser.fromGenUiAllowed(block, messageId = "m1")
        val second = A2UiExpressQuestionParser.fromGenUiAllowed(block, messageId = "m2")
        assertNotNull(first)
        assertNotNull(second)
        assertEquals(A2UiExpressBlockKey("m1", "b1"), first!!.expressKey)
        assertEquals(A2UiExpressBlockKey("m2", "b1"), second!!.expressKey)
        assertEquals(A2UiExpressBlockKey("m1", "b1").toStorageKey(), first.key)
        assertEquals(A2UiExpressBlockKey("m2", "b1").toStorageKey(), second.key)

        val colonLeft = A2UiExpressQuestionParser.fromGenUiAllowed(block.copy(blockId = "c"), messageId = "a:b")
        val colonRight = A2UiExpressQuestionParser.fromGenUiAllowed(block.copy(blockId = "b:c"), messageId = "a")
        assertNotNull(colonLeft)
        assertNotNull(colonRight)
        assertTrue(colonLeft!!.expressKey != colonRight!!.expressKey)
        assertTrue(colonLeft.key != colonRight.key)
    }

    @Test
    fun landscapeFlagsRequireWidthGreaterThanHeight() {
        val portraitShort = NaraViewport(360, 400)
        assertFalse(portraitShort.isPhoneLandscape)
        assertFalse(portraitShort.isCompactLandscape)

        val portraitVeryShort = NaraViewport(360, 320)
        assertTrue(portraitVeryShort.isPhoneLandscape)
        assertTrue(portraitVeryShort.isCompactLandscape)

        val squareShort = NaraViewport(360, 360)
        assertFalse(squareShort.isPhoneLandscape)
        assertFalse(squareShort.isCompactLandscape)

        val realLandscape = NaraViewport(667, 375)
        assertTrue(realLandscape.isPhoneLandscape)
        assertTrue(realLandscape.isCompactLandscape)
    }

    @Test
    fun compactHeightVisitPreservesSavedRightPanelUntilWideHeightReturns() {
        val savedAtMedium = NaraLayoutFoldState.initial(1440, 900).onResize(960, 900)
        assertEquals("overview", savedAtMedium.savedRightPanel)

        val compactMedium = savedAtMedium.onResize(960, 375)
        assertEquals(NaraLayoutTier.PHONE, compactMedium.tier)
        assertTrue(compactMedium.viewport.isCompactLandscape)
        assertEquals("overview", compactMedium.savedRightPanel)

        val compactWide = compactMedium.onResize(1440, 375)
        assertEquals(NaraLayoutTier.PHONE, compactWide.tier)
        assertTrue(compactWide.viewport.isCompactLandscape)
        assertFalse(compactWide.showsDockedRightPanel)
        assertEquals("overview", compactWide.savedRightPanel)

        val restoredWide = compactWide.onResize(1440, 900)
        assertEquals(NaraLayoutTier.WIDE, restoredWide.tier)
        assertTrue(restoredWide.showsDockedRightPanel)
        assertEquals("overview", restoredWide.activeRightPanel)
        assertNull(restoredWide.savedRightPanel)
    }

    @Test
    fun compactLandscapeHidesTabsOnlyWhenQuestionDockExpanded() {
        val phoneLand = NaraViewport(667, 375)
        assertEquals(NaraLayoutTier.PHONE, phoneLand.tier)
        assertTrue(phoneLand.isCompactLandscape)
        assertTrue(phoneLand.hidesBottomTabs(questionDockExpanded = true))
        assertFalse(phoneLand.hidesBottomTabs(questionDockExpanded = false))

        val phonePortrait = NaraViewport(390, 844)
        assertFalse(phonePortrait.isCompactLandscape)
        assertFalse(phonePortrait.hidesBottomTabs(questionDockExpanded = true))
    }

    @Test
    fun manualCloseAndConversationSwitchClearSavedPanelAndCloseDrawerOnTierChange() {
        val openedDrawer = NaraLayoutFoldState.initial(768, 1024).setNavDrawerOpen(true)
        assertTrue(openedDrawer.navDrawerOpen)
        assertFalse(openedDrawer.onResize(960, 900).navDrawerOpen)

        val manualClosed = NaraLayoutFoldState.initial(1440, 900)
            .onResize(960, 900)
            .toggleRightPanel()
            .closeRightPanel()
            .onResize(1440, 900)
        assertNull(manualClosed.activeRightPanel)

        val switchedConversation = NaraLayoutFoldState.initial(1440, 900)
            .onResize(960, 900)
            .onConversationChanged()
        assertNull(switchedConversation.savedRightPanel)
        assertFalse(switchedConversation.rightPanelExplicitlyClosed)
        assertEquals("overview", switchedConversation.onResize(1440, 900).activeRightPanel)

        val closedThenSwitched = NaraLayoutFoldState.initial(1440, 900)
            .onResize(960, 900)
            .closeRightPanel()
            .onConversationChanged()
            .onResize(1440, 900)
        assertNull(closedThenSwitched.activeRightPanel)
    }

    @Test
    fun recommendedTagParsingStripsPrefixAndSuffixCleanly() {
        val prefixKo = parseQuestionRecommendedLabel("(추천) 바로 머지")
        assertEquals("바로 머지", prefixKo.displayText)
        assertTrue(prefixKo.recommended)

        val suffixEn = parseQuestionRecommendedLabel("Deploy now (Recommended)")
        assertEquals("Deploy now", suffixEn.displayText)
        assertTrue(suffixEn.recommended)

        val plain = parseQuestionRecommendedLabel("그냥 보기")
        assertEquals("그냥 보기", plain.displayText)
        assertFalse(plain.recommended)
    }

    @Test
    fun parsesFlatA2UiExpressQuestionCardWithRecommendedAndDescription() {
        val raw = """
            {
              "version": "1.0",
              "surfaceId": "express-0",
              "catalogId": "agentflow.a2ui.v1",
              "root": "root",
              "components": [
                {"id": "root", "component": "Card", "child": "c1"},
                {"id": "c1", "component": "Column", "children": ["title", "order", "screens", "send"]},
                {"id": "title", "component": "Text", "text": "앱 화면 맞추기", "variant": "h3"},
                {
                  "id": "order",
                  "component": "ChoicePicker",
                  "label": "어느 앱부터 맞출까요?",
                  "options": [
                    {"id": "web", "label": "웹", "description": "바로 확인할 수 있어요", "recommended": true},
                    {"id": "android", "label": "안드로이드"}
                  ],
                  "value": {"@path": "/order"}
                },
                {
                  "id": "screens",
                  "component": "ChoicePicker",
                  "label": "어느 화면을 넣을까요?",
                  "options": [
                    {"id": "chat", "label": "대화", "recommended": true},
                    {"id": "ask", "label": "확인"}
                  ],
                  "value": {"@path": "/screens"},
                  "variant": "multipleSelection"
                },
                {
                  "id": "send",
                  "component": "Button",
                  "label": "보내기",
                  "action": {"event": {"name": "choice.submit", "context": {"order": {"@path": "/order"}, "screens": {"@path": "/screens"}}}}
                }
              ],
              "dataModel": {"order": "", "screens": []}
            }
        """.trimIndent()
        val parsed = A2UiExpressQuestionParser.parseFlatJson(Json.parseToJsonElement(raw).jsonObject, sourceKey = "expr:1")
        assertNotNull(parsed)
        val source = parsed!!
        assertEquals(NaraQuestionVia.MESSAGES, source.via)
        assertEquals("앱 화면 맞추기", source.title)
        assertEquals(2, source.questions.size)
        assertTrue(source.questions[0].options[0].recommended)
        assertEquals("바로 확인할 수 있어요", source.questions[0].options[0].description)
        assertFalse(source.questions[0].multiSelect)
        assertTrue(source.questions[1].multiSelect)

        var state = NaraQuestionDockState(source)
        assertEquals("질문 1 / 2", NaraQuestionDockCopy.stepHeader(state.safeIndex, state.total))
        assertEquals("다음", state.primaryActionLabel)

        state = state.stepBy(1).toggleOption("chat").toggleOption("ask")
        assertEquals("답변 보내기", state.primaryActionLabel)
        val (jumped, prematureOutcome) = state.advanceOrSubmit()
        assertNull(prematureOutcome)
        assertEquals(0, jumped.safeIndex)
        assertEquals("1번 질문에 아직 답하지 않았어요", jumped.noticeMessage)

        val ready = jumped.toggleOption("web").toggleCollapsed().toggleCollapsed()
        assertEquals(listOf("web"), ready.effectiveAnswers(0))
        val (afterNext, midOutcome) = ready.advanceOrSubmit()
        assertNull(midOutcome)
        assertEquals(1, afterNext.safeIndex)
        val (_, finalOutcome) = afterNext.advanceOrSubmit()
        assertNotNull(finalOutcome)
        assertEquals(
            "앱 화면 맞추기\n어느 앱부터 맞출까요?: 웹\n어느 화면을 넣을까요?: 대화, 확인",
            finalOutcome!!.formattedText,
        )
    }

    @Test
    fun rejectsNonExpressOrCreateSurfaceWrappedPayloads() {
        val wrapped = """
            {"createSurface":{"surfaceId":"s1","root":"root","components":[]}}
        """.trimIndent()
        assertNull(A2UiExpressQuestionParser.parseFlatJson(Json.parseToJsonElement(wrapped).jsonObject))

        val mixed = """
            {
              "version": "1.0",
              "root": "root",
              "components": [
                {"id": "root", "component": "Card", "child": "c1"},
                {"id": "c1", "component": "Column", "children": ["q", "note", "send"]},
                {"id": "q", "component": "ChoicePicker", "label": "선택", "options": [{"id": "a", "label": "A"}], "value": {"@path": "/q"}},
                {"id": "note", "component": "TextField", "label": "메모", "value": {"@path": "/note"}},
                {"id": "send", "component": "Button", "label": "보내기", "action": {"event": {"name": "choice.submit", "context": {}}}}
              ]
            }
        """.trimIndent()
        assertNull(A2UiExpressQuestionParser.parseFlatJson(Json.parseToJsonElement(mixed).jsonObject))
    }

    @Test
    fun singleAndMultiSelectFreeTextOverrideFollowsNaraContract() {
        val userQuestion = SessionUserQuestion(
            requestId = "toolu_01",
            status = "in_progress",
            questions = persistentListOf(
                SessionQuestion(
                    id = "q0",
                    question = "어떻게 이어 갈까요?",
                    options = persistentListOf(
                        SessionQuestionOption("q0_o0", "정리 후 머지 (추천)", "한 번에 정리"),
                        SessionQuestionOption("q0_o1", "먼저 실행"),
                    ),
                    multiSelect = false,
                    allowFreeText = true,
                ),
                SessionQuestion(
                    id = "q1",
                    question = "포함할 항목",
                    options = persistentListOf(
                        SessionQuestionOption("q1_o0", "웹"),
                        SessionQuestionOption("q1_o1", "안드로이드"),
                    ),
                    multiSelect = true,
                    allowFreeText = true,
                ),
            ),
        )
        val source = A2UiExpressQuestionParser.fromSessionUserQuestion(userQuestion)
        assertEquals("정리 후 머지", source.questions[0].options[0].label)
        assertTrue(source.questions[0].options[0].recommended)

        var state = NaraQuestionDockState(source).toggleOption("q0_o0")
        state = state.updateTypedText("직접 입력 답")
        assertTrue(state.currentTypedOverridesOptions)
        assertEquals(listOf("직접 입력 답"), state.effectiveAnswers(0))

        val blocked = state.toggleOption("q0_o1")
        assertEquals(NaraQuestionDockCopy.TYPED_BLOCKS_SELECT, blocked.noticeMessage)
        assertEquals(listOf("직접 입력 답"), blocked.effectiveAnswers(0))

        val cleared = blocked.updateTypedText("")
        assertFalse(cleared.currentTypedOverridesOptions)
        assertEquals(listOf("q0_o0"), cleared.effectiveAnswers(0))

        val multi = cleared.stepBy(1).toggleOption("q1_o0").updateTypedText("iOS")
        assertEquals(listOf("q1_o0", "iOS"), multi.effectiveAnswers(1))
        val multiDup = multi.updateTypedText("웹")
        assertEquals(listOf("q1_o0"), multiDup.effectiveAnswers(1))
    }
}
