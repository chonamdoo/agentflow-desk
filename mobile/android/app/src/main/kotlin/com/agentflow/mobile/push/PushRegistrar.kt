package com.agentflow.mobile.push

import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.PushQuietHours
import com.agentflow.mobile.domain.repository.PushRegistrationRepository
import com.agentflow.mobile.prefs.DevicePrefs
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import java.time.ZoneId
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** Where an FCM registration token comes from. The build has no Firebase SDK, so [UnconfiguredPushTokenSource] is the only source today. */
interface PushTokenSource {
    suspend fun currentToken(): String?
}

@Singleton
class UnconfiguredPushTokenSource @Inject constructor() : PushTokenSource {
    override suspend fun currentToken(): String? = null
}

/**
 * Registers this device's FCM token with the paired host (`POST /api/mobile/push-token`).
 *
 * Off by default: [BuildConfig.FCM_ENABLED] is false until the build has Firebase (google-services config,
 * firebase-messaging, a service that calls [register] from `onNewToken`, and a [PushTokenSource] bound to it).
 * No credential or Firebase config is part of this repository. While off, nothing leaves the phone.
 */
@Singleton
class PushRegistrar internal constructor(
    private val repository: PushRegistrationRepository,
    private val tokenSource: PushTokenSource,
    private val devicePrefs: DevicePrefs,
    private val hostRepository: HostConnectionRepository,
    private val isEnabled: () -> Boolean,
    private val currentZoneId: () -> ZoneId,
) {
    @Inject
    constructor(
        repository: PushRegistrationRepository,
        tokenSource: PushTokenSource,
        devicePrefs: DevicePrefs,
        hostRepository: HostConnectionRepository,
    ) : this(
        repository = repository,
        tokenSource = tokenSource,
        devicePrefs = devicePrefs,
        hostRepository = hostRepository,
        isEnabled = { BuildConfig.FCM_ENABLED },
        currentZoneId = ZoneId::systemDefault,
    )

    private val syncMutex = Mutex()
    private var lastSyncedKey: String? = null

    val enabled: Boolean get() = isEnabled()

    /** Registers the current token, if the build enables push and a token exists. Returns whether the host can send pushes. */
    suspend fun sync(): Result<Boolean>? {
        if (!enabled) return null
        return syncMutex.withLock {
            val token = tokenSource.currentToken()?.takeIf { it.isNotBlank() } ?: return@withLock null
            registerLocked(token)
        }
    }

    suspend fun register(token: String): Result<Boolean>? {
        if (!enabled) return null
        return syncMutex.withLock {
            registerLocked(token)
        }
    }

    suspend fun unregister(): Result<Unit>? {
        if (!enabled) return null
        return syncMutex.withLock {
            val result = repository.remove()
            val failure = result.exceptionOrNull()
            if (failure is CancellationException) throw failure
            if (result.isSuccess) {
                lastSyncedKey = null
            }
            result
        }
    }

    suspend fun clearSyncedState() {
        syncMutex.withLock {
            lastSyncedKey = null
        }
    }

    private suspend fun registerLocked(token: String): Result<Boolean>? {
        val host = hostRepository.activeProfile.value ?: run {
            lastSyncedKey = null
            return null
        }
        val hostPrefix = encodeParts(host.id, host.pairedAtEpochMs.toString())
        if (lastSyncedKey?.startsWith(hostPrefix) == false) {
            lastSyncedKey = null
        }
        val quietHours = devicePrefs.state.value.toPushQuietHours(currentZoneId())
        val syncKey = hostPrefix + encodeParts(
            token,
            quietHours.enabled.toString(),
            quietHours.start,
            quietHours.end,
            quietHours.timezone,
        )
        if (lastSyncedKey == syncKey) return null
        val result = repository.registerFcmToken(token = token, quietHours = quietHours)
        val failure = result.exceptionOrNull()
        if (failure is CancellationException) throw failure
        if (result.isSuccess) {
            lastSyncedKey = syncKey
        }
        return result
    }

    private fun encodeParts(vararg parts: String): String =
        parts.joinToString("") { "${it.length}:$it;" }
}

@Module
@InstallIn(SingletonComponent::class)
abstract class PushModule {
    @Binds
    @Singleton
    abstract fun bindPushTokenSource(impl: UnconfiguredPushTokenSource): PushTokenSource
}
