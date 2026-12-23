package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.AccountFailoverProvider
import com.agentflow.mobile.domain.repository.NewChatAccount

internal fun newChatAccount(
    defaultProvider: String?,
    selected: Map<AccountFailoverProvider, String>,
): NewChatAccount? {
    if (defaultProvider == null) {
        return selected.entries.singleOrNull()?.let { NewChatAccount(it.key.wire, it.value) }
    }
    val accountId = AccountFailoverProvider.fromWire(defaultProvider)?.let(selected::get) ?: return null
    return NewChatAccount(defaultProvider, accountId)
}
