package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

const val WORK_TASKS_CAPABILITY_ID = "sessions.pm_work_tasks"
const val WORK_TASK_PURPOSE = "work_task"
const val WORK_REQUEST_ID_PREFIX = "wreq-"

enum class WorkTaskStatus(val wire: String, val label: String, val tone: StatusTone) {
    NOT_STARTED("not_started", "시작 전", StatusTone.IDLE),
    WAITING("waiting", "대기", StatusTone.IDLE),
    RUNNING("running", "진행 중", StatusTone.RUNNING),
    NEEDS_REVIEW("needs_review", "확인 필요", StatusTone.NEEDS),
    PAUSED("paused", "멈춤", StatusTone.HUMAN),
    FAILED("failed", "실패", StatusTone.FAILED),
    DONE("done", "완료", StatusTone.DONE),
    ;

    companion object {
        fun fromWire(raw: String?): WorkTaskStatus = entries.firstOrNull { it.wire == raw?.trim() } ?: NEEDS_REVIEW
    }
}

enum class WorkTaskRequestType(val wire: String) {
    RESULT("result"),
    QUESTION("question"),
    SEND("send"),
    SEND_CHECK("send_check"),
    UNKNOWN(""),
    ;

    companion object {
        fun fromWire(raw: String?): WorkTaskRequestType = entries.firstOrNull { it.wire == raw?.trim() } ?: UNKNOWN
    }
}

@Immutable
data class WorkTaskRequest(
    val id: String,
    val type: WorkTaskRequestType,
    val title: String,
    val options: ImmutableList<SessionQuestionOption> = persistentListOf(),
) {
    val question: SessionQuestion?
        get() = when (type) {
            WorkTaskRequestType.QUESTION -> SessionQuestion(id = "answer", question = title, options = options, allowFreeText = true)
            WorkTaskRequestType.SEND_CHECK -> SessionQuestion(
                id = "choice",
                question = title,
                options = if (options.isEmpty()) SEND_CHECK_OPTIONS else options,
            )
            WorkTaskRequestType.RESULT, WorkTaskRequestType.SEND, WorkTaskRequestType.UNKNOWN -> null
        }

    private companion object {
        val SEND_CHECK_OPTIONS = persistentListOf(
            SessionQuestionOption(id = "sent", label = "보냈어요"),
            SessionQuestionOption(id = "not_sent", label = "보내지 않았어요"),
        )
    }
}

@Immutable
data class WorkTask(
    val id: String,
    val title: String,
    val status: WorkTaskStatus,
    val reason: String? = null,
    val activity: String? = null,
    val waitingFor: ImmutableList<String> = persistentListOf(),
    val todoDone: Int? = null,
    val todoTotal: Int? = null,
    val sessionId: String? = null,
    val startedAtEpochMs: Long? = null,
    val endedAtEpochMs: Long? = null,
    val canResume: Boolean = false,
    val request: WorkTaskRequest? = null,
    val batchId: String? = null,
) {
    val startIsUnknown: Boolean get() = reason == START_UNKNOWN

    val isUnfinished: Boolean
        get() = status != WorkTaskStatus.DONE && status != WorkTaskStatus.NOT_STARTED &&
            !(status == WorkTaskStatus.FAILED && reason in OVER_REASONS)

    val awaitsPlanApproval: Boolean get() = status == WorkTaskStatus.NOT_STARTED && reason == PLAN_NOT_APPROVED

    val progressLabel: String?
        get() = if (status == WorkTaskStatus.RUNNING && todoDone != null && todoTotal != null && todoTotal > 0) {
            "$todoDone/$todoTotal"
        } else {
            null
        }

    val detail: String? get() = activity ?: reasonNote()

    val note: String
        get() {
            return if (status in PLAIN_NOTE_STATUSES) detail ?: status.label else listOfNotNull(status.label, detail).joinToString(" · ")
        }

    fun elapsedLabel(nowMs: Long): String? {
        val started = startedAtEpochMs ?: return null
        return DurationLabel.minutes(((endedAtEpochMs ?: nowMs) - started).coerceAtLeast(0L) / 60_000L)
    }

    private fun reasonNote(): String? = when (reason) {
        PLAN_NOT_APPROVED -> "계획을 승인하면 시작해요"
        "dependency" -> waitingFor.takeIf { it.isNotEmpty() }?.joinToString(", ", postfix = " 작업이 끝나면 시작") ?: "앞 작업이 끝나면 시작"
        "slot" -> "자리가 나면 시작"
        "host_hold" -> "호스트 점검이 끝나면 시작"
        "result" -> "결과가 나왔어요"
        "question" -> "질문이 있어요"
        "send" -> "보내기 전에 확인이 필요해요"
        "send_check" -> "보냈는지 확인해 주세요"
        "no_result" -> "결과 없이 끝났어요"
        START_UNKNOWN -> "시작했는지 알 수 없어요"
        "run_needs_you" -> "실행 중에 확인이 필요해요"
        "estop" -> "전체 정지로 멈췄어요"
        "server_restarted" -> "서버를 다시 켜서 멈췄어요"
        "turn_interrupted" -> "답변을 멈췄어요"
        "turn_failed" -> "답변하다 실패했어요"
        "start_failed" -> "시작하지 못했어요"
        "run_failed" -> "실행하다 실패했어요"
        "withdrawn" -> "취소됐어요"
        else -> null
    }

    private companion object {
        const val PLAN_NOT_APPROVED = "plan_not_approved"
        const val START_UNKNOWN = "start_unknown"
        val OVER_REASONS = setOf("withdrawn", "run_failed", "start_failed", "cancelled")
        val PLAIN_NOTE_STATUSES =
            setOf(WorkTaskStatus.NOT_STARTED, WorkTaskStatus.WAITING, WorkTaskStatus.RUNNING, WorkTaskStatus.DONE)
    }
}

