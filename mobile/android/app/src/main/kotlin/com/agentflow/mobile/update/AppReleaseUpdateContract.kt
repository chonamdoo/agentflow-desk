package com.agentflow.mobile.update

import android.content.Context
import android.os.Build
import androidx.compose.runtime.Immutable
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.core.model.runSuspendCatching
import com.google.android.gms.tasks.Task
import com.google.android.play.core.appupdate.AppUpdateInfo
import com.google.android.play.core.appupdate.AppUpdateManager
import com.google.android.play.core.install.InstallException
import com.google.android.play.core.install.model.InstallErrorCode
import com.google.android.play.core.install.model.InstallStatus
import com.google.android.play.core.install.model.UpdateAvailability
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.suspendCancellableCoroutine

enum class AppReleaseChannel(val labelKo: String) {
    GOOGLE_PLAY("Google Play"),
}

@Immutable
data class AppReleaseInstalledBuild(
    val versionName: String,
    val versionCode: Long,
    val packageName: String,
) {
    companion object {
        fun current(): AppReleaseInstalledBuild = AppReleaseInstalledBuild(
            versionName = BuildConfig.VERSION_NAME,
            versionCode = BuildConfig.VERSION_CODE.toLong(),
            packageName = BuildConfig.APPLICATION_ID,
        )
    }
}

@Immutable
data class AppReleaseAvailability(
    val versionName: String,
    val versionCode: Long?,
    val channel: AppReleaseChannel = AppReleaseChannel.GOOGLE_PLAY,
    val summary: String = "",
    val releaseNotes: ImmutableList<String> = persistentListOf(),
    val checkedAtEpochMs: Long = 0L,
)

enum class AppReleaseLastKnownStatus {
    CURRENT,
    AVAILABLE,
}

@Immutable
data class AppReleaseLastSuccess(
    val status: AppReleaseLastKnownStatus,
    val checkedAtEpochMs: Long,
    val availableVersionName: String? = null,
)

@Immutable
sealed interface AppReleasePhase {
    data object Idle : AppReleasePhase

    data object Checking : AppReleasePhase

    @Immutable
    data class Available(val release: AppReleaseAvailability) : AppReleasePhase

    @Immutable
    data class Current(val checkedAtEpochMs: Long) : AppReleasePhase

    @Immutable
    data class Error(val detail: String?) : AppReleasePhase
}

sealed interface AppReleaseCheckOutcome {
    data class Available(val release: AppReleaseAvailability) : AppReleaseCheckOutcome

    data class Current(val checkedAtEpochMs: Long) : AppReleaseCheckOutcome

    data class Unavailable(val detail: String?) : AppReleaseCheckOutcome
}

@Immutable
data class AppReleaseUpdateUiState(
    val installedBuild: AppReleaseInstalledBuild = AppReleaseInstalledBuild.current(),
    val phase: AppReleasePhase = AppReleasePhase.Idle,
    val alertsEnabled: Boolean = true,
    val deferredVersion: String? = null,
    val isReleaseNotesExpanded: Boolean = false,
    val isGuideSheetOpen: Boolean = false,
    val lastSuccess: AppReleaseLastSuccess? = null,
    val activeRequestId: Long = 0L,
) {
    val isChecking: Boolean
        get() = phase is AppReleasePhase.Checking

    val availableRelease: AppReleaseAvailability?
        get() = (phase as? AppReleasePhase.Available)?.release

    val isDeferredForAvailable: Boolean
        get() {
            val target = availableRelease?.versionName ?: return false
            return deferredVersion != null && deferredVersion == target
        }

    val shouldShowHomeNotice: Boolean
        get() = alertsEnabled && availableRelease != null && !isDeferredForAvailable

    val sourceBadgeLabel: String
        get() = when (val current = phase) {
            is AppReleasePhase.Available -> current.release.channel.labelKo
            is AppReleasePhase.Current -> AppReleaseChannel.GOOGLE_PLAY.labelKo
            AppReleasePhase.Idle,
            AppReleasePhase.Checking,
            is AppReleasePhase.Error,
            -> "설치 정보"
        }
}

