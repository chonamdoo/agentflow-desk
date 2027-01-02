package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

@Immutable
data class BoardCard(
    val id: String,
    val title: String,
    val meta: String,
    val cardState: CardState,
    val waitingKind: WaitingKind,
    val retryAtEpochMs: Long? = null,
    val kindTag: String? = null,
    val source: String = "작업",
    val projectId: String? = null,
    val runId: String? = null,
    val approvalId: String? = null,
    val sessionId: String? = null,
    val avatarSeed: String = id,
    val parallelReview: ParallelReviewProgress? = null,
    val securityWarning: String? = null,
)

enum class BoardFilter(val labelKo: String) {
    ALL("모두"),
    APPROVAL("승인"),
    QUESTION("질문"),
    BATCH("모아 정하기"),
    MERGE("머지");

    fun matches(card: BoardCard): Boolean {
        val kind = card.kindTag?.trim()?.lowercase().orEmpty()
        val isApproval = card.approvalId != null || kind in approvalKinds
        val isBatch = kind in batchKinds || card.cardState == CardState.BLOCKED || card.waitingKind == WaitingKind.CONTROLLER
        val isMerge = card.cardState == CardState.READY_TO_MERGE ||
            kind in mergeKinds ||
            kind.contains("merge")
        return when (this) {
            ALL -> true
            APPROVAL -> isApproval
            QUESTION -> kind == "question" || (
                card.runId != null &&
                    card.cardState == CardState.NEEDS_YOU &&
                    card.waitingKind == WaitingKind.HUMAN &&
                    !isApproval &&
                    !isMerge &&
                    !isBatch
                )
            BATCH -> isBatch
            MERGE -> isMerge
        }
    }

    companion object {
        private val approvalKinds = setOf(
            "approval",
            "spec_approval",
            "승인",
            "설계 승인",
        )
        private val mergeKinds = setOf(
            "pr_review",
            "pr",
            "ready_to_merge",
            "머지",
        )
        private val batchKinds = setOf(
            "conflict",
            "triage",
            "run_failed",
            "attach_failed",
            "attach_stalled",
            "cleanup_failed",
            "setup_change",
            "handover",
            "escalated",
        )
    }
}

data class BoardChip(val filter: BoardFilter, val count: Int)

data class BoardView(
    /** Cards that need a person or a decision; the board title counts these. */
    val attention: List<BoardCard>,
    /** provider_backoff cards: in-flight handling, never drawn as failures. */
    val notFailures: List<BoardCard>,
    val chips: List<BoardChip>,
    val titleCount: Int,
)

object BoardProjection {
    private val attentionStates = setOf(
        CardState.NEEDS_YOU,
        CardState.BLOCKED,
        CardState.READY_TO_MERGE,
        CardState.PR_OPEN,
        CardState.ABORTING,
    )

    fun isAttention(card: BoardCard): Boolean =
        card.waitingKind != WaitingKind.PROVIDER_BACKOFF &&
            (card.waitingKind != WaitingKind.NONE || card.cardState in attentionStates)

    fun project(cards: List<BoardCard>, filter: BoardFilter): BoardView {
        val notFailures = cards.filter { it.waitingKind == WaitingKind.PROVIDER_BACKOFF }
        val attention = cards.filter(::isAttention)
        val chips = buildList {
            add(BoardChip(BoardFilter.ALL, attention.size))
            BoardFilter.entries.filter { it != BoardFilter.ALL }.forEach { chipFilter ->
                val count = attention.count { chipFilter.matches(it) }
                if (count > 0) add(BoardChip(chipFilter, count))
            }
        }
        val shownAttention = if (filter == BoardFilter.ALL) {
            attention
        } else {
            attention.filter { filter.matches(it) }
        }
        val shownBackoff = if (filter == BoardFilter.ALL) notFailures else emptyList()
        return BoardView(
            attention = shownAttention,
            notFailures = shownBackoff,
            chips = chips,
            titleCount = attention.size,
        )
    }

