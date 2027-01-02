package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.serialization.Serializable

@Serializable
enum class BotExecutionMode(
    val wire: String,
    val labelKo: String,
) {
    SINGLE_PASS("single_pass", "단일 실행"),
    REWRITE_AND_EXECUTE("rewrite_and_execute", "2단계 심화 자동 실행");

    val isTwoStageDeepExecution: Boolean
        get() = this == REWRITE_AND_EXECUTE

    companion object {
        fun fromWire(raw: String?): BotExecutionMode {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: SINGLE_PASS
        }
    }
}

@Immutable
@Serializable
data class RoomMemberDetail(
    val botId: String,
    val ordinal: Int = 0,
    val displayName: String? = null,
    val role: String? = null,
    val provider: String? = null,
    val model: String? = null,
    val state: String? = null,
    val avatarSeed: String? = null,
) {
    val providerModelBadge: String?
        get() = formatProviderModelBadge(provider, model)
}

@Immutable
sealed interface RoomReplyTarget {
    data object Auto : RoomReplyTarget

    data object All : RoomReplyTarget

    @Immutable
    data class Bot(
        val botId: String,
        val botName: String,
    ) : RoomReplyTarget

    val chipLabelKo: String
        get() = when (this) {
            Auto -> "답장: 자동"
            All -> "답장: 모든 봇"
            is Bot -> "답장: ${botName.trim().ifBlank { botId }}"
        }
}

@Immutable
@Serializable
data class RoomMessage(
    val messageId: String,
    val roomId: String,
    val senderRole: String = "assistant",
    val senderBotId: String? = null,
    val content: String = "",
    val hop: Int = 0,
    val turnSeq: Int = 0,
    val handoffTo: String? = null,
    val handoffSummary: String? = null,
    val inRoomHandoff: Boolean = false,
    val qaRequestId: String? = null,
    val provider: String? = null,
    val model: String? = null,
    val status: String = "done",
    val createdAtEpochMs: Long = 0L,
    val toolEvents: ImmutableList<BotToolActivity> = persistentListOf(),
    val contentRevision: Long? = null,
    val durationMs: Long? = null,
    val seqOrder: Int? = null,
    val heldClientMessageId: String? = null,
) {
    val isUser: Boolean
        get() = senderRole.equals("user", ignoreCase = true) || senderRole.equals("owner", ignoreCase = true)

    val isSystem: Boolean
        get() = senderRole.equals("system", ignoreCase = true)

    val isAssistant: Boolean
        get() = !isUser && !isSystem

    val isFailed: Boolean
        get() = status.equals("failed", ignoreCase = true)

    val isPassSignal: Boolean
        get() = isAssistant && content.trim().equals("(pass)", ignoreCase = true)

    val providerModelBadge: String?
        get() = formatProviderModelBadge(provider, model)

    val durationBadgeKo: String?
        get() = formatRoomDurationBadgeKo(durationMs)
}

@Serializable
enum class RoomOwnerCardKind(
    val wire: String,
    val labelKo: String,
) {
    ASK_OWNER("ask_owner", "확인 요청"),
    HALTED_LOOP("halted_loop", "반복 중단"),
    HALTED_BUDGET("halted_budget", "예산 중단"),
    ACTION_PROPOSAL("action_proposal", "다음 작업 제안"),
    UNKNOWN("unknown", "그룹 알림");

    companion object {
        fun fromWire(raw: String?): RoomOwnerCardKind {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: UNKNOWN
        }
    }
}

private const val MANUAL_HALT = "manual_halt"

fun roomHaltReasonKo(reason: String): String = when (reason.trim().lowercase().substringBefore(':')) {
    MANUAL_HALT, "owner_stopped" -> "사용자가 직접 멈췄습니다."
    "max_hops_exceeded" -> "봇끼리 주고받을 수 있는 횟수를 넘어 멈췄습니다."
    "duplicate_edge", "duplicate_brief" -> "같은 전달이 되풀이되어 멈췄습니다."
    "max_bot_visits_exceeded" -> "한 봇에게 전달이 너무 많이 몰려 멈췄습니다."
    "token_budget_exceeded" -> "이번 대화에 쓸 수 있는 토큰을 모두 써서 멈췄습니다."
    "estop_active" -> "전체 봇 멈춤이 켜져 멈췄습니다."
    else -> serverErrorMessageKo(reason.trim().substringBefore(':'), reason) ?: "이유를 확인하지 못했습니다."
}