object AppReleaseUpdateReducer {

    fun beginCheck(state: AppReleaseUpdateUiState): Pair<AppReleaseUpdateUiState, Long>? {
        if (state.phase is AppReleasePhase.Checking) {
            return null
        }
        val nextRequestId = state.activeRequestId + 1L
        val nextState = state.copy(
            phase = AppReleasePhase.Checking,
            isGuideSheetOpen = false,
            activeRequestId = nextRequestId,
        )
        return nextState to nextRequestId
    }

    fun applyCheckOutcome(
        state: AppReleaseUpdateUiState,
        requestId: Long,
        outcome: AppReleaseCheckOutcome,
    ): AppReleaseUpdateUiState {
        if (state.phase !is AppReleasePhase.Checking || requestId != state.activeRequestId) {
            return state
        }
        return when (outcome) {
            is AppReleaseCheckOutcome.Available -> {
                val release = outcome.release
                val candidateVersion = release.versionName.trim()
                val installedVersion = state.installedBuild.versionName.trim()
                val nonNewerVersionCode = release.versionCode != null && release.versionCode <= state.installedBuild.versionCode
                if (candidateVersion.isEmpty() || candidateVersion == installedVersion || nonNewerVersionCode) {
                    state.copy(
                        phase = AppReleasePhase.Error("스토어 버전 정보가 설치 빌드보다 새 버전이 아니어서 확인할 수 없어요."),
                        isGuideSheetOpen = false,
                    )
                } else {
                    val normalizedRelease = release.copy(
                        versionName = candidateVersion,
                        summary = release.summary.trim(),
                        releaseNotes = release.releaseNotes.map { it.trim() }.filter { it.isNotEmpty() }.toImmutableList(),
                    )
                    val keepDeferral = state.deferredVersion == candidateVersion
                    state.copy(
                        phase = AppReleasePhase.Available(normalizedRelease),
                        deferredVersion = if (keepDeferral) state.deferredVersion else null,
                        lastSuccess = AppReleaseLastSuccess(
                            status = AppReleaseLastKnownStatus.AVAILABLE,
                            checkedAtEpochMs = normalizedRelease.checkedAtEpochMs,
                            availableVersionName = candidateVersion,
                        ),
                    )
                }
            }
            is AppReleaseCheckOutcome.Current -> state.copy(
                phase = AppReleasePhase.Current(outcome.checkedAtEpochMs),
                isReleaseNotesExpanded = false,
                isGuideSheetOpen = false,
                lastSuccess = AppReleaseLastSuccess(
                    status = AppReleaseLastKnownStatus.CURRENT,
                    checkedAtEpochMs = outcome.checkedAtEpochMs,
                    availableVersionName = null,
                ),
            )
            is AppReleaseCheckOutcome.Unavailable -> state.copy(
                phase = AppReleasePhase.Error(outcome.detail?.trim()?.takeIf { it.isNotEmpty() }),
                isGuideSheetOpen = false,
            )
        }
    }

    fun setAlertsEnabled(
        state: AppReleaseUpdateUiState,
        enabled: Boolean,
    ): AppReleaseUpdateUiState = state.copy(alertsEnabled = enabled)

    fun toggleReleaseNotes(state: AppReleaseUpdateUiState): AppReleaseUpdateUiState {
        if (state.phase !is AppReleasePhase.Available) {
            return state
        }
        return state.copy(isReleaseNotesExpanded = !state.isReleaseNotesExpanded)
    }

    fun openGuideSheet(state: AppReleaseUpdateUiState): AppReleaseUpdateUiState {
        if (state.phase !is AppReleasePhase.Available) {
            return state
        }
        return state.copy(isGuideSheetOpen = true)
    }

