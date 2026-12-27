package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import java.net.URI

object AccountManagementAccess {
    fun allows(scope: String?, hostAllows: Boolean): Boolean =
        hostAllows && MobileScope.fromWire(scope) == MobileScope.MOBILE_STANDARD

    fun openableAuthorizationUrl(raw: String?): String? {
        val candidate = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val uri = runCatching { URI(candidate) }.getOrNull() ?: return null
        val secure = uri.scheme.equals("https", ignoreCase = true)
        return candidate.takeIf { secure && !uri.host.isNullOrEmpty() && uri.userInfo == null }
    }
}

enum class LoginAttemptState {
    STARTING,
    AWAITING_USER,
    VERIFYING,
    SUCCEEDED,
    FAILED,
    CANCELLED,
    EXPIRED,
    UNKNOWN,
    ;

    val isTerminal: Boolean
        get() = this == SUCCEEDED || this == FAILED || this == CANCELLED || this == EXPIRED
}

enum class LoginInteraction { HOST_BROWSER, HOST_TERMINAL, DEVICE_CODE, COPY_COMMAND, UNKNOWN }

@Immutable
data class ProviderLoginAttempt(
    val attemptId: String,
    val accountId: String,
    val state: LoginAttemptState,
    val interaction: LoginInteraction = LoginInteraction.UNKNOWN,
    val verified: Boolean = false,
    val deviceUserCode: String? = null,
    val authorizationUrl: String? = null,
    val message: String? = null,
)

@Immutable
data class AccountImpact(
    val projectNames: ImmutableList<String> = persistentListOf(),
    val scheduledJobCount: Int = 0,
    val automationCount: Int = 0,
    val runningTurns: Int = 0,
    val pendingApprovals: Int = 0,
    val sessionCount: Int = 0,
    val individualLogoutSupported: Boolean = false,
    val disconnectSupported: Boolean = false,
) {
    val isBlocked: Boolean get() = runningTurns > 0 || pendingApprovals > 0
}