    data class OngoingCounts(val working: Int, val needsYou: Int)

    fun ongoingCounts(cards: List<BoardCard>): OngoingCounts = OngoingCounts(
        working = cards.count { it.cardState == CardState.WORKING },
        needsYou = cards.count { it.cardState == CardState.NEEDS_YOU },
    )

    fun ongoingText(working: Int, needsYou: Int): String =
        "Nara · ${working}개 실행 중 · 확인 필요 $needsYou"
}

@Immutable
data class ThreadBot(
    val botId: String,
    val displayName: String,
    val subtitle: String,
    val cardState: CardState,
    val characterState: BotCharacterState,
    val pendingCount: Int,
    val identitySeed: String = botId,
)

@Immutable
data class RoomSummary(
    val roomId: String,
    val name: String,
    val mode: String,
    val memberCount: Int,
    val turnSeq: Int,
    val maxHops: Int,
    val chainStatus: String,
    val state: String = "",
    val coordinatorBotId: String? = null,
    val turnOwner: String? = null,
    val hopCount: Int = 0,
    val standupNextIndex: Int = 0,
    val policyEpoch: Int = 1,
    val taint: Int = 0,
    val starterPrompt: String? = null,
    val haltReason: String? = null,
    val activeChainId: String? = null,
    val interruptRequested: Boolean = false,
    val inRoomHandoff: Boolean = false,
    val members: List<String> = emptyList(),
    val memberDetails: List<RoomMemberDetail> = emptyList(),
    val messages: List<RoomMessage> = emptyList(),
    val activeChainTokensUsed: Long = 0L,
    val activeChainTokenBudget: Long = 0L,
    val ownerCards: List<RoomOwnerCard> = emptyList(),
    val workspacePath: String? = null,
    val workspaceLabel: String? = null,
    val replyProgress: RoomReplyProgress? = null,
) {
    val effectiveMemberCount: Int
        get() = when {
            memberCount > 0 -> memberCount
            members.isNotEmpty() -> members.size
            memberDetails.isNotEmpty() -> memberDetails.size
            else -> 0
        }

    val isAwaitingOwner: Boolean
        get() = chainStatus.equals("awaiting_owner", ignoreCase = true) ||
            state.equals("AWAITING_OWNER", ignoreCase = true)

    val isRunning: Boolean
        get() = !isAwaitingOwner && (
            chainStatus.equals("running", ignoreCase = true) ||
                state.uppercase() in setOf("TURN_ACTIVE", "ROUTING", "RUNNING", "ACTIVE")
            )

    val isCompleted: Boolean
        get() = chainStatus.equals("completed", ignoreCase = true) ||
            state.equals("COMPLETED", ignoreCase = true)

    val isHalted: Boolean
        get() = chainStatus.equals("halted", ignoreCase = true) ||
            state.uppercase() in setOf("HALTED_LOOP", "HALTED_BUDGET", "ESTOPPED", "HALTED", "STOPPED", "PAUSED")

    val isHaltedBudget: Boolean
        get() = state.equals("HALTED_BUDGET", ignoreCase = true)

    val isHaltedLoop: Boolean
        get() = state.equals("HALTED_LOOP", ignoreCase = true)

    val isManualHalt: Boolean
        get() = isHaltedLoop && isManualRoomHalt(haltReason)

    val isEstopped: Boolean
        get() = state.equals("ESTOPPED", ignoreCase = true)

    val isArchived: Boolean
        get() = chainStatus.equals("archived", ignoreCase = true) ||
            state.equals("ARCHIVED", ignoreCase = true)

    val canSendMessage: Boolean
        get() = !isArchived && !isHalted

    val canResume: Boolean
        get() = isHalted && !isArchived && !isEstopped

    val hasTokenBudget: Boolean
        get() = activeChainTokenBudget > 0L

    fun pendingOwnerCards(nowMs: Long): List<RoomOwnerCard> =
        ownerCards.filter { it.isActionable(nowMs) }

    fun pendingAskOwnerCard(nowMs: Long): RoomOwnerCard? =
        ownerCards.lastOrNull { it.kind == RoomOwnerCardKind.ASK_OWNER && it.isActionable(nowMs) }

    val effectiveHopCount: Int
        get() = if (hopCount > 0) hopCount else turnSeq

    val modeLabelKo: String
        get() = when (mode.trim().lowercase()) {
            "roundtable" -> "자유 토론"
            "pipeline" -> "순차 협업"
            "coordinator" -> "진행자 중심"
            "standup" -> "스탠드업"
            "" -> "그룹 대화"
            else -> mode.trim()
        }

    val stateLabelKo: String
        get() = when {
            isAwaitingOwner -> "확인 대기"
            isRunning -> "진행 중"
            isCompleted -> "완료"
            isHaltedBudget -> "예산 중단"
            isManualHalt -> "직접 멈춤"
            isHaltedLoop -> "반복 중단"
            isHalted -> "멈춤"
            isArchived -> "보관됨"
            else -> "준비됨"
        }

    val stateTone: StatusTone
        get() = when {
            isManualHalt -> StatusTone.IDLE
            isHalted -> StatusTone.FAILED
            isArchived -> StatusTone.IDLE
            else -> StatusTone.DONE
        }

    val detailLine: String
        get() {
            val count = effectiveMemberCount
            return when {
                isAwaitingOwner -> "확인 대기 · ${count}명 참여"
                isRunning -> "진행 중 · ${count}명 · ${effectiveHopCount}/${maxHops}단계"
                isCompleted -> "완료 · ${count}명 참여"
                isHalted -> "멈춤 · ${count}명 참여"
                else -> "${count}명 참여"
            }
        }
}

