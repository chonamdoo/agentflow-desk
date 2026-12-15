package com.agentflow.mobile.biometric

import androidx.biometric.BiometricPrompt
import javax.inject.Inject
import javax.inject.Singleton

internal interface BiometricPromptChannel {
    fun authenticate(
        title: String,
        subtitle: String,
        cryptoObject: BiometricPrompt.CryptoObject? = null,
    )

    fun cancelAuthentication()
}

internal interface BiometricPromptChannelFactory {
    fun isStrongAvailable(): Boolean

    fun postToMain(action: () -> Unit)

    fun createChannel(
        onSucceeded: (BiometricPrompt.AuthenticationResult?) -> Unit,
        onError: (Int, CharSequence) -> Unit,
    ): BiometricPromptChannel
}

@Singleton
class ActivityBiometricCoordinator @Inject constructor() {

    private data class PendingDeepLinkAuth(
        val deliveryId: String,
        val authGeneration: Long,
        val title: String,
        val subtitle: String,
    )

    private sealed interface ActiveAttempt {
        val attemptToken: Long
        var boundChannelId: Long

        data class DeepLink(
            override val attemptToken: Long,
            override var boundChannelId: Long,
            val deliveryId: String,
            val authGeneration: Long,
        ) : ActiveAttempt

        data class ShellAction(
            override val attemptToken: Long,
            override var boundChannelId: Long,
            val onResult: (Boolean) -> Unit,
        ) : ActiveAttempt

        data class HardwareSign(
            override val attemptToken: Long,
            override var boundChannelId: Long,
            val onResult: (Result<BiometricPrompt.AuthenticationResult?>) -> Unit,
        ) : ActiveAttempt
    }

    private data class StartDeepLinkAction(
        val factory: BiometricPromptChannelFactory,
        val channel: BiometricPromptChannel,
        val request: PendingDeepLinkAuth,
    )

    private val stateLock = Any()

    private var attachedHostToken: Any? = null
    private var channelFactory: BiometricPromptChannelFactory? = null
    private var activeChannel: BiometricPromptChannel? = null
    private var activeChannelId: Long = 0L
    private var nextChannelId: Long = 0L
    private var awaitingRotationRebind: Boolean = false
    private var deepLinkResultSink: ((Boolean, Boolean, String, Long) -> Unit)? = null

    private var nextAttemptToken: Long = 0L
    private var activeAttempt: ActiveAttempt? = null
    private var cancelingAttemptToken: Long? = null
    private var cancelDispatchedChannelId: Long = 0L
    private var pendingDeepLink: PendingDeepLinkAuth? = null

    internal fun attachHost(
        hostToken: Any,
        channelFactory: BiometricPromptChannelFactory,
        onDeepLinkResult: (succeeded: Boolean, biometricAvailable: Boolean, deliveryId: String, authGeneration: Long) -> Unit,
    ) {
        val channelId: Long
        var supersededChannel: BiometricPromptChannel? = null
        var supersededAttempt: ActiveAttempt? = null
        synchronized(stateLock) {
            channelId = ++nextChannelId
            if (awaitingRotationRebind) {
                activeAttempt?.boundChannelId = channelId
                awaitingRotationRebind = false
            } else if (attachedHostToken != null || activeAttempt != null || activeChannel != null) {
                supersededChannel = activeChannel
                supersededAttempt = activeAttempt
                activeChannel = null
                activeAttempt = null
                cancelingAttemptToken = null
                cancelDispatchedChannelId = 0L
                pendingDeepLink = null
            }
            attachedHostToken = hostToken
            this.channelFactory = channelFactory
            deepLinkResultSink = onDeepLinkResult
            activeChannelId = channelId
        }
        val createdChannel = channelFactory.createChannel(
            onSucceeded = { result ->
                handleTerminalResult(sourceChannelId = channelId, succeeded = true, authResult = result)
            },
            onError = { _, _ ->
                handleTerminalResult(sourceChannelId = channelId, succeeded = false, authResult = null)
            },
        )
        var channelToCancelOnRebind: BiometricPromptChannel? = null
        val pendingAction: StartDeepLinkAction? = synchronized(stateLock) {
            if (activeChannelId == channelId) {
                activeChannel = createdChannel
                val current = activeAttempt
                if (current != null &&
                    cancelingAttemptToken == current.attemptToken &&
                    cancelDispatchedChannelId != channelId
                ) {
                    cancelDispatchedChannelId = channelId
                    channelToCancelOnRebind = createdChannel
                    null
                } else {
                    popPendingDeepLinkLocked()
                }
            } else {
                null
            }
        }
        if (supersededAttempt != null) {
            runCatching { supersededChannel?.cancelAuthentication() }
            failClosedDetached(supersededAttempt!!)
        }
        if (channelToCancelOnRebind != null) {
            runCatching { channelToCancelOnRebind!!.cancelAuthentication() }
        } else if (pendingAction != null) {
            executeStartDeepLink(pendingAction)
        }
    }

