package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.util.Locale
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.json.JsonElement

const val PM_WORK_TASKS_CAPABILITY_ID = "sessions.pm_work_tasks"
const val WORK_TASK_REQUEST_PREFIX = "wreq-"
const val WORK_TASK_SESSION_PURPOSE = "work_task"
const val WORK_TASK_SKILL_EVIDENCE_SCHEMA = 1

enum class WorkTaskUnblockTarget(
    val wire: String,
    val labelKo: String,
) {
    PROJECT_PERMISSION("project_permission", "프로젝트 권한 열기"),
    PERMISSION_LIMITS("permission_limits", "권한 상한 열기"),
    INBOX("inbox", "확인 열기"),
    ;

    companion object {
        fun fromWire(raw: String?): WorkTaskUnblockTarget? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }
    }
}

enum class WorkTaskTeamState(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    RUNNING("running", "진행 중", StatusTone.RUNNING),
    STOPPING("stopping", "멈추는 중", StatusTone.NEEDS),
    STOPPED("stopped", "멈춤", StatusTone.IDLE),
    FINISHED("finished", "종료", StatusTone.DONE),
    UNKNOWN("unknown", "확인할 수 없음", StatusTone.NEEDS),
    ;

    companion object {
        fun fromWire(raw: String?): WorkTaskTeamState {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it != UNKNOWN && it.wire == normalized } ?: UNKNOWN
        }
    }
}

enum class WorkTaskTeamStopReason(
    val wire: String,
    val labelKo: String,
) {
    USER("user", "사용자 중지"),
    ESTOP("estop", "전체 정지"),
    BUDGET("budget", "토큰 한도 도달"),
    TIMEOUT("timeout", "시간 초과"),
    SERVER_RESTARTED("server_restarted", "서버 재시작"),
    DENIED("denied", "권한 거절"),
    ;

    companion object {
        fun fromWire(raw: String?): WorkTaskTeamStopReason? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }
    }
}

@Immutable
data class WorkTaskChildrenCounts(
    val running: Int = 0,
    val waiting: Int = 0,
    val blocked: Int = 0,
    val done: Int = 0,
    val failed: Int = 0,
    val cancelled: Int = 0,
    val unconfirmed: Int = 0,
) {
    val activeCount: Int
        get() = running + waiting + blocked

    val total: Int
        get() = running + waiting + blocked + done + failed + cancelled + unconfirmed

    val hasAny: Boolean
        get() = total > 0
}

@Immutable
data class WorkTaskTeamSummary(
    val state: WorkTaskTeamState = WorkTaskTeamState.UNKNOWN,
    val rawState: String = "",
    val stopReason: WorkTaskTeamStopReason? = null,
    val rawStopReason: String? = null,
    val usedTokens: Long = 0L,
    val limitTokens: Long = 0L,
    val usageComplete: Boolean = false,
) {
    val isLimitStopped: Boolean
        get() = state == WorkTaskTeamState.STOPPED &&
            (stopReason == WorkTaskTeamStopReason.BUDGET || stopReason == WorkTaskTeamStopReason.TIMEOUT)

    val stopReasonLabelKo: String?
        get() = stopReason?.labelKo ?: rawStopReason?.takeIf { it.isNotBlank() }?.let { "확인할 수 없음" }

    fun formatUsageLabelKo(): String {
        val prefix = if (usageComplete) "" else "약 "
        val used = String.format(Locale.US, "%,d", usedTokens.coerceAtLeast(0L))
        return if (limitTokens > 0L) {
            val limit = String.format(Locale.US, "%,d", limitTokens)
            "$prefix$used / $limit tok"
        } else {
            "$prefix$used tok"
        }
    }
}

private val WORK_TASK_WATCHER_ROLES = setOf("coordinator", "monitor", "narrator")

@Immutable
data class WorkTaskChildItem(
    val id: String,
    val parentId: String? = null,
    val title: String,
    val role: String? = null,
    val model: String? = null,
    val status: SubagentStatus = SubagentStatus.UNKNOWN,
    val rawStatus: String = "",
    val waiting: SubagentWaitingKind? = null,
    val unconfirmed: Boolean = false,
    val summary: String? = null,
    val totalTokens: Long? = null,
    val startedAt: String? = null,
    val endedAt: String? = null,
) {
    val isWatcherRole: Boolean
        get() = role?.trim()?.lowercase() in WORK_TASK_WATCHER_ROLES

    fun isEffectivelyUnconfirmed(parentTeamActive: Boolean = true): Boolean =
        unconfirmed || (status == SubagentStatus.IN_PROGRESS && !parentTeamActive)

    fun effectiveStatusLabelKo(parentTeamActive: Boolean = true): String = when {
        isEffectivelyUnconfirmed(parentTeamActive) -> "확인할 수 없음"
        status == SubagentStatus.IN_PROGRESS && waiting != null -> waiting.labelKo
        status == SubagentStatus.UNKNOWN -> "확인할 수 없음"
        else -> status.labelKo
    }

    fun effectiveStatusTone(parentTeamActive: Boolean = true): StatusTone = when {
        isEffectivelyUnconfirmed(parentTeamActive) -> StatusTone.NEEDS
        status == SubagentStatus.IN_PROGRESS && waiting != null -> StatusTone.NEEDS
        status == SubagentStatus.UNKNOWN -> StatusTone.NEEDS
        else -> status.statusTone
    }
}

enum class WorkTaskSkillDeliveryStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    LISTED("listed", "목록만 제공", StatusTone.NEEDS),
    DELIVERED("delivered", "전달 확인", StatusTone.DONE),
    FAILED("failed", "전달 실패", StatusTone.FAILED),
    UNOBSERVABLE("unobservable", "미확인", StatusTone.IDLE),
    ;

    companion object {
        fun fromWire(raw: String?): WorkTaskSkillDeliveryStatus? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }
    }
}

enum class WorkTaskSkillTransport(val wire: String) {
    HOST("host"),
    STDIO("stdio"),
    STDIO_CONFIG("stdio_config"),
    SANDBOXED_STDIO("sandboxed_stdio"),
    UNKNOWN("unknown"),
    ;

    companion object {
        fun fromWire(raw: String?): WorkTaskSkillTransport {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it != UNKNOWN && it.wire == normalized } ?: UNKNOWN
        }
    }
}

enum class WorkTaskSkillDeliveryChannel(
    val wire: String,
    val labelKo: String,
) {
    STAGED_PATH("staged_path", "경로"),
    INLINE_BODY("inline_body", "본문"),
    MCP("mcp", "MCP"),
    ;

    companion object {
        fun fromWire(raw: String?): WorkTaskSkillDeliveryChannel? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }
    }
}

@Immutable
data class WorkTaskSkillEvidenceCounts(
    val listAllowedCount: Int = 0,
    val listDeniedCount: Int = 0,
    val bodyReadAllowedCount: Int = 0,
    val bodyReadDeniedCount: Int = 0,
    val bodyDeliveredAllowedCount: Int = 0,
    val bodyDeliveredDeniedCount: Int = 0,
    val refReadAllowedCount: Int = 0,
    val refReadDeniedCount: Int = 0,
    val refDeliveredAllowedCount: Int = 0,
    val refDeliveredDeniedCount: Int = 0,
    val otherReadDeniedCount: Int = 0,
    val otherDeliveredDeniedCount: Int = 0,
    val unmatchedDeliveryCount: Int = 0,
    val pendingReadCount: Int = 0,
) {
    val failureCount: Int
        get() = listDeniedCount +
            bodyReadDeniedCount +
            bodyDeliveredDeniedCount +
            refReadDeniedCount +
            refDeliveredDeniedCount +
            otherReadDeniedCount +
            otherDeliveredDeniedCount +
            unmatchedDeliveryCount
}

@Immutable
data class WorkTaskSkillEvidenceEntry(
    val skillId: String,
    val status: WorkTaskSkillDeliveryStatus,
    val bodyStatus: WorkTaskSkillDeliveryStatus,
    val referenceStatus: WorkTaskSkillDeliveryStatus? = null,
    val source: String? = null,
    val version: String? = null,
    val approvalVersion: Int? = null,
    val bodyBytes: Int? = null,
    val bodySha256: String? = null,
    val referenceBytes: Int? = null,
    val reason: String? = null,
    val deliveryChannel: WorkTaskSkillDeliveryChannel? = null,
    val hostRead: Boolean = false,
    val bodyDeliveredToWorker: Boolean = false,
    val workerReadConfirmed: Boolean = false,
    val workerReadStatus: String = "unobservable",
    val missing: Boolean = false,
    val truncated: Boolean = false,
    val unobservable: Boolean = false,
)

@Immutable
data class WorkTaskSkillEvidence(
    val schema: Int = WORK_TASK_SKILL_EVIDENCE_SCHEMA,
    val status: WorkTaskSkillDeliveryStatus = WorkTaskSkillDeliveryStatus.UNOBSERVABLE,
    val reason: String? = null,
    val attempt: Int = 1,
    val turnId: String? = null,
    val provider: String = "unknown",
    val skillTransport: WorkTaskSkillTransport = WorkTaskSkillTransport.UNKNOWN,
    val resumed: Boolean = false,
    val compacted: Boolean = false,
    val promptDispatched: Boolean = false,
    val inlineBodiesSent: Boolean = false,
    val promptTruncated: Boolean = false,
    val catalogAttached: Boolean = false,
    val catalogUnobservable: Boolean = false,
    val eventsTruncated: Boolean = false,
    val revoked: Boolean = false,
    val revokedWithPendingReads: Boolean = false,
    val snapshotSha256: String? = null,
    val projectApprovalVersion: Int? = null,
    val workerReadConfirmed: Boolean = false,
    val workerReadStatus: String = "unobservable",
    val counts: WorkTaskSkillEvidenceCounts = WorkTaskSkillEvidenceCounts(),
    val skills: ImmutableList<WorkTaskSkillEvidenceEntry> = persistentListOf(),
) {
    val isSelectiveUnsupported: Boolean
        get() = reason == "skill_transport_unsupported" || reason == "skill_mcp_v2_unsupported"
}

