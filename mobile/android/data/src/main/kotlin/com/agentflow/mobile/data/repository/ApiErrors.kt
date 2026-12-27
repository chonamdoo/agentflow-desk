package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.dto.ApiErrorDetailDto
import com.agentflow.mobile.core.network.dto.ApiErrorEnvelopeDto
import kotlinx.serialization.json.Json

private val errorJson = Json { ignoreUnknownKeys = true }

/** Reads the host's `{ "error": { "code", "message" } }` envelope; null when the body is empty or not that shape. */
internal fun parseRawApiError(rawBody: String?): ApiErrorDetailDto? {
    if (rawBody.isNullOrBlank()) return null
    return runCatching { errorJson.decodeFromString<ApiErrorEnvelopeDto>(rawBody).error }.getOrNull()
}

internal fun parseApiError(rawBody: String?): ApiErrorDetailDto? {
    val detail = parseRawApiError(rawBody) ?: return null
    return detail.copy(message = serverErrorMessageKo(detail.code, detail.message))
}

internal fun mapInvalidDateTimeError(code: String?): String? =
    if (code.equals("invalid_datetime", ignoreCase = true)) "날짜 또는 시각이 올바르지 않습니다 ($code)" else null
