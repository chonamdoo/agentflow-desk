package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTarget
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.ui.components.LiveSurfaceChip
import com.agentflow.mobile.ui.components.LiveSurfaceMirrorContent
import com.agentflow.mobile.ui.components.LiveSurfacePickerContent
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.LiveSurfaceConnectionStatus
import com.agentflow.mobile.viewmodel.LiveSurfaceUiState
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import java.io.File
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
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class LiveSurfacePickerUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val android = LiveSurfaceSummary(
        surfaceId = "s-android",
        sessionId = "sess-1",
        kind = LiveSurfaceKind.ANDROID,
        state = LiveSurfaceState.LIVE,
        displayName = "emulator-5554",
        actions = LiveSurfaceActionCapabilities(tap = true, swipe = true, home = true, back = true),
        controlEpoch = 1L,
        canControl = true,
    )

    private val mixed = LiveSurfaceUiState(
        sessionId = "sess-1",
        capabilities = ALL_LIVE_CAPABILITIES.copy(
            ios = LiveCapabilityState.Unavailable("missing_dependency"),
        ),
        isReadOnly = false,
        surfaces = persistentListOf(android),
        activeSurfaceId = "s-android",
        pickerOpen = true,
        openFailure = "Chrome 화면을 다른 작업에서 쓰고 있어요. 그 화면을 닫은 뒤 다시 눌러 주세요.",
        targetChoices = persistentListOf(
            LiveSurfaceTarget("emulator-5554", "Pixel 8", isStopped = false),
            LiveSurfaceTarget("avd:Tablet", "Tablet", isStopped = true),
        ),
    )

    private fun bounds(tag: String): Rect = compose.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot

    private fun checkPicker(width: Int) {
        var dark by mutableStateOf(false)
        var host: View? = null
        val opened = mutableListOf<LiveSurfaceKind>()
        compose.setContent {
            host = LocalView.current
            AgentFlowTheme(darkTheme = dark) {
                Surface(modifier = Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    Column(Modifier.padding(AgentFlowSpacing.s4u)) {
                        LiveSurfacePickerContent(state = mixed, onOpenKind = { kind, _ -> opened += kind })
                    }
                }
            }
        }
        listOf(false, true).forEach { theme ->
            compose.runOnIdle { dark = theme }
            compose.waitForIdle()
            val density = compose.density.density
            val tiles = listOf("android", "ios", "chrome").map { bounds("live-surface-tile-$it") }
            tiles.forEach { tile ->
                assertTrue(tile.left >= 0f && tile.right <= width * density)
                assertTrue(tile.height >= 48f * density && tile.width >= 48f * density)
            }
            tiles.zipWithNext().forEach { (left, right) -> assertTrue(right.left - left.right >= 8f * density - 1f) }
            assertEquals(1, tiles.map { it.height }.toSet().size)
            val stacked = listOf(
                "live-surface-tile-ios",
                "live-surface-reason-ios",
                "live-surface-open-failure",
                "live-surface-target-emulator-5554",
                "live-surface-target-avd:Tablet",
                "live-surface-picker-caption",
            ).map(::bounds)
            stacked.zipWithNext().forEach { (upper, lower) -> assertTrue(lower.top >= upper.bottom) }
            stacked.forEach { assertTrue(it.left >= 0f && it.right <= width * density) }
            save(host, "live-surface-picker-${if (theme) "dark" else "light"}-$width.png")
        }
        compose.onNodeWithText("실행 중").assertIsDisplayed()
        compose.onNodeWithText("꺼짐").assertIsDisplayed()
        compose.onNodeWithText("선택하면 창 없이 시작").assertIsDisplayed()
        compose.onAllNodesWithText("avd:Tablet", substring = true).assertCountEquals(0)
        compose.onNodeWithText("iOS 시뮬레이터: 컴퓨터에 iOS 시뮬레이터 도구가 없어요.").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-tile-ios").assertIsNotEnabled()
        compose.onNodeWithTag("live-surface-tile-android").assertIsEnabled().performClick()
        compose.onNodeWithTag("live-surface-tile-chrome").assertIsEnabled().performClick()
        assertEquals(listOf(LiveSurfaceKind.ANDROID, LiveSurfaceKind.CHROME), opened)
    }

    @Test
    fun blockedStoppedAvdShowsKoreanReasonIsDisabledAndAnnouncesState() {
        val clicked = mutableListOf<String?>()
        val blocked = LiveSurfaceUiState(
            sessionId = "sess-1",
            capabilities = ALL_LIVE_CAPABILITIES,
            isReadOnly = false,
            pickerOpen = true,
            targetChoices = persistentListOf(
                LiveSurfaceTarget("emulator-5554", "Pixel 8", isStopped = false),
                LiveSurfaceTarget(
                    id = "avd:Scoped_Blocked",
                    name = "Scoped Blocked",
                    isStopped = true,
                    canBoot = false,
                    bootBlockedReason = "Project-scoped mobile sessions cannot boot or shut down shared host devices.",
                ),
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(modifier = Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    Column(Modifier.padding(AgentFlowSpacing.s4u)) {
                        LiveSurfacePickerContent(state = blocked, onOpenKind = { _, id -> clicked += id })
                    }
                }
            }
        }
        compose.onNodeWithText("실행 중").assertIsDisplayed()
        compose.onNodeWithText("제한됨").assertIsDisplayed()
        compose.onNodeWithText(
            "프로젝트로 범위가 제한된 휴대폰은 새 기기를 켤 수 없어요. 이미 켜진 허용 기기만 선택하거나 허용된 컴퓨터에서 켜 주세요.",
        ).assertIsDisplayed()
        compose.onAllNodesWithText("Project-scoped", substring = true).assertCountEquals(0)
        compose.onNodeWithTag("live-surface-target-avd:Scoped_Blocked").assertIsNotEnabled()
        compose.onNodeWithTag("live-surface-target-emulator-5554").assertIsEnabled().performClick()
        assertEquals(listOf("emulator-5554"), clicked)
    }

    @Test
    fun iosSimulatorChoicesDispatchesIosKindAndExplicitUdid() {
        val picked = mutableListOf<Pair<LiveSurfaceKind, String?>>()
        val iosPicker = LiveSurfaceUiState(
            sessionId = "sess-1",
            capabilities = ALL_LIVE_CAPABILITIES,
            isReadOnly = false,
            pickerOpen = true,
            targetChoicesKind = LiveSurfaceKind.IOS,
            targetChoices = persistentListOf(
                LiveSurfaceTarget("8010C576-41B5-4C64-BA6C-8D3CE304109B", "iPhone 17"),
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(modifier = Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    Column(Modifier.padding(AgentFlowSpacing.s4u)) {
                        LiveSurfacePickerContent(state = iosPicker, onOpenKind = { kind, id -> picked += kind to id })
                    }
                }
            }
        }
        compose.onNodeWithText("어떤 iOS 시뮬레이터를 열까요?").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-target-8010C576-41B5-4C64-BA6C-8D3CE304109B").performClick()
        assertEquals(listOf(LiveSurfaceKind.IOS to "8010C576-41B5-4C64-BA6C-8D3CE304109B"), picked)
    }

    @Test
    fun pickerFitsAt320dpInBothThemes() = checkPicker(320)

    @Test
    @Config(sdk = [34], qualifiers = "w430dp-h900dp-xhdpi")
    fun pickerFitsAt430dpInBothThemes() = checkPicker(430)

    private fun checkOverlay(width: Int) {
        var dark by mutableStateOf(false)
        var state by mutableStateOf(
            mixed.copy(isReadOnly = true, isOpen = true, openFailure = null, connectionStatus = LiveSurfaceConnectionStatus.CONNECTED),
        )
        var host: View? = null
        compose.setContent {
            host = LocalView.current
            AgentFlowTheme(darkTheme = dark) {
                LiveSurfaceMirrorContent(
                    state = state,
                    frameBytes = null,
                    onClose = {},
                    onSwitchSurface = {},
                    onReconnect = {},
                    onClaimControl = {},
                    onReleaseControl = {},
                    onTap = { _, _ -> },
                    onKey = {},
                    onToggleTextInput = {},
                    onEditTextDraft = {},
                    onSubmitText = {},
                    onCaptureScreenshot = {},
                    onOpenPicker = {},
                    onShutdownDevice = {},
                )
            }
        }
        listOf(false, true).forEach { theme ->
            compose.runOnIdle { dark = theme }
            compose.waitForIdle()
            val density = compose.density.density
            val note = bounds("live-surface-readonly-note")
            val viewport = bounds("live-surface-viewport")
            assertTrue(viewport.bottom <= note.top)
            assertTrue(note.left >= 0f && note.right <= width * density)
            save(host, "live-surface-readonly-${if (theme) "dark" else "light"}-$width.png")
        }
        listOf("home", "back", "control-toggle", "text-input").forEach {
            compose.onAllNodesWithTag("live-surface-$it").assertCountEquals(0)
        }
        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onAllNodesWithText("화면 캡처").assertCountEquals(0)
        compose.onAllNodesWithText("기기 전환").assertCountEquals(0)
        compose.onNodeWithTag("live-surface-switch").assertIsNotEnabled()

        val ios = android.copy(surfaceId = "s-ios", kind = LiveSurfaceKind.IOS, displayName = "iPhone 17")
        compose.runOnIdle { state = state.copy(surfaces = persistentListOf(android, ios)) }
        compose.onNodeWithTag("live-surface-switch").assertIsEnabled().performClick()
        compose.onNodeWithTag("live-surface-switch-item-s-ios").assertExists()
        compose.onAllNodesWithTag("live-surface-switch-open-chrome").assertCountEquals(0)

        compose.runOnIdle { state = state.copy(isReadOnly = false, activeSurfaceId = "s-ios") }
        compose.onNodeWithTag("live-surface-home").assertExists()
        compose.onAllNodesWithTag("live-surface-back").assertCountEquals(0)

        val redacted = android.copy(state = LiveSurfaceState.PAUSED, reasonCode = LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN)
        compose.runOnIdle {
            state = state.copy(surfaces = persistentListOf(redacted), activeSurfaceId = "s-android", sensitiveRedacted = false)
        }
        compose.onNodeWithTag("live-surface-sensitive-notice").assertExists()
        compose.runOnIdle { state = state.copy(surfaces = persistentListOf(android)) }
        compose.onAllNodesWithTag("live-surface-sensitive-notice").assertCountEquals(0)

        compose.runOnIdle {
            state = state.copy(
                isReadOnly = false,
                capabilities = ALL_LIVE_CAPABILITIES.copy(remoteControl = LiveCapabilityState.Missing),
            )
        }
        compose.onNodeWithText("이 컴퓨터는 휴대폰 조작을 지원하지 않아요.").assertExists()
        compose.onAllNodesWithTag("live-surface-home").assertCountEquals(0)

        compose.runOnIdle { state = state.copy(capabilities = ALL_LIVE_CAPABILITIES, deviceLocked = true) }
        compose.onNodeWithTag("live-surface-locked-notice").assertExists()
        compose.onNodeWithText("잠금이 풀리면 다시 보여요").assertExists()
        compose.onAllNodesWithTag("live-surface-frame-image").assertCountEquals(0)

        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onNodeWithTag("live-surface-action-power-off").assertIsDisplayed().performClick()
        compose.onNodeWithTag("nara-part-alert").assertIsDisplayed()
        compose.onNodeWithText("취소").performClick()
        compose.onAllNodesWithTag("nara-part-alert").assertCountEquals(0)

        val booting = android.copy(
            state = LiveSurfaceState.STARTING,
            displayName = "avd:Pixel_Mirror",
            reasonCode = null,
        )
        compose.runOnIdle {
            state = state.copy(
                surfaces = persistentListOf(booting),
                activeSurfaceId = "s-android",
                deviceLocked = false,
                sensitiveRedacted = false,
            )
        }
        compose.onNodeWithText("Pixel_Mirror").assertIsDisplayed()
        compose.onAllNodesWithText("avd:Pixel_Mirror", substring = true).assertCountEquals(0)
        compose.onNodeWithText("가상 기기를 창 없이 켜는 중…").assertIsDisplayed()
        compose.onAllNodesWithTag("live-surface-home").assertCountEquals(0)
        compose.onAllNodesWithTag("live-surface-control-toggle").assertCountEquals(0)
        compose.onNodeWithTag("live-surface-more").performClick()
        compose.onAllNodesWithTag("live-surface-control-toggle").assertCountEquals(0)
        compose.onAllNodesWithTag("live-surface-action-power-off").assertCountEquals(0)

        val bootFailed = booting.copy(state = LiveSurfaceState.ERROR, reasonCode = "boot_timeout")
        compose.runOnIdle {
            state = state.copy(
                surfaces = persistentListOf(bootFailed),
                errorMessage = "Android 가상 기기가 제시간에 켜지지 않았어요. 다시 시도하거나 컴퓨터에서 확인해 주세요.",
            )
        }
        compose.onNodeWithTag("live-surface-reconnect-banner").assertIsDisplayed()
        compose.onNodeWithText("다시 선택").assertIsDisplayed()
        compose.onNodeWithTag("live-surface-placeholder").assertIsDisplayed()
        compose.onAllNodesWithTag("live-surface-frame-image").assertCountEquals(0)

        val bootExited = booting.copy(state = LiveSurfaceState.ERROR, reasonCode = "boot_failed")
        compose.runOnIdle {
            state = state.copy(
                surfaces = persistentListOf(bootExited),
                errorMessage = "Android 가상 기기를 켜지 못했어요. 컴퓨터에서 에뮬레이터 상태를 확인한 뒤 다시 눌러 주세요.",
            )
        }
        compose.onNodeWithTag("live-surface-reconnect-banner").assertIsDisplayed()
        compose.onNodeWithText("다시 선택").assertIsDisplayed()
    }

    @Test
    fun readOnlyMirrorHidesControlsAt320dp() = checkOverlay(320)

    @Test
    @Config(sdk = [34], qualifiers = "w430dp-h900dp-xhdpi")
    fun readOnlyMirrorHidesControlsAt430dp() = checkOverlay(430)

    @Test
    fun readOnlySessionStillShowsTheOpenScreenChip() {
        var opened = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "sess-1",
                        projectName = "책방",
                        session = ProjectSessionSummary("sess-1", "p-1", "대화", "completed"),
                    ),
                    scope = MobileScope.MOBILE_READONLY.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    liveSurfaceChipSlot = {
                        LiveSurfaceChip(state = mixed.copy(isReadOnly = true), onOpen = { opened += 1 })
                    },
                )
            }
        }
        compose.onNodeWithTag("live-surface-chip").assertIsDisplayed().performClick()
        assertEquals(1, opened)
    }

    private fun save(host: View?, name: String) {
        val dir = File(System.getProperty("af.evidence.dir") ?: "build/reports/screenshots/live-surface").apply { mkdirs() }
        val view = requireNotNull(host)
        compose.runOnIdle {
            val bitmap = Bitmap.createBitmap(view.width.coerceAtLeast(1), view.height.coerceAtLeast(1), Bitmap.Config.ARGB_8888)
            view.draw(Canvas(bitmap))
            File(dir, name).outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
    }
}
