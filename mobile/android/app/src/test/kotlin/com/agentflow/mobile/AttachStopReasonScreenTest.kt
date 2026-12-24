package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AttachStopReason
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.ui.screens.EvidenceDetailScreen
import com.agentflow.mobile.ui.screens.EvidenceListScreen
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class AttachStopReasonScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val reason = AttachStopReason(
        summary = "지금 권한으로는 AI가 혼자 이어서 하지 못해요.",
        nextStep = "컴퓨터에서 직접 이어서 하거나, 작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요. 바꾼 권한은 새로 시작한 작업부터 적용돼요.",
    )
    private val why = "멈춘 까닭: ${reason.summary}"
    private val next = "다음에 할 일: ${reason.nextStep}"

    private fun target(stopReason: AttachStopReason?) = EvidenceTarget(
        runId = "run-1",
        projectId = "proj-1",
        title = "멈춘 작업",
        cardState = CardState.IDLE,
        sessionId = null,
        headSha = null,
        actions = emptyList(),
        stopReason = stopReason,
    )

    private fun show(content: @Composable () -> Unit) {
        compose.setContent {
            val density = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(density.density, fontScale = 2f)) {
                AgentFlowTheme {
                    Box(Modifier.width(360.dp).height(1400.dp)) { content() }
                }
            }
        }
    }

    private fun assertWholeTextShown(text: String) {
        compose.onNodeWithText(text, useUnmergedTree = true).performScrollTo().assertIsDisplayed()
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(text, useUnmergedTree = true)
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        assertFalse(layouts.single().hasVisualOverflow)
    }

    @Composable
    private fun list(stopReason: AttachStopReason?) {
        EvidenceListScreen(title = "변경", targets = listOf(target(stopReason)), connected = true, onOpen = {})
    }

    @Composable
    private fun detail(stopReason: AttachStopReason?) {
        EvidenceDetailScreen(
            target = target(stopReason),
            unlocked = false,
            state = EvidenceViewModel.State(),
            onUnlock = {},
            onSetMode = {},
            onAct = { _, _ -> },
            onLoadImage = {},
            onRetry = {},
            onBack = {},
        )
    }

    @Test
    fun theTaskRowSaysWhyItStoppedAndWhatToDoAtDoubleFontSize() {
        show { list(reason) }

        assertWholeTextShown(why)
        assertWholeTextShown(next)
    }

    @Test
    fun theTaskDetailSaysItBeforeTheDiffIsUnlocked() {
        show { detail(reason) }

        assertWholeTextShown(why)
        assertWholeTextShown(next)
    }

    @Test
    fun aTaskWithoutAReasonShowsNoReasonLines() {
        show { list(null) }

        compose.onNodeWithText("멈춘 작업").assertIsDisplayed()
        compose.onAllNodesWithText("멈춘 까닭", substring = true).assertCountEquals(0)
    }
}