    internal fun detachHost(hostToken: Any, changingConfigurations: Boolean) {
        var detachedChannel: BiometricPromptChannel? = null
        var detachedAttempt: ActiveAttempt? = null
        synchronized(stateLock) {
            if (attachedHostToken !== hostToken) return
            detachedChannel = activeChannel
            attachedHostToken = null
            channelFactory = null
            activeChannel = null
            activeChannelId = 0L
            deepLinkResultSink = null
            if (changingConfigurations) {
                awaitingRotationRebind = activeAttempt != null
                return
            }
            awaitingRotationRebind = false
            pendingDeepLink = null
            detachedAttempt = activeAttempt
            activeAttempt = null
            cancelingAttemptToken = null
            cancelDispatchedChannelId = 0L
        }
        if (detachedAttempt != null) {
            runCatching { detachedChannel?.cancelAuthentication() }
            failClosedDetached(detachedAttempt!!)
        }
    }

    internal fun hasAttachedHost(): Boolean = synchronized(stateLock) {
        attachedHostToken != null && activeChannel != null
    }

    internal fun isStrongAvailable(): Boolean {
        val factory = synchronized(stateLock) { channelFactory }
        return factory?.isStrongAvailable() == true
    }

    internal fun onHostBackgrounded() {
        val channelToCancel: BiometricPromptChannel? = synchronized(stateLock) {
            pendingDeepLink = null
            val current = activeAttempt as? ActiveAttempt.DeepLink ?: return
            markCancelingLocked(current)
        }
        if (channelToCancel != null) {
            runCatching { channelToCancel.cancelAuthentication() }
        }
    }

    internal fun clearDeepLinkAuth() {
        val channelToCancel: BiometricPromptChannel? = synchronized(stateLock) {
            pendingDeepLink = null
            val current = activeAttempt as? ActiveAttempt.DeepLink ?: return
            markCancelingLocked(current)
        }
        if (channelToCancel != null) {
            runCatching { channelToCancel.cancelAuthentication() }
        }
    }

    internal fun requestDeepLinkAuth(
        deliveryId: String,
        authGeneration: Long,
        title: String,
        subtitle: String,
    ) {
        var channelToCancel: BiometricPromptChannel? = null
        var startAction: StartDeepLinkAction? = null
        synchronized(stateLock) {
            val factory = channelFactory
            val channel = activeChannel
            if (factory == null || channel == null || (activeAttempt == null && pendingDeepLink != null)) {
                pendingDeepLink = PendingDeepLinkAuth(deliveryId, authGeneration, title, subtitle)
                return
            }
            val current = activeAttempt
            if (current is ActiveAttempt.DeepLink &&
                current.deliveryId == deliveryId &&
                current.authGeneration == authGeneration &&
                cancelingAttemptToken != current.attemptToken
            ) {
                pendingDeepLink = null
                return
            }
            if (current != null) {
                pendingDeepLink = PendingDeepLinkAuth(deliveryId, authGeneration, title, subtitle)
                channelToCancel = markCancelingLocked(current)
            } else {
                startAction = StartDeepLinkAction(
                    factory = factory,
                    channel = channel,
                    request = PendingDeepLinkAuth(deliveryId, authGeneration, title, subtitle),
                )
            }
        }
        if (channelToCancel != null) {
            runCatching { channelToCancel!!.cancelAuthentication() }
        } else if (startAction != null) {
            executeStartDeepLink(startAction!!)
        }
    }

