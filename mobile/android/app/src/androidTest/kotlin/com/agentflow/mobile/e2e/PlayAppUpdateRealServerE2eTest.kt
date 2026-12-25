package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.util.Log
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleCallback
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.AppUpdateBannerSlot
import com.agentflow.mobile.ui.screens.AppDeviceConnectionUpdateEntryRow
import com.agentflow.mobile.ui.screens.AppReleaseUpdateScreen
import com.agentflow.mobile.update.AppInstallerVerification
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.AppReleasePhase
import com.agentflow.mobile.update.AppReleaseUpdateViewModel
import com.agentflow.mobile.update.GooglePlayAppReleaseUpdateSource
import com.google.android.play.core.appupdate.testing.FakeAppUpdateManager
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

private const val LOG_TAG = "PlayAppUpdateE2e"

private val honestUnavailableDetails = setOf(
    GooglePlayAppReleaseUpdateSource.NOT_FROM_PLAY_DETAIL,
    GooglePlayAppReleaseUpdateSource.PLAY_UNAVAILABLE_DETAIL,
    GooglePlayAppReleaseUpdateSource.PLAY_UNKNOWN_DETAIL,
    GooglePlayAppReleaseUpdateSource.PLAY_ERROR_DETAIL,
    GooglePlayAppReleaseUpdateSource.PLAY_IN_PROGRESS_DETAIL,
)

private fun targetContext(): Context = InstrumentationRegistry.getInstrumentation().targetContext

private fun installerVerification(): AppInstallerVerification =
    GooglePlayAppReleaseUpdateSource.verifyInstaller(targetContext(), BuildConfig.APPLICATION_ID, Build.VERSION.SDK_INT)

private fun requiredArg(name: String): String =
    requireNotNull(InstrumentationRegistry.getArguments().getString(name)?.trim()?.takeIf { it.isNotEmpty() }) {
        "Missing instrumentation argument '$name'"
    }

private fun saveScreen(compose: ComposeTestRule, name: String) {
    compose.waitForIdle()
    Thread.sleep(300L)
    val instrumentation = InstrumentationRegistry.getInstrumentation()
    val bitmap = instrumentation.uiAutomation.takeScreenshot() ?: return
    val dir = File(targetContext().externalCacheDir ?: targetContext().cacheDir, "e1047")
    dir.mkdirs()
    FileOutputStream(File(dir, "$name.png")).use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    bitmap.recycle()
    Log.i(LOG_TAG, "screenshot=$name")
}

private fun ComposeTestRule.exists(matcher: SemanticsMatcher, unmerged: Boolean = false) =
    onAllNodes(matcher, useUnmergedTree = unmerged).fetchSemanticsNodes().isNotEmpty()

private fun ComposeTestRule.textOf(tag: String): String =
    onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().config
        .getOrElseNullable(SemanticsProperties.Text) { null }
        ?.joinToString("") { it.text }
        .orEmpty()

class PlayAppUpdateRealAppJourneyE2eTest {

    @get:Rule
    val compose = createEmptyComposeRule()

    private fun scrollToStep(label: String): Boolean {
        if (!compose.exists(hasScrollToIndexAction())) {
            return false
        }
        return runCatching {
            compose.onAllNodes(hasScrollToIndexAction()).onFirst().performScrollToNode(hasText(label))
        }.isSuccess && compose.exists(hasText(label))
    }