fun isManualRoomHalt(reason: String?): Boolean = reason?.trim().equals(MANUAL_HALT, ignoreCase = true)

@Serializable
enum class RoomOwnerCardStatus(
    val wire: String,
    val labelKo: String,
) {
    PENDING("pending", "대기 중"),
    COMMITTED("committed", "실행됨"),
    DISMISSED("dismissed", "취소됨"),
    EXPIRED("expired", "만료됨");

    val isSettled: Boolean
        get() = this != PENDING

    companion object {
        fun fromWire(raw: String?): RoomOwnerCardStatus {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: PENDING
        }
    }
}

@Serializable
enum class RoomCardActionKind(
    val wire: String,
    val labelKo: String,
    val settledLabelKo: String,
) {
    SAVE_RESEARCH_ARTIFACT("save_research_artifact", "리서치 문서 저장", "문서 저장 완료"),
    GENERATE_WIREFRAME_PREVIEW("generate_wireframe_preview", "와이어프레임 프리뷰 생성", "프리뷰 생성 완료"),
    START_CODING_NEW_BRANCH("start_coding_new_branch", "새 브랜치로 코딩 시작", "새 브랜치 작업 준비됨"),
    CREATE_NEW_PROJECT("create_new_project", "새 프로젝트 만들기", "새 프로젝트 준비됨"),
    CONTINUE_WITH_BOT("continue_with_bot", "담당 봇과 이어가기", "1:1 대화로 이어감"),
    DISMISS("dismiss", "닫기", "취소됨");

    companion object {
        fun fromWire(raw: String?): RoomCardActionKind? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }
    }
}

@Serializable
enum class RoomSendMode(
    val wire: String,
    val labelKo: String,
) {
    STEER("steer", "진행 중 방향 전달"),
    QUEUE("queue", "대기열에 추가"),
    STOP_AND_SEND("stop_and_send", "멈추고 새로 보내기");

    companion object {
        fun fromWire(raw: String?): RoomSendMode? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }
    }
}

@Immutable
@Serializable
data class RoomOwnerCardOption(
    val optionId: String,
    val actionKind: RoomCardActionKind,
    val label: String,
    val description: String? = null,
    val botId: String? = null,
    val params: ImmutableMap<String, String> = persistentMapOf(),
    val claims: DecisionOptionClaims = DecisionOptionClaims(),
)

@Immutable
@Serializable
data class RoomOwnerCard(
    val cardId: String,
    val kind: RoomOwnerCardKind = RoomOwnerCardKind.UNKNOWN,
    val roomId: String = "",
    val chainId: String = "",
    val reason: String = "",
    val botId: String? = null,
    val prompt: String? = null,
    val status: RoomOwnerCardStatus = RoomOwnerCardStatus.PENDING,
    val optionsJson: String? = null,
    val options: ImmutableList<RoomOwnerCardOption> = persistentListOf(),
    val expiresAtEpochMs: Long? = null,
    val committedAction: String? = null,
    val committedRef: String? = null,
    val createdAtEpochMs: Long = 0L,
    val seqOrder: Int = 0,
    val evidenceJson: String? = null,
    val evidence: DecisionCardEvidence = DecisionCardEvidence(),
    val hasEmptyEvidenceEnvelope: Boolean = false,
) {
    val evidenceState: RoomCardEvidenceState
        get() = when {
            options.any { !it.claims.isEmpty } || !evidence.isEmpty -> RoomCardEvidenceState.PRESENT
            hasEmptyEvidenceEnvelope || evidenceJson?.let(DecisionEvidenceJsonParser::isEmptyObjectJson) == true -> RoomCardEvidenceState.MISSING_EVIDENCE
            else -> RoomCardEvidenceState.LEGACY
        }

    fun effectiveStatus(nowMs: Long): RoomOwnerCardStatus {
        if (status != RoomOwnerCardStatus.PENDING) return status
        val expires = expiresAtEpochMs ?: return RoomOwnerCardStatus.PENDING
        return if (expires > 0L && nowMs >= expires) {
            RoomOwnerCardStatus.EXPIRED
        } else {
            RoomOwnerCardStatus.PENDING
        }
    }

    fun isActionable(nowMs: Long): Boolean = !effectiveStatus(nowMs).isSettled

    val isManualHalt: Boolean
        get() = kind == RoomOwnerCardKind.HALTED_LOOP && isManualRoomHalt(reason)

    val titleKo: String
        get() = if (isManualHalt) "직접 멈춤" else kind.labelKo

    val reasonKo: String
        get() = when (kind) {
            RoomOwnerCardKind.HALTED_LOOP, RoomOwnerCardKind.HALTED_BUDGET ->
                if (reason.isBlank()) "" else roomHaltReasonKo(reason)
            else -> reason
        }
}