    internal fun requestShellAuth(
        title: String,
        subtitle: String,
        onResult: (Boolean) -> Unit,
    ) {
        val factorySnapshot = synchronized(stateLock) { channelFactory }
        if (factorySnapshot == null || !factorySnapshot.isStrongAvailable()) {
            onResult(false)
            return
        }
        var channel: BiometricPromptChannel? = null
        var token: Long = 0L
        val rejected = synchronized(stateLock) {
            val currentChannel = activeChannel
            if (channelFactory !== factorySnapshot || currentChannel == null ||
                activeAttempt != null || pendingDeepLink != null
            ) {
                true
            } else {
                token = ++nextAttemptToken
                activeAttempt = ActiveAttempt.ShellAction(
                    attemptToken = token,
                    boundChannelId = activeChannelId,
                    onResult = onResult,
                )
                cancelingAttemptToken = null
                cancelDispatchedChannelId = 0L
                channel = currentChannel
                false
            }
        }
        if (rejected) {
            onResult(false)
            return
        }
        val activeCh = channel ?: return
        val started = runCatching {
            activeCh.authenticate(title = title, subtitle = subtitle, cryptoObject = null)
        }
        if (started.isFailure) {
            val shouldFail = synchronized(stateLock) {
                if (activeAttempt?.attemptToken == token) {
                    activeAttempt = null
                    cancelingAttemptToken = null
                    cancelDispatchedChannelId = 0L
                    true
                } else {
                    false
                }
            }
            if (shouldFail) {
                onResult(false)
            }
        }
    }

    internal fun requestHardwareSign(
        title: String,
        subtitle: String,
        cryptoObject: BiometricPrompt.CryptoObject,
        onResult: (Result<BiometricPrompt.AuthenticationResult?>) -> Unit,
    ): Long? {
        val factorySnapshot = synchronized(stateLock) { channelFactory }
        if (factorySnapshot == null || !factorySnapshot.isStrongAvailable()) {
            onResult(Result.failure(IllegalStateException("이 기기에 지문이 등록돼 있지 않습니다")))
            return null
        }
        var channel: BiometricPromptChannel? = null
        var token: Long = 0L
        val failureMessage: String? = synchronized(stateLock) {
            val currentChannel = activeChannel
            when {
                channelFactory !== factorySnapshot || currentChannel == null ->
                    "이 기기에 지문이 등록돼 있지 않습니다"
                activeAttempt != null || pendingDeepLink != null ->
                    "다른 지문 인증이 진행 중입니다"
                else -> {
                    token = ++nextAttemptToken
                    activeAttempt = ActiveAttempt.HardwareSign(
                        attemptToken = token,
                        boundChannelId = activeChannelId,
                        onResult = onResult,
                    )
                    cancelingAttemptToken = null
                    cancelDispatchedChannelId = 0L
                    channel = currentChannel
                    null
                }
            }
        }
        if (failureMessage != null) {
            onResult(Result.failure(IllegalStateException(failureMessage)))
            return null
        }
        val activeCh = channel ?: return null
        val started = runCatching {
            activeCh.authenticate(title = title, subtitle = subtitle, cryptoObject = cryptoObject)
        }
        if (started.isFailure) {
            val shouldFail = synchronized(stateLock) {
                if (activeAttempt?.attemptToken == token) {
                    activeAttempt = null
                    cancelingAttemptToken = null
                    cancelDispatchedChannelId = 0L
                    true
                } else {
                    false
                }
            }
            if (shouldFail) {
                onResult(Result.failure(IllegalStateException("지문 인증을 시작하지 못했습니다")))
            }
            return null
        }
        return token
    }

    internal fun cancelAttemptByToken(attemptToken: Long) {
        val factoryToPost: BiometricPromptChannelFactory? = synchronized(stateLock) {
            val current = activeAttempt ?: return
            if (current.attemptToken != attemptToken) return
            cancelingAttemptToken = attemptToken
            if (activeChannelId != 0L && cancelDispatchedChannelId == activeChannelId) return
            channelFactory
        }
        factoryToPost?.postToMain {
            val channelToCancel: BiometricPromptChannel? = synchronized(stateLock) {
                val current = activeAttempt
                if (current != null &&
                    current.attemptToken == attemptToken &&
                    cancelingAttemptToken == attemptToken &&
                    activeChannel != null &&
                    activeChannelId != 0L &&
                    cancelDispatchedChannelId != activeChannelId
                ) {
                    cancelDispatchedChannelId = activeChannelId
                    activeChannel
                } else {
                    null
                }
            }
            if (channelToCancel != null) {
                runCatching { channelToCancel.cancelAuthentication() }
            }
        }
    }

    internal fun activeDeepLinkGenerationForTest(): Pair<String, Long>? = synchronized(stateLock) {
        val dl = activeAttempt as? ActiveAttempt.DeepLink ?: return null
        dl.deliveryId to dl.authGeneration
    }

