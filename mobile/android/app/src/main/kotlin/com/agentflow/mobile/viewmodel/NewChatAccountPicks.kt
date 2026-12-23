package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.AccountFailoverProvider
import com.agentflow.mobile.core.model.ProviderFailoverSlice
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.ui.screens.activeProjectSessions

internal class NewChatAccountPicks {
    private var count = 0L
    private val latest = mutableMapOf<AccountFailoverProvider, Long>()

    fun picked(provider: AccountFailoverProvider) {
        latest[provider] = ++count
    }

    fun hold(): (String?) -> AccountFailoverProvider? {
        val held = latest.toMap()
        return { wire -> AccountFailoverProvider.fromWire(wire)?.takeIf { latest[it] == held[it] } }
    }
}

internal fun newChatStartLabel(
    project: RegisteredProject?,
    selected: Map<AccountFailoverProvider, String>,
    slices: List<ProviderFailoverSlice>,
): String? {
    if (project == null || project.activeProjectSessions().any { it.role == "pm" }) return null
    val ai = project.defaultModel?.trim()?.takeIf { it.isNotEmpty() }
    val pick = newChatAccount(project.defaultProvider, selected)
    if (pick == null) {
        val provider = project.defaultProvider?.let { AccountFailoverProvider.fromWire(it)?.displayName ?: it }
        return ai ?: provider ?: "서버 기본 AI"
    }
    val provider = AccountFailoverProvider.fromWire(pick.provider)
    val account = slices.flatMap { it.allAccounts }.firstOrNull { it.provider == provider && it.id == pick.accountId }
    return listOfNotNull(ai, provider?.displayName, account?.displayLabel).joinToString(" · ")
}