enum class NotificationFilter(val labelKo: String) {
    ALL("전체"),
    UNREAD("안 읽음"),
    ERROR("오류"),
}

@Immutable
data class NotificationEntry(
    val id: String,
    val title: String,
    val kindTag: String,
    val createdAtEpochMs: Long,
    val isOpen: Boolean,
    val isError: Boolean,
    val cardState: CardState,
    val sessionId: String? = null,
    val rawKind: String = kindTag,
    val projectId: String? = null,
    val requestId: String? = null,
    val securityWarning: String? = null,
) {
    val isWorkTaskRequest: Boolean
        get() = id.startsWith(WORK_TASK_REQUEST_PREFIX) ||
            requestId?.startsWith(WORK_TASK_REQUEST_PREFIX) == true
}

data class NotificationChip(val filter: NotificationFilter, val count: Int)

data class NotificationView(
    val entries: List<NotificationEntry>,
    val chips: List<NotificationChip>,
    val unreadCount: Int,
)

object NotificationProjection {
    /** `lastReadEpochMs` is the device-local read cursor; an entry is unread when it is open and newer. */
    fun isUnread(entry: NotificationEntry, lastReadEpochMs: Long): Boolean =
        entry.isOpen && entry.createdAtEpochMs > lastReadEpochMs

    fun project(
        entries: List<NotificationEntry>,
        filter: NotificationFilter,
        lastReadEpochMs: Long,
    ): NotificationView {
        val sorted = entries.sortedByDescending { it.createdAtEpochMs }
        val unread = sorted.count { isUnread(it, lastReadEpochMs) }
        val errors = sorted.count { it.isError }
        val chips = buildList {
            add(NotificationChip(NotificationFilter.ALL, sorted.size))
            if (unread > 0) add(NotificationChip(NotificationFilter.UNREAD, unread))
            if (errors > 0) add(NotificationChip(NotificationFilter.ERROR, errors))
        }
        val effective = if (chips.any { it.filter == filter }) filter else NotificationFilter.ALL
        val shown = when (effective) {
            NotificationFilter.ALL -> sorted
            NotificationFilter.UNREAD -> sorted.filter { isUnread(it, lastReadEpochMs) }
            NotificationFilter.ERROR -> sorted.filter { it.isError }
        }
        return NotificationView(shown, chips, unread)
    }

