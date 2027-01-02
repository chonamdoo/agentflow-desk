package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull

enum class SubagentStatus(
    val wire: String,
    val labelKo: String,
    val statusTone: StatusTone,
) {
    IN_PROGRESS("in_progress", "실행 중", StatusTone.RUNNING),
    COMPLETED("completed", "완료", StatusTone.DONE),
    CANCELLED("cancelled", "중지됨", StatusTone.IDLE),
    FAILED("failed", "실패", StatusTone.FAILED),
    UNKNOWN("unknown", "상태 미확인", StatusTone.IDLE),
    ;

    val isTerminal: Boolean
        get() = this != IN_PROGRESS

    companion object {
        fun fromWire(raw: String?): SubagentStatus = when (raw?.trim()?.lowercase()) {
            "in_progress", "running" -> IN_PROGRESS
            "completed", "done" -> COMPLETED
            "cancelled", "canceled", "stopped" -> CANCELLED
            "failed", "error" -> FAILED
            else -> UNKNOWN
        }
    }
}

enum class SubagentWaitingKind(
    val wire: String,
    val labelKo: String,
) {
    TURN("turn", "차례 대기"),
    APPROVAL("approval", "승인 대기"),
    USAGE_LIMIT("usage_limit", "한도 대기"),
    ;

    companion object {
        fun fromWire(raw: String?): SubagentWaitingKind? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }
    }
}

@Immutable
data class SubagentStats(
    val totalTokens: Long? = null,
    val toolUses: Int? = null,
    val durationMs: Long? = null,
)

@Immutable
data class SubagentItem(
    val itemId: String,
    val sessionId: String,
    val parentThreadId: String = "",
    val childThreadId: String,
    val title: String,
    val agentType: String? = null,
    val model: String? = null,
    val status: SubagentStatus = SubagentStatus.UNKNOWN,
    val waiting: SubagentWaitingKind? = null,
    val unconfirmed: Boolean = false,
    val summary: String? = null,
    val stats: SubagentStats? = null,
    val controllable: Boolean = false,
    val controlId: String? = null,
    val position: Int = 0,
    val createdAtEpochMs: Long = 0L,
    val updatedAtEpochMs: Long = 0L,
) {
    val hasValidControlId: Boolean
        get() = SubagentControlPolicy.isValidControl(
            sessionId = sessionId,
            status = status,
            controllable = controllable,
            controlId = controlId,
        )

    fun withoutControl(): SubagentItem =
        if (!controllable && controlId == null) this else copy(controllable = false, controlId = null)

    fun isEffectivelyUnconfirmed(parentTurnActive: Boolean = true): Boolean =
        unconfirmed || (status == SubagentStatus.IN_PROGRESS && !parentTurnActive)

    fun isActivelyRunning(parentTurnActive: Boolean = true): Boolean =
        status == SubagentStatus.IN_PROGRESS && !isEffectivelyUnconfirmed(parentTurnActive)

    fun effectiveStatusLabelKo(parentTurnActive: Boolean = true): String = when {
        isEffectivelyUnconfirmed(parentTurnActive) -> "확인할 수 없음"
        status == SubagentStatus.IN_PROGRESS && waiting != null -> waiting.labelKo
        status == SubagentStatus.UNKNOWN -> "확인할 수 없음"
        else -> status.labelKo
    }

    fun effectiveStatusTone(parentTurnActive: Boolean = true): StatusTone = when {
        isEffectivelyUnconfirmed(parentTurnActive) -> StatusTone.NEEDS
        status == SubagentStatus.IN_PROGRESS && waiting != null -> StatusTone.NEEDS
        status == SubagentStatus.UNKNOWN -> StatusTone.NEEDS
        else -> status.statusTone
    }
}

enum class SubagentStopOutcomeStatus(val wire: String) {
    REQUESTED("requested"),
    UNKNOWN("unknown"),
    ;

    companion object {
        fun fromWire(raw: String?): SubagentStopOutcomeStatus = when (raw?.trim()?.lowercase()) {
            "requested" -> REQUESTED
            else -> UNKNOWN
        }
    }
}