@Immutable
data class RoomCardCommitPrefill(
    val botId: String? = null,
    val displayName: String? = null,
    val prompt: String? = null,
    val projectId: String? = null,
    val projectName: String? = null,
    val branchName: String? = null,
    val task: String? = null,
    val name: String? = null,
    val slug: String? = null,
    val summary: String? = null,
    val starterPrompt: String? = null,
)

@Immutable
data class RoomCardCommitExecution(
    val actionKind: RoomCardActionKind? = null,
    val targetSurface: String? = null,
    val requiresHumanConfirmation: Boolean = false,
    val artifactPath: String? = null,
    val previewPath: String? = null,
    val title: String? = null,
    val prefill: RoomCardCommitPrefill? = null,
    val committedRef: String? = null,
    val delegated: Boolean? = null,
    val afRunId: String? = null,
) {
    fun resolvedBotId(fallbackBotId: String? = null): String? {
        val fromPrefill = prefill?.botId?.trim()?.takeIf { it.isNotEmpty() }
        if (fromPrefill != null) return fromPrefill
        val fromRef = committedRef?.trim()
            ?.takeIf { it.startsWith("bot:") }
            ?.removePrefix("bot:")
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
        if (fromRef != null) return fromRef
        return fallbackBotId?.trim()?.takeIf { it.isNotEmpty() }
    }

    val isAfDelegated: Boolean
        get() = delegated == true && !afRunId.isNullOrBlank()

    val settledFeedbackKo: String
        get() = when (actionKind) {
            RoomCardActionKind.SAVE_RESEARCH_ARTIFACT -> "리서치 문서를 저장했습니다."
            RoomCardActionKind.GENERATE_WIREFRAME_PREVIEW -> "와이어프레임 프리뷰를 생성했습니다."
            RoomCardActionKind.START_CODING_NEW_BRANCH -> if (isAfDelegated) {
                "af 코딩 실행을 시작했습니다 (${afRunId!!.trim()})."
            } else {
                "새 브랜치 작업 초안을 준비했습니다. 데스크톱에서 최종 확인 후 시작하세요."
            }
            RoomCardActionKind.CREATE_NEW_PROJECT -> "새 프로젝트 초안을 준비했습니다. 데스크톱에서 최종 확인 후 생성하세요."
            RoomCardActionKind.CONTINUE_WITH_BOT -> "담당 봇과의 1:1 대화로 이동합니다."
            RoomCardActionKind.DISMISS -> "제안 카드를 닫았습니다."
            null -> "카드 작업을 처리했습니다."
        }
}

@Immutable
data class RoomCardCommitResult(
    val room: RoomSummary,
    val execution: RoomCardCommitExecution? = null,
    val delegated: Boolean? = null,
    val afRunId: String? = null,
)

@Immutable
data class RoomBotHandoff(
    val botId: String,
    val displayName: String? = null,
    val prompt: String? = null,
)

class RoomCardRemoteSettledException(
    val cardId: String,
    val settledStatus: RoomOwnerCardStatus,
    override val message: String,
) : IllegalStateException(message)

@Immutable
data class RoomProgressState(
    val roomId: String,
    val chainId: String? = null,
    val botId: String,
    val displayName: String,
    val provider: String? = null,
    val model: String? = null,
    val hop: Int = 0,
    val maxHops: Int = 0,
    val phase: String = "",
    val label: String = "",
    val heartbeat: Boolean = false,
    val hasOutput: Boolean = false,
    val updatedAtEpochMs: Long = 0L,
) {
    val providerModelBadge: String?
        get() = formatProviderModelBadge(provider, model)
}

