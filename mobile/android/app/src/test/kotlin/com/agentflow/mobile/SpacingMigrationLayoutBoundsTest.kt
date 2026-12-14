package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SnackbarSurface
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.WorkingBotSubject
import com.agentflow.mobile.core.designsystem.components.WorkingCard
import com.agentflow.mobile.core.designsystem.components.WorkingCardModel
import com.agentflow.mobile.core.designsystem.components.WorkingCopy
import com.agentflow.mobile.core.designsystem.components.WorkingDetails
import com.agentflow.mobile.core.designsystem.components.WorkingFileRead
import com.agentflow.mobile.core.designsystem.components.WorkingNote
import com.agentflow.mobile.core.designsystem.components.WorkingNoteKind
import com.agentflow.mobile.core.designsystem.components.WorkingRoomStack
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.components.WorkingStatus
import com.agentflow.mobile.core.designsystem.components.WorkingStep
import com.agentflow.mobile.core.designsystem.components.WorkingStepKind
import com.agentflow.mobile.core.designsystem.components.WorkingStepState
import com.agentflow.mobile.core.designsystem.components.WorkingTimeSplit
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiFormField
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiSelectOption
import com.agentflow.mobile.core.model.StatusTone
import kotlin.math.abs
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class SpacingMigrationLayoutBoundsTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun pumpFrames() {
        composeRule.mainClock.advanceTimeBy(120L)
        composeRule.waitForIdle()
    }

    @Test
    fun genUiFrameBoundsPaddingAndTouchTargetsHoldInDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        val selectBlock = GenUiGateResult.Allowed(
            id = "gen-select-1",
            botDisplayName = "Alpha",
            kind = GenUiAllowedKind.SELECT_LIST,
            title = "배포 옵션",
            payload = GenUiPayload(
                options = persistentListOf(
                    GenUiSelectOption("opt-1", "점진 배포", "카나리 10% 적용"),
                    GenUiSelectOption("opt-2", "즉시 배포", "전체 트래픽 전환"),
                ),
            ),
        )
        val previewBlock = GenUiGateResult.Allowed(
            id = "gen-preview-1",
            botDisplayName = "Alpha",
            kind = GenUiAllowedKind.PREVIEW_CARD,
            title = "미리보기",
            payload = GenUiPayload(
                previewTitle = "스테이징 빌드",
                previewSubtitle = "변경 3건 반영",
                previewUrl = "https://preview.example.test",
                previewLive = true,
            ),
        )
        val formBlock = GenUiGateResult.Allowed(
            id = "gen-form-1",
            botDisplayName = "Alpha",
            kind = GenUiAllowedKind.FORM,
            title = "설정 입력",
            payload = GenUiPayload(
                fields = persistentListOf(
                    GenUiFormField("f-1", "호스트 주소", placeholder = "https://desk.local"),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Column(modifier = Modifier.width(360.dp)) {
                    GenUiFrame(
                        result = selectBlock,
                        selectedOptionId = "opt-1",
                        modifier = Modifier.testTag("genui-select"),
                    )
                    GenUiFrame(
                        result = previewBlock,
                        modifier = Modifier.testTag("genui-preview"),
                    )
                    GenUiFrame(
                        result = formBlock,
                        modifier = Modifier.testTag("genui-form"),
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()

            val selectFrame = composeRule.onNodeWithTag("genui-select").assertIsDisplayed().getUnclippedBoundsInRoot()
            val previewFrame = composeRule.onNodeWithTag("genui-preview").assertIsDisplayed().getUnclippedBoundsInRoot()
            val formFrame = composeRule.onNodeWithTag("genui-form").assertIsDisplayed().getUnclippedBoundsInRoot()
            val optionBounds = composeRule.onNodeWithText("점진 배포").assertIsDisplayed().getUnclippedBoundsInRoot()

            println(
                "BOUNDS genui dark=$isDark select=[${selectFrame.left.value},${selectFrame.top.value},${selectFrame.right.value},${selectFrame.bottom.value}] " +
                    "preview=[${previewFrame.left.value},${previewFrame.top.value},${previewFrame.right.value},${previewFrame.bottom.value}] " +
                    "form=[${formFrame.left.value},${formFrame.top.value},${formFrame.right.value},${formFrame.bottom.value}] " +
                    "optH=${(optionBounds.bottom - optionBounds.top).value}",
            )

            assertTrue("select left >= 0", selectFrame.left.value >= 0f)
            assertTrue("select right <= 360.5dp", selectFrame.right.value <= 360.5f)
            assertTrue("preview right <= 360.5dp", previewFrame.right.value <= 360.5f)
            assertTrue("form right <= 360.5dp", formFrame.right.value <= 360.5f)
            assertTrue("option touch height >= 48dp (actual=${(optionBounds.bottom - optionBounds.top).value})", (optionBounds.bottom - optionBounds.top).value >= 48f)
        }
    }

    @Test
    fun workingCardAndRoomStackBoundsTouchTargetsAndPaddingHoldInDarkAndLight() {
        composeRule.mainClock.autoAdvance = false
        var darkTheme by mutableStateOf(true)
        val bot = WorkingBotSubject.fromSeed("Content Studio", "bot-content")
        val runningModel = WorkingCardModel(
            id = "wk-run-1",
            bot = bot,
            stage = WorkingStage.USING_TOOL,
            status = WorkingStatus.RUNNING,
            elapsedMs = 9_000L,
            steps = listOf(
                WorkingStep("s-1", WorkingStepKind.FILE_READ, "파일 3개 읽음", "Surfaces.kt", WorkingStepState.DONE),
                WorkingStep("s-2", WorkingStepKind.COMMAND, "테스트 실행 중", "gradlew", WorkingStepState.RUNNING),
            ),
            note = WorkingCopy.lateNote(20),
        )
        val doneModel = WorkingCardModel(
            id = "wk-done-1",
            bot = bot,
            stage = WorkingStage.DONE,
            status = WorkingStatus.DONE,
            elapsedMs = 4_200L,
            steps = listOf(
                WorkingStep("s-d1", WorkingStepKind.FILE_READ, "파일 2개 읽음", state = WorkingStepState.DONE),
            ),
            doneSummary = WorkingCopy.doneSummary(commandCount = 1, fileCount = 2),
            details = WorkingDetails(
                fullCommand = "gradlew testDebugUnitTest",
                readFiles = listOf(WorkingFileRead("mobile/android/Surfaces.kt", 120)),
                timeSplit = WorkingTimeSplit(thinkingMs = 1_000L, commandMs = 1_500L, writingMs = 1_700L),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Column(modifier = Modifier.width(360.dp)) {
                    WorkingRoomStack(
                        roomName = "점검실",
                        items = listOf(runningModel),
                        onStopAll = {},
                        onStopBot = {},
                        modifier = Modifier.testTag("working-room-stack"),
                    )
                    WorkingCard(
                        model = doneModel,
                        initialExpanded = true,
                        onCopyCommand = {},
                        modifier = Modifier.testTag("working-card-done"),
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            pumpFrames()

            val stackBounds = composeRule.onNodeWithTag("working-room-stack").assertIsDisplayed().getUnclippedBoundsInRoot()
            val doneBounds = composeRule.onNodeWithTag("working-card-done").assertIsDisplayed().getUnclippedBoundsInRoot()
            val copyBounds = composeRule.onNodeWithText(WorkingCopy.ACTION_COPY).assertIsDisplayed().getUnclippedBoundsInRoot()
            val collapseBounds = composeRule.onNodeWithText(WorkingCopy.ACTION_COLLAPSE).assertIsDisplayed().getUnclippedBoundsInRoot()

            println(
                "BOUNDS working dark=$isDark stack=[${stackBounds.left.value},${stackBounds.top.value},${stackBounds.right.value},${stackBounds.bottom.value}] " +
                    "done=[${doneBounds.left.value},${doneBounds.top.value},${doneBounds.right.value},${doneBounds.bottom.value}] " +
                    "copyH=${(copyBounds.bottom - copyBounds.top).value} collapseH=${(collapseBounds.bottom - collapseBounds.top).value}",
            )

            assertTrue("stack left >= 0", stackBounds.left.value >= 0f)
            assertTrue("stack right <= 360.5dp", stackBounds.right.value <= 360.5f)
            assertTrue("done left >= 0", doneBounds.left.value >= 0f)
            assertTrue("done right <= 360.5dp", doneBounds.right.value <= 360.5f)
            assertTrue("copy touch height >= 48dp (actual=${(copyBounds.bottom - copyBounds.top).value})", (copyBounds.bottom - copyBounds.top).value >= 48f)
            assertTrue("collapse touch height >= 48dp (actual=${(collapseBounds.bottom - collapseBounds.top).value})", (collapseBounds.bottom - collapseBounds.top).value >= 48f)
        }
    }

    @Test
    fun dsCardAndSurfacesSymmetricPaddingAndTouchTargetsHoldInDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Column(modifier = Modifier.width(360.dp)) {
                    BackHeader(
                        onBack = {},
                        label = "뒤로",
                        trailing = {
                            TextAction(
                                label = "모두 읽음",
                                onClick = {},
                                modifier = Modifier.testTag("surface-text-action"),
                            )
                        },
                        modifier = Modifier.testTag("surface-back-header"),
                    )
                    DsCard(modifier = Modifier.testTag("surface-dscard")) {
                        Box(modifier = Modifier.fillMaxWidth().height(24.dp).testTag("surface-dscard-child")) {
                            Text("카드 본문")
                        }
                    }
                    NoticeBox(
                        title = "안내 제목",
                        body = "안내 본문입니다.",
                        tone = NoticeTone.INFO,
                        modifier = Modifier.testTag("surface-notice"),
                    )
                    StatusPill(
                        text = "진행 중",
                        tone = StatusTone.RUNNING,
                        modifier = Modifier.testTag("surface-pill"),
                    )
                    SnackbarSurface(
                        message = "저장되었습니다",
                        actionLabel = "확인",
                        onAction = {},
                        tone = SnackbarTone.SUCCESS,
                        modifier = Modifier.testTag("surface-snackbar"),
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()

            val backBounds = composeRule.onNodeWithTag("surface-back-header").assertIsDisplayed().getUnclippedBoundsInRoot()
            val actionBounds = composeRule.onNodeWithTag("surface-text-action").assertIsDisplayed().getUnclippedBoundsInRoot()
            val cardBounds = composeRule.onNodeWithTag("surface-dscard").assertIsDisplayed().getUnclippedBoundsInRoot()
            val childBounds = composeRule.onNodeWithTag("surface-dscard-child").assertIsDisplayed().getUnclippedBoundsInRoot()
            val noticeBounds = composeRule.onNodeWithTag("surface-notice").assertIsDisplayed().getUnclippedBoundsInRoot()
            val pillBounds = composeRule.onNodeWithTag("surface-pill").assertIsDisplayed().getUnclippedBoundsInRoot()
            val snackBounds = composeRule.onNodeWithTag("surface-snackbar").assertIsDisplayed().getUnclippedBoundsInRoot()

            val topPad = (childBounds.top - cardBounds.top).value
            val bottomPad = (cardBounds.bottom - childBounds.bottom).value
            val leftPad = (childBounds.left - cardBounds.left).value
            val rightPad = (cardBounds.right - childBounds.right).value

            println(
                "BOUNDS surfaces dark=$isDark backH=${(backBounds.bottom - backBounds.top).value} " +
                    "actionH=${(actionBounds.bottom - actionBounds.top).value} " +
                    "card=[${cardBounds.left.value},${cardBounds.top.value},${cardBounds.right.value},${cardBounds.bottom.value}] " +
                    "cardPad=(t=$topPad,b=$bottomPad,l=$leftPad,r=$rightPad) " +
                    "notice=[${noticeBounds.left.value},${noticeBounds.top.value},${noticeBounds.right.value},${noticeBounds.bottom.value}] " +
                    "pillW=${(pillBounds.right - pillBounds.left).value} pillH=${(pillBounds.bottom - pillBounds.top).value} " +
                    "snack=[${snackBounds.left.value},${snackBounds.top.value},${snackBounds.right.value},${snackBounds.bottom.value}]",
            )

            assertTrue("back header touch height >= 48dp", (backBounds.bottom - backBounds.top).value >= 48f)
            assertTrue("text action touch height >= 48dp", (actionBounds.bottom - actionBounds.top).value >= 48f)
            assertTrue("DsCard symmetric vertical padding <= 1.5dp (top=$topPad, bottom=$bottomPad)", abs(topPad - bottomPad) <= 1.5f)
            assertTrue("DsCard symmetric horizontal padding <= 1.5dp (left=$leftPad, right=$rightPad)", abs(leftPad - rightPad) <= 1.5f)
            assertTrue("DsCard default 14dp top padding preserved (actual=$topPad)", abs(topPad - 14f) <= 1.5f)
            assertTrue("card right <= 360.5dp", cardBounds.right.value <= 360.5f)
            assertTrue("notice right <= 360.5dp", noticeBounds.right.value <= 360.5f)
            assertTrue("snackbar right <= 360.5dp", snackBounds.right.value <= 360.5f)
        }
    }

    @Test
    fun workingNoteRowExact15dpHorizontalInsetsAndWrappingHoldInNarrowAndNormalDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        var widthDp by mutableStateOf(360)
        val noteModel = WorkingCardModel(
            id = "wc-note-1035",
            title = "여백 정합 검증",
            stage = WorkingStage.USING_TOOL,
            status = WorkingStatus.DONE,
            note = WorkingNote(
                kind = WorkingNoteKind.WARN,
                leadBold = "여백 정합 점검:",
                body = "좁은 화면과 일반 화면에서 줄바꿈과 좌우 15dp 여백 대칭을 확인합니다.",
            ),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Column(modifier = Modifier.width(widthDp.dp)) {
                    WorkingCard(
                        model = noteModel,
                        modifier = Modifier.testTag("working-card-note-1035"),
                    )
                }
            }
        }
        for (targetWidth in listOf(320, 360)) {
            widthDp = targetWidth
            for (isDark in listOf(true, false)) {
                darkTheme = isDark
                pumpFrames()
                val cardBounds = composeRule.onNodeWithTag("working-card-note-1035").assertIsDisplayed().getUnclippedBoundsInRoot()
                val iconBounds = composeRule.onNodeWithTag("working-note-icon", useUnmergedTree = true).getUnclippedBoundsInRoot()
                val textBounds = composeRule.onNodeWithTag("working-note-text", useUnmergedTree = true).getUnclippedBoundsInRoot()
                val leftPad = (iconBounds.left - cardBounds.left).value
                val rightPad = (cardBounds.right - textBounds.right).value
                val symDiff = abs(leftPad - rightPad)
                val textHeight = (textBounds.bottom - textBounds.top).value
                println("BOUNDS working-note width=$targetWidth dark=$isDark leftPad=$leftPad rightPad=$rightPad symDiff=$symDiff textH=$textHeight")
                assertTrue("WorkingNoteRow left pad != 15dp (actual=$leftPad)", abs(leftPad - 15f) <= 1.5f)
                assertTrue("WorkingNoteRow right pad != 15dp (actual=$rightPad)", abs(rightPad - 15f) <= 1.5f)
                assertTrue("WorkingNoteRow horizontal pads asymmetric ($symDiff)", symDiff <= 1.5f)
                assertTrue("WorkingNoteRow text clipped", textBounds.right.value <= cardBounds.right.value + 0.5f && textHeight > 0f)
            }
        }
    }
}
