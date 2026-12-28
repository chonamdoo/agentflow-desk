package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.network.dto.ChatModelSelectionDto
import com.agentflow.mobile.core.network.dto.ChatModelsResponseDto
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive
import retrofit2.Response

internal fun ChatModelOption.toSelectionDto(): ChatModelSelectionDto {
    val cleanedEffort = effort?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
    val effortJson = when {
        cleanedEffort != null -> JsonPrimitive(cleanedEffort)
        clearEffort -> JsonNull
        else -> null
    }
    val cleanedTier = serviceTier?.trim()?.lowercase()?.takeIf { it.isNotEmpty() && it != "standard" }
    val tierJson = when {
        cleanedTier != null -> JsonPrimitive(cleanedTier)
        clearServiceTier -> JsonNull
        else -> null
    }
    return ChatModelSelectionDto(
        accountId = accountId,
        model = model,
        effort = effortJson,
        serviceTier = tierJson,
    )
}

internal fun Response<ChatModelsResponseDto>.chatModels(): List<ChatModelOption> {
    if (code() == 401) throw UnauthorizedSessionException()
    if (code() == 404) return emptyList()
    return body()?.models ?: throw IllegalStateException("모델 목록을 불러오지 못했습니다 (HTTP ${code()})")
}