enum class WorkTaskResultBucket(
    val labelKo: String,
    val tone: StatusTone,
) {
    SUCCEEDED("성공", StatusTone.DONE),
    FAILED("실패", StatusTone.FAILED),
    DEFERRED("보류", StatusTone.NEEDS),
    MISSING("누락", StatusTone.NEEDS),
}

@Immutable
data class WorkTaskResultsSummary(
    val required: Int = 0,
    val succeeded: Int = 0,
    val failed: Int = 0,
    val deferred: Int = 0,
    val missing: Int = 0,
) {
    val sum: Int
        get() = succeeded + failed + deferred + missing

    val allComplete: Boolean
        get() = required > 0 &&
            sum == required &&
            succeeded == required &&
            failed == 0 &&
            deferred == 0 &&
            missing == 0
}

@Immutable
data class WorkTaskEvidenceSummary(
    val bucket: WorkTaskResultBucket,
    val workKindLabel: String,
    val completionRule: String,
    val completionState: String,
    val submitSupport: String,
    val submitTone: StatusTone,
    val runRecordLabel: String? = null,
    val nextAction: String,
    val reuseNote: String? = null,
) {
    val submitChipLabel: String
        get() = if (submitSupport == "지원함") "제출 지원" else submitSupport
}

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
    val children: WorkTaskChildrenCounts? = null,
    val team: WorkTaskTeamSummary? = null,
    val unobserved: ImmutableList<String> = persistentListOf(),
) {
    val isChildrenUnobserved: Boolean
        get() = "children" in unobserved

    val hasTeamInfo: Boolean
        get() = team != null || (children?.hasAny == true) || isChildrenUnobserved
}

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
    val skillEvidence: WorkTaskSkillEvidence? = null,
)

private val BLOCKED_WORK_TASK_REASONS = setOf(
    "worker_permission",
    "worker_not_attached",
)

private val KNOWN_WORK_TASK_REASONS = setOf(
    "worker_permission",
    "worker_not_attached",
    "plan_not_approved",
    "dependency",
    "slot",
    "host_hold",
    "result",
    "question",
    "send",
    "send_check",
    "no_result",
    "start_unknown",
    "run_needs_you",
    "run_blocked",
    "user",
    "estop",
    "server_restarted",
    "turn_interrupted",
    "turn_failed",
    "start_failed",
    "run_failed",
    "cancelled",
    "withdrawn",
    "provider_disabled",
    "unknown_provider",
    "unsupported_af_coding_provider",
    "provider_not_selected",
    "provider_mcp_unsupported",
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
    val unblock: WorkTaskUnblockTarget? = null,
    val children: WorkTaskChildrenCounts? = null,
    val team: WorkTaskTeamSummary? = null,
    val unobserved: ImmutableList<String> = persistentListOf(),
    val request: WorkTaskRequestSummary? = null,
    val skillEvidence: WorkTaskSkillEvidence? = null,
) {
    val displayStatusLabelKo: String
        get() {
            if (status == WorkTaskStatus.UNKNOWN) return "확인 필요"
            val r = reason?.trim()?.lowercase()
            if (r != null && r !in KNOWN_WORK_TASK_REASONS) return "확인 필요"
            if (r in BLOCKED_WORK_TASK_REASONS) return "막힘"
            return status.labelKo
        }

    val displayStatusTone: StatusTone
        get() {
            if (status == WorkTaskStatus.UNKNOWN) return StatusTone.NEEDS
            val r = reason?.trim()?.lowercase()
            if (r != null && r !in KNOWN_WORK_TASK_REASONS) return StatusTone.NEEDS
            if (r in BLOCKED_WORK_TASK_REASONS) return StatusTone.NEEDS
            return status.tone
        }

    val isChildrenUnobserved: Boolean
        get() = "children" in unobserved

    val isTodoUnobserved: Boolean
        get() = "todo" in unobserved

    val isChangedFilesUnobserved: Boolean
        get() = "changedFiles" in unobserved

    val hasTeamInfo: Boolean
        get() = team != null || (children?.hasAny == true) || isChildrenUnobserved

    val resultBucket: WorkTaskResultBucket
        get() = resolveWorkTaskResultBucket(this)
}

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
    val childItems: ImmutableList<WorkTaskChildItem> = persistentListOf(),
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

@Immutable
data class PmTeamContinueReceipt(
    val sessionId: String,
    val turnId: String? = null,
    val alreadyQueued: Boolean = false,
)