@Immutable
data class RoomSendResult(
    val room: RoomSummary? = null,
    val message: RoomMessage? = null,
)

@Immutable
data class RoomMessagesPage(
    val roomId: String,
    val messages: List<RoomMessage> = emptyList(),
    val hasMore: Boolean = false,
    val nextBeforeSeq: String? = null,
    val totalCount: Int? = null,
)

sealed interface DeskRealtimeEvent {
    val timestampEpochMs: Long

    @Immutable
    data class AgentTurnProgress(
        val sessionId: String,
        val turnId: String,
        val label: String,
        val phase: String,
        val heartbeat: Boolean,
        val hasOutput: Boolean,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class AgentTurnTerminal(
        val sessionId: String,
        val turnId: String,
        val status: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SessionUpdated(
        val sessionId: String,
        val status: String? = null,
        override val timestampEpochMs: Long,
        val effectiveAutonomy: String? = null,
        val autonomy: String? = null,
        val pinnedAt: String? = null,
        val archivedAt: String? = null,
        val hasSessionPatch: Boolean = false,
        val hasPinnedField: Boolean = false,
        val hasArchivedField: Boolean = false,
        val provider: String? = null,
        val accountId: String? = null,
        val hasAccountIdField: Boolean = false,
        val hostLoginInUse: Boolean = false,
        val contextHandoff: SessionContextHandoff? = null,
    ) : DeskRealtimeEvent {
        val isActiveTurn: Boolean
            get() = ProjectSessionSummary.isActiveTurnStatus(status)

        val isTerminal: Boolean
            get() = status != null && !isActiveTurn
    }

    @Immutable
    data class SessionWorkItemsUpdated(
        val sessionId: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class ReportedTodoUpdated(
        val sessionId: String,
        val todoList: ReportedTodoList,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SessionFollowupsUpdated(
        val sessionId: String,
        val followups: FollowupList,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SessionToolApprovalsChanged(
        val sessionId: String,
        override val timestampEpochMs: Long,
        val approvalId: String? = null,
        val eventType: String? = null,
        val securityWarning: String? = null,
    ) : DeskRealtimeEvent

    @Immutable
    data class SessionSecretRequestUpdated(
        val sessionId: String,
        val requestId: String,
        val status: SecretRequestStatus,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotApprovalsChanged(
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SwarmBatchUpdated(
        val action: String? = null,
        val projectId: String? = null,
        val batchId: String? = null,
        val planSha: String? = null,
        val state: String? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class WorkTasksUpdated(
        val action: String? = null,
        val projectId: String? = null,
        val sessionId: String? = null,
        val revision: String? = null,
        val at: String? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SubagentItemUpdated(
        val sessionId: String,
        val eventType: String,
        val item: SubagentItem,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotPageUpdated(
        val botId: String,
        val pageId: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class ArtifactCreated(
        val artifactId: String,
        val projectId: String?,
        val sessionId: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SessionSchedulesUpdated(
        val projectId: String?,
        val sessionId: String?,
        val action: String,
        val revision: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SessionAgentsUpdated(
        val action: String? = null,
        val projectId: String? = null,
        val sessionId: String? = null,
        val revision: String? = null,
        val at: String? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotChatProgress(
        val botId: String,
        val conversationId: String,
        val messageId: String,
        val phase: String,
        val label: String,
        val heartbeat: Boolean,
        val hasOutput: Boolean,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotChatMessageTerminal(
        val botId: String,
        val conversationId: String,
        val messageId: String,
        val phase: BotMessagePhase,
        override val timestampEpochMs: Long,
        val contentRevision: Long? = null,
        val isFinal: Boolean? = null,
    ) : DeskRealtimeEvent {
        val isTerminal: Boolean
            get() = phase.isFinal
    }

    @Immutable
    data class RoomMessageReceived(
        val roomId: String,
        val chainId: String? = null,
        val state: String? = null,
        val turnSeq: Int? = null,
        val message: RoomMessage,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomUpdated(
        val roomId: String,
        val name: String? = null,
        val mode: String? = null,
        val state: String? = null,
        val turnOwner: String? = null,
        val turnSeq: Int? = null,
        val hopCount: Int? = null,
        val maxHops: Int? = null,
        val activeChainId: String? = null,
        val haltReason: String? = null,
        val members: List<String>? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomCompleted(
        val roomId: String,
        val chainId: String? = null,
        val state: String = "COMPLETED",
        val turnSeq: Int? = null,
        val hopCount: Int? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomHalted(
        val roomId: String,
        val chainId: String? = null,
        val state: String? = null,
        val reason: String? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomProgressReceived(
        val progress: RoomProgressState,
        override val timestampEpochMs: Long = progress.updatedAtEpochMs,
    ) : DeskRealtimeEvent

    @Immutable
    data class Reconnected(
        val reason: String,
        override val timestampEpochMs: Long,
        val hasConnectionId: Boolean = false,
        val sameConnection: Boolean = false,
    ) : DeskRealtimeEvent

    @Immutable
    data class EstopChanged(val active: Boolean, override val timestampEpochMs: Long) : DeskRealtimeEvent

    @Immutable
    data class PersonalStyleChanged(override val timestampEpochMs: Long) : DeskRealtimeEvent

    @Immutable
    data class PersonalAccessRevoked(override val timestampEpochMs: Long) : DeskRealtimeEvent

    @Immutable
    data class PersonalCapabilityChanged(override val timestampEpochMs: Long) : DeskRealtimeEvent

    @Immutable
    data class Disconnected(
        val reason: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class ProviderFailover(
        val scope: String,
        val reason: String,
        val fromProvider: String,
        val fromAccountLabel: String?,
        val toProvider: String?,
        val toAccountLabel: String?,
        val resetsAt: String?,
        val targetId: String,
        val projectId: String?,
        val title: String?,
        val body: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class ProviderLimitReached(
        val sessionId: String,
        val projectId: String?,
        val provider: String,
        val model: String?,
        val accountId: String?,
        val accountLabel: String?,
        val resetsAt: String?,
        val allBackupsLimited: Boolean,
        val recommendedBackupAccountId: String?,
        val recommendedBackupAccountLabel: String?,
        val message: String,
        val lastPrompt: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SessionDeleted(
        val sessionId: String,
        val projectId: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class InboxChanged(
        val id: String?,
        val status: String?,
        val eventType: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotMemoryChanged(
        val botId: String,
        val noteId: String?,
        val eventType: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotDashboardChanged(
        val botId: String,
        val eventType: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class ScheduleUpdated(
        val action: String?,
        val botId: String?,
        val routineId: String?,
        val automationId: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotRoutineChanged(
        val botId: String?,
        val routineId: String?,
        val eventType: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class AutomationChanged(
        val automationId: String?,
        val botId: String?,
        val projectId: String?,
        val eventType: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class WorkflowChanged(
        val botId: String?,
        val workflowId: String?,
        val workflowRunId: String?,
        val eventType: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class ProjectUpdated(
        val projectId: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SettingsUpdated(
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class ProvidersUpdated(
        val reason: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class SessionLifecycleChanged(
        val sessionId: String,
        val projectId: String?,
        val eventType: String,
        val status: String? = null,
        override val timestampEpochMs: Long,
        val approvalId: String? = null,
        val securityWarning: String? = null,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotUpdated(
        val botId: String?,
        val eventType: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class WorkspaceDomainUpdated(
        val eventType: String,
        val projectId: String?,
        val sessionId: String?,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent
}

fun formatProviderModelBadge(provider: String?, model: String?): String? {
    val cleanProvider = provider?.trim()?.takeIf { it.isNotEmpty() }
    val cleanModel = model?.trim()?.takeIf { it.isNotEmpty() }
    return when {
        cleanProvider != null && cleanModel != null -> "$cleanProvider · $cleanModel"
        cleanModel != null -> cleanModel
        cleanProvider != null -> cleanProvider
        else -> null
    }
}

fun formatRoomDurationBadgeKo(durationMs: Long?): String? {
    val ms = durationMs ?: return null
    if (ms < 0L) return null
    val seconds = when {
        ms == 0L -> 0L
        ms < 1_000L -> 1L
        else -> (ms + 500L) / 1_000L
    }
    return "${seconds}s 작업 완료"
}
