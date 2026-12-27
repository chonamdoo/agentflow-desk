package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget

internal object ComposerCommandCompat {
    fun filterForProvider(
        items: List<ComposerDirectoryItem>,
        requestedProvider: String?,
    ): List<ComposerDirectoryItem> {
        val target = ComposerDirectoryTarget.normalizeProviderId(requestedProvider) ?: return items
        return items.filter { item ->
            val owner = ComposerDirectoryTarget.normalizeProviderId(item.provider)
            owner == null || owner == target
        }
    }
}