fun workTaskContinueBlockedReasonKo(task: WorkTaskItem): String? {
    if (task.canResume) return null
    return when {
        task.status == WorkTaskStatus.NEEDS_REVIEW ->
            "먼저 확인 요청에 답해야 이어 할 수 있어요"
        task.waitingFor.isNotEmpty() ->
            "선행 작업이 끝난 뒤 이어 할 수 있어요"
        else ->
            "지금은 이어 할 수 없는 상태예요"
    }
}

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
    "team_still_working",
    "estop_active",
    "estop_epoch_changed",
)

private val EMAIL_REGEX = Regex("""[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}""")
private val SECRET_TOKEN_REGEX = Regex(
    """\b(?:sk-[A-Za-z0-9_-]{12,}|ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|Bearer\s+[A-Za-z0-9._-]{16,})\b""",
)
private val UNIX_PATH_ROOTS = setOf(
    "Users", "home", "tmp", "var", "etc", "opt", "private", "Volumes",
    "root", "usr", "srv", "mnt", "workspace", "workspaces", "Applications",
    "Library", "data", "storage", "sdcard", "System", "run",
)
private val PATH_TRAILING_STOPWORDS = setOf(
    "and", "or", "to", "from", "in", "with", "for", "by", "at", "on", "of",
    "is", "was", "are", "be", "not", "no", "if", "as", "than", "then",
    "because", "failed", "error", "ok", "done", "after", "before", "into",
    "via", "but", "so", "the", "a", "an",
)
private val PATH_KOREAN_BREAK_TOKENS = setOf(
    "후", "전", "및", "또는", "와", "과", "을", "를", "이", "가", "은", "는",
    "에서", "으로", "로", "의", "확인", "열기", "진행", "완료", "실패", "오류",
)
private val FILE_EXTENSION_REGEX = Regex("""^.+\.[A-Za-z][A-Za-z0-9]{0,7}$""")
private val ASCII_FILENAME_TOKEN_REGEX = Regex("""^(?:[A-Za-z0-9._-]+|\([^()\r\n/\\]{1,24}\))+$""")

private fun isUnixBoundaryChar(ch: Char): Boolean =
    ch.isLetterOrDigit() || ch == '_' || ch == '.' || ch == '/' || ch == '-'

private fun isWinBoundaryChar(ch: Char): Boolean =
    ch.isLetterOrDigit() || ch == '_'

private fun isPathDelimiterChar(ch: Char, sep: Char): Boolean =
    ch.isWhitespace() ||
        ch == sep ||
        ch == '"' ||
        ch == '\'' ||
        ch == '`' ||
        ch == ')' ||
        ch == ']' ||
        ch == '|' ||
        ch == ',' ||
        ch == ';' ||
        ch == ':' ||
        ch == '<' ||
        ch == '>'

private fun scanPathTokenEnd(raw: String, pos: Int, sep: Char): Int {
    var i = pos
    while (i < raw.length) {
        val ch = raw[i]
        if (ch == '(') {
            val closeLimit = minOf(raw.length, i + 26)
            var closeIdx = -1
            var j = i + 1
            while (j < closeLimit) {
                val inner = raw[j]
                if (inner == ')' && j > i + 1) {
                    closeIdx = j
                    break
                }
                if (inner == '\r' || inner == '\n' || inner == sep || inner == '(') {
                    break
                }
                j++
            }
            if (closeIdx > i) {
                i = closeIdx + 1
                continue
            }
            break
        }
        if (isPathDelimiterChar(ch, sep)) break
        i++
    }
    return i
}

private fun isNumericRatioAcrossSep(raw: String, token: String, sepIdx: Int, sep: Char): Boolean {
    if (token.isEmpty() || !token.all(Char::isDigit)) return false
    val afterStart = sepIdx + 1
    val afterEnd = scanPathTokenEnd(raw, afterStart, sep)
    if (afterEnd <= afterStart) return false
    return raw.substring(afterStart, afterEnd).all(Char::isDigit)
}