@Immutable
data class SubagentStopResult(
    val status: SubagentStopOutcomeStatus,
)

enum class SubagentStopErrorKind {
    UNAUTHORIZED,
    FORBIDDEN,
    NOT_FOUND,
    INVALID_REQUEST,
    STALE,
    NOT_CONTROLLABLE,
    RUNNER_UNAVAILABLE,
    DATABASE_ERROR,
    OTHER,
}

class SubagentStopException(
    val kind: SubagentStopErrorKind,
    val httpCode: Int? = null,
    val errorCode: String? = null,
    override val message: String,
) : IllegalStateException(message)

fun formatSubagentStopErrorKo(
    kind: SubagentStopErrorKind,
    fallback: String? = null,
): String = when (kind) {
    SubagentStopErrorKind.UNAUTHORIZED ->
        "기기 인증이 만료되었습니다. 기기를 다시 연결해 주세요."
    SubagentStopErrorKind.FORBIDDEN ->
        "보기만 권한 또는 읽기 전용 대화에서는 하위 에이전트를 중지할 수 없습니다."
    SubagentStopErrorKind.NOT_FOUND ->
        "대상 하위 에이전트를 찾을 수 없습니다."
    SubagentStopErrorKind.INVALID_REQUEST ->
        "하위 에이전트 중지 요청 형식이 올바르지 않습니다."
    SubagentStopErrorKind.STALE ->
        "이미 종료되었거나 제어 권한이 만료된 하위 에이전트입니다. 최신 상태를 다시 확인합니다."
    SubagentStopErrorKind.NOT_CONTROLLABLE ->
        "이 하위 에이전트는 개별 중지를 지원하지 않습니다. 관찰 전용으로 표시합니다."
    SubagentStopErrorKind.RUNNER_UNAVAILABLE ->
        "실행기 연결이 일시적으로 끊어졌습니다. 연결 복구 후 다시 시도해 주세요."
    SubagentStopErrorKind.DATABASE_ERROR ->
        "서버 저장 오류로 중지 요청을 기록하지 못했습니다. 잠시 후 다시 시도해 주세요."
    SubagentStopErrorKind.OTHER ->
        fallback?.trim()?.takeIf { it.isNotEmpty() } ?: "하위 에이전트를 중지하지 못했습니다."
}

object SubagentControlPolicy {
    fun sanitizeControlId(
        sessionId: String,
        status: SubagentStatus,
        controllable: Boolean,
        rawControlId: String?,
    ): String? {
        if (!controllable || status != SubagentStatus.IN_PROGRESS) return null
        val candidate = rawControlId ?: return null
        if (candidate.isEmpty() || candidate.trim() != candidate) return null
        if (candidate == sessionId.trim()) return null
        return candidate
    }

    fun isValidControl(
        sessionId: String,
        status: SubagentStatus,
        controllable: Boolean,
        controlId: String?,
    ): Boolean = sanitizeControlId(sessionId, status, controllable, controlId) != null

    fun validateControls(
        sessionId: String,
        items: List<SubagentItem>,
    ): List<SubagentItem> {
        val counts = mutableMapOf<String, Int>()
        val sanitized = items.map { item ->
            val validId = sanitizeControlId(
                sessionId = sessionId,
                status = item.status,
                controllable = item.controllable,
                rawControlId = item.controlId,
            )
            if (validId != null) {
                counts[validId] = (counts[validId] ?: 0) + 1
                item.copy(controllable = true, controlId = validId)
            } else {
                item.withoutControl()
            }
        }
        return sanitized.map { item ->
            val id = item.controlId
            if (id != null && counts[id] != 1) {
                item.withoutControl()
            } else {
                item
            }
        }
    }

