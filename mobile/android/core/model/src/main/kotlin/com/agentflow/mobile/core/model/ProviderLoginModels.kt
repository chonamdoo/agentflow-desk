package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

object ProviderLoginContract {
    const val SCHEMA = 1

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

object ProviderLoginMobileBoundary {
    const val CAN_START_CLI_LOGIN: Boolean = false
}