@Immutable
data class WorkTaskBoard(
    val sessionId: String,
    val revision: String,
    val pmAnswerCount: Int,
    val tasks: ImmutableList<WorkTask>,
    val projectId: String = "",
) {
    val active: List<WorkTask> get() = tasks.filter { it.status in ACTIVE_STATUSES }
    val planned: List<WorkTask> get() = tasks.filter { it.awaitsPlanApproval }
    val waiting: List<WorkTask> get() = tasks.filter { it.status in WAITING_STATUSES && !it.awaitsPlanApproval }
    val done: List<WorkTask> get() = tasks.filter { it.status == WorkTaskStatus.DONE }

    val isShown: Boolean get() = planned.isNotEmpty() || tasks.any { it.status != WorkTaskStatus.NOT_STARTED }

    private fun count(status: WorkTaskStatus) = tasks.count { it.status == status }

    val stripStatus: WorkTaskStatus
        get() = listOf(WorkTaskStatus.NEEDS_REVIEW, WorkTaskStatus.RUNNING, WorkTaskStatus.PAUSED)
            .firstOrNull { count(it) > 0 }
            ?: if (planned.isNotEmpty()) WorkTaskStatus.NOT_STARTED else if (tasks.all { it.status == WorkTaskStatus.DONE }) WorkTaskStatus.DONE else WorkTaskStatus.WAITING

    val stripLabel: String
        get() = when (stripStatus) {
            WorkTaskStatus.NEEDS_REVIEW -> "확인 필요 ${count(WorkTaskStatus.NEEDS_REVIEW)} · 작업 ${tasks.size}개"
            WorkTaskStatus.RUNNING -> "작업 ${count(WorkTaskStatus.RUNNING)}개 진행 중"
            WorkTaskStatus.PAUSED -> "멈춘 작업 ${count(WorkTaskStatus.PAUSED)}개"
            WorkTaskStatus.NOT_STARTED -> "승인할 계획 · 작업 ${planned.size}개"
            else -> "작업 ${tasks.size}개"
        }

    val summary: String
        get() = listOf(
            WorkTaskStatus.RUNNING to "진행 중",
            WorkTaskStatus.NEEDS_REVIEW to "확인 필요",
            WorkTaskStatus.PAUSED to "멈춤",
            WorkTaskStatus.FAILED to "실패",
        ).mapNotNull { (status, label) -> count(status).takeIf { it > 0 }?.let { "${it}개 $label" } }
            .joinToString(" · ")
            .ifEmpty { if (planned.isNotEmpty()) "승인을 기다리는 중" else if (waiting.isEmpty()) "모두 끝남" else "시작을 기다리는 중" }

    private companion object {
        val ACTIVE_STATUSES =
            setOf(WorkTaskStatus.RUNNING, WorkTaskStatus.NEEDS_REVIEW, WorkTaskStatus.PAUSED, WorkTaskStatus.FAILED)
        val WAITING_STATUSES = setOf(WorkTaskStatus.WAITING, WorkTaskStatus.NOT_STARTED)
    }
}
