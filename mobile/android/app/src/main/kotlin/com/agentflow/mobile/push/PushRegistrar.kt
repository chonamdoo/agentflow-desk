package com.agentflow.mobile.push

import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.domain.repository.PushRegistrationRepository
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Inject
import javax.inject.Singleton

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
class PushRegistrar @Inject constructor(
    private val repository: PushRegistrationRepository,
    private val tokenSource: PushTokenSource,
) {
    val enabled: Boolean get() = BuildConfig.FCM_ENABLED

    /** Registers the current token, if the build enables push and a token exists. Returns whether the host can send pushes. */
    suspend fun sync(): Result<Boolean>? {
        if (!enabled) return null
        val token = tokenSource.currentToken()?.takeIf { it.isNotBlank() } ?: return null
        return register(token)
    }

    suspend fun register(token: String): Result<Boolean>? {
        if (!enabled) return null
        return repository.registerFcmToken(token)
    }

    suspend fun unregister(): Result<Unit>? {
        if (!enabled) return null
        return repository.remove()
    }
}

@Module
@InstallIn(SingletonComponent::class)
abstract class PushModule {
    @Binds
    @Singleton
    abstract fun bindPushTokenSource(impl: UnconfiguredPushTokenSource): PushTokenSource
}