private fun scanLocalPathBody(raw: String, bodyStart: Int, sep: Char): Int {
    var segStart = bodyStart
    var lastCommitted = -1
    while (segStart < raw.length) {
        val firstEnd = scanPathTokenEnd(raw, segStart, sep)
        if (firstEnd <= segStart) break
        lastCommitted = firstEnd
        val firstToken = raw.substring(segStart, firstEnd)
        if (firstEnd < raw.length && raw[firstEnd] == sep) {
            segStart = firstEnd + 1
            continue
        }
        val firstHasExt = FILE_EXTENSION_REGEX.matches(firstToken)
        var cursor = firstEnd
        var foundDirSep = -1
        var extEnd = -1
        var asciiTailEnd = -1
        var asciiChainOpen = !firstHasExt && ASCII_FILENAME_TOKEN_REGEX.matches(firstToken)
        var words = 0
        while (words < 4 && cursor < raw.length && (raw[cursor] == ' ' || raw[cursor] == '\t')) {
            var nextStart = cursor
            while (nextStart < raw.length && (raw[nextStart] == ' ' || raw[nextStart] == '\t')) {
                nextStart++
            }
            val nextEnd = scanPathTokenEnd(raw, nextStart, sep)
            if (nextEnd <= nextStart) break
            val token = raw.substring(nextStart, nextEnd)
            if (nextEnd < raw.length && raw[nextEnd] == sep) {
                if (isNumericRatioAcrossSep(raw, token, nextEnd, sep)) break
                foundDirSep = nextEnd
                break
            }
            if (token in PATH_KOREAN_BREAK_TOKENS) break
            if (firstHasExt) {
                if (token.lowercase() in PATH_TRAILING_STOPWORDS) break
            } else {
                if (FILE_EXTENSION_REGEX.matches(token)) {
                    extEnd = nextEnd
                    break
                }
                if (asciiChainOpen &&
                    ASCII_FILENAME_TOKEN_REGEX.matches(token) &&
                    token.lowercase() !in PATH_TRAILING_STOPWORDS &&
                    !token.all(Char::isDigit)
                ) {
                    asciiTailEnd = nextEnd
                } else {
                    asciiChainOpen = false
                }
            }
            cursor = nextEnd
            words++
        }
        if (foundDirSep >= 0) {
            lastCommitted = foundDirSep
            segStart = foundDirSep + 1
            continue
        }
        if (firstHasExt) return lastCommitted
        if (extEnd > lastCommitted) return extEnd
        if (asciiTailEnd > lastCommitted) return asciiTailEnd
        return lastCommitted
    }
    return lastCommitted
}

private fun isAsciiDriveLetter(ch: Char): Boolean =
    ch in 'A'..'Z' || ch in 'a'..'z'

private fun matchLocalPathEnd(raw: String, i: Int): Int {
    if (raw.regionMatches(i, "file://", 0, 7, ignoreCase = true)) {
        var bodyStart = i + 7
        if (bodyStart < raw.length && raw[bodyStart] == '/') bodyStart++
        if (bodyStart + 2 < raw.length &&
            isAsciiDriveLetter(raw[bodyStart]) &&
            raw[bodyStart + 1] == ':' &&
            raw[bodyStart + 2] == '/'
        ) {
            bodyStart += 3
        }
        return scanLocalPathBody(raw, bodyStart, '/')
    }
    if (i + 2 < raw.length &&
        isAsciiDriveLetter(raw[i]) &&
        raw[i + 1] == ':' &&
        (raw[i + 2] == '\\' || raw[i + 2] == '/') &&
        (i == 0 || !isWinBoundaryChar(raw[i - 1]))
    ) {
        return scanLocalPathBody(raw, i + 3, raw[i + 2])
    }
    if (i + 1 < raw.length &&
        raw[i] == '~' &&
        raw[i + 1] == '/' &&
        (i == 0 || !isUnixBoundaryChar(raw[i - 1]))
    ) {
        return scanLocalPathBody(raw, i + 2, '/')
    }
    if (raw[i] == '/' && (i == 0 || !isUnixBoundaryChar(raw[i - 1]))) {
        val slashAfterRoot = raw.indexOf('/', i + 1)
        if (slashAfterRoot > i + 1) {
            val rootName = raw.substring(i + 1, slashAfterRoot)
            if (rootName in UNIX_PATH_ROOTS) {
                return scanLocalPathBody(raw, slashAfterRoot + 1, '/')
            }
        }
    }
    return -1
}

private fun redactLocalPaths(raw: String): String {
    val out = StringBuilder(raw.length)
    var i = 0
    while (i < raw.length) {
        val pathEnd = matchLocalPathEnd(raw, i)
        if (pathEnd > i) {
            out.append("[경로 숨김]")
            i = pathEnd
        } else {
            out.append(raw[i])
            i++
        }
    }
    return out.toString()
}

fun sanitizeWorkTaskEvidenceText(raw: String): String =
    redactLocalPaths(raw.replace(SECRET_TOKEN_REGEX, "[비밀 숨김]"))
        .replace(EMAIL_REGEX, "[계정 숨김]")

enum class WorkTaskResultVerification {
    PENDING,
    FAILED,
    PRESENT,
    MISSING,
}

fun workTaskScopeKey(task: WorkTaskItem): String =
    "${task.id}|${task.batchId}|${task.attempt}|${task.sessionId.orEmpty()}|${task.status.wire}"

fun isWorkTaskDetailResultMissing(
    task: WorkTaskItem,
    detail: WorkTaskDetailSnapshot?,
): Boolean {
    if (detail == null || workTaskScopeKey(detail.task) != workTaskScopeKey(task)) {
        return false
    }
    val result = detail.result
    return result == null ||
        (task.completion == WorkTaskCompletion.HUMAN_CHOICE &&
            result.type == WorkTaskRequestType.RESULT &&
            result.choice == null)
}

