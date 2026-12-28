package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.DsCheckbox
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.ui.components.ChatModelPicker
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.ScrollToEndPill
import com.agentflow.mobile.ui.components.VoiceToolbar
import com.agentflow.mobile.ui.screens.AppDeviceConnectionUpdateEntryRow
import kotlin.math.abs
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class DesignTokenLayoutBoundsTest {
    @get:Rule
    val compose = createComposeRule()

    private val tolerance = 1f

    @Test
    @Config(qualifiers = "w320dp-h800dp-xhdpi")
    fun controlsStayCenteredAt320() = measureControls(320)

    @Test
    @Config(qualifiers = "w360dp-h800dp-xhdpi")
    fun controlsStayCenteredAt360() = measureControls(360)

    @Test
    @Config(qualifiers = "w390dp-h844dp-xhdpi")
    fun controlsStayCenteredAt390() = measureControls(390)

    @Test
    @Config(qualifiers = "w768dp-h1024dp-xhdpi")
    fun controlsStayCenteredAt768() = measureControls(768)

    @Test
    @Config(qualifiers = "w320dp-h800dp-xhdpi")
    fun unknownProviderSharesPickerGeometryAt320() = measurePicker(320)

    @Test
    @Config(qualifiers = "w360dp-h800dp-xhdpi")
    fun unknownProviderSharesPickerGeometryAt360() = measurePicker(360)

    @Test
    @Config(qualifiers = "w390dp-h844dp-xhdpi")
    fun unknownProviderSharesPickerGeometryAt390() = measurePicker(390)

    @Test
    @Config(qualifiers = "w768dp-h1024dp-xhdpi")
    fun unknownProviderSharesPickerGeometryAt768() = measurePicker(768)

    private fun measureControls(width: Int) {
        lateinit var host: View
        compose.mainClock.autoAdvance = false
        compose.setContent {
            host = LocalView.current
            AgentFlowTheme(darkTheme = false) {
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(AgentFlowTokens.colors.bg)
                        .padding(AgentFlowSpacing.s4u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                ) {
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        PrimaryActionButton("승인", {}, Modifier.weight(1f).testTag("primary"))
                        SecondaryActionButton("나중에", {}, Modifier.weight(1f).testTag("secondary"))
                    }
                    PrimaryActionButton("보내기", {}, Modifier.testTag("wrapped"))
                    DsCheckbox(checked = true, modifier = Modifier.testTag("checkbox"))
                    AppDeviceConnectionUpdateEntryRow("0.7.12", "0.7.13", {})
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        VoiceToolbar(
                            finishing = false,
                            running = true,
                            stopping = false,
                            onCancel = {},
                            onFinish = {},
                            onStop = {},
                        )
                    }
                    ScrollToEndPill(visible = true, onClick = {})
                }
            }
        }
        compose.mainClock.advanceTimeBy(500L)

        val primary = compose.onNodeWithTag("primary").bounds()
        val secondary = compose.onNodeWithTag("secondary").bounds()
        val wrapped = compose.onNodeWithTag("wrapped").bounds()
        assertCentered(width, "primary", primary, rawText("승인"))
        assertCentered(width, "secondary", secondary, rawText("나중에"))
        assertCentered(width, "wrapped", wrapped, rawText("보내기"))
        assertEquals(primary.right - primary.left, secondary.right - secondary.left)

        val cancel = compose.onNodeWithTag("composer-voice-cancel", useUnmergedTree = true).bounds()
        val cancelIcon = compose.onNodeWithContentDescription("받아쓰기 취소", useUnmergedTree = true).bounds()
        assertCentered(width, "voice-cancel", cancel, cancelIcon)
        val taskStop = compose.onNodeWithTag("composer-voice-task-stop", useUnmergedTree = true).bounds()
        assertCentered(width, "voice-task-stop", taskStop, rawText("작업 중지"))
        val wave = compose.onNodeWithTag("composer-voice-wave", useUnmergedTree = true).bounds()
        assertTrue("wave=$wave", wave.right > wave.left && wave.right <= taskStop.left)

        val entry = compose.onNodeWithTag("app-update-device-entry").bounds()
        assertInside(width, "update-entry", entry)
        println("TOKEN_BOUNDS $width update-entry x=${entry.left.value}..${entry.right.value} height=${(entry.bottom - entry.top).value}")
        assertEquals(68f, (entry.bottom - entry.top).value, tolerance)

        val pill = compose.onNodeWithTag("scroll-to-end").bounds()
        assertInside(width, "scroll-to-end", pill)
        println("TOKEN_BOUNDS $width scroll-to-end x=${pill.left.value}..${pill.right.value} height=${(pill.bottom - pill.top).value}")
        assertEquals(48f, (pill.bottom - pill.top).value, tolerance)

        assertCheckmarkCentered(width, host)
    }

    private fun measurePicker(width: Int) {
        val directory = ProviderDirectory(
            persistentListOf(ProviderEntry(ProviderId("nova-local"), "노바 로컬", usesLogin = false)),
        )
        val listed = option("nova-local", "Nova 1")
        val unknown = option("zeta-unlisted", "Zeta 1")
        var selected by mutableStateOf(listed)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides directory) {
                    ChatModelPicker(
                        threadId = "s-1",
                        selected = selected,
                        enabled = true,
                        onLoad = { Result.success(listOf(listed, unknown)) },
                        onSelect = {},
                    )
                }
            }
        }
        compose.onNodeWithContentDescription("모델 선택", substring = true).performClick()
        compose.waitUntil(5_000) { compose.onAllNodes(isSelectable() and hasText("Nova 1")).fetchSemanticsNodes().isNotEmpty() }

        compose.onNodeWithTag("model-picker-effort").performSemanticsAction(SemanticsActions.OnClick)
        val geometry = listOf(listed, unknown).map { option ->
            selected = option
            compose.waitForIdle()
            val card = compose.onNode(isSelectable() and hasText(option.label)).bounds()
            val title = compose.onNode(
                hasText(option.label) and hasAnyAncestor(isSelectable()),
                useUnmergedTree = true,
            ).bounds()
            val name = "picker-${option.provider}"
            assertInside(width, name, card)
            val start = (title.left - card.left).value
            val end = (card.right - title.right).value
            val above = (title.top - card.top).value
            val below = (card.bottom - title.bottom).value
            report(width, name, card, start, end, above, below)
            assertTrue("$name inset", minOf(start, end) >= 8f)
            assertTrue("$name height", (card.bottom - card.top).value >= 48f)
            assertEquals("$name title centering", above, below, tolerance)

            val effort = compose.onNode(isSelectable() and hasText("높음")).bounds()
            assertCentered(width, "$name-effort", effort, rawText("높음"))
            listOf((card.right - card.left).value, (card.bottom - card.top).value, start, above, below)
        }
        assertEquals(geometry.first(), geometry.last())
    }

    private fun option(provider: String, label: String) = ChatModelOption(
        accountId = "host:$provider",
        provider = provider,
        model = label.lowercase().replace(' ', '-'),
        label = label,
        efforts = listOf("low", "high"),
    )

    private fun rawText(text: String): DpRect = compose.onNodeWithText(text, useUnmergedTree = true).bounds()

    private fun SemanticsNodeInteraction.bounds(): DpRect = getUnclippedBoundsInRoot()

    private fun assertInside(width: Int, name: String, rect: DpRect) {
        assertTrue("$name overflows $width: $rect", rect.left >= 0.dp && rect.right <= width.dp && rect.right > rect.left)
    }

    private fun assertCentered(width: Int, name: String, outer: DpRect, inner: DpRect) {
        assertInside(width, name, outer)
        val start = (inner.left - outer.left).value
        val end = (outer.right - inner.right).value
        val above = (inner.top - outer.top).value
        val below = (outer.bottom - inner.bottom).value
        report(width, name, outer, start, end, above, below)
        assertTrue("$name content escapes", minOf(start, end, above, below) >= 0f)
        assertEquals("$name horizontal inset", start, end, tolerance)
        assertEquals("$name vertical inset", above, below, tolerance)
    }

    private fun assertCheckmarkCentered(width: Int, host: View) {
        val box = compose.onNodeWithTag("checkbox").bounds()
        val bitmap = compose.runOnIdle {
            Bitmap.createBitmap(host.width, host.height, Bitmap.Config.ARGB_8888).also { host.draw(Canvas(it)) }
        }
        val scale = host.resources.displayMetrics.density
        val left = (box.left.value * scale).toInt()
        val top = (box.top.value * scale).toInt()
        val side = ((box.right - box.left).value * scale).toInt()
        val ink = AgentFlowLightColors.actionInk.toArgb()
        val inset = (AgentFlowSpacing.s0_5u.value * scale).toInt()
        val marks = (inset until side - inset).flatMap { y ->
            (inset until side - inset).filter { x -> bitmap.getPixel(left + x, top + y) == ink }.map { x -> x to y }
        }
        assertTrue("checkmark is not drawn", marks.isNotEmpty())
        val start = marks.minOf { it.first } / scale
        val end = (side - 1 - marks.maxOf { it.first }) / scale
        val above = marks.minOf { it.second } / scale
        val below = (side - 1 - marks.maxOf { it.second }) / scale
        report(width, "checkbox-mark", box, start, end, above, below)
        assertTrue("checkmark off center: $start/$end/$above/$below", abs(start - end) / 2 <= tolerance && abs(above - below) / 2 <= tolerance)
    }

    private fun report(width: Int, name: String, rect: DpRect, start: Float, end: Float, above: Float, below: Float) {
        println(
            "TOKEN_BOUNDS $width $name x=${rect.left.value}..${rect.right.value} " +
                "size=${(rect.right - rect.left).value}x${(rect.bottom - rect.top).value} " +
                "start=$start end=$end above=$above below=$below",
        )
    }
}
