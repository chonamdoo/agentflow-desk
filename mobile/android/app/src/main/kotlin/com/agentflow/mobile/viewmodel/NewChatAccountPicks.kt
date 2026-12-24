package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderFailoverSlice
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.ui.screens.activeProjectSessions

internal class NewChatAccountPicks {
    private var count = 0L
    private val latest = mutableMapOf<ProviderId, Long>()

    fun picked(provider: ProviderId) {
        latest[provider] = ++count
    }

    fun hold(providers: ProviderDirectory): (String?) -> ProviderId? {
        val held = latest.toMap()
        return { wire -> providers.idOf(wire)?.takeIf { latest[it] == held[it] } }
    }
}

internal fun newChatStartLabel(
    providers: ProviderDirectory,
    project: RegisteredProject?,
    selected: Map<ProviderId, String>,
    slices: List<ProviderFailoverSlice>,
): String? {
    if (project == null || project.activeProjectSessions().any { it.role == "pm" }) return null
    return newConversationStartLabel(providers, project.defaultProvider, selected, slices)
}

internal fun newConversationStartLabel(
    providers: ProviderDirectory,
    defaultProvider: String?,
    selected: Map<ProviderId, String>,
    slices: List<ProviderFailoverSlice>,
): String {
    val pick = newChatAccount(providers, defaultProvider, selected)
    val picked = pick?.let { providers.idOf(it.provider) }
    if (pick != null && picked != null) {
        val account = slices.flatMap { it.allAccounts }.firstOrNull { it.provider == picked && it.id == pick.accountId }
        return "시작 AI: ${providers.nameOf(picked)} · ${account?.displayLabel ?: "고른 계정"}"
    }
    val wire = defaultProvider?.takeIf { it.isNotEmpty() } ?: return "시작 AI: 컴퓨터에 정한 기본 AI"
    return "시작 AI: ${providers.nameOf(wire)} · 기본 계정"
}
