package com.agentflow.mobile

import android.view.View
import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.components.ActivityDrawerHost
import com.agentflow.mobile.ui.components.MobileMenuDrawer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ActivityDrawerHostTest {
    @get:Rule
    val compose = createComposeRule()
    private lateinit var back: OnBackPressedDispatcher
    private lateinit var view: View
    private var open by mutableStateOf(false)
    private var blocked by mutableStateOf(false)
    private var taps = 0

    private val menuTitle = compositionLocalOf { "호스트 기본값" }

    private fun launch() {
        compose.setContent {
            back = checkNotNull(LocalOnBackPressedDispatcherOwner.current).onBackPressedDispatcher
            view = LocalView.current
            AgentFlowTheme(darkTheme = false) {
                ActivityDrawerHost(blocked) {
                    Box(Modifier.fillMaxSize().clickable { taps++ }.consumeWindowInsets(WindowInsets.safeDrawing).padding(56.dp)) {
                        Text("열기", Modifier.clickable { open = true })
                        if (open) {
                            CompositionLocalProvider(menuTitle provides "목록") {
                                MobileMenuDrawer({ open = false }, {}, { Text("이동") }) { Text(menuTitle.current) }
                            }
                        }
                    }
                }
            }
        }
        compose.onNodeWithText("열기").performTouchInput { click() }
        compose.onNodeWithText("목록").assertIsDisplayed()
        compose.onNodeWithText("열기").assertDoesNotExist()
    }

    @Test
    fun backgroundStaysHiddenAndScrimBackAndBlockingGateAllDismiss() {
        launch()
        compose.onRoot().performTouchInput { click(Offset(width - 8f, height / 2f)) }
        compose.onNodeWithText("열기").assertIsDisplayed().performClick()
        compose.runOnIdle {
            assertEquals(0, taps)
            back.onBackPressed()
        }
        compose.onNodeWithText("열기").assertIsDisplayed().performClick()
        compose.runOnIdle { blocked = true }
        compose.onNodeWithText("목록").assertDoesNotExist()
        compose.runOnIdle { blocked = false }
        compose.runOnIdle { assertFalse(open) }
    }

    @Test
    fun replacementDismissesPriorOwnerAndBlockedOverlayReleasesBackgroundDuringDelayedDismissal() {
        var second by mutableStateOf(false)
        var dismissals = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ActivityDrawerHost(blocked) {
                    Text("배경")
                    if (open) MobileMenuDrawer({ open = false }, {}, { Text("첫 메뉴") }) {}
                    if (second) MobileMenuDrawer({ dismissals++ }, {}, { Text("둘째 메뉴") }) {}
                }
            }
        }
        compose.runOnIdle { open = true }
        compose.onNodeWithText("첫 메뉴").assertIsDisplayed()
        compose.runOnIdle { second = true }
        compose.onNodeWithText("둘째 메뉴").assertIsDisplayed()
        compose.runOnIdle {
            assertFalse(open)
            blocked = true
        }
        compose.onNodeWithText("둘째 메뉴").assertDoesNotExist()
        compose.onNodeWithText("배경").assertIsDisplayed()
        compose.runOnIdle { assertEquals(1, dismissals) }
    }

    @Test
    fun escapeAfterTouchOpenDismissesWithoutForwardingToTheBackground() {
        launch()
        compose.onRoot().performKeyInput { pressKey(Key.Escape) }
        compose.onNodeWithText("이동").assertDoesNotExist()
        compose.onNodeWithText("열기").assertIsDisplayed()
        compose.runOnIdle {
            assertFalse(open)
            assertEquals(0, taps)
        }
    }

    @Test
    fun drawerUsesActivityInsetsOnceAndFollowsTheKeyboard() {
        launch()
        fun inset(ime: Int, top: Int = 48) {
            compose.runOnIdle {
                val result = WindowInsetsCompat.Builder()
                    .setInsets(WindowInsetsCompat.Type.statusBars(), Insets.of(0, top, 0, 0))
                    .setInsets(WindowInsetsCompat.Type.navigationBars(), Insets.of(0, 0, 0, 96))
                    .setInsets(WindowInsetsCompat.Type.ime(), Insets.of(0, 0, 0, ime))
                    .build()
                ViewCompat.dispatchApplyWindowInsets(view, result)
            }
        }
        inset(0, top = 0)
        val close = compose.onNodeWithContentDescription("메뉴 닫기")
        val initial = close.getUnclippedBoundsInRoot()
        assertEquals(34f, (initial.top + initial.bottom).value / 2, 0.5f)
        inset(0)
        val bounds = close.getUnclippedBoundsInRoot()
        assertEquals(24f, (bounds.top - initial.top).value, 0.5f)
        assertEquals(58f, (bounds.top + bounds.bottom).value / 2, 0.5f)
        assertEquals(283f, (bounds.left + bounds.right).value / 2, 0.5f)
        assertEquals(12f, compose.onNodeWithText("목록").getUnclippedBoundsInRoot().left.value, 0.5f)
        val footer = compose.onNodeWithText("설정")
        val baseline = footer.getUnclippedBoundsInRoot().bottom.value
        inset(540)
        assertEquals(baseline - 222f, footer.getUnclippedBoundsInRoot().bottom.value, 0.5f)
        inset(0)
        assertEquals(baseline, footer.getUnclippedBoundsInRoot().bottom.value, 0.5f)
        close.performClick()
        compose.onNodeWithText("열기").assertIsDisplayed()
    }
}
