package com.agentflow.mobile

import android.content.Context
import android.os.Build
import androidx.test.core.app.ApplicationProvider
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.update.AppInstallerVerification
import com.agentflow.mobile.update.AppReleaseCheckOutcome
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.AppReleasePhase
import com.agentflow.mobile.update.AppReleaseUpdateSource
import com.agentflow.mobile.update.AppReleaseUpdateViewModel
import com.agentflow.mobile.update.GooglePlayAppReleaseUpdateSource
import com.agentflow.mobile.update.awaitResult
import com.google.android.gms.tasks.Tasks
import com.google.android.play.core.appupdate.AppUpdateOptions
import com.google.android.play.core.appupdate.testing.FakeAppUpdateManager
import com.google.android.play.core.common.IntentSenderForResultStarter
import com.google.android.play.core.install.InstallException
import com.google.android.play.core.install.model.AppUpdateType
import com.google.android.play.core.install.model.InstallErrorCode
import com.google.android.play.core.install.model.InstallStatus
import com.google.android.play.core.install.model.UpdateAvailability
import kotlinx.coroutines.CancellationException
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
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class GooglePlayAppReleaseUpdateSourceTest {

    private val context: Context = ApplicationProvider.getApplicationContext()
    private val installed = AppReleaseInstalledBuild.current()
    private val dottedVersion = Regex("""\d+\.\d+""")

    @Before
    fun installFromGooglePlay() {
        shadowOf(context.packageManager).setInstallSourceInfo(
            installed.packageName,
            GooglePlayAppReleaseUpdateSource.GOOGLE_PLAY_PACKAGE,
            GooglePlayAppReleaseUpdateSource.GOOGLE_PLAY_PACKAGE,
        )
    }

    private fun sourceWith(manager: FakeAppUpdateManager) = GooglePlayAppReleaseUpdateSource(context, manager)

    private fun unavailableDetail(outcome: AppReleaseCheckOutcome): String? {
        assertTrue(outcome is AppReleaseCheckOutcome.Unavailable)
        return (outcome as AppReleaseCheckOutcome.Unavailable).detail
    }

    @Test
    fun playUpdateAvailableMapsToAvailableWithPlayVersionCodeOnly() = runTest {
        val manager = FakeAppUpdateManager(context)
        val nextCode = installed.versionCode.toInt() + 3
        manager.setUpdateAvailable(nextCode)

        val outcome = sourceWith(manager).checkForAppUpdate(installed)

        assertTrue(outcome is AppReleaseCheckOutcome.Available)
        val release = (outcome as AppReleaseCheckOutcome.Available).release
        assertEquals(nextCode.toLong(), release.versionCode)
        assertEquals("빌드 $nextCode", release.versionName)
        assertFalse(dottedVersion.containsMatchIn(release.versionName))
        assertEquals("", release.summary)
        assertTrue(release.releaseNotes.isEmpty())
        assertTrue(release.checkedAtEpochMs > 0L)
    }

    @Test
    fun playUpdateNotAvailableMapsToCurrent() = runTest {
        val manager = FakeAppUpdateManager(context)
        manager.setUpdateNotAvailable()

        val outcome = sourceWith(manager).checkForAppUpdate(installed)

        assertTrue(outcome is AppReleaseCheckOutcome.Current)
        assertTrue((outcome as AppReleaseCheckOutcome.Current).checkedAtEpochMs > 0L)
    }

    @Test
    fun playVersionCodeNotNewerThanInstalledIsNeverAvailable() = runTest {
        val manager = FakeAppUpdateManager(context)
        manager.setUpdateAvailable(installed.versionCode.toInt())

        val outcome = sourceWith(manager).checkForAppUpdate(installed)

        assertEquals(GooglePlayAppReleaseUpdateSource.PLAY_UNKNOWN_DETAIL, unavailableDetail(outcome))
    }

    @Test
    fun playDownloadInProgressMapsToHonestInProgressNotInstalled() = runTest {
        val manager = FakeAppUpdateManager(context)
        manager.setUpdateAvailable(installed.versionCode.toInt() + 1, AppUpdateType.FLEXIBLE)
        val info = manager.appUpdateInfo.result
        val starter = IntentSenderForResultStarter { _, _, _, _, _, _, _ -> }
        manager.startUpdateFlowForResult(info, starter, AppUpdateOptions.defaultOptions(AppUpdateType.FLEXIBLE), 0)
        manager.userAcceptsUpdate()
        manager.downloadStarts()

        val downloading = sourceWith(manager).checkForAppUpdate(installed)
        assertEquals(GooglePlayAppReleaseUpdateSource.PLAY_IN_PROGRESS_DETAIL, unavailableDetail(downloading))

        manager.downloadCompletes()
        val downloaded = sourceWith(manager).checkForAppUpdate(installed)
        assertEquals(GooglePlayAppReleaseUpdateSource.PLAY_IN_PROGRESS_DETAIL, unavailableDetail(downloaded))
    }

    @Test
    fun nonPlayInstallStaysUnavailableEvenWhenPlayReportsUpdate() = runTest {
        shadowOf(context.packageManager).setInstallSourceInfo(installed.packageName, null, null)
        val manager = FakeAppUpdateManager(context)
        manager.setUpdateAvailable(installed.versionCode.toInt() + 1)

        val outcome = sourceWith(manager).checkForAppUpdate(installed)

        assertEquals(GooglePlayAppReleaseUpdateSource.NOT_FROM_PLAY_DETAIL, unavailableDetail(outcome))
    }

    @Test
    fun unverifiableInstallerBelowAndroid11NeverQueriesPlay() = runTest {
        assertEquals(
            AppInstallerVerification.UnsupportedSdk,
            GooglePlayAppReleaseUpdateSource.verifyInstaller(context, installed.packageName, Build.VERSION_CODES.Q),
        )
        val manager = FakeAppUpdateManager(context)
        manager.setUpdateAvailable(installed.versionCode.toInt() + 1)
        val source = sourceWith(manager)
        assertEquals(
            GooglePlayAppReleaseUpdateSource.UNSUPPORTED_SDK_DETAIL,
            unavailableDetail(source.checkVerifiedInstall(AppInstallerVerification.UnsupportedSdk, installed)),
        )
        manager.setUpdateNotAvailable()
        assertEquals(
            GooglePlayAppReleaseUpdateSource.UNSUPPORTED_SDK_DETAIL,
            unavailableDetail(source.checkVerifiedInstall(AppInstallerVerification.UnsupportedSdk, installed)),
        )
        assertTrue(source.checkVerifiedInstall(AppInstallerVerification.VerifiedGooglePlay, installed) is AppReleaseCheckOutcome.Current)
    }

    @Test
    fun canceledPlayTaskBecomesErrorInsteadOfCoroutineCancellation() = runTest {
        val failure = runCatching { Tasks.forCanceled<Int>().awaitResult() }.exceptionOrNull()
        assertTrue(failure is IllegalStateException)
        assertFalse(failure is CancellationException)
        assertEquals(
            GooglePlayAppReleaseUpdateSource.PLAY_ERROR_DETAIL,
            GooglePlayAppReleaseUpdateSource.mapPlayFailure(failure!!).detail,
        )
        assertEquals(7, Tasks.forResult(7).awaitResult())
    }

    @Test
    fun primitiveMappingCoversUnknownInProgressAndForeignPackage() {
        val now = 42L
        val next = installed.versionCode.toInt() + 1
        assertEquals(
            GooglePlayAppReleaseUpdateSource.PLAY_UNKNOWN_DETAIL,
            unavailableDetail(
                GooglePlayAppReleaseUpdateSource.mapPlayInfo(
                    installed.packageName, UpdateAvailability.UNKNOWN, InstallStatus.UNKNOWN, 0, installed, now,
                ),
            ),
        )
        assertEquals(
            GooglePlayAppReleaseUpdateSource.PLAY_IN_PROGRESS_DETAIL,
            unavailableDetail(
                GooglePlayAppReleaseUpdateSource.mapPlayInfo(
                    installed.packageName,
                    UpdateAvailability.DEVELOPER_TRIGGERED_UPDATE_IN_PROGRESS,
                    InstallStatus.UNKNOWN,
                    next,
                    installed,
                    now,
                ),
            ),
        )
        assertEquals(
            GooglePlayAppReleaseUpdateSource.PLAY_IN_PROGRESS_DETAIL,
            unavailableDetail(
                GooglePlayAppReleaseUpdateSource.mapPlayInfo(
                    installed.packageName, UpdateAvailability.UPDATE_AVAILABLE, InstallStatus.INSTALLING, next, installed, now,
                ),
            ),
        )
        assertEquals(
            GooglePlayAppReleaseUpdateSource.PLAY_UNKNOWN_DETAIL,
            unavailableDetail(
                GooglePlayAppReleaseUpdateSource.mapPlayInfo(
                    "other.package", UpdateAvailability.UPDATE_AVAILABLE, InstallStatus.UNKNOWN, next, installed, now,
                ),
            ),
        )
        assertEquals(
            AppReleaseCheckOutcome.Current(now),
            GooglePlayAppReleaseUpdateSource.mapPlayInfo(
                installed.packageName, UpdateAvailability.UPDATE_NOT_AVAILABLE, InstallStatus.INSTALLED, 0, installed, now,
            ),
        )
    }

    @Test
    fun playFailuresMapToHonestUnavailableDetails() {
        val cases = mapOf(
            InstallErrorCode.ERROR_APP_NOT_OWNED to GooglePlayAppReleaseUpdateSource.NOT_FROM_PLAY_DETAIL,
            InstallErrorCode.ERROR_API_NOT_AVAILABLE to GooglePlayAppReleaseUpdateSource.PLAY_UNAVAILABLE_DETAIL,
            InstallErrorCode.ERROR_PLAY_STORE_NOT_FOUND to GooglePlayAppReleaseUpdateSource.PLAY_UNAVAILABLE_DETAIL,
            InstallErrorCode.ERROR_INSTALL_UNAVAILABLE to GooglePlayAppReleaseUpdateSource.PLAY_UNAVAILABLE_DETAIL,
            InstallErrorCode.ERROR_INSTALL_NOT_ALLOWED to GooglePlayAppReleaseUpdateSource.PLAY_UNAVAILABLE_DETAIL,
            InstallErrorCode.ERROR_INTERNAL_ERROR to GooglePlayAppReleaseUpdateSource.PLAY_ERROR_DETAIL,
        )
        cases.forEach { (code, detail) ->
            assertEquals(detail, GooglePlayAppReleaseUpdateSource.mapPlayFailure(InstallException(code)).detail)
        }
        assertEquals(
            GooglePlayAppReleaseUpdateSource.PLAY_ERROR_DETAIL,
            GooglePlayAppReleaseUpdateSource.mapPlayFailure(IllegalStateException("offline")).detail,
        )
    }

    @Test
    fun viewModelWithPlaySourceIgnoresDuplicateChecksWhileOneIsInFlight() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val manager = FakeAppUpdateManager(context)
            val playSource = sourceWith(manager)
            val gates = ArrayDeque<CompletableDeferred<Unit>>()
            var calls = 0
            val gatedSource = object : AppReleaseUpdateSource {
                override fun installedBuild() = installed
                override suspend fun checkForAppUpdate(installed: AppReleaseInstalledBuild): AppReleaseCheckOutcome {
                    calls += 1
                    val gate = CompletableDeferred<Unit>()
                    gates.addLast(gate)
                    gate.await()
                    return playSource.checkForAppUpdate(installed)
                }
            }
            val vm = AppReleaseUpdateViewModel(updateSource = gatedSource, devicePrefs = DevicePrefs(context))

            manager.setUpdateAvailable(installed.versionCode.toInt() + 1)
            vm.checkForUpdates()
            vm.checkForUpdates()
            advanceUntilIdle()
            assertEquals(1, calls)
            assertTrue(vm.state.value.isChecking)

            gates.removeFirst().complete(Unit)
            advanceUntilIdle()
            val available = vm.state.value.availableRelease
            assertEquals("빌드 ${installed.versionCode + 1}", available?.versionName)
            assertTrue(vm.state.value.shouldShowHomeNotice)

            manager.setUpdateNotAvailable()
            vm.checkForUpdates()
            advanceUntilIdle()
            gates.removeFirst().complete(Unit)
            advanceUntilIdle()
            assertTrue(vm.state.value.phase is AppReleasePhase.Current)
            assertFalse(vm.state.value.shouldShowHomeNotice)
            assertEquals(2, calls)
        } finally {
            Dispatchers.resetMain()
        }
    }
}
