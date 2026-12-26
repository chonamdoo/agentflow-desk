package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

object ProviderLoginContract {
    const val SCHEMA = 1
    const val DEFAULT_TTL_SECS = 300L
    const val POLL_INTERVAL_MIN_MS = 1_000L
    const val POLL_INTERVAL_MAX_MS = 2_000L
    const val MAX_ID_LEN = 128

    const val ERROR_AUTO_SWITCH_FORBIDDEN = "account_auto_switch_forbidden"
    const val ERROR_RETRY_TRANSFER_FORBIDDEN = "account_switch_retry_transfer_forbidden"
    const val ERROR_NEW_SESSION_REQUIRED = "account_switch_new_session_required"
    const val ERROR_LOGIN_FORBIDDEN = "forbidden"

    const val MOBILE_LOGIN_NOTICE_TITLE = "컴퓨터(Mac/웹)에서 공식 CLI로 로그인해 주세요"
    const val MOBILE_LOGIN_NOTICE_BODY = "보안 경계상 휴대폰에서는 공식 CLI 로그인을 실행하거나 인증 URL·기기 코드를 표시하지 않습니다. 컴퓨터에서 로그인을 마친 뒤 상태를 새로 고치거나 허용된 경우 계정을 수동으로 골라 주세요."
}

@Immutable
data class ProviderAccountCapabilities(
    val officialLogin: Boolean = false,
    val identityVerification: Boolean = false,
    val isolatedMultiProfile: Boolean = false,
    val individualLogout: Boolean = false,
    val concurrentMultiAccount: Boolean = false,
    val perAccountUsageSource: Boolean = false,
    val latestVersionCheck: Boolean = false,
    val optInAutoUpdate: Boolean = false,
) {
    val supportsMultiAccount: Boolean
        get() = officialLogin && identityVerification && isolatedMultiProfile

    val supportsConcurrentMultiAccount: Boolean
        get() = supportsMultiAccount && concurrentMultiAccount

    val supportsIndividualLogout: Boolean
        get() = isolatedMultiProfile && individualLogout

    companion object {
        val DEFAULT_DISABLED = ProviderAccountCapabilities()
    }
}

enum class ProviderAccountIsolationStatus(val wire: String) {
    ISOLATED_VERIFIED("isolated_verified"),
    HOST_SHARED("host_shared"),
    UNSUPPORTED("unsupported"),
    UNVERIFIED("unverified"),
    UNKNOWN("unknown"),
    ;

    companion object {
        fun fromWire(raw: String?): ProviderAccountIsolationStatus =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() } ?: UNKNOWN
    }
}

enum class ProviderLoginVerificationState(val wire: String) {
    UNSUPPORTED("unsupported"),
    UNVERIFIED("unverified"),
    NEEDS_LOGIN("needs_login"),
    VERIFIED("verified"),
    UNKNOWN("unknown"),
    ;

    companion object {
        fun fromWire(raw: String?): ProviderLoginVerificationState =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() } ?: UNKNOWN
    }
}

enum class ProviderLoginAttemptState(val wire: String) {
    STARTING("starting"),
    AWAITING_USER("awaiting_user"),
    VERIFYING("verifying"),
    SUCCEEDED("succeeded"),
    FAILED("failed"),
    CANCELLED("cancelled"),
    EXPIRED("expired"),
    UNKNOWN("unknown"),
    ;

    val isTerminal: Boolean
        get() = this == SUCCEEDED || this == FAILED || this == CANCELLED || this == EXPIRED

    fun canTransitionTo(next: ProviderLoginAttemptState): Boolean = when (this) {
        STARTING -> next in setOf(AWAITING_USER, VERIFYING, FAILED, CANCELLED, EXPIRED)
        AWAITING_USER -> next in setOf(VERIFYING, FAILED, CANCELLED, EXPIRED)
        VERIFYING -> next in setOf(SUCCEEDED, FAILED, CANCELLED, EXPIRED)
        SUCCEEDED, FAILED, CANCELLED, EXPIRED, UNKNOWN -> false
    }

    companion object {
        fun fromWire(raw: String?): ProviderLoginAttemptState =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() } ?: UNKNOWN
    }
}

enum class ProviderLoginInteraction(val wire: String) {
    HOST_BROWSER("host_browser"),
    HOST_TERMINAL("host_terminal"),
    DEVICE_CODE("device_code"),
    COPY_COMMAND("copy_command"),
    UNKNOWN("unknown"),
    ;

    companion object {
        fun fromWire(raw: String?): ProviderLoginInteraction =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() } ?: UNKNOWN
    }
}

@Immutable
data class ProviderLoginSession(
    val attemptId: String,
    val accountId: String,
    val state: ProviderLoginAttemptState,
    val interaction: ProviderLoginInteraction,
    val expiresAt: String,
    val verificationState: ProviderLoginVerificationState,
    val requestId: String? = null,
    val authGeneration: Long? = null,
    val reasonCode: String? = null,
    val message: String? = null,
    val deduplicated: Boolean? = null,
    val recheckRequired: Boolean? = null,
) {
    fun matchesAuthGeneration(currentGeneration: Long): Boolean =
        authGeneration != null && authGeneration == currentGeneration

    fun hasValidVerificationPair(): Boolean =
        state != ProviderLoginAttemptState.SUCCEEDED ||
            verificationState == ProviderLoginVerificationState.VERIFIED
}

object ProviderLoginMobileBoundary {
    const val CAN_START_CLI_LOGIN: Boolean = false
    const val MIRROR_AUTH_URL_OR_CODE: Boolean = false
}