fun resolveWorkTaskDetailResultVerification(
    task: WorkTaskItem,
    detail: WorkTaskDetailSnapshot?,
): WorkTaskResultVerification {
    if (detail == null || workTaskScopeKey(detail.task) != workTaskScopeKey(task)) {
        return WorkTaskResultVerification.PENDING
    }
    return if (isWorkTaskDetailResultMissing(task, detail)) {
        WorkTaskResultVerification.MISSING
    } else {
        WorkTaskResultVerification.PRESENT
    }
}

fun resolveWorkTaskResultBucket(
    task: WorkTaskItem,
    resultVerification: WorkTaskResultVerification = WorkTaskResultVerification.PRESENT,
): WorkTaskResultBucket {
    val tone = task.displayStatusTone
    if (tone == StatusTone.FAILED || task.status == WorkTaskStatus.FAILED) {
        return WorkTaskResultBucket.FAILED
    }
    val reason = task.reason?.trim()?.lowercase()
    if (reason == "no_result" || reason == "provider_mcp_unsupported" || reason == "start_unknown") {
        return WorkTaskResultBucket.MISSING
    }
    if (tone == StatusTone.DONE) {
        if (task.completion == WorkTaskCompletion.UNKNOWN) return WorkTaskResultBucket.DEFERRED
        if (task.completion == WorkTaskCompletion.CHECKS) {
            return if (task.runId.isNullOrBlank()) WorkTaskResultBucket.MISSING else WorkTaskResultBucket.SUCCEEDED
        }
        return when (resultVerification) {
            WorkTaskResultVerification.PRESENT -> WorkTaskResultBucket.SUCCEEDED
            WorkTaskResultVerification.MISSING -> WorkTaskResultBucket.MISSING
            WorkTaskResultVerification.PENDING, WorkTaskResultVerification.FAILED -> WorkTaskResultBucket.DEFERRED
        }
    }
    return WorkTaskResultBucket.DEFERRED
}

fun resolveWorkTaskResultBucket(
    task: WorkTaskItem,
    resultMissing: Boolean,
): WorkTaskResultBucket = resolveWorkTaskResultBucket(
    task = task,
    resultVerification = if (resultMissing) WorkTaskResultVerification.MISSING else WorkTaskResultVerification.PRESENT,
)

