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
            )
        }.distinctBy { it.id.wire.lowercase() }.toImmutableList(),
    )
