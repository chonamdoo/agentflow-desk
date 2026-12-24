package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.dto.ProviderDescriptorDto

internal val testProviderDescriptors = listOf(
    ProviderDescriptorDto("claude", "Claude", listOf("claude-code"), "claude auth login"),
    ProviderDescriptorDto("codex", "Codex", emptyList(), "codex login"),
    ProviderDescriptorDto("agy", "Antigravity", listOf("antigravity"), "agy acp --login"),
)

internal val newProviderDescriptors = testProviderDescriptors + listOf(
    ProviderDescriptorDto("aurora", "오로라", listOf("aurora-cli"), "aurora login"),
    ProviderDescriptorDto("nova-local", "노바 로컬", emptyList(), null),
)
