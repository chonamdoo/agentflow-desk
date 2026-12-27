package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.network.dto.HostLocalServerDto
import com.agentflow.mobile.core.network.dto.HostResourcesSnapshotDto
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.components.HostPressureHide
import com.agentflow.mobile.ui.components.HostPressureHideMode
import com.agentflow.mobile.ui.components.HostPressureHidePolicy
import com.agentflow.mobile.ui.components.HostPressureKind
import com.agentflow.mobile.ui.components.HostResourcesFormatter
import com.agentflow.mobile.ui.components.HostResourcesSheet
import com.agentflow.mobile.ui.components.HostResourcesSheetBody
import com.agentflow.mobile.ui.components.HostResourcesUiReducer
import com.agentflow.mobile.ui.components.HostResourcesUiState
import com.agentflow.mobile.ui.screens.NaraConversationCardDeck
import com.agentflow.mobile.ui.screens.NaraDeckEntry
import com.agentflow.mobile.ui.screens.UsageScreen
import java.io.File
import java.io.FileOutputStream
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class HostResourcesUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val cpuSnapshot = HostResourcesSnapshotDto(
        hostName = "조남두의 맥북",
        cpuCores = 12,
        loadAvg1m = 14.2,
        cpuBusyRatio = 0.94,
        overloaded = true,
        pressureKind = "cpu",
        memoryTotalBytes = 34_359_738_368L,
        memoryUsedBytes = 20_000_000_000L,
        diskTotalBytes = 994_662_584_320L,
        diskFreeBytes = 4_200_000_000L,
        diskLow = true,
        waitingTasksCount = 2,
        sampledAt = "2026-12-26T00:00:00Z",
    )

    private val memorySnapshot = HostResourcesSnapshotDto(
        hostName = "Mac",
        cpuCores = 8,
        cpuBusyRatio = 0.4,
        overloaded = false,
        pressureKind = "memory",
        memoryTotalBytes = 34_359_738_368L,
        memoryUsedBytes = 31_568_009_626L,
        diskLow = false,
        waitingTasksCount = 0,
        sampledAt = "2026-12-26T00:00:00Z",
    )

    private val diskSnapshot = HostResourcesSnapshotDto(
        hostName = "Mac",
        cpuCores = 8,
        overloaded = false,
        pressureKind = "disk",
        diskFreeBytes = 4_200_000_000L,
        diskLow = true,
        waitingTasksCount = 0,
        sampledAt = "2026-12-26T00:00:00Z",
    )

    private val idleSnapshot = HostResourcesSnapshotDto(
        hostName = "Mac",
        cpuCores = 8,
        overloaded = false,
        pressureKind = null,
        diskLow = false,
        waitingTasksCount = 0,
        sampledAt = "2026-12-26T00:00:00Z",
    )

    private val sampleServers = listOf(
        HostLocalServerDto(4226, "localhost", "http://localhost:4226", "sccache", "agent"),
        HostLocalServerDto(3000, "localhost", "http://localhost:3000", "host-api", "host"),
        HostLocalServerDto(5173, "localhost", "http://localhost:5173", "웹 개발 서버", "project", "proj-a"),
        HostLocalServerDto(5174, "localhost", "http://localhost:5174", "관리자", "project", "proj-a"),
        HostLocalServerDto(6006, "localhost", "http://localhost:6006", "갤러리", "project", "proj-a"),
        HostLocalServerDto(4000, "localhost", "http://localhost:4000", "다른 프로젝트", "project", "proj-b"),
    )

    @Test
    fun formatterHandlesAllThreePressureKindsParticlesAndNullFields() {
        val cpu = HostResourcesFormatter.formatPressureAlert(cpuSnapshot, compact = false)!!
        assertEquals(HostPressureKind.CPU, cpu.kind)
        assertEquals("조남두의 맥북이 바빠요", cpu.title)
        assertEquals("작업 2개가 빈 CPU를 기다리고 있어요", cpu.reason)
        assertEquals("CPU 94% · 대기 2 · 남은 공간 4.2 GB", cpu.metrics)

        val cpuCompact = HostResourcesFormatter.formatPressureAlert(
            cpuSnapshot.copy(hostName = "", cpuBusyRatio = null, waitingTasksCount = 0, diskLow = false),
            compact = true,
        )!!
        assertEquals("컴퓨터가 바빠요", cpuCompact.title)
        assertNull(cpuCompact.reason)
        assertEquals("", cpuCompact.metrics)

        val memory = HostResourcesFormatter.formatPressureAlert(memorySnapshot, compact = false)!!
        assertEquals("메모리가 거의 다 찼어요", memory.title)
        assertEquals("29.4 / 32 GB 사용 중", memory.metrics)

        val memoryNull = HostResourcesFormatter.formatPressureAlert(
            memorySnapshot.copy(memoryUsedBytes = null),
            compact = false,
        )!!
        assertEquals("", memoryNull.metrics)

        val disk = HostResourcesFormatter.formatPressureAlert(diskSnapshot, compact = false)!!
        assertEquals("저장 공간이 부족해요", disk.title)
        assertEquals("남은 공간 4.2 GB · 빌드가 멈출 수 있어요", disk.metrics)

        val diskCompact = HostResourcesFormatter.formatPressureAlert(diskSnapshot, compact = true)!!
        assertEquals("남은 공간 4.2 GB", diskCompact.metrics)

        assertNull(HostResourcesFormatter.formatPressureAlert(idleSnapshot))
    }

    @Test
    fun reducerKeepsEntryReopenableAfterClosingSheetAndHidesOffline() {
        var state = HostResourcesUiState()
        assertFalse(state.showPressureCard())
        assertFalse(state.showServerCard("proj-a"))

        state = HostResourcesUiReducer.onSnapshotUpdated(state, cpuSnapshot, sampleServers, true)
        assertTrue(state.showPressureCard())

        state = HostResourcesUiReducer.onOpenSheet(state)
        assertTrue(state.sheetOpen)
        assertTrue(state.showPressureCard())

        state = HostResourcesUiReducer.onCloseSheet(state)
        assertFalse(state.sheetOpen)
        assertTrue(state.showPressureCard())

        state = HostResourcesUiReducer.onSnapshotUpdated(state, idleSnapshot, sampleServers, true)
        assertFalse(state.showPressureCard())
        assertTrue(state.showServerCard("proj-a"))

        state = HostResourcesUiReducer.onOfflineChanged(state, offline = true)
        assertFalse(state.showPressureCard())
        assertFalse(state.showServerCard("proj-a"))
        assertNull(state.activePressureKind)

        state = HostResourcesUiReducer.onOfflineChanged(state, offline = false)
        assertTrue(state.showServerCard("proj-a"))
    }

    @Test
    fun hidingOverloadNeverHidesDiskAndEndsOnKindChangeCalmOrTimeout() {
        val now = 1_000_000L
        val untilCalm = HostPressureHidePolicy.start(HostPressureKind.CPU, HostPressureHideMode.UNTIL_CALM, now)!!
        val oneHour = HostPressureHidePolicy.start(HostPressureKind.CPU, HostPressureHideMode.ONE_HOUR, now)!!
        assertNull(HostPressureHidePolicy.start(HostPressureKind.DISK, HostPressureHideMode.ONE_HOUR, now))
        assertNull(HostPressureHide.decode("disk||"))
        assertEquals(oneHour, HostPressureHide.decode(oneHour.encode()))

        assertNull(HostPressureHidePolicy.advance(untilCalm, HostPressureKind.MEMORY, now))
        assertNull(HostPressureHidePolicy.advance(oneHour, HostPressureKind.MEMORY, now))
        assertNull(HostPressureHidePolicy.advance(untilCalm, HostPressureKind.DISK, now))
        assertNull(HostPressureHidePolicy.advance(oneHour, HostPressureKind.DISK, now))
        assertEquals(oneHour, HostPressureHidePolicy.advance(oneHour, null, now + 59 * 60_000L))
        assertNull(HostPressureHidePolicy.advance(oneHour, HostPressureKind.CPU, now + 60 * 60_000L))

        val calm = HostPressureHidePolicy.advance(untilCalm, null, now)!!
        assertEquals(now, calm.calmSinceEpochMs)
        val stillHidden = HostPressureHidePolicy.advance(calm, null, now + 179_000L)!!
        assertEquals(now, stillHidden.calmSinceEpochMs)
        val flapped = HostPressureHidePolicy.advance(stillHidden, HostPressureKind.CPU, now + 179_000L)!!
        assertNull(flapped.calmSinceEpochMs)
        assertNull(HostPressureHidePolicy.advance(calm, null, now + 180_000L))
        assertNull(HostPressureHidePolicy.advance(calm, HostPressureKind.CPU, now + 180_000L))

        assertEquals(180_000L, HostPressureHidePolicy.CALM_RELEASE_MS)
        val afterDisk = HostPressureHidePolicy.advance(untilCalm, HostPressureKind.DISK, now)
        assertNull(afterDisk)
        assertNull(afterDisk?.let { HostPressureHidePolicy.advance(it, HostPressureKind.CPU, now + 1_000L) })

        val hidden = HostResourcesUiState(resources = cpuSnapshot, hiddenPressureKind = HostPressureKind.CPU)
        assertEquals(HostPressureKind.DISK, hidden.activePressureKind)
        assertFalse(hidden.copy(resources = cpuSnapshot.copy(diskLow = false)).showPressureCard())
        assertTrue(hidden.copy(resources = memorySnapshot).showPressureCard())
    }

    @Test
    fun sheetOffersTwoHideChoicesForOverloadButNoneForDisk() {
        var uiState by mutableStateOf(HostResourcesUiState(resources = memorySnapshot, sheetOpen = true))
        val chosen = mutableListOf<HostPressureHideMode>()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                HostResourcesSheetBody(state = uiState, currentProjectId = null, onHidePressure = { chosen += it })
            }
        }
        compose.onNodeWithText("풀릴 때까지").performClick()
        compose.onNodeWithText("1시간").performClick()
        compose.runOnIdle {
            assertEquals(listOf(HostPressureHideMode.UNTIL_CALM, HostPressureHideMode.ONE_HOUR), chosen)
            uiState = uiState.copy(resources = diskSnapshot)
        }
        compose.onAllNodesWithTag("host-pressure-hide").assertCountEquals(0)
    }

    @Test
    fun cardDeckShowsHostResourcesFirstOpensSheetWithoutFakeClickAndAllowsReentry() {
        var uiState by mutableStateOf(
            HostResourcesUiState(
                resources = cpuSnapshot,
                servers = sampleServers,
                serversLoaded = true,
            ),
        )
        val controller = NaraSheetController()

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    val alert = HostResourcesFormatter.formatPressureAlert(uiState.resources, compact = true)
                    val deckEntries = buildList {
                        if (alert != null) {
                            add(
                                NaraDeckEntry(
                                    id = "host-resources",
                                    title = alert.title,
                                    detail = alert.metrics,
                                    icon = DsIcons.Warning,
                                    isCritical = true,
                                    onClick = { uiState = HostResourcesUiReducer.onOpenSheet(uiState) },
                                ),
                            )
                        }
                        add(NaraDeckEntry(id = "turn", title = "답을 만드는 중", icon = DsIcons.Spinner))
                    }
                    NaraConversationCardDeck(
                        entries = deckEntries,
                        offline = uiState.offline,
                        hasBlockingAsk = true,
                        deckKey = "session-1",
                    )
                    HostResourcesSheet(
                        state = uiState,
                        currentProjectId = "proj-a",
                        onDismiss = { uiState = HostResourcesUiReducer.onCloseSheet(uiState) },
                    )
                }
            }
        }

        compose.onNodeWithTag("nara-card-deck-single").assertIsDisplayed()
        compose.onNodeWithText("조남두의 맥북이 바빠요").assertIsDisplayed()
        compose.onAllNodesWithText("답을 만드는 중").assertCountEquals(0)
        compose.onAllNodesWithText("2026-12-26T00:00:00Z").assertCountEquals(0)
        compose.onNodeWithTag("nara-card-deck-single").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()

        compose.onNodeWithTag("host-resources-sheet").assertIsDisplayed()
        compose.onNodeWithText("작업 2개가 빈 CPU를 기다리고 있어요\nCPU 94% · 대기 2 · 남은 공간 4.2 GB").assertIsDisplayed()
        compose.onAllNodesWithText("공간 비우기").assertCountEquals(0)
        compose.onAllNodesWithText("sccache").assertCountEquals(0)
        compose.onAllNodesWithText("host-api").assertCountEquals(0)

        compose.onAllNodesWithTag("host-server-row").assertCountEquals(3)
        compose.onNode(hasTestTag("host-server-row") and hasAnyDescendant(hasText("localhost:5173")))
            .assertHasNoClickAction()
        compose.onNodeWithText("더 보기 1")
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithTag("host-server-row").fetchSemanticsNodes().size == 4
        }

        compose.onNode(hasTestTag("host-server-row") and hasAnyDescendant(hasText("localhost:4000")))
            .assertHasNoClickAction()
        compose.onNodeWithText("접기")
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithTag("host-server-row").fetchSemanticsNodes().size == 3
        }

        compose.runOnIdle { uiState = HostResourcesUiReducer.onCloseSheet(uiState) }
        compose.waitForIdle()
        compose.onAllNodesWithTag("host-resources-sheet").assertCountEquals(0)
        compose.onNodeWithTag("nara-card-deck-single").assertIsDisplayed()
    }

    @Test
    fun emptyProjectServersShowsNoneLabelInSheet() {
        val controller = NaraSheetController()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    HostResourcesSheet(
                        state = HostResourcesUiState(
                            resources = diskSnapshot,
                            servers = listOf(HostLocalServerDto(4226, "localhost", "http://localhost:4226", "sccache", "agent")),
                            serversLoaded = true,
                            sheetOpen = true,
                        ),
                        currentProjectId = "proj-a",
                        onDismiss = {},
                    )
                }
            }
        }
        compose.onNodeWithText("저장 공간이 부족해요").assertIsDisplayed()
        compose.onNodeWithText("없음").assertIsDisplayed()
        compose.onAllNodesWithText("공간 비우기").assertCountEquals(0)
        compose.onAllNodesWithText("sccache").assertCountEquals(0)
    }

    @Test
    fun usageBudgetSaveFailureReportsGlobalCallbackAfterLeavingUsageScreen() {
        val externalScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
        val deferred = CompletableDeferred<Result<String>>()
        var showUsage by mutableStateOf(true)
        var started = false
        var globalError: String? = null
        val snapshot = UsageSnapshot(
            rangeLabel = "오늘",
            timezone = "Asia/Seoul",
            billingLabel = "구독",
            isApiEquivalent = false,
            totalCostUsd = 1.0,
            perDayUsd = 1.0,
            estimatedCostUsd = 1.0,
            dailyCostUsd = emptyList(),
            dailyLabels = emptyList(),
            windows = emptyList(),
            budgets = emptyList(),
        )
        try {
            compose.setContent {
                AgentFlowTheme(darkTheme = false) {
                    ProvideNaraSheetHost(controller = NaraSheetController()) {
                        if (showUsage) {
                            UsageScreen(
                                state = Loadable.Loaded(snapshot),
                                nowMs = 1_765_000_000_000L,
                                onRetry = {},
                                onBack = {},
                                saveScope = externalScope,
                                onBudgetSaveFailure = { globalError = it },
                                onBudget = {
                                    started = true
                                    deferred.await()
                                },
                            )
                        }
                    }
                }
            }
            compose.onNode(hasScrollAction()).performScrollToNode(hasText("예산 알림"))
            compose.onNodeWithText("예산 알림").performClick()
            compose.onNodeWithText("한도 (USD)").performTextInput("75")
            compose.waitForIdle()
            compose.onNode(hasText("저장") and hasAnyAncestor(hasTestTag("nara-part-sheet")))
                .assertIsEnabled()
                .performSemanticsAction(SemanticsActions.OnClick)
            compose.waitUntil(timeoutMillis = 5_000) { started }

            compose.runOnIdle { showUsage = false }
            compose.waitForIdle()
            compose.runOnIdle { deferred.complete(Result.failure(IllegalStateException("서버 저장 실패"))) }
            compose.waitUntil(timeoutMillis = 5_000) { globalError != null }
            assertEquals("서버 저장 실패", globalError)
        } finally {
            externalScope.cancel()
        }
    }

    @Test
    fun render320dpDarkAndLightCapturesForDeckAndSheet() {
        val outDir = System.getProperty("af.screenshot.dir") ?: "build/reports/screenshots/host-resources"
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        val uiState = HostResourcesUiState(
            resources = cpuSnapshot,
            servers = sampleServers,
            serversLoaded = true,
            sheetOpen = true,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                val tokens = AgentFlowTokens.colors
                hostView = LocalView.current
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.bg)
                        .padding(AgentFlowSpacing.s3u),
                ) {
                    val alert = HostResourcesFormatter.formatPressureAlert(cpuSnapshot, compact = true)!!
                    NaraConversationCardDeck(
                        entries = listOf(
                            NaraDeckEntry(
                                id = "host-resources",
                                title = alert.title,
                                detail = alert.metrics,
                                icon = DsIcons.Warning,
                                isCritical = true,
                                onClick = {},
                            ),
                        ),
                        offline = false,
                        hasBlockingAsk = true,
                        deckKey = "shot",
                    )
                    Box(modifier = Modifier.padding(top = AgentFlowSpacing.s4u)) {
                        HostResourcesSheetBody(
                            state = uiState,
                            currentProjectId = "proj-a",
                            onHidePressure = {},
                        )
                    }
                }
            }
        }
        savePng(renderView { hostView }, File(outDir, "host-resources-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        savePng(renderView { hostView }, File(outDir, "host-resources-dark-320.png"))
    }

    private fun renderView(provider: () -> View?): Bitmap {
        compose.waitForIdle()
        return compose.runOnIdle {
            val v = requireNotNull(provider())
            val width = v.width.takeIf { it > 0 } ?: v.measuredWidth
            val height = v.height.takeIf { it > 0 } ?: v.measuredHeight
            assertTrue(width > 0 && height > 0)
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            v.draw(Canvas(bitmap))
            bitmap
        }
    }

    private fun savePng(bitmap: Bitmap, outFile: File) {
        outFile.parentFile?.mkdirs()
        FileOutputStream(outFile).use { stream ->
            assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
        }
        assertTrue(outFile.exists() && outFile.length() > 0L)
        bitmap.recycle()
    }
}