    private fun markCancelingLocked(current: ActiveAttempt): BiometricPromptChannel? {
        cancelingAttemptToken = current.attemptToken
        val ch = activeChannel ?: return null
        if (activeChannelId == 0L || cancelDispatchedChannelId == activeChannelId) return null
        cancelDispatchedChannelId = activeChannelId
        return ch
    }

    private fun popPendingDeepLinkLocked(): StartDeepLinkAction? {
        if (activeAttempt != null) return null
        val next = pendingDeepLink ?: return null
        val factory = channelFactory ?: return null
        val channel = activeChannel ?: return null
        pendingDeepLink = null
        return StartDeepLinkAction(factory = factory, channel = channel, request = next)
    }

    private fun handleTerminalResult(
        sourceChannelId: Long,
        succeeded: Boolean,
        authResult: BiometricPrompt.AuthenticationResult?,
    ) {
        val current: ActiveAttempt
        val wasCanceled: Boolean
        val sink: ((Boolean, Boolean, String, Long) -> Unit)?
        val pendingFactory: BiometricPromptChannelFactory?
        synchronized(stateLock) {
            if (sourceChannelId != activeChannelId) return
            val active = activeAttempt ?: return
            if (active.boundChannelId != sourceChannelId) return
            current = active
            wasCanceled = cancelingAttemptToken == active.attemptToken
            sink = deepLinkResultSink
            activeAttempt = null
            cancelingAttemptToken = null
            cancelDispatchedChannelId = 0L
            pendingFactory = channelFactory.takeIf { pendingDeepLink != null }
        }
        val effectiveSuccess = succeeded && !wasCanceled

        when (current) {
            is ActiveAttempt.DeepLink -> {
                sink?.invoke(
                    effectiveSuccess,
                    true,
                    current.deliveryId,
                    current.authGeneration,
                )
            }
            is ActiveAttempt.ShellAction -> {
                current.onResult(effectiveSuccess)
            }
            is ActiveAttempt.HardwareSign -> {
                if (effectiveSuccess) {
                    current.onResult(Result.success(authResult))
                } else {
                    current.onResult(Result.failure(IllegalStateException("지문 인증을 마치지 못했습니다")))
                }
            }
        }

        pendingFactory?.postToMain {
            val nextAction = synchronized(stateLock) {
                if (activeChannelId != sourceChannelId) return@postToMain
                popPendingDeepLinkLocked()
            }
            if (nextAction != null) executeStartDeepLink(nextAction)
        }
    }

    private fun executeStartDeepLink(action: StartDeepLinkAction) {
        if (!action.factory.isStrongAvailable()) {
            val sink = synchronized(stateLock) { deepLinkResultSink }
            sink?.invoke(false, false, action.request.deliveryId, action.request.authGeneration)
            return
        }
        val token: Long
        synchronized(stateLock) {
            if (activeAttempt != null || activeChannel !== action.channel) {
                pendingDeepLink = action.request
                return
            }
            token = ++nextAttemptToken
            activeAttempt = ActiveAttempt.DeepLink(
                attemptToken = token,
                boundChannelId = activeChannelId,
                deliveryId = action.request.deliveryId,
                authGeneration = action.request.authGeneration,
            )
            cancelingAttemptToken = null
            cancelDispatchedChannelId = 0L
        }
        val started = runCatching {
            action.channel.authenticate(
                title = action.request.title,
                subtitle = action.request.subtitle,
                cryptoObject = null,
            )
        }
        if (started.isFailure) {
            val sink: ((Boolean, Boolean, String, Long) -> Unit)? = synchronized(stateLock) {
                if (activeAttempt?.attemptToken == token) {
                    activeAttempt = null
                    cancelingAttemptToken = null
                    cancelDispatchedChannelId = 0L
                    deepLinkResultSink
                } else {
                    null
                }
            }
            sink?.invoke(false, true, action.request.deliveryId, action.request.authGeneration)
        }
    }

    private fun failClosedDetached(attempt: ActiveAttempt) {
        when (attempt) {
            is ActiveAttempt.DeepLink -> Unit
            is ActiveAttempt.ShellAction -> attempt.onResult(false)
            is ActiveAttempt.HardwareSign -> attempt.onResult(
                Result.failure(IllegalStateException("화면이 닫혀 지문 인증이 취소되었습니다")),
            )
        }
    }
}
