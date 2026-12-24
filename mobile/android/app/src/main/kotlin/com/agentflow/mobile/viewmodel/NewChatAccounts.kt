package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.domain.repository.NewChatAccount

internal fun newChatAccount(
    providers: ProviderDirectory,
    defaultProvider: String?,
    selected: Map<ProviderId, String>,
): NewChatAccount? {
    if (defaultProvider == null) {
        return selected.entries.singleOrNull()?.let { NewChatAccount(it.key.wire, it.value) }
    }
    val accountId = providers.idOf(defaultProvider)?.let(selected::get) ?: return null
    return NewChatAccount(defaultProvider, accountId)
}