    @Test
    fun pairedRealAppChecksPlayFromDeviceMenuAndShowsOnlyHonestState() {
        val pairUri = requiredArg("afdesk_pair_uri")
        val serverVersion = requiredArg("afdesk_server_version")
        val installer = installerVerification()
        Log.i(LOG_TAG, "installer=$installer app=${BuildConfig.VERSION_NAME}(${BuildConfig.VERSION_CODE}) server=$serverVersion")
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), instrumentation.targetContext, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val activities = mutableSetOf<MainActivity>()
        val observer = ActivityLifecycleCallback { activity, _ ->
            if (activity is MainActivity) {
                activities.add(activity)
            }
        }
        val teardown = AutoCloseable {
            try {
                compose.waitUntil("MainActivity DESTROYED", 15_000L) {
                    compose.runOnUiThread {
                        activities.forEach { if (!it.isFinishing && !it.isDestroyed) it.finish() }
                        activities.all { it.isDestroyed && monitor.getLifecycleStageOf(it) == Stage.DESTROYED }
                    }
                }
            } finally {
                monitor.removeLifecycleCallback(observer)
            }
        }
        monitor.addLifecycleCallback(observer)
        teardown.use {
            val launched = instrumentation.startActivitySync(intent) as MainActivity
            compose.waitUntil("MainActivity RESUMED", 15_000L) {
                compose.runOnUiThread {
                    launched in activities && monitor.getLifecycleStageOf(launched) == Stage.RESUMED
                }
            }
            val menu = hasContentDescription("빠른 메뉴 열기")
            val steps = listOf("코드가 같습니다", "호스트 확인하고 연결", "이 권한으로 연결", "생체 인증 없이 완료", "완료", "홈으로", "닫기")
            var lastLabel: String? = null
            compose.waitUntil(60_000L) {
                if (compose.exists(menu)) return@waitUntil true
                val label = steps.firstOrNull { compose.exists(hasText(it)) } ?: steps.firstOrNull { scrollToStep(it) }
                if (label != null) {
                    val node = compose.onAllNodes(hasText(label)).onFirst()
                    runCatching { node.performScrollTo() }
                    if (label != lastLabel) {
                        saveScreen(compose, "real-0-pairing-${steps.indexOf(label)}")
                        lastLabel = label
                    }
                    node.performClick()
                    compose.waitForIdle()
                }
                false
            }
            compose.onNodeWithTag("app-update-home-notice").assertDoesNotExist()
            saveScreen(compose, "real-1-home-paired")

            compose.onNode(menu).performClick()
            compose.waitUntil(10_000L) { compose.exists(hasText("기기 연결")) }
            compose.onAllNodes(hasText("기기 연결")).onFirst().performClick()
            val entry = hasTestTag("app-update-device-entry")
            compose.waitUntil(15_000L) { compose.exists(hasScrollToIndexAction()) }
            compose.onAllNodes(hasScrollToIndexAction()).onFirst().performScrollToNode(entry)
            compose.onNode(entry).assertIsDisplayed()
            assertTrue(
                compose.exists(hasText("이 휴대폰에 설치한 버전 확인 · ${BuildConfig.VERSION_NAME}", substring = true), unmerged = true),
            )
            saveScreen(compose, "real-2-device-menu-entry")

            compose.onNode(entry).performClick()
            compose.waitUntil(10_000L) { compose.exists(hasTestTag("app-update-screen")) }
            compose.waitUntil(30_000L) {
                compose.exists(hasTestTag("app-update-status-title"), unmerged = true) &&
                    compose.textOf("app-update-status-title") !in setOf("새 버전을 확인하고 있어요", "버전 확인 전이에요")
            }
            assertTrue(compose.exists(hasText("현재 ${BuildConfig.VERSION_NAME}"), unmerged = true))
            if (serverVersion != BuildConfig.VERSION_NAME) {
                assertTrue(!compose.exists(hasText(serverVersion, substring = true), unmerged = true))
            }
            val title = compose.textOf("app-update-status-title")
            val copy = compose.textOf("app-update-status-copy")
            Log.i(LOG_TAG, "result title=$title copy=${copy.replace('\n', '|')}")
            saveScreen(compose, "real-3-update-result")
            assertEquals("버전을 확인하지 못했어요", title)
            val detail = copy.substringAfter('\n', "")
            if (installer == AppInstallerVerification.NotFromGooglePlay) {
                assertEquals(GooglePlayAppReleaseUpdateSource.NOT_FROM_PLAY_DETAIL, detail)
            } else {
                assertTrue("unexpected detail: $detail", detail in honestUnavailableDetails)
            }
            compose.onNodeWithTag("app-update-target-version", useUnmergedTree = true).assertDoesNotExist()
            compose.onNodeWithTag("app-update-guide-button", useUnmergedTree = true).assertDoesNotExist()
            assertTrue(compose.exists(hasTestTag("app-update-retry-button"), unmerged = true))
            if (serverVersion != BuildConfig.VERSION_NAME) {
                assertTrue(!compose.exists(hasText(serverVersion, substring = true), unmerged = true))
            }

            compose.onNodeWithTag("app-update-back-button", useUnmergedTree = true).performClick()
            compose.waitForIdle()
            compose.runOnUiThread { launched.onBackPressedDispatcher.onBackPressed() }
            compose.waitUntil(10_000L) { compose.exists(menu) }
            compose.onNodeWithTag("app-update-home-notice").assertDoesNotExist()
            saveScreen(compose, "real-4-home-after-check")
        }
    }
}

