package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.longOrNull

@Immutable
data class TurnTiming(
    val turnId: String,
    val startedAtEpochMs: Long,
    val budgetMs: Long?,
)

object TurnTimingHarness {
    fun parse(raw: JsonElement?): TurnTiming? {
        val root = raw as? JsonObject ?: return null
        val turnId = (root["turnId"] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() } ?: return null
        val startedAt = (root["startedAtMs"] as? JsonPrimitive)?.longOrNull?.takeIf { it > 0L } ?: return null
        val budget = (root["budgetMs"] as? JsonPrimitive)?.longOrNull?.takeIf { it > 0L }
        return TurnTiming(turnId, startedAt, budget)
    }

    fun executionStartEpochMs(timing: TurnTiming?): Long? = timing?.takeIf { it.budgetMs != null }?.startedAtEpochMs

    fun labelKo(timing: TurnTiming?, nowMs: Long): String? {
        if (timing == null) return null
        val budget = timing.budgetMs ?: return "차례를 기다리는 중 · 아직 시작 전"
        val elapsed = (nowMs - timing.startedAtEpochMs).coerceAtLeast(0L)
        val remaining = (budget - elapsed).coerceAtLeast(0L)
        return "이번 답 ${spanKo(elapsed)} 경과 · 시간 한도까지 ${spanKo(remaining)} 남음"
    }

    private fun spanKo(ms: Long): String {
        val minutes = ms / 60_000L
        val hours = minutes / 60
        return if (hours > 0) "${hours}시간 ${minutes % 60}분" else "${minutes}분"
    }
}