fun resolveWorkTaskEvidence(
    task: WorkTaskItem,
    resultVerification: WorkTaskResultVerification = WorkTaskResultVerification.PRESENT,
): WorkTaskEvidenceSummary {
    val tone = task.displayStatusTone
    val reason = task.reason?.trim()?.lowercase()
    val isChecks = task.completion == WorkTaskCompletion.CHECKS
    val isChoice = task.completion == WorkTaskCompletion.HUMAN_CHOICE
    val isApproval = task.completion == WorkTaskCompletion.HUMAN_APPROVAL
    val isSend = reason == "send" || reason == "send_check"
    val doneWithoutResult = resultVerification == WorkTaskResultVerification.MISSING && tone == StatusTone.DONE && !isChecks
    val doneResultUnverified = (resultVerification == WorkTaskResultVerification.PENDING ||
        resultVerification == WorkTaskResultVerification.FAILED) && tone == StatusTone.DONE && !isChecks
    val bucket = resolveWorkTaskResultBucket(task, resultVerification = resultVerification)

    val workKindLabel = when {
        isChecks -> "코드 작업"
        isChoice || isApproval -> "비개발 작업"
        else -> "미확인"
    }
    val completionRule = when {
        isChecks -> "run.done 필요"
        isChoice -> "사람 선택 필요"
        isApproval && isSend -> "발송 별도 승인 필요"
        isApproval -> "사람 승인 필요"
        else -> "완료 기준 미확인"
    }
    val completionState = when {
        isChecks -> when {
            tone == StatusTone.DONE -> if (!task.runId.isNullOrBlank()) "run.done 충족" else "실행 기록 미수신"
            bucket == WorkTaskResultBucket.FAILED -> "미충족"
            reason == "start_unknown" -> "관측 불가"
            else -> "확인 대기"
        }
        isChoice || isApproval -> when {
            doneWithoutResult -> "결과 없음"
            doneResultUnverified ->
                if (resultVerification == WorkTaskResultVerification.FAILED) "결과 확인 실패" else "결과 확인 대기"
            tone == StatusTone.DONE -> if (isChoice) "선택 완료" else "승인 완료"
            reason == "provider_mcp_unsupported" -> "제출 불가"
            reason == "no_result" -> "결과 없음"
            reason == "result" -> if (isChoice) "선택 대기" else "승인 대기"
            isSend -> "별도 승인 대기"
            bucket == WorkTaskResultBucket.FAILED -> "미충족"
            else -> "확인 대기"
        }
        else -> "미확인"
    }

    val (submitSupport, submitTone) = when {
        reason == "provider_mcp_unsupported" -> "결과 제출 불가" to StatusTone.FAILED
        reason == "unsupported_af_coding_provider" -> "실행기 미지원" to StatusTone.FAILED
        reason in setOf("provider_disabled", "unknown_provider", "provider_not_selected") ->
            "실행기 확인 필요" to StatusTone.NEEDS
        (isChoice || isApproval) && (reason == "result" || (tone == StatusTone.DONE && !doneWithoutResult && !doneResultUnverified)) ->
            "지원함" to StatusTone.DONE
        else -> "미확인" to StatusTone.IDLE
    }

    val nextAction = when {
        doneWithoutResult -> "결과 없음 · 직접 확인 필요"
        doneResultUnverified ->
            if (resultVerification == WorkTaskResultVerification.FAILED) "최신 결과를 다시 확인해 주세요." else "상세 결과를 확인하는 중이에요."
        bucket == WorkTaskResultBucket.FAILED ->
            if (task.canResume) "실패한 작업만 다시 시도" else "재시도 불가 · 사유 확인 필요"
        reason == "provider_mcp_unsupported" -> "결과 제출 불가 · 지원 실행기 필요"
        reason == "unsupported_af_coding_provider" -> "실행기 미지원 · 지원 실행기 필요"
        reason == "no_result" ->
            if (task.canResume) "결과 없음 · 다시 시도 가능" else "결과 없음 · 직접 확인 필요"
        reason == "start_unknown" -> "시작 여부 미확인 · 중복 실행 주의"
        isSend -> "발송 전 별도 승인 확인"
        reason == "result" -> if (isChoice) "사람 선택 대기" else "사람 승인 대기"
        reason == "question" -> "질문 답변 대기"
        reason == "dependency" -> "선행 작업 완료 대기"
        reason == "estop" -> "비상 정지 해제 대기"
        reason == "host_hold" || reason == "slot" -> "실행 대기"
        reason == "plan_not_approved" -> "계획 승인 대기"
        reason == "run_needs_you" || reason == "run_blocked" -> "직접 확인 필요"
        reason == "worker_permission" -> "권한 확인 필요 · 고치면 이어서 시작"
        reason == "worker_not_attached" -> "작업자가 붙지 못한 이유 확인 필요"
        bucket == WorkTaskResultBucket.SUCCEEDED -> "완료 기준 충족 · 실제 사용 여부는 별도 확인"
        tone == StatusTone.RUNNING -> "진행 중 · 완료 기준 대기"
        task.status == WorkTaskStatus.PAUSED ->
            if (task.canResume) "멈춤 · 이어 가기 가능" else "멈춤 · 상태 확인 필요"
        else -> "상태 확인 필요"
    }

    val reuseNote = when {
        bucket == WorkTaskResultBucket.FAILED || task.attempt > 1 ->
            "시도 ${task.attempt} 기준 · 이전 시도의 성공은 재사용하지 않습니다."
        bucket == WorkTaskResultBucket.MISSING ->
            "결과 없는 작업과 미검증 요약은 완료로 세지 않습니다."
        else -> null
    }

    return WorkTaskEvidenceSummary(
        bucket = bucket,
        workKindLabel = workKindLabel,
        completionRule = completionRule,
        completionState = completionState,
        submitSupport = submitSupport,
        submitTone = submitTone,
        runRecordLabel = if (isChecks) {
            if (!task.runId.isNullOrBlank()) "실행 기록 있음" else "실행 기록 미수신"
        } else {
            null
        },
        nextAction = nextAction,
        reuseNote = reuseNote,
    )
}

fun resolveScopedSkillEvidence(
    evidence: WorkTaskSkillEvidence?,
    expectedAttempt: Int,
    expectedSessionId: String?,
    completion: WorkTaskCompletion,
    scopeMatches: Boolean,
    connectionStale: Boolean,
): WorkTaskSkillEvidence? {
    if (evidence == null ||
        !scopeMatches ||
        connectionStale ||
        completion == WorkTaskCompletion.CHECKS ||
        expectedSessionId.isNullOrBlank() ||
        evidence.attempt != expectedAttempt
    ) {
        return null
    }
    return evidence
}

fun splitApprovedWorkTaskPlans(
    tasks: List<WorkTaskItem>,
): Pair<List<WorkTaskItem>, List<WorkTaskItem>> {
    val approved = tasks.filter { it.reason?.trim()?.lowercase() != "plan_not_approved" }
    val currentBatchId = approved.lastOrNull()?.batchId ?: return emptyList<WorkTaskItem>() to emptyList()
    val current = approved.filter { it.batchId == currentBatchId }
    val earlier = approved.filter { it.batchId != currentBatchId }
    return current to earlier
}

