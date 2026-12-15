package com.agentflow.mobile

import android.view.View
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusManager
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.core.view.drawToBitmap
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class UnifiedChatComposerFocusRingTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun darkRingTracksInputFocus() = verifyFocusRing(dark = true)

    @Test
    fun lightRingTracksInputFocus() = verifyFocusRing(dark = false)

    private fun verifyFocusRing(dark: Boolean) {
        val colors = if (dark) AgentFlowDarkColors else AgentFlowLightColors
        val opposite = if (dark) AgentFlowLightColors else AgentFlowDarkColors
        var text by mutableStateOf("")
        lateinit var focus: FocusManager
        lateinit var root: View
        compose.setContent {
            AgentFlowTheme(darkTheme = dark) {
                focus = LocalFocusManager.current
                root = LocalView.current
                UnifiedChatComposer(
                    value = text,
                    placeholder = "메시지를 입력하세요",
                    canSend = text.isNotBlank(),
                    isSending = false,
                    onEdit = { text = it },
                    onSend = { error("입력만으로 전송하면 안 됩니다") },
                )
            }
        }
        val input = compose.onNodeWithTag("composer-input")
        val card = compose.onNodeWithTag("composer-container")
        fun checkRing(focused: Boolean) {
            if (focused) input.assertIsFocused() else input.assertIsNotFocused()
            val bounds = card.assertIsDisplayed().fetchSemanticsNode().boundsInRoot
            val image = compose.runOnIdle { root.drawToBitmap() }
            val columns = bounds.left.roundToInt() until bounds.right.roundToInt()
            val y = bounds.top.roundToInt() + 1
            assertTrue(!columns.isEmpty())
            fun coverage(argb: Int): Float {
                val hits = columns.count { x -> image.getPixel(x, y) == argb }
                return hits.toFloat() / columns.count()
            }
            val ratio = coverage(colors.ring.toArgb())
            val sample = "dark=$dark focused=$focused ratio=$ratio"
            println(sample)
            assertTrue(sample, if (focused) ratio >= 0.60f else ratio < 0.05f)
            assertEquals(0f, coverage(opposite.ring.toArgb()), 0f)
            assertEquals(0f, coverage(colors.merged.toArgb()), 0f)
        }
        fun checkAction(enabled: Boolean) {
            val action = compose.onNodeWithTag("composer-primary-action").assertIsDisplayed()
            val bounds = action.fetchSemanticsNode().boundsInRoot
            val image = compose.runOnIdle { root.drawToBitmap() }
            val expected = if (enabled) colors.action else colors.s3
            val columns = bounds.left.roundToInt() until bounds.right.roundToInt()
            val rows = bounds.top.roundToInt() until bounds.bottom.roundToInt()
            val hits = rows.sumOf { y -> columns.count { x -> image.getPixel(x, y) == expected.toArgb() } }
            assertTrue("dark=$dark enabled=$enabled background=$hits", hits > columns.count() * rows.count() / 2)
            if (enabled) {
                assertTrue(rows.any { y -> columns.any { x -> image.getPixel(x, y) == colors.actionInk.toArgb() } })
            }
        }
        checkRing(false)
        checkAction(false)
        input.performClick()
        checkRing(true)
        val draft = "  포커스 확인  "
        input.performTextInput(draft)
        checkAction(true)
        checkRing(true)
        compose.runOnIdle { focus.clearFocus() }
        checkRing(false)
        compose.runOnIdle { assertEquals(draft, text) }
    }
}
