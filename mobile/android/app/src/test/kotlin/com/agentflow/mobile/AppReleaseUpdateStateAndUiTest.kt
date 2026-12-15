package com.agentflow.mobile

import android.os.Build
import android.view.View
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import androidx.test.core.app.ApplicationProvider
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.screens.AppDeviceConnectionUpdateEntryRow
import com.agentflow.mobile.ui.screens.AppReleaseUpdateCard
import com.agentflow.mobile.ui.screens.AppReleaseUpdateScreen
import com.agentflow.mobile.ui.screens.AppUpdateHomeNoticeBanner
import com.agentflow.mobile.ui.screens.GooglePlayUpdateGuideSheetContent
import com.agentflow.mobile.update.AppInstallerVerification
import com.agentflow.mobile.update.AppReleaseAvailability
import com.agentflow.mobile.update.AppReleaseChannel
import com.agentflow.mobile.update.AppReleaseCheckOutcome
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.AppReleaseLastKnownStatus
import com.agentflow.mobile.update.AppReleasePhase
import com.agentflow.mobile.update.AppReleaseUpdateReducer
import com.agentflow.mobile.update.AppReleaseUpdateSource
import com.agentflow.mobile.update.AppReleaseUpdateUiState
import com.agentflow.mobile.update.AppReleaseUpdateViewModel
import com.agentflow.mobile.update.GooglePlayAppReleaseUpdateSource
import com.google.android.play.core.appupdate.testing.FakeAppUpdateManager
import kotlin.math.roundToInt
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class AppReleaseUpdateStateAndUiTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testBuild = AppReleaseInstalledBuild(
        versionName = "0.7.12",
        versionCode = 25L,
        packageName = "com.agentflow.mobile",
    )

    private fun sampleRelease(
        version: String = "0.7.13",
        versionCode: Long? = 26L,
    ) = AppReleaseAvailability(
        versionName = version,
        versionCode = versionCode,
        channel = AppReleaseChannel.GOOGLE_PLAY,
        summary = "답장 칸의 테두리와 업데이트 안내를 개선했어요.",
        releaseNotes = persistentListOf(
            "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
            "Google Play 업데이트 안내를 확인할 수 있습니다.",
        ),
        checkedAtEpochMs = 1_765_000_000_000L,
    )

    private fun printBounds(scene: String, tag: String) {
        val b = composeRule.onNodeWithTag(tag, useUnmergedTree = true).getUnclippedBoundsInRoot()
        val w = (b.right - b.left).value
        val h = (b.bottom - b.top).value
        println("ANDROID_LAYOUT_MEASURE scene=$scene tag=$tag left=${b.left.value} top=${b.top.value} right=${b.right.value} bottom=${b.bottom.value} width=$w height=$h")
    }

    @Test
    fun googlePlaySourceDistinguishesSdkLimitAndNeverFakesCurrent() = runTest {
        val context = ApplicationProvider.getApplicationContext<android.content.Context>()
        val playManager = FakeAppUpdateManager(context)
        val source = GooglePlayAppReleaseUpdateSource(context, playManager)
        val installed = source.installedBuild()
        playManager.setUpdateAvailable(installed.versionCode.toInt() + 1)
        assertEquals(BuildConfig.VERSION_NAME, installed.versionName)
        assertEquals(BuildConfig.VERSION_CODE.toLong(), installed.versionCode)
        assertEquals(
            AppInstallerVerification.UnsupportedSdk,
            GooglePlayAppReleaseUpdateSource.verifyInstaller(context, installed.packageName, Build.VERSION_CODES.Q),
        )
        assertEquals(
            AppInstallerVerification.NotFromGooglePlay,
            GooglePlayAppReleaseUpdateSource.verifyInstaller(context, installed.packageName, Build.VERSION_CODES.R),
        )
        val outcome = source.checkForAppUpdate(installed)
        assertTrue(outcome is AppReleaseCheckOutcome.Unavailable)
    }

    @Test
    fun availableReleaseWithoutPlayNotesHidesEmptyReleaseNotesRow() {
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                AppReleaseUpdateScreen(
                    state = AppReleaseUpdateUiState(
                        installedBuild = testBuild,
                        phase = AppReleasePhase.Available(
                            AppReleaseAvailability(versionName = "빌드 26", versionCode = 26L),
                        ),
                    ),
                    onCheckForUpdates = {},
                    onToggleReleaseNotes = {},
                    onOpenGuideSheet = {},
                    onCloseGuideSheet = {},
                    onToggleDefer = {},
                    onToggleAlerts = {},
                    onBack = {},
                )
            }
        }
        composeRule.onNodeWithTag("app-update-target-version", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithTag("app-update-release-summary", useUnmergedTree = true).assertDoesNotExist()
        composeRule.onNodeWithTag("app-update-guide-button", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun reducerGuardsNonCheckingStateDropsStaleOutcomesAndRejectsDowngradesOrBlankVersions() {
        val initial = AppReleaseUpdateUiState(installedBuild = testBuild)
        val ignoredWhileIdle = AppReleaseUpdateReducer.applyCheckOutcome(
            state = initial,
            requestId = 0L,
            outcome = AppReleaseCheckOutcome.Available(sampleRelease("0.7.13", 26L)),
        )
        assertEquals(AppReleasePhase.Idle, ignoredWhileIdle.phase)

        val started1 = AppReleaseUpdateReducer.beginCheck(initial)
        assertNotNull(started1)
        val (checking1, req1) = started1!!
        assertEquals(AppReleasePhase.Checking, checking1.phase)
        assertNull(AppReleaseUpdateReducer.beginCheck(checking1))

        val availableState = AppReleaseUpdateReducer.applyCheckOutcome(
            state = checking1,
            requestId = req1,
            outcome = AppReleaseCheckOutcome.Available(sampleRelease("  0.7.13  ", 26L)),
        )
        assertTrue(availableState.phase is AppReleasePhase.Available)
        assertEquals("0.7.13", availableState.availableRelease?.versionName)
        assertTrue(availableState.shouldShowHomeNotice)
        assertEquals(AppReleaseLastKnownStatus.AVAILABLE, availableState.lastSuccess?.status)
        assertEquals("0.7.13", availableState.lastSuccess?.availableVersionName)

        val ignoredWhileAlreadyAvailable = AppReleaseUpdateReducer.applyCheckOutcome(
            state = availableState,
            requestId = req1,
            outcome = AppReleaseCheckOutcome.Current(1_765_000_000_500L),
        )
        assertTrue(ignoredWhileAlreadyAvailable.phase is AppReleasePhase.Available)

        val (checking2, req2) = AppReleaseUpdateReducer.beginCheck(availableState)!!
        val ignoredStale = AppReleaseUpdateReducer.applyCheckOutcome(
            state = checking2,
            requestId = req1,
            outcome = AppReleaseCheckOutcome.Current(1_765_000_001_000L),
        )
        assertEquals(AppReleasePhase.Checking, ignoredStale.phase)

        val failedState = AppReleaseUpdateReducer.applyCheckOutcome(
            state = checking2,
            requestId = req2,
            outcome = AppReleaseCheckOutcome.Unavailable("오프라인 상태입니다."),
        )
        assertTrue(failedState.phase is AppReleasePhase.Error)
        assertEquals(AppReleaseLastKnownStatus.AVAILABLE, failedState.lastSuccess?.status)
        assertEquals("0.7.13", failedState.lastSuccess?.availableVersionName)
        assertFalse(failedState.shouldShowHomeNotice)

        val invalidCandidates = listOf(
            sampleRelease("   ", 26L),
            sampleRelease(" ${testBuild.versionName} ", 26L),
            sampleRelease("0.7.13", 25L),
            sampleRelease("0.7.11", 24L),
        )
        invalidCandidates.forEach { bad ->
            val (checkingBad, reqBad) = AppReleaseUpdateReducer.beginCheck(failedState)!!
            val rejected = AppReleaseUpdateReducer.applyCheckOutcome(
                state = checkingBad,
                requestId = reqBad,
                outcome = AppReleaseCheckOutcome.Available(bad),
            )
            assertTrue("Expected Error for $bad", rejected.phase is AppReleasePhase.Error)
        }
    }

    @Test
    fun deferReShowsOnNewerVersionAndInjectConstructorSyncsWithDevicePrefs() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val context = ApplicationProvider.getApplicationContext<android.content.Context>()
            val prefs = DevicePrefs(context)
            prefs.setAppUpdateAlerts(true)

            var callCount = 0
            val gate1 = CompletableDeferred<AppReleaseCheckOutcome>()
            val gate2 = CompletableDeferred<AppReleaseCheckOutcome>()
            val source = object : AppReleaseUpdateSource {
                override fun installedBuild() = testBuild
                override suspend fun checkForAppUpdate(installed: AppReleaseInstalledBuild): AppReleaseCheckOutcome {
                    callCount += 1
                    return if (callCount == 1) gate1.await() else gate2.await()
                }
            }
            val vm = AppReleaseUpdateViewModel(
                updateSource = source,
                devicePrefs = prefs,
            )

            vm.checkForUpdates()
            vm.checkForUpdates()
            assertTrue(vm.state.value.isChecking)

            gate1.complete(AppReleaseCheckOutcome.Available(sampleRelease("0.7.13", 26L)))
            advanceUntilIdle()
            assertEquals(1, callCount)
            assertTrue(vm.state.value.shouldShowHomeNotice)

            assertTrue(vm.toggleDeferCurrentVersion())
            assertFalse(vm.state.value.shouldShowHomeNotice)
            assertTrue(vm.state.value.isDeferredForAvailable)

            vm.checkForUpdates()
            gate2.complete(AppReleaseCheckOutcome.Available(sampleRelease("0.7.14", 27L)))
            advanceUntilIdle()
            assertEquals(2, callCount)
            assertEquals("0.7.14", vm.state.value.availableRelease?.versionName)
            assertNull(vm.state.value.deferredVersion)
            assertTrue(vm.state.value.shouldShowHomeNotice)

            assertTrue(vm.toggleDeferCurrentVersion())
            assertFalse(vm.state.value.shouldShowHomeNotice)
            assertFalse(vm.toggleDeferCurrentVersion())
            assertTrue(vm.state.value.shouldShowHomeNotice)

            prefs.setAppUpdateAlerts(false)
            advanceUntilIdle()
            assertFalse(vm.state.value.alertsEnabled)
            assertFalse(vm.state.value.shouldShowHomeNotice)

            vm.toggleAlertsEnabled()
            advanceUntilIdle()
            assertTrue(vm.state.value.alertsEnabled)
            assertTrue(DevicePrefs(context).state.value.appUpdateAlertsEnabled)
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun updateAndSendActionsUseThemeInkAndNoticeTilesInBothThemes() {
        var dark by mutableStateOf(true)
        var guide by mutableStateOf(false)
        lateinit var root: View
        lateinit var inputModes: InputModeManager
        val noticeFocus = FocusRequester()
        val release = sampleRelease()
        val state = AppReleaseUpdateUiState(
            installedBuild = testBuild,
            phase = AppReleasePhase.Available(release),
            alertsEnabled = true,
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = dark) {
                root = LocalView.current
                inputModes = LocalInputModeManager.current
                if (guide) {
                    GooglePlayUpdateGuideSheetContent(release.channel, release.versionName, onClose = { guide = false })
                } else {
                    Column {
                        AppUpdateHomeNoticeBanner(
                            release.versionName,
                            onOpenUpdates = {},
                            modifier = Modifier.focusRequester(noticeFocus),
                        )
                        UnifiedChatComposer(
                            value = "보낼 메시지",
                            placeholder = "메시지 입력",
                            canSend = true,
                            isSending = false,
                            onEdit = {},
                            onSend = {},
                        )
                        AppReleaseUpdateCard(
                            state = state,
                            onCheckForUpdates = {},
                            onToggleReleaseNotes = {},
                            onOpenGuideSheet = { guide = true },
                            onToggleDefer = {},
                        )
                    }
                }
            }
        }

        for (isDark in listOf(true, false)) {
            dark = isDark
            val colors = if (isDark) AgentFlowDarkColors else AgentFlowLightColors
            fun assertPaint(tag: String, surface: Color, ink: Color, focused: Boolean = false) {
                val bounds = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
                    .assertIsDisplayed().fetchSemanticsNode().boundsInRoot
                val image = composeRule.runOnIdle { root.drawToBitmap() }
                val width = bounds.width.roundToInt()
                val height = bounds.height.roundToInt()
                val pixels = IntArray(width * height)
                image.getPixels(pixels, 0, width, bounds.left.roundToInt(), bounds.top.roundToInt(), width, height)
                val sample = "dark=$isDark tag=$tag"
                assertTrue(sample, pixels.count { it == surface.toArgb() } > pixels.size / 2)
                assertTrue(sample, pixels.any { it == ink.toArgb() })
                assertFalse(sample, pixels.any { it == colors.merged.toArgb() })
                if (focused) assertTrue(sample, pixels.count { it == colors.ring.toArgb() } > width)
            }
            composeRule.runOnIdle { inputModes.requestInputMode(InputMode.Keyboard) }
            composeRule.runOnIdle { noticeFocus.requestFocus() }
            composeRule.onNodeWithTag("app-update-home-notice").assertIsFocused()
            assertPaint("app-update-home-notice", colors.tileBg, colors.tileFg, focused = true)
            assertPaint("composer-primary-action", colors.action, colors.actionInk)
            assertPaint("app-update-guide-button", colors.action, colors.actionInk)
            composeRule.onNodeWithTag("app-update-guide-button").performClick()
            assertPaint("app-update-install-confirm", colors.action, colors.actionInk)
            composeRule.onNodeWithTag("app-update-install-confirm").performClick()
        }
    }

    @Test
    fun rendersAllSixUpdateStatesIncludingRealModalGuideSheetAcrossDarkAndLightThemesAt360dp() {
        var darkTheme by mutableStateOf(true)
        var screenMode by mutableStateOf("notice")
        var uiState by mutableStateOf(
            AppReleaseUpdateUiState(
                installedBuild = testBuild,
                phase = AppReleasePhase.Available(sampleRelease("0.7.13", 26L)),
                alertsEnabled = true,
            ),
        )
        var openCount = 0
        var checkCount = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    when (screenMode) {
                        "notice" -> Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s4u),
                        ) {
                            AppUpdateHomeNoticeBanner(
                                versionName = "0.7.13",
                                onOpenUpdates = { openCount += 1 },
                            )
                            AppDeviceConnectionUpdateEntryRow(
                                installedVersion = testBuild.versionName,
                                availableVersion = "0.7.13",
                                onOpenUpdates = { openCount += 1 },
                                modifier = Modifier.padding(top = AgentFlowSpacing.s3u),
                            )
                        }
                        else -> AppReleaseUpdateScreen(
                            state = uiState,
                            onCheckForUpdates = { checkCount += 1 },
                            onToggleReleaseNotes = { uiState = AppReleaseUpdateReducer.toggleReleaseNotes(uiState) },
                            onOpenGuideSheet = { uiState = AppReleaseUpdateReducer.openGuideSheet(uiState) },
                            onCloseGuideSheet = { uiState = AppReleaseUpdateReducer.closeGuideSheet(uiState) },
                            onToggleDefer = { uiState = AppReleaseUpdateReducer.toggleDeferCurrentVersion(uiState).first },
                            onToggleAlerts = { uiState = AppReleaseUpdateReducer.setAlertsEnabled(uiState, !uiState.alertsEnabled) },
                            onBack = {},
                        )
                    }
                }
            }
        }

        for (isDark in listOf(true, false)) {
            val theme = if (isDark) "dark" else "light"
            darkTheme = isDark

            screenMode = "notice"
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("app-update-home-notice").assertIsDisplayed()
            val noticeBounds = composeRule.onNodeWithTag("app-update-home-notice", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val arrowBounds = composeRule.onNodeWithTag("app-update-home-notice-arrow", useUnmergedTree = true).getUnclippedBoundsInRoot()
            printBounds("360-$theme-notice", "app-update-home-notice")
            printBounds("360-$theme-notice", "app-update-home-notice-arrow")
            printBounds("360-$theme-notice", "app-update-device-entry")
            assertEquals(48f, (noticeBounds.bottom - noticeBounds.top).value, 0.5f)
            assertEquals(12f, (noticeBounds.right - arrowBounds.right).value, 0.5f)
            val noticeCenterY = (noticeBounds.top.value + noticeBounds.bottom.value) / 2f
            val arrowCenterY = (arrowBounds.top.value + arrowBounds.bottom.value) / 2f
            assertEquals(0f, kotlin.math.abs(noticeCenterY - arrowCenterY), 0.5f)
            composeRule.onNodeWithTag("app-update-home-notice").performClick()

            screenMode = "updates"
            uiState = AppReleaseUpdateUiState(
                installedBuild = testBuild,
                phase = AppReleasePhase.Available(sampleRelease("0.7.13", 26L)),
                alertsEnabled = true,
                isReleaseNotesExpanded = false,
                isGuideSheetOpen = false,
            )
            composeRule.waitForIdle()
            printBounds("360-$theme-updates", "app-update-header")
            printBounds("360-$theme-updates", "app-update-back-button")
            printBounds("360-$theme-updates", "app-update-release-card")
            printBounds("360-$theme-updates", "app-update-status-mark")
            printBounds("360-$theme-updates", "app-update-release-summary")
            printBounds("360-$theme-updates", "app-update-release-chevron")
            printBounds("360-$theme-updates", "app-update-guide-button")
            printBounds("360-$theme-updates", "app-update-later-button")
            printBounds("360-$theme-updates", "app-update-alert-toggle")
            val markBounds = composeRule.onNodeWithTag("app-update-status-mark").getUnclippedBoundsInRoot()
            assertEquals(46f, (markBounds.right - markBounds.left).value, 0.5f)
            assertEquals(46f, (markBounds.bottom - markBounds.top).value, 0.5f)
            val guideBounds = composeRule.onNodeWithTag("app-update-guide-button").getUnclippedBoundsInRoot()
            assertTrue((guideBounds.bottom - guideBounds.top).value >= 48f)
            val laterBounds = composeRule.onNodeWithTag("app-update-later-button").getUnclippedBoundsInRoot()
            assertTrue((laterBounds.bottom - laterBounds.top).value >= 48f)
            val summaryBounds = composeRule.onNodeWithTag("app-update-release-summary", useUnmergedTree = true).getUnclippedBoundsInRoot()
            val chevronBounds = composeRule.onNodeWithTag("app-update-release-chevron", useUnmergedTree = true).getUnclippedBoundsInRoot()
            assertEquals(
                0f,
                kotlin.math.abs(((summaryBounds.top + summaryBounds.bottom).value / 2f) - ((chevronBounds.top + chevronBounds.bottom).value / 2f)),
                0.5f,
            )

            composeRule.onNodeWithTag("app-update-release-summary").performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("app-update-release-notes-list").assertIsDisplayed()
            printBounds("360-$theme-release", "app-update-release-card")
            printBounds("360-$theme-release", "app-update-release-notes-list")

            composeRule.onNodeWithTag("app-update-guide-button").performClick()
            composeRule.waitForIdle()
            assertTrue(uiState.isGuideSheetOpen)
            composeRule.onNodeWithTag("app-update-install-sheet").assertIsDisplayed()
            composeRule.onNodeWithText("Google Play에서 업데이트").assertIsDisplayed()
            printBounds("360-$theme-install", "app-update-install-sheet")
            printBounds("360-$theme-install", "app-update-install-close")
            printBounds("360-$theme-install", "app-update-install-confirm")
            val closeBounds = composeRule.onNodeWithTag("app-update-install-close").getUnclippedBoundsInRoot()
            assertEquals(44f, (closeBounds.right - closeBounds.left).value, 0.5f)
            val confirmBounds = composeRule.onNodeWithTag("app-update-install-confirm").getUnclippedBoundsInRoot()
            assertTrue((confirmBounds.bottom - confirmBounds.top).value >= 48f)
            composeRule.onNodeWithTag("app-update-install-confirm").performSemanticsAction(SemanticsActions.OnClick)
            composeRule.waitForIdle()
            assertFalse(uiState.isGuideSheetOpen)
            composeRule.onAllNodesWithTag("app-update-install-sheet").assertCountEquals(0)

            uiState = AppReleaseUpdateUiState(
                installedBuild = testBuild,
                phase = AppReleasePhase.Current(1_765_000_000_000L),
                alertsEnabled = true,
            )
            composeRule.waitForIdle()
            composeRule.onNodeWithText("최신 버전입니다").assertIsDisplayed()
            composeRule.onAllNodesWithTag("app-update-guide-button").assertCountEquals(0)
            composeRule.onAllNodesWithTag("app-update-later-button").assertCountEquals(0)
            composeRule.onNodeWithTag("app-update-check-button").assertIsDisplayed().performClick()
            printBounds("360-$theme-current", "app-update-release-card")
            printBounds("360-$theme-current", "app-update-status-mark")
            printBounds("360-$theme-current", "app-update-check-button")

            uiState = AppReleaseUpdateUiState(
                installedBuild = testBuild,
                phase = AppReleasePhase.Error("네트워크 연결을 확인해 주세요."),
                alertsEnabled = true,
            )
            composeRule.waitForIdle()
            composeRule.onNodeWithText("버전을 확인하지 못했어요").assertIsDisplayed()
            composeRule.onNodeWithTag("app-update-retry-button").assertIsDisplayed().performClick()
            printBounds("360-$theme-updateerror", "app-update-release-card")
            printBounds("360-$theme-updateerror", "app-update-status-mark")
            printBounds("360-$theme-updateerror", "app-update-retry-button")
            val errMark = composeRule.onNodeWithTag("app-update-status-mark").getUnclippedBoundsInRoot()
            assertEquals(46f, (errMark.right - errMark.left).value, 0.5f)
            assertEquals(46f, (errMark.bottom - errMark.top).value, 0.5f)
        }

        assertEquals(2, openCount)
        assertEquals(4, checkCount)
    }

    @Test
    fun openingUpdateNoticeAndDismissingLaterPreservesDraftAndAttachments() {
        var showingUpdates by mutableStateOf(false)
        var draft by mutableStateOf("초안 내용이 그대로 남아야 합니다")
        val attachments = listOf(
            ChatAttachmentDraft(
                id = "att-1",
                name = "note.txt",
                mimeType = "text/plain",
                dataBase64 = "aGk=",
                sizeBytes = 2L,
            ),
        )
        var updateState by mutableStateOf(
            AppReleaseUpdateUiState(
                installedBuild = testBuild,
                phase = AppReleasePhase.Available(sampleRelease("0.7.13", 26L)),
                alertsEnabled = true,
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    if (showingUpdates) {
                        AppReleaseUpdateScreen(
                            state = updateState,
                            onCheckForUpdates = {},
                            onToggleReleaseNotes = {},
                            onOpenGuideSheet = {},
                            onCloseGuideSheet = {},
                            onToggleDefer = {
                                val (next, deferred) = AppReleaseUpdateReducer.toggleDeferCurrentVersion(updateState)
                                updateState = next
                                if (deferred) showingUpdates = false
                            },
                            onToggleAlerts = {},
                            onBack = { showingUpdates = false },
                        )
                    } else {
                        Column(modifier = Modifier.fillMaxSize()) {
                            if (updateState.shouldShowHomeNotice) {
                                AppUpdateHomeNoticeBanner(
                                    versionName = updateState.availableRelease!!.versionName,
                                    onOpenUpdates = { showingUpdates = true },
                                    modifier = Modifier.padding(AgentFlowSpacing.s4u),
                                )
                            }
                            UnifiedChatComposer(
                                value = draft,
                                placeholder = "메시지를 입력하세요",
                                canSend = draft.isNotBlank(),
                                isSending = false,
                                onEdit = { draft = it },
                                onSend = {},
                                onOpenPlus = {},
                                attachments = attachments,
                            )
                        }
                    }
                }
            }
        }

        composeRule.onNodeWithTag("app-update-home-notice").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("app-update-later-button").assertIsDisplayed().performClick()
        composeRule.waitForIdle()

        composeRule.onAllNodesWithTag("app-update-home-notice").assertCountEquals(0)
        composeRule.onNodeWithText("초안 내용이 그대로 남아야 합니다").assertIsDisplayed()
        composeRule.onNodeWithText("note.txt").assertIsDisplayed()
        assertEquals("초안 내용이 그대로 남아야 합니다", draft)
    }
}
