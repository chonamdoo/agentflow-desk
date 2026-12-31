package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.json.JsonElement

const val PM_WORK_TASKS_CAPABILITY_ID = "sessions.pm_work_tasks"
const val WORK_TASK_REQUEST_PREFIX = "wreq-"
const val WORK_TASK_SESSION_PURPOSE = "work_task"

enum class WorkTaskStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    NOT_STARTED("not_started", "시작 전", StatusTone.IDLE),
    WAITING("waiting", "대기", StatusTone.IDLE),
    RUNNING("running", "진행 중", StatusTone.RUNNING),
    NEEDS_REVIEW("needs_review", "확인 필요", StatusTone.NEEDS),
    PAUSED("paused", "멈춤", StatusTone.IDLE),
    FAILED("failed", "실패", StatusTone.FAILED),
    DONE("done", "완료", StatusTone.DONE),
    UNKNOWN("unknown", "확인 필요", StatusTone.NEEDS);

    companion object {
        fun fromWire(raw: String?): WorkTaskStatus {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it != UNKNOWN && it.wire == normalized } ?: UNKNOWN
        }
    }
}

enum class WorkTaskCompletion(val wire: String) {
    CHECKS("checks"),
    HUMAN_CHOICE("human_choice"),
    HUMAN_APPROVAL("human_approval"),
    UNKNOWN("unknown");

    companion object {
        fun fromWire(raw: String?): WorkTaskCompletion {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it != UNKNOWN && it.wire == normalized } ?: UNKNOWN
        }
    }
}

enum class WorkTaskRequestType(val wire: String) {
    RESULT("result"),
    QUESTION("question"),
    SEND("send"),
    SEND_CHECK("send_check"),
    UNKNOWN("unknown");

    companion object {
        fun fromWire(raw: String?): WorkTaskRequestType {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it != UNKNOWN && it.wire == normalized } ?: UNKNOWN
        }
    }
}

enum class WorkTaskContentFormat(val wire: String) {
    MARKDOWN("markdown"),
    HTML("html"),
    SVG("svg"),
    UNKNOWN("unknown");

    companion object {
        fun fromWire(raw: String?): WorkTaskContentFormat {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it != UNKNOWN && it.wire == normalized } ?: UNKNOWN
        }
    }
}

@Immutable
data class WorkTaskPmSummary(
    val answerCount: Int = 0,
    val latestAnswerAt: String? = null,
)

@Immutable
data class WorkTaskWaitingFor(
    val ref: String,
    val title: String,
)

@Immutable
data class WorkTaskTodoProgress(
    val done: Int,
    val total: Int,
)

@Immutable
data class WorkTaskRequestOption(
    val id: String,
    val title: String,
)

@Immutable
data class WorkTaskRequestSummary(
    val id: String,
    val type: WorkTaskRequestType,
    val rawType: String,
    val sessionId: String? = null,
    val title: String,
    val options: ImmutableList<WorkTaskRequestOption> = persistentListOf(),
    val createdAt: String? = null,
)

@Immutable
data class WorkTaskChoiceOption(
    val id: String,
    val title: String,
    val format: WorkTaskContentFormat,
    val content: String,
)

sealed interface WorkTaskRequestContent {
    @Immutable
    data class Choice(
        val summary: String? = null,
        val options: ImmutableList<WorkTaskChoiceOption> = persistentListOf(),
    ) : WorkTaskRequestContent

    @Immutable
    data class Approval(
        val summary: String? = null,
        val format: WorkTaskContentFormat = WorkTaskContentFormat.MARKDOWN,
        val content: String = "",
    ) : WorkTaskRequestContent

    @Immutable
    data class Question(
        val context: String? = null,
    ) : WorkTaskRequestContent

    @Immutable
    data class Send(
        val connectorId: String,
        val kind: String,
        val accountLabel: String,
        val botId: String,
        val recipients: ImmutableList<String> = persistentListOf(),
        val subject: String? = null,
        val body: String = "",
        val threadId: String? = null,
    ) : WorkTaskRequestContent

    @Immutable
    data class Unknown(
        val raw: JsonElement? = null,
    ) : WorkTaskRequestContent
}

@Immutable
data class WorkTaskRequestDetail(
    val id: String,
    val type: WorkTaskRequestType,
    val rawType: String,
    val sessionId: String? = null,
    val title: String,
    val options: ImmutableList<WorkTaskRequestOption> = persistentListOf(),
    val createdAt: String? = null,
    val content: WorkTaskRequestContent,
)

@Immutable
data class WorkTaskSelectedChoice(
    val id: String,
    val title: String,
)

@Immutable
data class WorkTaskResult(
    val type: WorkTaskRequestType,
    val rawType: String,
    val title: String,
    val content: WorkTaskRequestContent,
    val choice: WorkTaskSelectedChoice? = null,
)

@Immutable
data class WorkTaskAttempt(
    val attempt: Int,
    val sessionId: String? = null,
    val status: WorkTaskStatus,
    val rawStatus: String,
    val reason: String? = null,
    val startedAt: String? = null,
    val endedAt: String? = null,
)

@Immutable
data class WorkTaskItem(
    val id: String,
    val ref: String,
    val batchId: String,
    val kind: String,
    val title: String,
    val status: WorkTaskStatus,
    val rawStatus: String,
    val reason: String? = null,
    val activity: String? = null,
    val completion: WorkTaskCompletion = WorkTaskCompletion.CHECKS,
    val waitingFor: ImmutableList<WorkTaskWaitingFor> = persistentListOf(),
    val todo: WorkTaskTodoProgress? = null,
    val provider: String = "",
    val model: String? = null,
    val effort: String? = null,
    val attempt: Int = 1,
    val sessionId: String? = null,
    val runId: String? = null,
    val changedFiles: Int? = null,
    val startedAt: String? = null,
    val endedAt: String? = null,
    val elapsedMs: Long? = null,
    val canPause: Boolean = false,
    val canResume: Boolean = false,
    val request: WorkTaskRequestSummary? = null,
)

