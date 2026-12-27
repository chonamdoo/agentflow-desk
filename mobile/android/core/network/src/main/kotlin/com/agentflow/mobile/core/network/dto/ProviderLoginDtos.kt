package com.agentflow.mobile.core.network.dto

import com.agentflow.mobile.core.model.ProviderAccountCapabilities
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

@Serializable
data class ProviderAccountCapabilitiesDto(
    val officialLogin: Boolean = false,
    val identityVerification: Boolean = false,
    val isolatedMultiProfile: Boolean = false,
    val individualLogout: Boolean = false,
    val concurrentMultiAccount: Boolean = false,
    val perAccountUsageSource: Boolean = false,
    val latestVersionCheck: Boolean = false,
    val optInAutoUpdate: Boolean = false,
    val readOnly: Boolean = false,
    val liveTodoStream: Boolean? = null,
    val liveSubagentStream: Boolean? = null,
) {
    fun toDomain(): ProviderAccountCapabilities = ProviderAccountCapabilities(
        officialLogin = officialLogin,
        identityVerification = identityVerification,
        isolatedMultiProfile = isolatedMultiProfile,
        individualLogout = individualLogout,
        concurrentMultiAccount = concurrentMultiAccount,
        perAccountUsageSource = perAccountUsageSource,
        latestVersionCheck = latestVersionCheck,
        optInAutoUpdate = optInAutoUpdate,
    )
}

@Serializable
data class LoginCommandRequestDto(
    val action: String,
    val requestId: String? = null,
    val attemptId: String? = null,
)

@Serializable
data class ProviderLoginSessionDto(
    val attemptId: String = "",
    val accountId: String = "",
    val state: String = "",
    val interaction: String = "",
    val verificationState: String = "",
    val deviceUserCode: String? = null,
    val authorizationUrl: String? = null,
    val message: String? = null,
)

@Serializable
data class AccountImpactProjectDto(val name: String = "")

@Serializable
data class AccountImpactBlockingWorkDto(val runningTurns: Int = 0, val pendingApprovals: Int = 0)

@Serializable
data class AccountImpactPreservedDto(val sessionCount: Int = 0)

@Serializable
data class AccountImpactCapabilitiesDto(
    val individualLogoutSupported: Boolean = false,
    val disconnectSupported: Boolean = false,
)

@Serializable
data class ProviderAccountImpactDto(
    val accountId: String = "",
    val affectedProjects: List<AccountImpactProjectDto> = emptyList(),
    val affectedScheduledJobs: List<JsonElement> = emptyList(),
    val affectedAutomations: List<JsonElement> = emptyList(),
    val blockingWork: AccountImpactBlockingWorkDto = AccountImpactBlockingWorkDto(),
    val preservedRecords: AccountImpactPreservedDto = AccountImpactPreservedDto(),
    val capabilities: AccountImpactCapabilitiesDto = AccountImpactCapabilitiesDto(),
)
