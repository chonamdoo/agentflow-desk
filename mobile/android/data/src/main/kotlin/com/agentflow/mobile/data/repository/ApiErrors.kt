package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.dto.ApiErrorDetailDto
import com.agentflow.mobile.core.network.dto.ApiErrorEnvelopeDto
import kotlinx.serialization.json.Json

private val errorJson = Json { ignoreUnknownKeys = true }

/** Reads the host's `{ "error": { "code", "message" } }` envelope; null when the body is empty or not that shape. */
internal fun parseApiError(rawBody: String?): ApiErrorDetailDto? {
    if (rawBody.isNullOrBlank()) return null
    return runCatching { errorJson.decodeFromString<ApiErrorEnvelopeDto>(rawBody).error }.getOrNull()
}
