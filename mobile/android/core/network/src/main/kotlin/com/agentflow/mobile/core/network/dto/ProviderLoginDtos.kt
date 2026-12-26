package com.agentflow.mobile.core.network.dto

import com.agentflow.mobile.core.model.ProviderAccountCapabilities
import kotlinx.serialization.Serializable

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
