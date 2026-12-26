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
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull

enum class TodoOuterTurnState(val labelKo: String) {
    ACTIVE(""),
    COMPLETED("턴 종료"),
    INTERRUPTED("턴 중단"),
}

@Immutable
data class ActiveTodoEntry(
    val entryId: String,
    val text: String,
    val status: ReportedTodoStatus,
    val nativeId: String? = null,
    val position: Int = 0,
    val entryRevision: Long = 1L,
    val source: String = "unknown",
    val supersedesId: String? = null,
)

@Immutable
data class ActiveTodoPlan(
    val planId: String,
    val rootThreadId: String,
    val generation: Long,
    val planRevision: Long,
    val active: Boolean,
    val source: String,
    val turnId: String,
    val lastSeq: Long,
    val entries: ImmutableList<ActiveTodoEntry> = persistentListOf(),
    val rawEntriesEmpty: Boolean = entries.isEmpty(),
) {
    val isExplicitClear: Boolean
        get() = rawEntriesEmpty && entries.isEmpty()

    val completedCount: Int
        get() = entries.count { it.status == ReportedTodoStatus.COMPLETED }

    val activeCount: Int
        get() = entries.count { it.status != ReportedTodoStatus.CANCELLED }
}

object ActiveTodoPlanParser {
    fun parse(element: JsonElement?): ActiveTodoPlan? {
        val obj = element as? JsonObject ?: return null
        val planId = obj.str("planId")?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val rootThreadId = obj.str("rootThreadId")?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val generation = obj.long("generation") ?: return null
        val planRevision = obj.long("planRevision") ?: return null
        val active = obj.bool("active") ?: return null
        val source = obj.str("source")?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val turnId = obj.str("turnId")?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val lastSeq = obj.long("lastSeq") ?: return null
        val rawEntries = obj["entries"] as? JsonArray ?: return null
        val seenIds = mutableSetOf<String>()
        val entries = buildList {
            for (raw in rawEntries) {
                val entry = raw as? JsonObject ?: continue
                val entryId = entry.str("entryId")?.trim()?.takeIf { it.isNotEmpty() } ?: continue
                val text = entry.str("text")?.trim()?.takeIf { it.isNotEmpty() } ?: continue
                val rawStatus = entry.str("status") ?: continue
                if (!seenIds.add(entryId)) continue
                val position = entry.int("position") ?: size
                val entryRevision = entry.long("entryRevision") ?: 1L
                val entrySource = entry.str("source")?.trim()?.takeIf { it.isNotEmpty() } ?: source
                add(
                    ActiveTodoEntry(
                        entryId = entryId,
                        text = text,
                        status = ReportedTodoStatus.fromWire(rawStatus),
                        nativeId = entry.str("nativeId")?.trim()?.takeIf { it.isNotEmpty() },
                        position = position,
                        entryRevision = entryRevision,
                        source = entrySource,
                        supersedesId = entry.str("supersedesId")?.trim()?.takeIf { it.isNotEmpty() },
                    ),
                )
            }
        }.sortedBy { it.position }
        if (rawEntries.isNotEmpty() && entries.isEmpty()) return null
        return ActiveTodoPlan(
            planId = planId,
            rootThreadId = rootThreadId,
            generation = generation,
            planRevision = planRevision,
            active = active,
            source = source,
            turnId = turnId,
            lastSeq = lastSeq,
            entries = entries.toImmutableList(),
            rawEntriesEmpty = rawEntries.isEmpty(),
        )
    }
}

enum class WorkItemActor(val wire: String, val labelKo: String) {
    HUMAN("human", "사용자"),
    AGENT("agent", "AI"),
    SYSTEM("system", "시스템"),
    ;

    companion object {
        fun fromWire(raw: String?): WorkItemActor? = when (raw?.trim()?.lowercase()) {
            "human", "user_host" -> HUMAN
            "agent", "agent_mcp" -> AGENT
            "system" -> SYSTEM
            else -> null
        }
    }
}

enum class WorkItemConflictCode(val wire: String, val messageKo: String) {
    REVISION_CONFLICT(
        "work_item_revision_conflict",
        "다른 기기에서 먼저 변경된 항목입니다. 최신 상태로 다시 동기화합니다 (HTTP 409)",
    ),
    HUMAN_PROTECTED(
        "work_item_human_protected",
        "사용자가 고정하거나 보호한 항목은 AI가 덮어쓸 수 없습니다 (HTTP 409)",
    ),
    TERMINAL_LOCKED(
        "work_item_terminal_locked",
        "종결된 항목이거나 사용자만 변경할 수 있는 상태입니다 (HTTP 409)",
    ),
    IDEMPOTENCY_MISMATCH(
        "work_item_idempotency_mismatch",
        "동일 요청 키로 다른 변경이 감지되었습니다. 새로고침 후 다시 시도해 주세요 (HTTP 409)",
    ),
    DEPENDENCY_INCOMPLETE(
        "work_item_dependency_incomplete",
        "선행 의존 항목이 아직 완료되지 않았습니다 (HTTP 409)",
    ),
    LIMIT_EXCEEDED(
        "work_item_limit_exceeded",
        "세션 작업 항목 최대 개수(200건)를 초과했습니다 (HTTP 400)",
    ),
    ;

    companion object {
        fun fromWire(raw: String?): WorkItemConflictCode? =
            entries.firstOrNull { it.wire == raw?.trim()?.lowercase() }
    }
}

fun resolveOuterTurnState(turnStatus: String?): TodoOuterTurnState? = when (turnStatus?.trim()?.lowercase()) {
    "running", "in_progress", "active", "pending" -> TodoOuterTurnState.ACTIVE
    "interrupted", "cancelled", "canceled", "failed", "stopped", "aborted", "error" -> TodoOuterTurnState.INTERRUPTED
    "completed", "done" -> TodoOuterTurnState.COMPLETED
    else -> null
}

private fun JsonObject.str(key: String): String? =
    (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

private fun JsonObject.bool(key: String): Boolean? =
    (this[key] as? JsonPrimitive)?.booleanOrNull

private fun JsonObject.int(key: String): Int? =
    (this[key] as? JsonPrimitive)?.intOrNull

private fun JsonObject.long(key: String): Long? =
    (this[key] as? JsonPrimitive)?.longOrNull