class PlayAppUpdateFakePlayBoundaryE2eTest {

    @get:Rule
    val compose = createComposeRule()

    private val json = Json { ignoreUnknownKeys = true }

    private fun serverCurrentVersion(baseUrl: String, token: String): String {
        val conn = (URL("$baseUrl/api/updates").openConnection() as HttpURLConnection).apply {
            connectTimeout = 10_000
            readTimeout = 15_000
            setRequestProperty("Authorization", "Bearer $token")
        }
        val code = conn.responseCode
        val body = (if (code in 200..299) conn.inputStream else conn.errorStream)
            ?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
        conn.disconnect()
        assertEquals("GET /api/updates body=$body", 200, code)
        val current = json.parseToJsonElement(body).jsonObject["current"]?.jsonPrimitive?.contentOrNull.orEmpty()
        Log.i(LOG_TAG, "server /api/updates current=$current")
        return current
    }

    @Test
    fun connectedSourceDrivesHomeNoticeDeviceEntryAndUpdateScreen() {
        val baseUrl = requiredArg("afdesk_server_url").trimEnd('/')
        val token = requiredArg("afdesk_token")
        assertEquals(
            "install the debug APK with 'pm install -i com.android.vending' for this journey",
            AppInstallerVerification.VerifiedGooglePlay,
            installerVerification(),
        )
        val serverVersion = serverCurrentVersion(baseUrl, token)
        assertTrue(serverVersion.isNotEmpty())

        val context = targetContext()
        DevicePrefs(context).setAppUpdateAlerts(true)
        DevicePrefs(context).setHiddenUpdateVersion(null)
        val installed = AppReleaseInstalledBuild.current()
        val nextCode = installed.versionCode.toInt() + 1
        val play = FakeAppUpdateManager(context)
        play.setUpdateAvailable(nextCode)
        fun launchViewModel(): AppReleaseUpdateViewModel {
            lateinit var created: AppReleaseUpdateViewModel
            compose.runOnUiThread {
                created = AppReleaseUpdateViewModel(
                    updateSource = GooglePlayAppReleaseUpdateSource(context, play),
                    devicePrefs = DevicePrefs(context),
                )
            }
            return created
        }
        var vm by mutableStateOf(launchViewModel())
        var screen by mutableStateOf("updates")

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(AgentFlowTokens.colors.bg)
                        .let { if (screen == "updates") it else it.statusBarsPadding() },
                ) {
                    AppUpdateBannerSlot(
                        state = state,
                        currentKey = if (screen == "updates") AppDestination.AppUpdates else AppDestination.Projects(),
                        onOpenUpdates = { screen = "updates" },
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
                    )
                    if (screen == "updates") {
                        AppReleaseUpdateScreen(
                            state = state,
                            onCheckForUpdates = vm::checkForUpdates,
                            onToggleReleaseNotes = vm::toggleReleaseNotes,
                            onOpenGuideSheet = vm::openGuideSheet,
                            onCloseGuideSheet = vm::closeGuideSheet,
                            onToggleDefer = { vm.toggleDeferCurrentVersion() },
                            onToggleAlerts = vm::toggleAlertsEnabled,
                            onBack = { screen = "home" },
                            modifier = Modifier.weight(1f),
                        )
                    } else {
                        Column(
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxWidth()
                                .padding(AgentFlowSpacing.s4u),
                        ) {
                            AppDeviceConnectionUpdateEntryRow(
                                installedVersion = state.installedBuild.versionName,
                                availableVersion = state.availableRelease?.versionName,
                                onOpenUpdates = { screen = "updates" },
                                modifier = Modifier.padding(top = AgentFlowSpacing.s4u),
                            )
                        }
                    }
                }
            }
        }

        compose.waitUntil(15_000L) { vm.state.value.phase is AppReleasePhase.Available }
        assertEquals("새 버전이 있습니다", compose.textOf("app-update-status-title"))
        assertEquals("빌드 $nextCode", compose.textOf("app-update-target-version"))
        compose.onNodeWithTag("app-update-release-summary", useUnmergedTree = true).assertDoesNotExist()
        compose.onNodeWithTag("app-update-home-notice").assertDoesNotExist()
        assertTrue(!compose.exists(hasText(serverVersion, substring = true), unmerged = true) || serverVersion == installed.versionName)
        saveScreen(compose, "fake-1-update-available")

        compose.onNodeWithTag("app-update-guide-button", useUnmergedTree = true).performClick()
        compose.waitUntil(10_000L) { compose.exists(hasTestTag("app-update-install-sheet"), unmerged = true) }
        assertEquals("Google Play · 빌드 $nextCode", compose.textOf("app-update-install-channel"))
        saveScreen(compose, "fake-2-install-guide")
        compose.onNodeWithTag("app-update-install-confirm", useUnmergedTree = true).performClick()
        compose.waitUntil(10_000L) { !compose.exists(hasTestTag("app-update-install-sheet"), unmerged = true) }

        compose.onNodeWithTag("app-update-back-button", useUnmergedTree = true).performClick()
        compose.waitUntil(10_000L) { compose.exists(hasTestTag("app-update-home-notice")) }
        assertTrue(compose.exists(hasText("새 버전 빌드 $nextCode"), unmerged = true))
        assertTrue(compose.exists(hasText("현재 ${installed.versionName} · 새 버전 빌드 $nextCode"), unmerged = true))
        saveScreen(compose, "fake-3-home-notice-and-device-entry")

        compose.onNodeWithTag("app-update-home-notice").performClick()
        compose.waitUntil(10_000L) { compose.exists(hasTestTag("app-update-screen")) }
        compose.onNodeWithTag("app-update-later-button", useUnmergedTree = true).performClick()
        compose.waitUntil(10_000L) { compose.exists(hasTestTag("app-update-deferred-copy"), unmerged = true) }
        saveScreen(compose, "fake-4-update-deferred")
        compose.onNodeWithTag("app-update-back-button", useUnmergedTree = true).performClick()
        compose.waitUntil(10_000L) { compose.exists(hasTestTag("app-update-device-entry")) }
        compose.onNodeWithTag("app-update-home-notice").assertDoesNotExist()
        assertTrue(compose.exists(hasText("현재 ${installed.versionName} · 새 버전 빌드 $nextCode"), unmerged = true))
        saveScreen(compose, "fake-5-home-deferred")

        play.setUpdateNotAvailable()
        vm = launchViewModel()
        screen = "updates"
        compose.waitUntil(10_000L) { compose.exists(hasTestTag("app-update-check-button"), unmerged = true) }
        compose.onNodeWithTag("app-update-check-button", useUnmergedTree = true).performClick()
        compose.waitUntil(15_000L) { vm.state.value.phase is AppReleasePhase.Current }
        assertEquals("최신 버전입니다", compose.textOf("app-update-status-title"))
        compose.onNodeWithTag("app-update-target-version", useUnmergedTree = true).assertDoesNotExist()
        compose.onNodeWithTag("app-update-guide-button", useUnmergedTree = true).assertDoesNotExist()
        saveScreen(compose, "fake-6-update-current")

        compose.onNodeWithTag("app-update-back-button", useUnmergedTree = true).performClick()
        compose.waitUntil(10_000L) { compose.exists(hasTestTag("app-update-device-entry")) }
        compose.onNodeWithTag("app-update-home-notice").assertDoesNotExist()
        assertTrue(compose.exists(hasText("이 휴대폰에 설치한 버전 확인 · ${installed.versionName}"), unmerged = true))
        saveScreen(compose, "fake-7-home-current")
    }
}