    fun canShowStopControl(
        item: SubagentItem,
        canWrite: Boolean,
        isOffline: Boolean,
        authExpired: Boolean,
        isArchived: Boolean,
        isStopping: Boolean,
        isStopRequested: Boolean,
        isStopUnknown: Boolean,
        parentTurnActive: Boolean = true,
    ): Boolean =
        canWrite &&
            !isOffline &&
            !authExpired &&
            !isArchived &&
            !isStopping &&
            !isStopRequested &&
            !isStopUnknown &&
            !item.isEffectivelyUnconfirmed(parentTurnActive) &&
            item.hasValidControlId
}

object SubagentJsonParser {
    fun parseSubagentItem(
        obj: JsonObject,
        sessionId: String,
        parentThreadId: String = "",
        position: Int = 0,
        createdAtEpochMs: Long = 0L,
        updatedAtEpochMs: Long = 0L,
        threadTitle: String? = null,
        threadAgentType: String? = null,
        allowControlId: Boolean = true,
    ): SubagentItem? {
        val kind = obj.optionalTrimmedString("kind")?.lowercase() ?: return null
        if (kind != "subagent") return null
        val itemId = obj.optionalTrimmedString("id") ?: return null
        val childThreadId = obj.optionalTrimmedString("childThreadId").orEmpty()
        val status = SubagentStatus.fromWire(obj.optionalTrimmedString("status"))
        val description = obj.optionalTrimmedString("description")
        val agentType = obj.optionalTrimmedString("agentType")
            ?: threadAgentType?.trim()?.takeIf { it.isNotEmpty() }
        val model = obj.optionalTrimmedString("model")
        val waiting = SubagentWaitingKind.fromWire(obj.optionalTrimmedString("waiting"))
        val unconfirmed = obj.optionalBoolean("unconfirmed") == true
        val title = description
            ?: threadTitle?.trim()?.takeIf { it.isNotEmpty() }
            ?: agentType
            ?: "하위 에이전트"
        val summary = obj.optionalTrimmedString("summary")
        val statsObj = obj["stats"] as? JsonObject
        val stats = statsObj?.let { s ->
            val totalTokens = s.optionalLong("totalTokens")
            val toolUses = s.optionalInt("toolUses")
            val durationMs = s.optionalLong("durationMs")
            if (totalTokens == null && toolUses == null && durationMs == null) {
                null
            } else {
                SubagentStats(
                    totalTokens = totalTokens,
                    toolUses = toolUses,
                    durationMs = durationMs,
                )
            }
        }
        val rawControllable = allowControlId && (obj.optionalBoolean("controllable") == true)
        val rawControlId = if (allowControlId) obj.optionalRawString("controlId") else null
        val validControlId = SubagentControlPolicy.sanitizeControlId(
            sessionId = sessionId,
            status = status,
            controllable = rawControllable,
            rawControlId = rawControlId,
        )
        return SubagentItem(
            itemId = itemId,
            sessionId = sessionId,
            parentThreadId = parentThreadId,
            childThreadId = childThreadId,
            title = title,
            agentType = agentType,
            model = model,
            status = status,
            waiting = waiting,
            unconfirmed = unconfirmed,
            summary = summary,
            stats = stats,
            controllable = validControlId != null,
            controlId = validControlId,
            position = position,
            createdAtEpochMs = createdAtEpochMs,
            updatedAtEpochMs = updatedAtEpochMs,
        )
    }

    private fun JsonObject.optionalRawString(key: String): String? =
        (this[key] as? JsonPrimitive)?.takeIf { it !is JsonNull }?.contentOrNull

    private fun JsonObject.optionalTrimmedString(key: String): String? =
        optionalRawString(key)?.trim()?.takeIf { it.isNotEmpty() }

    private fun JsonObject.optionalBoolean(key: String): Boolean? =
        (this[key] as? JsonPrimitive)?.takeIf { it !is JsonNull }?.booleanOrNull

    private fun JsonObject.optionalInt(key: String): Int? =
        (this[key] as? JsonPrimitive)?.takeIf { it !is JsonNull }?.intOrNull

    private fun JsonObject.optionalLong(key: String): Long? =
        (this[key] as? JsonPrimitive)?.takeIf { it !is JsonNull }?.longOrNull
}
