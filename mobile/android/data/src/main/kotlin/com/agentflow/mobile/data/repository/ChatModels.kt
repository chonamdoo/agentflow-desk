package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.network.dto.ChatModelSelectionDto
import com.agentflow.mobile.core.network.dto.ChatModelsResponseDto
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import retrofit2.Response

internal fun ChatModelOption.toSelectionDto() = ChatModelSelectionDto(
    accountId = accountId,
    model = model,
    effort = effort?.trim()?.lowercase()?.takeIf { it.isNotEmpty() },
)

internal fun Response<ChatModelsResponseDto>.chatModels(): List<ChatModelOption> {
    if (code() == 401) throw UnauthorizedSessionException()
    if (code() == 404) return emptyList()
    return body()?.models ?: throw IllegalStateException("모델 목록을 불러오지 못했습니다 (HTTP ${code()})")
}