@Immutable
data class WorkTaskListSnapshot(
    val schema: String,
    val sessionId: String,
    val projectId: String,
    val revision: String,
    val pm: WorkTaskPmSummary = WorkTaskPmSummary(),
    val tasks: ImmutableList<WorkTaskItem> = persistentListOf(),
)

@Immutable
data class WorkTaskDetailSnapshot(
    val task: WorkTaskItem,
    val request: WorkTaskRequestDetail? = null,
    val result: WorkTaskResult? = null,
    val attempts: ImmutableList<WorkTaskAttempt> = persistentListOf(),
)

@Immutable
data class EnsureProjectPmResult(
    val session: ProjectSessionSummary,
    val seq: Long,
    val archivedSessionId: String? = null,
) {
    val created: Boolean
        get() = seq > 0L
}

sealed interface WorkTaskAnswer {
    data class SelectChoice(val optionId: String) : WorkTaskAnswer
    data class RequestChoiceRevision(val feedback: String) : WorkTaskAnswer
    data class AnswerQuestion(val text: String) : WorkTaskAnswer
    data object Approve : WorkTaskAnswer
    data class Deny(val message: String? = null) : WorkTaskAnswer
    data class ConfirmSendCheck(val sent: Boolean) : WorkTaskAnswer
}

@Immutable
data class WorkTaskAnswerReceipt(
    val requestId: String,
    val idempotentReplay: Boolean = false,
)

class PmWorkTasksException(
    val httpStatus: Int,
    val errorCode: String? = null,
    override val message: String,
    val isCapabilityUnavailable: Boolean = httpStatus == 503 || errorCode == "capability_unavailable",
    val isConflict: Boolean = httpStatus == 409,
    val isNotFound: Boolean = httpStatus == 404,
    val isForbidden: Boolean = httpStatus == 403,
    val needsRefresh: Boolean = pmWorkTasksNeedsRefresh(errorCode),
) : IllegalStateException(message)

private val PM_WORK_TASKS_REFRESH_ERROR_CODES = setOf(
    "request_already_settled",
    "task_already_done",
    "work_task_not_running",
    "work_task_not_resumable",
    "estop_active",
    "estop_epoch_changed",
)

fun pmWorkTasksNeedsRefresh(errorCode: String?): Boolean =
    errorCode?.trim()?.lowercase() in PM_WORK_TASKS_REFRESH_ERROR_CODES

fun pmWorkTasksErrorMessageKo(
    httpStatus: Int,
    errorCode: String?,
    fallbackMessage: String?,
): String {
    val cleanCode = errorCode?.trim()?.lowercase().orEmpty()
    return when (cleanCode) {
        "capability_unavailable" -> "컴퓨터에서 작업 세션 기능이 꺼져 있습니다."
        "work_tasks_not_found" -> "이 대화에는 작업 목록이 없습니다."
        "work_task_not_found" -> "작업을 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요."
        "task_already_done" -> "이미 완료된 작업입니다."
        "work_task_not_running" -> "진행 중인 작업이 아닙니다."
        "work_task_not_resumable" -> "지금 상태에서는 작업을 이어 갈 수 없습니다."
        "work_task_still_running" -> "작업이 아직 멈추지 않았습니다. 잠시 후 다시 확인해 주세요."
        "work_session_archived", "session_archived" -> "보관된 대화라 작업을 이어 가거나 답할 수 없습니다."
        "project_archived" -> "제거된 프로젝트라 작업을 이어 갈 수 없습니다."
        "estop_active" -> "전체 정지가 켜져 있어 작업을 이어 갈 수 없습니다."
        "estop_epoch_changed" -> "정지 상태가 바뀌어 발송하지 않았습니다. 다시 확인해 주세요."
        "provider_mcp_unsupported" -> "이 작업의 프로바이더는 결과 제출 도구를 지원하지 않습니다."
        "request_already_settled" -> "이미 처리된 요청입니다. 최신 상태를 다시 불러왔습니다."
        "work_request_needs_answer" -> "작업 요청은 해당 작업 대화에서 직접 답해야 닫힙니다."
        "invalid_question_answer" -> "올바른 선택이나 답변 내용을 입력해 주세요."
        "owner_required" -> "소유자만 이 작업을 처리할 수 있습니다."
        "readonly_forbidden", "forbidden", "mobile_readonly" -> "보기만 권한에서는 변경하거나 답할 수 없습니다."
        "project_forbidden" -> "이 프로젝트에 접근할 권한이 없습니다."
        "project_not_found", "session_not_found" -> "대상을 찾을 수 없습니다 (HTTP 404)."
        else -> serverErrorMessageKo(errorCode, fallbackMessage)
            ?: fallbackMessage?.trim()?.takeIf { it.isNotEmpty() }
            ?: when (httpStatus) {
                403 -> "권한이 없어 처리할 수 없습니다 (HTTP 403)."
                404 -> "대상을 찾을 수 없습니다 (HTTP 404)."
                409 -> "작업 상태가 바뀌어 처리하지 못했습니다 (HTTP 409)."
                503 -> "컴퓨터에서 이 기능을 사용할 수 없습니다 (HTTP 503)."
                else -> "작업 요청을 처리하지 못했습니다 (HTTP $httpStatus)."
            }
    }
}
