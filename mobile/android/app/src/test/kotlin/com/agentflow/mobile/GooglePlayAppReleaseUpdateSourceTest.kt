package com.agentflow.mobile

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import com.agentflow.mobile.update.AppReleaseCheckOutcome
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.GooglePlayAppReleaseUpdateSource
import com.google.android.play.core.install.model.InstallStatus
import com.google.android.play.core.install.model.UpdateAvailability
import kotlinx.coroutines.ExperimentalCoroutinesApi
import org.junit.Assert.assertEquals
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

    @Before
    fun installFromGooglePlay() {
        shadowOf(context.packageManager).setInstallSourceInfo(
            installed.packageName,
            GooglePlayAppReleaseUpdateSource.GOOGLE_PLAY_PACKAGE,
            GooglePlayAppReleaseUpdateSource.GOOGLE_PLAY_PACKAGE,
        )
    }

    private fun unavailableDetail(outcome: AppReleaseCheckOutcome): String? {
        assertTrue(outcome is AppReleaseCheckOutcome.Unavailable)
        return (outcome as AppReleaseCheckOutcome.Unavailable).detail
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
}
