package com.agentflow.mobile

import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import kotlinx.collections.immutable.persistentListOf

internal val testProviders = ProviderDirectory(
    persistentListOf(
        ProviderEntry(ProviderId("claude"), "Claude", persistentListOf("claude-code")),
        ProviderEntry(ProviderId("codex"), "Codex"),
        ProviderEntry(ProviderId("agy"), "Antigravity", persistentListOf("antigravity")),
        ProviderEntry(ProviderId("aurora"), "오로라", persistentListOf("aurora-cli")),
        ProviderEntry(ProviderId("nova-local"), "노바 로컬", usesLogin = false),
    ),
)
