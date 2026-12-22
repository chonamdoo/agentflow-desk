package com.agentflow.mobile.ui.screens

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.view.View
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelPairingItem
import com.agentflow.mobile.domain.repository.ChannelPairingKind
import com.agentflow.mobile.domain.repository.ChannelPairingScope
import com.agentflow.mobile.domain.repository.ChannelPairingStatus
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.CompactionChange
import com.agentflow.mobile.domain.repository.CompactionPolicy
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.io.FileOutputStream
import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class ChannelPairingsScreenshotTest {
    @get:Rule
    val compose = createComposeRule()

    private class StaticWorkspace(
        private val overview: ChannelPairingsOverview,
    ) : TestWorkspace {
        override suspend fun channelPairings(host: HostProfile): Result<ChannelPairingsOverview> =
            Result.success(overview)

        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.failure(UnsupportedOperationException())
        override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> = Result.success(emptyList())
        override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = Result.success(emptyList())
        override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = Result.success(emptyList())
        override suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>> = Result.success(emptyList())
        override suspend fun flowRuns(host: HostProfile): Result<List<WorkflowRunSummary>> = Result.success(emptyList())
        override suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>> = Result.success(emptyList())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun compaction(host: HostProfile) = Result.success(CompactionPolicy(null, null))
        override suspend fun changeCompaction(host: HostProfile, change: CompactionChange): Result<CompactionPolicy> = error("Unexpected compaction change")
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> =
            Result.failure(AssertionError("read-only screenshot test must not mutate"))
    }

    private data class SurfaceMetrics(
        val totalSamples: Int,
        val opaqueSamples: Int,
        val backgroundMatches: Int,
        val contentSamples: Int,
        val marginSamples: Int,
        val marginBackgroundMatches: Int,
        val marginMeanLuminance: Double,
        val overallMeanLuminance: Double,
        val dominantMarginPixel: Int,
    )

    private val pngMagicHeader = byteArrayOf(
        0x89.toByte(),
        0x50,
        0x4E,
        0x47,
        0x0D,
        0x0A,
        0x1A,
        0x0A,
    )

    private val fixtureOverview = ChannelPairingsOverview(
        pending = listOf(
            ChannelPairingItem(
                kind = ChannelPairingKind.TELEGRAM,
                status = ChannelPairingStatus.PENDING,
                scopes = listOf(ChannelPairingScope.BOARD_READ, ChannelPairingScope.ACTION_APPROVE),
                allowedProjectCount = 2,
                expiresAtEpochMs = 1780301700000L,
            ),
        ),
        connected = listOf(
            ChannelPairingItem(
                kind = ChannelPairingKind.SLACK,
                status = ChannelPairingStatus.OWNER_CONNECTED,
                scopes = listOf(ChannelPairingScope.BOARD_READ, ChannelPairingScope.REQUEST_START),
                allowedProjectCount = 0,
            ),
        ),
    )

    private val fixtureHost = HostProfile(
        id = "mac-narrow",
        displayName = "Mac Studio",
        baseUrl = "https://mac-narrow.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1700000000000L,
    )

    private fun isNearColor(actual: Int, expected: Int, maxChannelDelta: Int): Boolean =
        Color.alpha(actual) == 255 &&
            abs(Color.red(actual) - Color.red(expected)) <= maxChannelDelta &&
            abs(Color.green(actual) - Color.green(expected)) <= maxChannelDelta &&
            abs(Color.blue(actual) - Color.blue(expected)) <= maxChannelDelta

    private fun luminanceOf(pixel: Int): Double =
        0.2126 * Color.red(pixel) + 0.7152 * Color.green(pixel) + 0.0722 * Color.blue(pixel)

    private fun inspectSurface(bitmap: Bitmap, expectedBg: Int): SurfaceMetrics {
        val width = bitmap.width
        val height = bitmap.height
        val step = 8
        var totalSamples = 0
        var opaqueSamples = 0
        var backgroundMatches = 0
        var contentSamples = 0
        var luminanceSum = 0.0
        var y = 0
        while (y < height) {
            var x = 0
            while (x < width) {
                val pixel = bitmap.getPixel(x, y)
                totalSamples++
                if (Color.alpha(pixel) == 255) {
                    opaqueSamples++
                }
                if (isNearColor(pixel, expectedBg, maxChannelDelta = 2)) {
                    backgroundMatches++
                } else if (!isNearColor(pixel, expectedBg, maxChannelDelta = 4)) {
                    contentSamples++
                }
                luminanceSum += luminanceOf(pixel)
                x += step
            }
            y += step
        }

        val marginXs = listOf(2, 4, width - 5, width - 3).filter { it in 0 until width }.distinct()
        val marginCounts = LinkedHashMap<Int, Int>()
        var marginSamples = 0
        var marginBackgroundMatches = 0
        var marginLuminanceSum = 0.0
        var my = 0
        while (my < height) {
            for (mx in marginXs) {
                val pixel = bitmap.getPixel(mx, my)
                marginSamples++
                if (isNearColor(pixel, expectedBg, maxChannelDelta = 2)) {
                    marginBackgroundMatches++
                }
                marginLuminanceSum += luminanceOf(pixel)
                marginCounts[pixel] = (marginCounts[pixel] ?: 0) + 1
            }
            my += 16
        }
        val dominantMarginPixel = requireNotNull(marginCounts.maxByOrNull { it.value }?.key)

        return SurfaceMetrics(
            totalSamples = totalSamples,
            opaqueSamples = opaqueSamples,
            backgroundMatches = backgroundMatches,
            contentSamples = contentSamples,
            marginSamples = marginSamples,
            marginBackgroundMatches = marginBackgroundMatches,
            marginMeanLuminance = marginLuminanceSum / marginSamples.toDouble(),
            overallMeanLuminance = luminanceSum / totalSamples.toDouble(),
            dominantMarginPixel = dominantMarginPixel,
        )
    }

    private fun verifyRenderedSurface(bitmap: Bitmap, darkTheme: Boolean): SurfaceMetrics {
        val expectedBg = (if (darkTheme) AgentFlowDarkColors.bg else AgentFlowLightColors.bg).toArgb()
        val metrics = inspectSurface(bitmap, expectedBg)
        assertTrue(metrics.totalSamples > 0)
        assertEquals(metrics.totalSamples, metrics.opaqueSamples)
        assertTrue(metrics.backgroundMatches * 100 >= metrics.totalSamples * 10)
        assertTrue(metrics.contentSamples * 100 >= metrics.totalSamples * 5)
        assertTrue(metrics.marginSamples > 0)
        assertTrue(metrics.marginBackgroundMatches * 100 >= metrics.marginSamples * 70)
        assertTrue(isNearColor(metrics.dominantMarginPixel, expectedBg, maxChannelDelta = 2))
        if (darkTheme) {
            assertTrue(metrics.marginMeanLuminance <= 40.0)
            assertTrue(metrics.overallMeanLuminance <= 85.0)
        } else {
            assertTrue(metrics.marginMeanLuminance >= 200.0)
            assertTrue(metrics.overallMeanLuminance >= 170.0)
        }
        return metrics
    }

    private fun renderHostView(hostViewProvider: () -> View?): Bitmap {
        compose.waitForIdle()
        return compose.runOnIdle {
            val v = requireNotNull(hostViewProvider())
            val width = v.width.takeIf { it > 0 } ?: v.measuredWidth
            val height = v.height.takeIf { it > 0 } ?: v.measuredHeight
            assertTrue(width > 0 && height > 0)
            if (v.width != width || v.height != height || v.isLayoutRequested) {
                v.measure(
                    View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                    View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY),
                )
                v.layout(v.left, v.top, v.left + width, v.top + height)
            }
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            v.draw(Canvas(bitmap))
            bitmap
        }
    }

    private fun saveAndVerifyPng(bitmap: Bitmap, fileName: String, darkTheme: Boolean): ByteArray {
        assertTrue(bitmap.width > 0 && bitmap.height > 0)
        val outDir = File(System.getProperty("af.screenshot.dir") ?: "build/reports/screenshots/channel-pairings")
        outDir.mkdirs()
        val outFile = File(outDir, fileName)
        FileOutputStream(outFile).use { stream ->
            assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
        }
        assertTrue(outFile.exists() && outFile.length() > pngMagicHeader.size.toLong())
        val bytes = outFile.readBytes()
        assertTrue(bytes.copyOfRange(0, pngMagicHeader.size).contentEquals(pngMagicHeader))
        val options = BitmapFactory.Options()
        options.inScaled = false
        val decoded = requireNotNull(BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options))
        try {
            assertEquals(bitmap.width, decoded.width)
            assertEquals(bitmap.height, decoded.height)
            verifyRenderedSurface(decoded, darkTheme = darkTheme)
        } finally {
            decoded.recycle()
        }
        return bytes
    }

    private fun verifyNarrowLayout() {
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(0)
        compose.waitForIdle()
        compose.onNodeWithText("채널 페어링").assertExists()
        compose.onNodeWithTag("channel-pairings-mac-notice").assertExists()
        compose.onNodeWithTag("channel-pairing-pending-0", useUnmergedTree = true)
            .assertExists()
            .assert(hasAnyDescendant(hasText("Telegram")))
            .assert(hasAnyDescendant(hasText("허용 프로젝트 2개")))
            .assert(hasAnyDescendant(hasText("승인 대기")))
            .assert(hasAnyDescendant(hasText("요청 권한 · 보드 조회 · 승인 처리")))
        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("channel-pairing-connected-0"))
        compose.waitForIdle()
        compose.onNodeWithTag("channel-pairing-connected-0", useUnmergedTree = true)
            .assertExists()
            .assert(hasAnyDescendant(hasText("Slack")))
            .assert(hasAnyDescendant(hasText("모든 프로젝트")))
            .assert(hasAnyDescendant(hasText("소유자 연결")))
            .assert(hasAnyDescendant(hasText("허용 권한 · 보드 조회 · 작업 요청")))
        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("channel-pairings-device-qr"))
        compose.waitForIdle()
        compose.onNodeWithTag("channel-pairings-device-qr")
            .assertExists()
            .assertHeightIsAtLeast(48.dp)
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(0)
        compose.waitForIdle()
        compose.onNodeWithText("채널 페어링").assertExists()
    }

    private fun captureSingleTheme(darkTheme: Boolean, fileName: String): Bitmap {
        val vm = WorkspaceViewModel(StaticWorkspace(fixtureOverview), DevicePrefs(RuntimeEnvironment.getApplication()))
        var hostView: View? = null
        compose.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkTheme) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = fixtureHost,
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "페어링",
                    )
                }
            }
        }
        compose.waitForIdle()
        verifyNarrowLayout()
        val bitmap = renderHostView { hostView }
        verifyRenderedSurface(bitmap, darkTheme = darkTheme)
        saveAndVerifyPng(bitmap, fileName, darkTheme = darkTheme)
        return bitmap
    }

    @Test
    fun capturesNarrowLightScreenshotOfChannelPairings() {
        val light = captureSingleTheme(darkTheme = false, fileName = "channel-pairings-narrow-light.png")
        assertTrue(light.width >= 600)
        assertTrue(light.height > light.width)
    }

    @Test
    fun capturesNarrowDarkScreenshotOfChannelPairings() {
        val dark = captureSingleTheme(darkTheme = true, fileName = "channel-pairings-narrow-dark.png")
        assertTrue(dark.width >= 600)
        assertTrue(dark.height > dark.width)
    }

    @Test
    fun narrowLightAndDarkThemesRenderDistinctSurfacePixels() {
        val vm = WorkspaceViewModel(StaticWorkspace(fixtureOverview), DevicePrefs(RuntimeEnvironment.getApplication()))
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        compose.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkTheme) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = fixtureHost,
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "페어링",
                    )
                }
            }
        }
        compose.waitForIdle()
        verifyNarrowLayout()
        val light = renderHostView { hostView }
        val lightMetrics = verifyRenderedSurface(light, darkTheme = false)
        val lightPngBytes = saveAndVerifyPng(light, "channel-pairings-narrow-light-compare.png", darkTheme = false)

        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        verifyNarrowLayout()
        val dark = renderHostView { hostView }
        val darkMetrics = verifyRenderedSurface(dark, darkTheme = true)
        val darkPngBytes = saveAndVerifyPng(dark, "channel-pairings-narrow-dark-compare.png", darkTheme = true)

        assertTrue(light.width >= 600 && light.height > light.width)
        assertEquals(light.width, dark.width)
        assertEquals(light.height, dark.height)
        assertNotEquals(lightMetrics.dominantMarginPixel, darkMetrics.dominantMarginPixel)
        assertTrue(lightMetrics.marginMeanLuminance - darkMetrics.marginMeanLuminance >= 150.0)
        assertTrue(lightMetrics.overallMeanLuminance - darkMetrics.overallMeanLuminance >= 100.0)
        assertFalse(lightPngBytes.contentEquals(darkPngBytes))
    }
}
