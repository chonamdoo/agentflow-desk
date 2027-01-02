package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.OmittedModelReasonSummary
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderDiscoveryFormatter
import com.agentflow.mobile.core.model.ProviderDiscoveryInfo
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.network.dto.OmittedModelReasonDto
import com.agentflow.mobile.core.network.dto.ProviderDescriptorDto
import com.agentflow.mobile.core.network.dto.RunnerCapabilitiesDto
import com.agentflow.mobile.core.network.dto.RunnerProviderDto
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList

internal fun mapOmittedModelReasons(
    raw: List<OmittedModelReasonDto>?,
): ImmutableList<OmittedModelReasonSummary> {
    if (raw.isNullOrEmpty()) return persistentListOf()
    return raw.mapNotNull { entry ->
        val reason = entry.reason.trim().takeIf { it.isNotEmpty() } ?: return@mapNotNull null
        if (entry.count <= 0) return@mapNotNull null
        OmittedModelReasonSummary(
            reason = reason,
            count = entry.count,
            samples = ProviderDiscoveryFormatter.sanitizeSamples(entry.samples).toImmutableList(),
        )
    }.toImmutableList()
}

internal fun mapProviderDiscoveryInfo(
    capabilities: RunnerCapabilitiesDto?,
): ProviderDiscoveryInfo? {
    if (capabilities == null) return null
    val status = capabilities.discoveryStatus?.trim()?.takeIf { it.isNotEmpty() }
    val error = capabilities.discoveryError?.trim()?.takeIf { it.isNotEmpty() }
    val failureKind = capabilities.discoveryFailureKind?.trim()?.takeIf { it.isNotEmpty() }
    val omittedCount = capabilities.omittedModelCount?.takeIf { it >= 0 }
    val omittedReasons = mapOmittedModelReasons(capabilities.omittedModelReasons)
    val fetchedAt = capabilities.fetchedAt?.trim()?.takeIf { it.isNotEmpty() }
    if (status == null &&
        error == null &&
        failureKind == null &&
        omittedCount == null &&
        omittedReasons.isEmpty() &&
        fetchedAt == null
    ) {
        return null
    }
    return ProviderDiscoveryInfo(
        status = status,
        error = error,
        failureKind = failureKind,
        omittedModelCount = omittedCount,
        omittedModelReasons = omittedReasons,
        fetchedAt = fetchedAt,
    )
}

internal fun mapProviderDirectory(
    descriptors: List<ProviderDescriptorDto>,
    runners: List<RunnerProviderDto> = emptyList(),
): ProviderDirectory =
    ProviderDirectory(
        descriptors.mapNotNull { descriptor ->
            val id = descriptor.id.trim().takeIf { it.isNotEmpty() } ?: return@mapNotNull null
            val runner = runners.firstOrNull { it.id.equals(id, ignoreCase = true) }?.capabilities
            ProviderEntry(
                id = ProviderId(id),
                displayName = descriptor.displayName.trim().ifEmpty { id },
                aliases = descriptor.aliases.toImmutableList(),
                usesLogin = !descriptor.loginCommand.isNullOrBlank(),
                accountCapabilities = descriptor.capabilities.toDomain(),
                supportsReadOnly = descriptor.capabilities.readOnly,
                supportsCompact = runner?.compact,
                liveTodoStream = runner?.liveTodoStream ?: descriptor.capabilities.liveTodoStream,
                liveSubagentStream = runner?.liveSubagentStream ?: descriptor.capabilities.liveSubagentStream,
                discovery = mapProviderDiscoveryInfo(runner),
            )
        }.distinctBy { it.id.wire.lowercase() }.toImmutableList(),
    )
