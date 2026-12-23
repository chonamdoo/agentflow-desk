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
    return newConversationStartLabel(project.defaultProvider, selected, slices)
}

internal fun newConversationStartLabel(
    defaultProvider: String?,
    selected: Map<AccountFailoverProvider, String>,
    slices: List<ProviderFailoverSlice>,
): String {
    val pick = newChatAccount(defaultProvider, selected)
    val picked = pick?.let { AccountFailoverProvider.fromWire(it.provider) }
    if (pick != null && picked != null) {
        val account = slices.flatMap { it.allAccounts }.firstOrNull { it.provider == picked && it.id == pick.accountId }
        return "시작 AI: ${picked.displayName} · ${account?.displayLabel ?: "고른 계정"}"
    }
    val wire = defaultProvider?.takeIf { it.isNotEmpty() } ?: return "시작 AI: 컴퓨터에 정한 기본 AI"
    return "시작 AI: ${AccountFailoverProvider.fromWire(wire)?.displayName ?: wire} · 기본 계정"
}
