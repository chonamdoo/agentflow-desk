package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import java.time.Instant

private fun JsonObject.text(key: String): String? =
    (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }

private fun JsonObject.number(key: String): Int? = (this[key] as? JsonPrimitive)?.intOrNull

private fun JsonObject.flag(key: String): Boolean = (this[key] as? JsonPrimitive)?.booleanOrNull == true

private fun JsonObject.objects(key: String): List<JsonObject> =
    (this[key] as? JsonArray).orEmpty().filterIsInstance<JsonObject>()

private fun epochMs(raw: String?): Long? = raw?.let { runCatching { Instant.parse(it).toEpochMilli() }.getOrNull() }
    ?: raw?.let { runCatching { java.time.OffsetDateTime.parse(it).toInstant().toEpochMilli() }.getOrNull() }

fun autonomyLabelKo(raw: String?): String? = when (raw?.trim()?.lowercase()) {
    null, "" -> null
    "read_only", "readonly", "read-only" -> "읽기 전용"
    "supervised" -> "승인 후 수정"
    "auto" -> "자동 수정"
    "full" -> "전체 허용"
    else -> "확인 안 된 권한"
}

@Immutable
data class SessionLimitState(
    val scheduled: Boolean,
    val resumeAtEpochMs: Long? = null,
    val reason: String? = null,
    val resetsAtEpochMs: Long? = null,
)

object SessionLimitParser {
    fun parse(limitResume: JsonElement?, lastTurnError: JsonElement?): SessionLimitState? {
        val resume = limitResume as? JsonObject
        val resetsAt = epochMs((lastTurnError as? JsonObject)?.text("resetsAt"))
        if (resume == null) {
            return resetsAt?.let { SessionLimitState(scheduled = false, resetsAtEpochMs = it) }
        }
        val scheduled = resume.text("state") == "scheduled"
        return SessionLimitState(
            scheduled = scheduled,
            resumeAtEpochMs = if (scheduled) epochMs(resume.text("resumeAt")) else null,
            reason = if (scheduled) null else resume.text("reason") ?: "unknown",
            resetsAtEpochMs = resetsAt,
        )
    }

    fun notScheduledReasonKo(reason: String): String = when (reason) {
        "setting_off" -> "자동 이어 하기가 꺼져 있어요."
        "reset_unknown" -> "언제 풀리는지 몰라서 이어 하지 않아요."
        "attempts_exhausted" -> "연속으로 한도에 닿아 이어 하지 않아요."
        "stopped" -> "대화가 멈추거나 보관돼서 이어 하지 않아요."
        "expired" -> "보낼 시각이 너무 지나 이어 하지 않아요."
        "account_changed" -> "계정이나 로그인, 모델이 바뀌어 이어 하지 않아요."
        "policy_denied" -> "지금 권한이나 설정으로는 이어 할 수 없어요."
        else -> "저절로 이어 하지 않아요."
    }
}

@Immutable
data class DiffRiskBriefing(
    val riskTier: String,
    val hardestToUndoPaths: ImmutableList<String> = persistentListOf(),
    val hardestToUndoTotal: Int = 0,
    val diffIncomplete: Boolean = false,
    val verifiedCount: Int = 0,
    val failedCount: Int = 0,
    val unverifiedCount: Int = 0,
    val verifiedTruncated: Boolean = false,
    val unverifiedTruncated: Boolean = false,
) {
    val riskLabelKo: String
        get() = when (riskTier) {
            "low" -> "위험 낮음"
            "standard" -> "위험 보통"
            "human_required" -> "사람 확인 필요"
            else -> "위험 등급 미확인"
        }

    companion object {
        fun parse(raw: JsonElement?): DiffRiskBriefing? {
            val root = raw as? JsonObject ?: return null
            if (root.number("schema") != 1) return null
            val paths = root.objects("hardestToUndoPaths").mapNotNull { it.text("path") }
            val (failed, unknown) = root.objects("unverifiedScope")
                .partition { it.text("status") == "failed" && it.text("reason") != "superseded_by_retry" }
            return DiffRiskBriefing(
                riskTier = root.text("riskTier") ?: "unknown",
                hardestToUndoPaths = paths.toImmutableList(),
                hardestToUndoTotal = maxOf(root.number("hardestToUndoTotalCount") ?: 0, paths.size),
                diffIncomplete = root.flag("diffIncomplete"),
                verifiedCount = root.objects("verifiedScope").size,
                failedCount = failed.size,
                unverifiedCount = unknown.size,
                verifiedTruncated = root.flag("verifiedTruncated"),
                unverifiedTruncated = root.flag("unverifiedTruncated"),
            )
        }
    }
}

@Immutable
data class WorktreeConflictNotice(
    val otherSessionId: String,
    val otherTitle: String,
    val sameWorktree: Boolean,
    val paths: ImmutableList<String>,
    val totalPaths: Int,
)
