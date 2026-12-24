package com.agentflow.mobile

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.test.core.app.ApplicationProvider
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.AppReleaseUpdateCard
import com.agentflow.mobile.update.AppReleaseAvailability
import com.agentflow.mobile.update.AppReleaseCheckOutcome
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.AppReleasePhase
import com.agentflow.mobile.update.AppReleaseUpdateSource
import com.agentflow.mobile.update.AppReleaseUpdateViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class AppReleaseLaunchCheckTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val context = ApplicationProvider.getApplicationContext<android.app.Application>()
    private val installed = AppReleaseInstalledBuild(
        versionName = "0.7.12",
        versionCode = 25L,
        packageName = "com.agentflow.mobile",
    )
    private var checks = 0
    private var answer: () -> AppReleaseCheckOutcome = {
        AppReleaseCheckOutcome.Available(
            AppReleaseAvailability(versionName = "빌드 26", versionCode = 26L, checkedAtEpochMs = 1L),
        )
    }
    private val source = object : AppReleaseUpdateSource {
        override fun installedBuild() = installed
        override suspend fun checkForAppUpdate(installed: AppReleaseInstalledBuild): AppReleaseCheckOutcome {
            checks += 1
            return answer()
        }
    }

    @Before
    fun runMainImmediately() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun restoreMain() {
        Dispatchers.resetMain()
    }

    private fun prefs(alerts: Boolean) = DevicePrefs(context).also { it.setAppUpdateAlerts(alerts) }

    @Test
    fun openingTheAppChecksOnceAndARecreatedScreenDoesNotAskAgain() {
        val devicePrefs = prefs(alerts = true)
        val factory = viewModelFactory { initializer { AppReleaseUpdateViewModel(source, devicePrefs) } }
        val controller = Robolectric.buildActivity(ComponentActivity::class.java).setup()
        fun open() = ViewModelProvider(controller.get(), factory)[AppReleaseUpdateViewModel::class.java]

        val first = open()
        assertEquals(1, checks)
        assertTrue(first.state.value.shouldShowHomeNotice)

        controller.recreate()
        assertSame(first, open())
        assertEquals(1, checks)
    }

    @Test
    fun alertsOffAsksNothingUntilTheButtonIsPressed() {
        val vm = AppReleaseUpdateViewModel(source, prefs(alerts = false))
        assertEquals(0, checks)
        assertEquals(AppReleasePhase.Idle, vm.state.value.phase)

        vm.checkForUpdates()
        assertEquals(1, checks)
        assertEquals("빌드 26", vm.state.value.availableRelease?.versionName)
        assertTrue(!vm.state.value.shouldShowHomeNotice)
    }

    @Test
    fun aFailedLaunchCheckNeverSaysLatest() {
        answer = { throw IllegalStateException("offline") }
        val vm = AppReleaseUpdateViewModel(source, prefs(alerts = true))
        val state = vm.state.value
        assertEquals(1, checks)
        assertTrue(state.phase is AppReleasePhase.Error)
        assertNull(state.availableRelease)

        composeRule.setContent {
            AgentFlowTheme {
                AppReleaseUpdateCard(
                    state = state,
                    onCheckForUpdates = {},
                    onToggleReleaseNotes = {},
                    onOpenGuideSheet = {},
                    onToggleDefer = {},
                )
            }
        }
        composeRule.onNodeWithText("버전을 확인하지 못했어요").assertIsDisplayed()
        composeRule.onAllNodesWithText("최신 버전", substring = true).assertCountEquals(0)
    }

    private fun openApp() = AppReleaseUpdateViewModel(source, DevicePrefs(context))

    private fun offers(versionCode: Long) = AppReleaseCheckOutcome.Available(
        AppReleaseAvailability(versionName = "빌드 $versionCode", versionCode = versionCode, checkedAtEpochMs = 1L),
    )

    @Test
    fun aHiddenVersionStaysHiddenAfterTheAppIsOpenedAgain() {
        assertTrue(openApp().toggleDeferCurrentVersion())

        val state = openApp().state.value
        assertFalse(state.shouldShowHomeNotice)
        composeRule.setContent {
            AgentFlowTheme {
                AppReleaseUpdateCard(
                    state = state,
                    onCheckForUpdates = {},
                    onToggleReleaseNotes = {},
                    onOpenGuideSheet = {},
                    onToggleDefer = {},
                )
            }
        }
        composeRule.onNodeWithText("알림 숨기기 취소").assertExists()
        composeRule.onNodeWithText("이 버전의 알림을 숨겼어요. 더 새로운 버전이 나오면 다시 알려요.").assertExists()
    }

    @Test
    fun aNewerVersionIsAnnouncedAndForgetsTheHiddenOne() {
        openApp().toggleDeferCurrentVersion()

        answer = { offers(27L) }
        assertTrue(openApp().state.value.shouldShowHomeNotice)

        answer = { offers(26L) }
        assertTrue(openApp().state.value.shouldShowHomeNotice)
    }

    @Test
    fun undoingTheHideLastsAfterTheAppIsOpenedAgain() {
        openApp().toggleDeferCurrentVersion()

        assertFalse(openApp().toggleDeferCurrentVersion())

        assertTrue(openApp().state.value.shouldShowHomeNotice)
    }

    @Test
    fun aFailedCheckOrTheSameVersionAgainKeepsItHidden() {
        openApp().toggleDeferCurrentVersion()

        answer = { throw IllegalStateException("offline") }
        val app = openApp()
        answer = { AppReleaseCheckOutcome.Current(2L) }
        app.checkForUpdates()
        answer = { offers(26L) }
        app.checkForUpdates()

        assertFalse(app.state.value.shouldShowHomeNotice)
        assertFalse(openApp().state.value.shouldShowHomeNotice)
    }

    @Test
    fun aStoredValueThatCannotBeReadShowsTheNoticeAndDoesNotStopTheApp() {
        context.getSharedPreferences("agentflow_device_prefs", Context.MODE_PRIVATE)
            .edit().putInt("app_update_hidden_version", 26).commit()

        assertTrue(openApp().state.value.shouldShowHomeNotice)
    }
}
