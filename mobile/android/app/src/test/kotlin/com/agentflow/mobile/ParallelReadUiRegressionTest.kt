package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performScrollTo
import androidx.navigation3.runtime.NavKey
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.repository.RecentProjectMaterial
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.ui.navigateToQaDetail
import com.agentflow.mobile.ui.screens.BriefingScreen
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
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
class ParallelReadUiRegressionTest {
    @get:Rule
    val compose = createComposeRule()

    private fun savePng(hostView: View, fileName: String) {
        val dir = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val outDir = File(dir).apply { mkdirs() }
        val w = hostView.width.takeIf { it > 0 } ?: hostView.measuredWidth
        val h = hostView.height.takeIf { it > 0 } ?: hostView.measuredHeight
        if (w <= 0 || h <= 0) return
        val bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        try {
            hostView.draw(Canvas(bitmap))
            FileOutputStream(File(outDir, fileName)).use {
                assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it))
            }
        } finally {
            bitmap.recycle()
        }
    }

    private fun sampleHome(generatedAt: String): HomeUiState = HomeUiState(
        activeHost = HostProfile(
            id = "host-1",
            displayName = "Studio Mac",
            baseUrl = "http://127.0.0.1:19129",
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = "mobile:standard",
        ),
        snapshot = DeskSnapshot(
            serverVersion = "0.7.14",
            generatedAt = generatedAt,
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = "sess-orch-1",
            projectMaterialsAvailable = true,
        ),
    )

    @Test
    fun briefingKeepsMaterialPreviewVisibleWhenSnapshotTimeChangesAndCaptures320dp() {
        var snapshotTime by mutableStateOf("2026-12-26T00:00:00Z")
        var dark by mutableStateOf(false)
        var hostView: View? = null
        var readCount = 0
        val secondReadGate = CompletableDeferred<Result<RecentProjectMaterial?>>()
        val thirdReadGate = CompletableDeferred<Result<RecentProjectMaterial?>>()
        val project = RegisteredProject(
            projectId = "proj-1",
            name = "agentflow-desk",
            sessions = persistentListOf(
                ProjectSessionSummary(
                    sessionId = "sess-1",
                    projectId = "proj-1",
                    title = "진행 중인 대화",
                    status = "idle",
                    updatedAtEpochMs = 1_000L,
                ),
            ),
        )
        compose.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = dark) {
                BriefingScreen(
                    home = sampleHome(snapshotTime),
                    state = BriefingUiState(selectedProjectId = "proj-1"),
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 1_734_000_000_000L,
                    onEdit = {},
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                    activeScope = "mobile:standard",
                    projects = listOf(project),
                    onCachedMaterial = { _, _ -> null },
                    onReadMaterialResult = { _, _ ->
                        readCount += 1
                        when (readCount) {
                            1 -> Result.success(RecentProjectMaterial("notes", "낭독회 초안", "핵심 요약 메모"))
                            2 -> secondReadGate.await()
                            else -> thirdReadGate.await()
                        }
                    },
                )
            }
        }
        compose.onNodeWithTag("project-start-material").performScrollTo().assertIsDisplayed()
        compose.runOnIdle { hostView?.let { savePng(it, "briefing-material-light-320.png") } }
        compose.runOnIdle { dark = true }
        compose.waitForIdle()
        compose.runOnIdle { hostView?.let { savePng(it, "briefing-material-dark-320.png") } }

        compose.runOnIdle { snapshotTime = "2026-12-26T00:01:00Z" }
        compose.waitForIdle()
        compose.onNodeWithTag("project-start-material").assertIsDisplayed()

        secondReadGate.complete(Result.failure(IOException("transient")))
        compose.waitForIdle()
        compose.onNodeWithTag("project-start-material").assertIsDisplayed()
        assertEquals(2, readCount)

        compose.runOnIdle { snapshotTime = "2026-12-26T00:02:00Z" }
        compose.waitForIdle()
        thirdReadGate.complete(Result.success(null))
        compose.waitForIdle()
        compose.onNodeWithTag("project-start-material").assertDoesNotExist()
        assertEquals(3, readCount)
    }

    @Test
    fun navigateToQaDetailRefreshesSameTopAndResetsOtherwise() {
        val target = AppDestination.QaDetail(
            afRun = "run-1",
            requestId = "req-1",
            attempt = 2,
            platform = "android",
        )
        val sameStack = mutableListOf<NavKey>(AppDestination.Home, AppDestination.QaList, target)
        val refreshed = mutableListOf<AppDestination.QaDetail>()
        navigateToQaDetail(sameStack, target, clearToHomeList = true) { refreshed += it }
        assertEquals(listOf(target), refreshed)
        assertEquals(listOf(AppDestination.Home, AppDestination.QaList, target), sameStack)

        val otherStack = mutableListOf<NavKey>(
            AppDestination.Home,
            AppDestination.QaDetail("run-1", "req-other", 1, "android"),
        )
        val refreshedOther = mutableListOf<AppDestination.QaDetail>()
        navigateToQaDetail(otherStack, target, clearToHomeList = true) { refreshedOther += it }
        assertTrue(refreshedOther.isEmpty())
        assertEquals(listOf(AppDestination.Home, AppDestination.QaList, target), otherStack)
    }
}
