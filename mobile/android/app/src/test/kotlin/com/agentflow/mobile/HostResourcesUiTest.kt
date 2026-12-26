package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasClickAction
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
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.network.dto.HostLocalServerDto
import com.agentflow.mobile.core.network.dto.HostResourcesSnapshotDto
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.components.HostPressureKind
import com.agentflow.mobile.ui.components.HostResourcesBanner
import com.agentflow.mobile.ui.components.HostResourcesFormatter
import com.agentflow.mobile.ui.components.HostResourcesSheet
import com.agentflow.mobile.ui.components.HostResourcesUiReducer
import com.agentflow.mobile.ui.components.HostResourcesUiState
import com.agentflow.mobile.ui.screens.UsageScreen
import java.time.Instant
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

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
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
    fun reducerHandlesDismissRecurKindSwitchAndStalenessRule() {
        val sampledMs = Instant.parse("2026-12-26T00:00:00Z").toEpochMilli()
        var state = HostResourcesUiState(nowEpochMs = sampledMs + 5_000L)
        assertFalse(state.showBanner)

        state = HostResourcesUiReducer.onSnapshotUpdated(state, cpuSnapshot, emptyList(), true, nowEpochMs = sampledMs + 5_000L)
        assertTrue(state.showBanner)
        assertFalse(state.isSampleStale)

        state = HostResourcesUiReducer.onOpenSheet(state)
        assertTrue(state.sheetOpen)
        assertFalse(state.showBanner)

        state = HostResourcesUiReducer.onCloseSheet(state)
        assertFalse(state.sheetOpen)
        assertFalse(state.showBanner)

        state = HostResourcesUiReducer.onSnapshotUpdated(state, cpuSnapshot, emptyList(), true, nowEpochMs = sampledMs + 31_000L)
        assertTrue(state.isSampleStale)
        assertFalse(state.showBanner)

        state = HostResourcesUiReducer.onSnapshotUpdated(state, memorySnapshot, emptyList(), true, nowEpochMs = sampledMs + 35_000L)
        assertTrue(state.showBanner)

        state = HostResourcesUiReducer.onCloseSheet(HostResourcesUiReducer.onOpenSheet(state))
        assertFalse(state.showBanner)

        state = HostResourcesUiReducer.onSnapshotUpdated(state, idleSnapshot, emptyList(), true, nowEpochMs = sampledMs + 40_000L)
        assertFalse(state.showBanner)

        state = HostResourcesUiReducer.onSnapshotUpdated(state, cpuSnapshot, emptyList(), true, nowEpochMs = sampledMs + 45_000L)
        assertTrue(state.showBanner)

        state = HostResourcesUiReducer.onOfflineChanged(state, offline = true)
        assertFalse(state.showBanner)
        assertNull(state.activePressureKind)

        state = HostResourcesUiReducer.onOfflineChanged(state, offline = false)
        assertTrue(state.showBanner)
        assertTrue(state.isSampleStale)
    }

    @Test
    fun bannerAndSheetHideDuplicatesFilterMobileServersAndToggleShowMore() {
        val servers = listOf(
            HostLocalServerDto(4226, "localhost", "http://localhost:4226", "sccache", "agent"),
            HostLocalServerDto(3000, "localhost", "http://localhost:3000", "host-api", "host"),
            HostLocalServerDto(5173, "localhost", "http://localhost:5173", "웹 개발 서버", "project", "proj-a"),
            HostLocalServerDto(5174, "localhost", "http://localhost:5174", "관리자", "project", "proj-a"),
            HostLocalServerDto(6006, "localhost", "http://localhost:6006", "갤러리", "project", "proj-a"),
            HostLocalServerDto(4000, "localhost", "http://localhost:4000", "다른 프로젝트", "project", "proj-b"),
        )
        var uiState by mutableStateOf(
            HostResourcesUiState(
                resources = cpuSnapshot,
                servers = servers,
                serversLoaded = true,
                nowEpochMs = Instant.parse("2026-12-26T00:00:00Z").toEpochMilli() + 45_000L,
            ),
        )
        var openedServer: HostLocalServerDto? = null
        val controller = NaraSheetController()

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    HostResourcesBanner(
                        state = uiState,
                        currentProjectId = "proj-a",
                        onOpenSheet = { uiState = HostResourcesUiReducer.onOpenSheet(uiState) },
                    )
                    HostResourcesSheet(
                        state = uiState,
                        currentProjectId = "proj-a",
                        onDismiss = { uiState = HostResourcesUiReducer.onCloseSheet(uiState) },
                        onOpenProjectServer = { openedServer = it },
                    )
                }
            }
        }

        compose.onNodeWithTag("host-resource-alert").assertIsDisplayed()
        compose.onNodeWithText("조남두의 맥북이 바빠요").assertIsDisplayed()
        compose.onAllNodesWithText("2026-12-26T00:00:00Z").assertCountEquals(0)
        compose.onAllNodesWithText("14.2").assertCountEquals(0)
        compose.onNodeWithText("보기").performClick()
        compose.waitForIdle()

        compose.onAllNodesWithTag("host-resource-alert").assertCountEquals(0)
        compose.onNodeWithTag("host-resources-sheet").assertIsDisplayed()
        compose.onNodeWithText("작업 2개가 빈 CPU를 기다리고 있어요\nCPU 94% · 대기 2 · 남은 공간 4.2 GB").assertIsDisplayed()
        compose.onAllNodesWithText("공간 비우기").assertCountEquals(0)
        compose.onAllNodesWithText("sccache").assertCountEquals(0)
        compose.onAllNodesWithText("host-api").assertCountEquals(0)

        compose.onAllNodesWithTag("host-server-row").assertCountEquals(3)
        compose.onNodeWithText("더 보기 1")
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithTag("host-server-row").fetchSemanticsNodes().size == 4
        }

        compose.onAllNodesWithTag("host-server-row").assertCountEquals(4)
        compose.onNodeWithText("localhost:4000").assertExists()
        compose.onNode(hasTestTag("host-server-row") and hasAnyDescendant(hasText("localhost:4000")))
            .assertHasNoClickAction()
        compose.onNodeWithText("접기")
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithTag("host-server-row").fetchSemanticsNodes().size == 3
        }
        compose.onAllNodesWithTag("host-server-row").assertCountEquals(3)

        compose.onNode(hasTestTag("host-server-row") and hasText("localhost:5173", substring = true))
            .assertHasClickAction()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(timeoutMillis = 5_000) { openedServer?.port == 5173 }

        assertEquals(5173, openedServer?.port)
        compose.onAllNodesWithTag("host-resources-sheet").assertCountEquals(0)
        compose.onAllNodesWithTag("host-resource-alert").assertCountEquals(0)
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
    fun usageBudgetSaveSurvivesLeavingUsageScreenWhenUsingExternalMutationScope() {
        val externalScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
        val deferred = CompletableDeferred<Result<String>>()
        var showUsage by mutableStateOf(true)
        var started = false
        var completed = false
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
                                onBudget = {
                                    started = true
                                    val result = deferred.await()
                                    completed = true
                                    result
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
            compose.runOnIdle { deferred.complete(Result.success("저장됨")) }
            compose.waitUntil(timeoutMillis = 5_000) { completed }
            assertTrue(completed)
        } finally {
            externalScope.cancel()
        }
    }
}
