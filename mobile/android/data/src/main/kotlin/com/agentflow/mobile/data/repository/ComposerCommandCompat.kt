package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.ProviderDirectory

internal object ComposerCommandCompat {
    fun filterForProvider(
        items: List<ComposerDirectoryItem>,
        requestedProvider: String?,
        providerDirectory: ProviderDirectory = ProviderDirectory(),
    ): List<ComposerDirectoryItem> {
        val target = resolveCanonicalProvider(requestedProvider, providerDirectory) ?: return items
        return items.filter { item ->
            val owner = resolveCanonicalProvider(item.provider, providerDirectory)
            owner == null || owner == target
        }
    }

    fun resolveCanonicalProvider(
        rawProvider: String?,
        providerDirectory: ProviderDirectory = ProviderDirectory(),
    ): String? {
        val cleaned = ComposerDirectoryTarget.normalizeProviderId(rawProvider) ?: return null
        val mapped = providerDirectory.idOf(cleaned)?.wire
        return ComposerDirectoryTarget.normalizeProviderId(mapped) ?: cleaned
    }
}