    fun closeGuideSheet(state: AppReleaseUpdateUiState): AppReleaseUpdateUiState =
        state.copy(isGuideSheetOpen = false)

    fun toggleDeferCurrentVersion(state: AppReleaseUpdateUiState): Pair<AppReleaseUpdateUiState, Boolean> {
        val targetVersion = state.availableRelease?.versionName ?: return state to false
        return if (state.deferredVersion == targetVersion) {
            state.copy(deferredVersion = null) to false
        } else {
            state.copy(deferredVersion = targetVersion, isGuideSheetOpen = false) to true
        }
    }
}

interface AppReleaseUpdateSource {
    fun installedBuild(): AppReleaseInstalledBuild
    suspend fun checkForAppUpdate(installed: AppReleaseInstalledBuild): AppReleaseCheckOutcome
}

sealed interface AppInstallerVerification {
    data object VerifiedGooglePlay : AppInstallerVerification
    data object NotFromGooglePlay : AppInstallerVerification
    data object UnsupportedSdk : AppInstallerVerification
}

@Singleton
class GooglePlayAppReleaseUpdateSource @Inject constructor(
    @param:ApplicationContext private val context: Context,
    private val appUpdateManager: AppUpdateManager,
) : AppReleaseUpdateSource {

    override fun installedBuild(): AppReleaseInstalledBuild = AppReleaseInstalledBuild.current()

    override suspend fun checkForAppUpdate(installed: AppReleaseInstalledBuild): AppReleaseCheckOutcome =
        checkVerifiedInstall(verifyInstaller(context, installed.packageName, Build.VERSION.SDK_INT), installed)

    internal suspend fun checkVerifiedInstall(
        verification: AppInstallerVerification,
        installed: AppReleaseInstalledBuild,
    ): AppReleaseCheckOutcome {
        when (verification) {
            AppInstallerVerification.VerifiedGooglePlay -> Unit
            AppInstallerVerification.NotFromGooglePlay ->
                return AppReleaseCheckOutcome.Unavailable(detail = NOT_FROM_PLAY_DETAIL)
            AppInstallerVerification.UnsupportedSdk ->
                return AppReleaseCheckOutcome.Unavailable(detail = UNSUPPORTED_SDK_DETAIL)
        }
        val info = try {
            appUpdateManager.appUpdateInfo.awaitResult()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            return mapPlayFailure(error)
        }
        return mapPlayInfo(info, installed, System.currentTimeMillis())
    }

    companion object {
        const val GOOGLE_PLAY_PACKAGE = "com.android.vending"

        internal const val UNSUPPORTED_SDK_DETAIL = "Android 11 미만 기기에서는 설치 출처 확인이 제한되어 Google Play 업데이트를 자동 판정할 수 없어요."
        internal const val NOT_FROM_PLAY_DETAIL = "Google Play에서 설치된 빌드가 아니라 스토어 업데이트를 확인할 수 없어요."
        internal const val PLAY_UNAVAILABLE_DETAIL = "이 기기에서 Google Play 업데이트 정보를 사용할 수 없어요."
        internal const val PLAY_UNKNOWN_DETAIL = "Google Play가 이 기기의 업데이트 가능 여부를 알려 주지 않았어요."
        internal const val PLAY_IN_PROGRESS_DETAIL = "Google Play에서 업데이트를 진행하고 있어요. 설치가 끝난 뒤 앱을 다시 열면 새 버전을 확인할 수 있어요."
        internal const val PLAY_ERROR_DETAIL = "Google Play 업데이트 정보를 가져오지 못했어요."

        private val inProgressInstallStatuses = setOf(
            InstallStatus.PENDING,
            InstallStatus.DOWNLOADING,
            InstallStatus.DOWNLOADED,
            InstallStatus.INSTALLING,
        )

        internal fun mapPlayInfo(
            info: AppUpdateInfo,
            installed: AppReleaseInstalledBuild,
            nowEpochMs: Long,
        ): AppReleaseCheckOutcome = mapPlayInfo(
            packageName = info.packageName(),
            updateAvailability = info.updateAvailability(),
            installStatus = info.installStatus(),
            availableVersionCode = info.availableVersionCode(),
            installed = installed,
            nowEpochMs = nowEpochMs,
        )

        internal fun mapPlayInfo(
            packageName: String?,
            updateAvailability: Int,
            installStatus: Int,
            availableVersionCode: Int,
            installed: AppReleaseInstalledBuild,
            nowEpochMs: Long,
        ): AppReleaseCheckOutcome {
            if (packageName != installed.packageName) {
                return AppReleaseCheckOutcome.Unavailable(detail = PLAY_UNKNOWN_DETAIL)
            }
            if (installStatus in inProgressInstallStatuses) {
                return AppReleaseCheckOutcome.Unavailable(detail = PLAY_IN_PROGRESS_DETAIL)
            }
            return when (updateAvailability) {
                UpdateAvailability.UPDATE_AVAILABLE -> {
                    val versionCode = availableVersionCode.toLong()
                    if (versionCode <= installed.versionCode) {
                        AppReleaseCheckOutcome.Unavailable(detail = PLAY_UNKNOWN_DETAIL)
                    } else {
                        AppReleaseCheckOutcome.Available(
                            AppReleaseAvailability(
                                versionName = "빌드 $versionCode",
                                versionCode = versionCode,
                                channel = AppReleaseChannel.GOOGLE_PLAY,
                                checkedAtEpochMs = nowEpochMs,
                            ),
                        )
                    }
                }
                UpdateAvailability.UPDATE_NOT_AVAILABLE -> AppReleaseCheckOutcome.Current(nowEpochMs)
                UpdateAvailability.DEVELOPER_TRIGGERED_UPDATE_IN_PROGRESS ->
                    AppReleaseCheckOutcome.Unavailable(detail = PLAY_IN_PROGRESS_DETAIL)
                else -> AppReleaseCheckOutcome.Unavailable(detail = PLAY_UNKNOWN_DETAIL)
            }
        }

        internal fun mapPlayFailure(error: Throwable): AppReleaseCheckOutcome.Unavailable {
            val code = (error as? InstallException)?.errorCode
            val detail = when (code) {
                InstallErrorCode.ERROR_APP_NOT_OWNED -> NOT_FROM_PLAY_DETAIL
                InstallErrorCode.ERROR_API_NOT_AVAILABLE,
                InstallErrorCode.ERROR_PLAY_STORE_NOT_FOUND,
                InstallErrorCode.ERROR_INSTALL_UNAVAILABLE,
                InstallErrorCode.ERROR_INSTALL_NOT_ALLOWED,
                -> PLAY_UNAVAILABLE_DETAIL
                else -> PLAY_ERROR_DETAIL
            }
            return AppReleaseCheckOutcome.Unavailable(detail = detail)
        }

        internal fun verifyInstaller(
            context: Context,
            packageName: String,
            sdkInt: Int,
        ): AppInstallerVerification {
            if (sdkInt < Build.VERSION_CODES.R) {
                return AppInstallerVerification.UnsupportedSdk
            }
            val installer = runSuspendCatching {
                context.packageManager.getInstallSourceInfo(packageName).installingPackageName
            }.getOrNull()
            return if (installer == GOOGLE_PLAY_PACKAGE) {
                AppInstallerVerification.VerifiedGooglePlay
            } else {
                AppInstallerVerification.NotFromGooglePlay
            }
        }
    }
}

internal suspend fun <T> Task<T>.awaitResult(): T = suspendCancellableCoroutine { continuation ->
    addOnCompleteListener({ runnable -> runnable.run() }) { task ->
        val failure = task.exception
        when {
            failure != null -> continuation.resumeWithException(failure)
            task.isCanceled -> continuation.resumeWithException(IllegalStateException("Google Play task was canceled"))
            else -> continuation.resume(task.result)
        }
    }
}