    /** Fixed push body: no amounts, recipients or hashes. */
    fun pushBody(botName: String, kindLabel: String): String = "$botName: $kindLabel 승인 필요"
}

data class EvidenceTarget(
    val runId: String,
    val projectId: String,
    val title: String,
    val cardState: CardState,
    val sessionId: String?,
    val headSha: String?,
    val actions: List<AfActionRef>,
    val parallelReview: ParallelReviewProgress? = null,
    val stopReason: AttachStopReason? = null,
)

data class VisualEvidence(
    val evidenceId: String,
    val artifactId: String,
    val kindLabel: String,
    val sha256: String,
    val capturedAt: String,
)

/** Image bytes plus what the host and this phone computed. `matchesRecorded` is false when the hash differs from the recorded one. */
class EvidenceImage(
    val bytes: ByteArray,
    val mimeType: String,
    val sha256: String,
    val matchesRecorded: Boolean,
)

data class RunDoneFacts(
    val afRunId: String,
    val verified: Boolean,
    val headCommitSha: String?,
    val cardState: String,
)

data class EvidenceDetail(
    val target: EvidenceTarget,
    val files: List<RunDiffFile>,
    val diffUnavailableReason: String?,
    val visual: List<VisualEvidence>,
    val runDone: RunDoneFacts?,
    val riskBriefing: DiffRiskBriefing? = null,
)

/** Counts read from the snapshot, written as plain sentences. This is an app-side tally, not an agent report. */
object BriefingSummary {
    fun lines(cards: List<BoardCard>, approvals: List<BotApprovalItem>, nowMs: Long): List<String> {
        val needsYou = cards.count { it.cardState == CardState.NEEDS_YOU }
        val ready = cards.count { it.cardState == CardState.READY_TO_MERGE }
        val prOpen = cards.count { it.cardState == CardState.PR_OPEN }
        val blocked = cards.count { it.cardState == CardState.BLOCKED }
        val working = cards.count { it.cardState == CardState.WORKING }
        val backoff = cards.count { it.waitingKind == WaitingKind.PROVIDER_BACKOFF }
        return buildList {
            if (needsYou > 0) add("확인 필요 ${needsYou}건이 기다립니다.")
            approvals.filter { it.createdAtEpochMs > 0 && !it.stoppedRun }.minByOrNull { it.createdAtEpochMs }?.let {
                val minutes = ((nowMs - it.createdAtEpochMs) / 60_000L).coerceAtLeast(0)
                add("가장 오래 기다린 확인은 ${it.botDisplayName} 봇의 ${it.descriptor.actionClass.kindLabelKo}이고 ${DurationLabel.minutes(minutes)}째입니다.")
            }
            if (ready > 0) add("머지 준비 ${ready}건.")
            if (prOpen > 0) add("PR 열림 ${prOpen}건.")
            if (blocked > 0) add("막힘 ${blocked}건.")
            if (working > 0) add("실행 중 ${working}건.")
            if (backoff > 0) add("프로바이더 한도로 재시도를 기다리는 작업 ${backoff}건은 실패가 아닙니다.")
            if (isEmpty()) add("지금 처리할 항목이 없습니다.")
        }
    }
}

object DurationLabel {
    fun minutes(total: Long): String = when {
        total < 1 -> "1분 미만"
        total < 60 -> "${total}분"
        total < 60 * 24 -> "${total / 60}시간"
        else -> "${total / (60 * 24)}일"
    }
}

/** Decides which pending approvals still need an alert. The server stays the source of what is pending. */
object ApprovalAlertPolicy {
    fun newApprovals(approvals: List<BotApprovalItem>, alreadyNotified: Set<String>): List<BotApprovalItem> =
        approvals.filter { it.approvalId !in alreadyNotified }

    /** Keep only ids that are still pending, so a re-opened approval can alert again. */
    fun retain(approvals: List<BotApprovalItem>, notified: Set<String>): Set<String> =
        notified.intersect(approvals.map { it.approvalId }.toSet())
}
