package com.agentflow.mobile

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.test.core.app.ApplicationProvider
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.update.AppReleaseAvailability
import com.agentflow.mobile.update.AppReleaseCheckOutcome
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.AppReleaseUpdateSource
import com.agentflow.mobile.update.AppReleaseUpdateViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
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

    private fun openApp() = AppReleaseUpdateViewModel(source, DevicePrefs(context))

    @Test
    fun aStoredValueThatCannotBeReadShowsTheNoticeAndDoesNotStopTheApp() {
        context.getSharedPreferences("agentflow_device_prefs", Context.MODE_PRIVATE)
            .edit().putInt("app_update_hidden_version", 26).commit()

        assertTrue(openApp().state.value.shouldShowHomeNotice)
    }
}
