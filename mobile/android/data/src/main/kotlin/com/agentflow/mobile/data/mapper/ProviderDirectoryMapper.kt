package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.network.dto.ProviderDescriptorDto
import com.agentflow.mobile.core.network.dto.RunnerProviderDto
import kotlinx.collections.immutable.toImmutableList

internal fun mapProviderDirectory(
    descriptors: List<ProviderDescriptorDto>,
    runners: List<RunnerProviderDto> = emptyList(),
): ProviderDirectory =
    ProviderDirectory(
        descriptors.mapNotNull { descriptor ->
            val id = descriptor.id.trim().takeIf { it.isNotEmpty() } ?: return@mapNotNull null
            ProviderEntry(
                id = ProviderId(id),
                displayName = descriptor.displayName.trim().ifEmpty { id },
                aliases = descriptor.aliases.toImmutableList(),
                usesLogin = !descriptor.loginCommand.isNullOrBlank(),
                accountCapabilities = descriptor.capabilities.toDomain(),
                supportsReadOnly = descriptor.capabilities.readOnly,
                supportsCompact = runners.firstOrNull { it.id.equals(id, ignoreCase = true) }?.capabilities?.compact,
            )
        }.distinctBy { it.id.wire.lowercase() }.toImmutableList(),
    )