fun summarizeWorkTaskResults(
    tasks: List<WorkTaskItem>,
    resultVerification: (WorkTaskItem) -> WorkTaskResultVerification = { WorkTaskResultVerification.PRESENT },
): WorkTaskResultsSummary {
    var succeeded = 0
    var failed = 0
    var deferred = 0
    var missing = 0
    tasks.forEach { task ->
        when (resolveWorkTaskResultBucket(task, resultVerification = resultVerification(task))) {
            WorkTaskResultBucket.SUCCEEDED -> succeeded += 1
            WorkTaskResultBucket.FAILED -> failed += 1
            WorkTaskResultBucket.DEFERRED -> deferred += 1
            WorkTaskResultBucket.MISSING -> missing += 1
        }
    }
    return WorkTaskResultsSummary(
        required = tasks.size,
        succeeded = succeeded,
        failed = failed,
        deferred = deferred,
        missing = missing,
    )
}

private val WORK_TASK_SKILL_SOURCE_LABELS = mapOf(
    "embedded_reviewed" to "내장",
    "local_project" to "프로젝트",
    "local_user" to "사용자",
    "local_shared_project" to "프로젝트 공유",
    "local_data_dir" to "앱 저장소",
    "local_cross_provider_project" to "프로젝트 공용",
    "project_approved" to "프로젝트 승인",
)

private val WORK_TASK_SKILL_UNOBSERVABLE_NOTES = mapOf(
    "skill_mcp_unattended_restricted" to "이 작업은 자동 실행 중에 스킬 목록을 열 수 없어요.",
    "skill_mcp_unattended_rejected" to "이 작업은 자동 실행 중에 스킬 목록을 열 수 없어요.",
    "skill_transport_unsupported" to "이 실행 환경은 선택형 스킬을 지원하지 않아요.",
    "skill_mcp_v2_unsupported" to "이 실행 환경은 선택형 스킬을 지원하지 않아요.",
    "skill_mcp_disabled" to "선택형 스킬 조회가 꺼져 있어요.",
    "auto_skills_disabled" to "선택형 스킬 조회가 꺼져 있어요.",
    "skill_mcp_no_tools" to "도구를 쓰지 않는 작업이라 스킬 목록을 열지 않았어요.",
    "skill_mcp_permission_missing" to "권한을 확인하지 못해 스킬 목록을 열지 않았어요.",
    "skill_mcp_v2_prepare_failed" to "스킬 목록을 준비하지 못했어요.",
    "catalog_unavailable" to "스킬 목록을 준비하지 못했어요.",
    "catalog_not_attached" to "이 시도에는 스킬 목록을 연결하지 않았어요.",
    "turn_cancelled" to "전달을 확인하기 전에 작업이 멈췄어요.",
)

fun workTaskSkillSourceLabelKo(source: String): String =
    WORK_TASK_SKILL_SOURCE_LABELS[source] ?: source

fun workTaskSkillUnobservableNoteKo(reason: String?): String =
    reason?.let { WORK_TASK_SKILL_UNOBSERVABLE_NOTES[it] } ?: "스킬 전달 여부를 확인할 수 없어요."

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
        "work_tasks_not_stopped" -> "진행 중인 작업이나 팀원이 아직 멈추지 않았습니다."
        "team_still_working" -> "팀원이 아직 일하고 있어 지금은 승인하거나 고를 수 없어요."
        "worker_permission" -> "작업자가 혼자 일할 권한이 부족해 시작하지 못했어요."
        "provider_not_selected" -> "작업을 실행할 프로바이더가 선택되지 않았어요."
        "unknown_provider" -> "알 수 없는 프로바이더가 지정되었어요."
        "provider_disabled" -> "지정한 프로바이더가 비활성화되어 있어요."
        "work_session_archived", "session_archived" -> "보관된 대화라 작업을 이어 가거나 답할 수 없습니다."
        "project_archived" -> "제거된 프로젝트라 작업을 이어 갈 수 없습니다."
        "estop_active" -> "전체 정지가 켜져 있어 작업을 이어 갈 수 없습니다."
        "estop_epoch_changed" -> "정지 상태가 바뀌어 발송하지 않았습니다. 다시 확인해 주세요."
        "provider_mcp_unsupported" -> "이 작업의 프로바이더는 결과 제출 도구를 지원하지 않습니다."
        "request_already_settled" -> "이미 처리된 요청입니다. 최신 상태를 다시 불러왔습니다."
        "work_request_needs_answer" -> "작업 요청은 해당 작업 대화에서 직접 답해야 닫힙니다."
        "invalid_question_answer" -> "올바른 선택이나 답변 내용을 입력해 주세요."
        "owner_required" -> "소유자만 이 작업을 처리할 수 있습니다."
        "readonly_forbidden", "forbidden", "mobile_readonly", "mobile_scope_denied", "mobile_forbidden" ->
            "보기만 권한에서는 변경하거나 답할 수 없습니다."
        "host_boot_hold", "boot_hold_active" -> "컴퓨터가 재개 대기 상태라 지금은 이어 할 수 없습니다."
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
