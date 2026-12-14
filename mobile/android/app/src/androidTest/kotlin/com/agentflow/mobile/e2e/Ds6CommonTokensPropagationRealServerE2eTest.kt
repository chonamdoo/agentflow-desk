package com.agentflow.mobile.e2e

import android.util.Log
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.WorkingCard
import com.agentflow.mobile.core.designsystem.components.WorkingCardModel
import com.agentflow.mobile.core.designsystem.components.WorkingNote
import com.agentflow.mobile.core.designsystem.components.WorkingNoteKind
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowWorkingCardMetrics
import com.agentflow.mobile.core.model.CardState
import kotlin.math.abs
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class Ds6CommonTokensPropagationRealServerE2eTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun commonTokensPropagateToSharedComponentsAndKeepUnrelatedRegionInvariant() {
        val args = InstrumentationRegistry.getArguments()
        val isDark = args.getString("af1280_dark")?.trim()?.equals("true", ignoreCase = true) ?: true
        val viewportDp = args.getString("af1280_width_dp")?.trim()?.toIntOrNull() ?: 360
        val prefix = args.getString("af1280_prefix")?.trim().orEmpty().ifEmpty { if (isDark) "dark" else "light" }

        var observedRunningArgb = 0
        var observedDoneArgb = 0
        var observedControlMdDp = 0f
        var observedControlLgDp = 0f
        var densityPx = 1f

        composeRule.setContent {
            densityPx = LocalDensity.current.density
            AgentFlowTheme(darkTheme = isDark) {
                val colors = AgentFlowTokens.colors
                observedRunningArgb = colors.running.toArgb()
                observedDoneArgb = colors.done.toArgb()
                observedControlMdDp = AgentFlowComponentSize.controlMd.value
                observedControlLgDp = AgentFlowComponentSize.controlLg.value

                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(colors.bg),
                ) {
                    Column(
                        modifier = Modifier
                            .testTag("ds6-surface-root")
                            .width(viewportDp.dp)
                            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s4u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        ) {
                            CardStateBadge(
                                state = CardState.WORKING,
                                modifier = Modifier.testTag("ds6-running-badge"),
                            )
                            CardStateBadge(
                                state = CardState.READY_TO_MERGE,
                                modifier = Modifier.testTag("ds6-unrelated-done-badge"),
                            )
                        }
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        ) {
                            FilterPill(
                                label = "진행 중",
                                selected = true,
                                onClick = {},
                                modifier = Modifier.testTag("ds6-control-md-filter"),
                            )
                            TextAction(
                                label = "모두 읽음",
                                onClick = {},
                                modifier = Modifier.testTag("ds6-control-md-action"),
                            )
                        }
                        PrimaryActionButton(
                            label = "확인 진행",
                            onClick = {},
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("ds6-unrelated-control-lg-btn"),
                        )
                        WorkingCard(
                            model = WorkingCardModel(
                                id = "wc-ds6-1035",
                                stage = WorkingStage.USING_TOOL,
                                note = WorkingNote(
                                    kind = WorkingNoteKind.WARN,
                                    leadBold = "여백 정합 점검:",
                                    body = "좁은 화면과 일반 화면에서 줄바꿈과 좌우 여백 대칭을 확인합니다.",
                                ),
                            ),
                            modifier = Modifier.testTag("ds6-working-card"),
                        )
                        Text(
                            text = "running=#${Integer.toHexString(observedRunningArgb).uppercase()} controlMd=${observedControlMdDp}dp",
                            color = colors.fg2,
                        )
                    }
                }
            }
        }

        composeRule.waitForIdle()
        val rootBounds = composeRule.onNodeWithTag("ds6-surface-root").fetchSemanticsNode().boundsInRoot
        val filterBounds = composeRule.onNodeWithTag("ds6-control-md-filter").fetchSemanticsNode().boundsInRoot
        val actionBounds = composeRule.onNodeWithTag("ds6-control-md-action").fetchSemanticsNode().boundsInRoot
        val primaryBounds = composeRule.onNodeWithTag("ds6-unrelated-control-lg-btn").fetchSemanticsNode().boundsInRoot
        val runningBounds = composeRule.onNodeWithTag("ds6-running-badge").fetchSemanticsNode().boundsInRoot
        val doneBounds = composeRule.onNodeWithTag("ds6-unrelated-done-badge").fetchSemanticsNode().boundsInRoot
        val workingCardBounds = composeRule.onNodeWithTag("ds6-working-card").fetchSemanticsNode().boundsInRoot
        val noteRowBounds = composeRule.onNodeWithTag("working-note-row").fetchSemanticsNode().boundsInRoot
        val noteIconBounds = composeRule.onNodeWithTag("working-note-icon", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val noteTextBounds = composeRule.onNodeWithTag("working-note-text", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val noteLeftMarginPx = noteIconBounds.left - workingCardBounds.left
        val noteRightMarginPx = workingCardBounds.right - noteTextBounds.right
        val noteSymDiffPx = abs(noteLeftMarginPx - noteRightMarginPx)
        val expectedNotePadPx = (AgentFlowWorkingCardMetrics.horizontalInset.value * densityPx).roundToInt()

        val expectedMdPx = (observedControlMdDp * densityPx).roundToInt()
        val expectedLgPx = (observedControlLgDp * densityPx).roundToInt()
        val padLeft = primaryBounds.left - rootBounds.left
        val padRight = rootBounds.right - primaryBounds.right
        val symDiff = abs(padLeft - padRight)

        Log.i(
            TAG,
            "MEASURE theme=$prefix widthDp=$viewportDp runningArgb=#${Integer.toHexString(observedRunningArgb).uppercase()} doneArgb=#${Integer.toHexString(observedDoneArgb).uppercase()} controlMdDp=$observedControlMdDp filterH=${filterBounds.height} actionH=${actionBounds.height} primaryH=${primaryBounds.height} expectedMdPx=$expectedMdPx expectedLgPx=$expectedLgPx padL=$padLeft padR=$padRight symDiff=$symDiff noteRowW=${noteRowBounds.width} noteTextH=${noteTextBounds.height} noteLeftMargin=$noteLeftMarginPx noteRightMargin=$noteRightMarginPx noteSymDiff=$noteSymDiffPx expectedNotePadPx=$expectedNotePadPx runningRight=${runningBounds.right} doneRight=${doneBounds.right} rootRight=${rootBounds.right}",
        )

        assertEquals(expectedMdPx, filterBounds.height.roundToInt())
        assertEquals(expectedMdPx, actionBounds.height.roundToInt())
        assertEquals(expectedLgPx, primaryBounds.height.roundToInt())
        assertTrue("Symmetric horizontal padding diff > 1.5px: $symDiff", symDiff <= 1.5f)
        assertTrue("Primary button clipped horizontally", primaryBounds.left >= rootBounds.left && primaryBounds.right <= rootBounds.right)
        assertTrue("Running badge clipped horizontally", runningBounds.left >= rootBounds.left && runningBounds.right <= rootBounds.right)
        assertTrue("Done badge clipped horizontally", doneBounds.left >= rootBounds.left && doneBounds.right <= rootBounds.right)
        assertTrue("WorkingNoteRow clipped horizontally", noteRowBounds.left >= workingCardBounds.left && noteRowBounds.right <= workingCardBounds.right)
        assertTrue("WorkingNoteRow left margin mismatch: $noteLeftMarginPx vs $expectedNotePadPx", abs(noteLeftMarginPx - expectedNotePadPx) <= 1.5f)
        assertTrue("WorkingNoteRow right margin mismatch: $noteRightMarginPx vs $expectedNotePadPx", abs(noteRightMarginPx - expectedNotePadPx) <= 1.5f)
        assertTrue("WorkingNoteRow horizontal margins asymmetric: $noteSymDiffPx", noteSymDiffPx <= 1.5f)

        val pfd = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(
            "screencap -p /data/local/tmp/af1280ds6/$prefix.png",
        )
        android.os.ParcelFileDescriptor.AutoCloseInputStream(pfd).bufferedReader().use { it.readText() }
    }

    private companion object {
        const val TAG = "AF1280DS6"
    }
}
