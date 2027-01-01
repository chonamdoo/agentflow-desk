package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.saveable.rememberSaveable
import com.agentflow.mobile.core.model.roomHaltReasonKo
import com.agentflow.mobile.domain.repository.HeldExecutionState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.LocalTurnJumpBookmarkStore
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerActionSurface
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerMenuGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraAnswerMenuItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraMessageActionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraMessageToastHost
import com.agentflow.mobile.core.designsystem.components.nara.NaraSelectionQuoteScope
import com.agentflow.mobile.core.designsystem.components.nara.NaraTranscriptEntry
import com.agentflow.mobile.core.designsystem.components.nara.NaraTurnJumpRail
import com.agentflow.mobile.core.designsystem.components.nara.SentMessageCopyButton
import com.agentflow.mobile.core.designsystem.components.nara.copyTextHonestly
import com.agentflow.mobile.core.designsystem.components.nara.extractRoomTurnJumpItems
import com.agentflow.mobile.core.designsystem.components.nara.formatTranscriptJson
import com.agentflow.mobile.core.designsystem.components.nara.formatTranscriptMarkdown
import com.agentflow.mobile.core.designsystem.components.nara.isValidTurnJumpScopeKey
import com.agentflow.mobile.core.designsystem.components.nara.rememberNaraSelectionController
import com.agentflow.mobile.core.designsystem.components.nara.showNaraMessageToast
import com.agentflow.mobile.core.designsystem.components.nara.turnJumpScopeForRoom
import com.agentflow.mobile.core.model.appendQuotedReply
import kotlinx.coroutines.launch
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.components.BotToolActivityStrip
import com.agentflow.mobile.core.designsystem.components.CopyTextButton
import com.agentflow.mobile.core.designsystem.components.DecisionCardDefaults
import com.agentflow.mobile.core.designsystem.components.DecisionCardEvidenceHeader
import com.agentflow.mobile.core.designsystem.components.DecisionMissingEvidenceRow
import com.agentflow.mobile.core.designsystem.components.DecisionOptionCard
import com.agentflow.mobile.core.designsystem.components.DecisionRecommendationBanner
import com.agentflow.mobile.core.designsystem.components.DecisionTriangulationSection
import com.agentflow.mobile.core.designsystem.components.DecisionUnverifiedSection
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.MarkdownBlock
import com.agentflow.mobile.core.designsystem.components.MarkdownBlocks
import com.agentflow.mobile.core.designsystem.components.MarkdownParser
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.WORKING_LATE_THRESHOLD_MS
import com.agentflow.mobile.core.designsystem.components.WorkingBotSubject
import com.agentflow.mobile.core.designsystem.components.WorkingCard
import com.agentflow.mobile.core.designsystem.components.WorkingCardModel
import com.agentflow.mobile.core.designsystem.components.WorkingCopy
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.components.WorkingStatus
import com.agentflow.mobile.core.designsystem.components.WorkingStep
import com.agentflow.mobile.core.designsystem.components.WorkingStepKind
import com.agentflow.mobile.core.designsystem.components.WorkingStepState
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.DecisionEvidenceSanitizer
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.components.AttachmentUploadProgressCard
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.ui.components.ChatAttachmentSheet
import com.agentflow.mobile.ui.components.ComposerPickerChip
import com.agentflow.mobile.ui.components.ConversationDisconnectedNote
import com.agentflow.mobile.ui.components.ConversationLoadingSkeleton
import com.agentflow.mobile.ui.components.OlderMessagesButton
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.hidesScrollToEnd
import com.agentflow.mobile.ui.components.rememberChatAttachmentPicker
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardCommitExecution
import com.agentflow.mobile.core.model.RoomCardEvidenceState
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.core.model.RoomOwnerCard
import com.agentflow.mobile.core.model.RoomOwnerCardKind
import com.agentflow.mobile.core.model.RoomOwnerCardOption
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.formatProviderModelBadge
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.RoomMemberEdit
import com.agentflow.mobile.domain.mvi.editSource
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.domain.repository.PendingRoomDelivery
import com.agentflow.mobile.ui.components.ChatScreenList
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.coroutines.delay

internal val CANONICAL_ROOM_MODE_OPTIONS: List<Pair<String, String>> = listOf(
    "coordinator" to "진행자 중심",
    "pipeline" to "순차 협업",
    "standup" to "스탠드업",
)

private data class RecommendedRoomPreset(
    val title: String,
    val mode: String,
)

private val RECOMMENDED_ROOM_PRESETS: List<RecommendedRoomPreset> = listOf(
    RecommendedRoomPreset("아이템 발굴 → PRD → 심플 앱/웹 빌드", "pipeline"),
    RecommendedRoomPreset("아이디어 → PRD → 구현 리뷰 파이프라인", "pipeline"),
    RecommendedRoomPreset("신사업·기능 검증 파이프라인", "pipeline"),
    RecommendedRoomPreset("런칭 전 최종 점검실 (Go / No-Go)", "standup"),
)

internal fun isRoomEligibleBot(bot: BotSummary): Boolean = isRoomEligible(bot.slug, bot.role)

private fun isRoomEligible(rawSlug: String, rawRole: String): Boolean {
    val slug = rawSlug.trim().lowercase()
    val role = rawRole.trim().lowercase()
    val isScheduleOnly = slug in setOf("scheduler", "schedule", "cron") ||
        slug.startsWith("schedule-") ||
        slug.startsWith("scheduler-") ||
        slug.startsWith("routine-") ||
        slug.startsWith("cron-") ||
        slug.startsWith("daily-watch") ||
        slug.startsWith("repo-watch") ||
        slug.startsWith("competitor-watch") ||
        role in setOf("schedule_only", "routine_only") ||
        role.contains("스케줄 전용") ||
        role.contains("예약 실행 전용") ||
        role.contains("자동 감시 전용")
    return !isScheduleOnly
}

private val MENTION_REGEX = Regex("@[^\\s@]+")

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun RoomThreadScreen(
    state: RoomThreadUiState,
    installedBots: ImmutableList<BotSummary>,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    nowMs: Long,
    onEditInput: (String) -> Unit,
    onAddAttachment: (ChatAttachmentDraft) -> Unit = {},
    onRemoveAttachment: (String) -> Unit = {},
    onAttachmentError: (String) -> Unit = {},
    onInsertMention: (String) -> Unit,
    onSendMessage: () -> Unit,
    onCheckExecution: ((RoomDeliveryContext, String, Boolean) -> Unit)? = null,
    onRetryDelivery: (PendingRoomDelivery) -> Unit,
    onResumeDelivery: (PendingRoomDelivery, String) -> Unit = { _, _ -> },
    onDiscardDelivery: (PendingRoomDelivery) -> Unit,
    onSelectSendMode: (RoomSendMode) -> Unit = {},
    onSelectReplyTarget: (RoomReplyTarget) -> Unit = {},
    onReplyToBot: (botId: String, botName: String) -> Unit = { botId, botName ->
        onSelectReplyTarget(RoomReplyTarget.Bot(botId = botId, botName = botName))
    },
    onToggleDeepDrill: () -> Unit = {},
    onResumeRoom: (String?) -> Unit = {},
    onCommitOwnerCard: (
        card: RoomOwnerCard,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: Map<String, String>?,
    ) -> Unit = { _, _, _, _ -> },
    onDismissCommitHandoff: () -> Unit = {},
    onEditMembers: ((Boolean) -> Unit)? = null,
    onUpdateRoom: (RoomMemberEdit) -> Unit,
    onStopRoom: () -> Unit,
    onStopBot: ((String) -> Unit)? = null,
    onLoadOlderMessages: () -> Unit = {},
    onRetry: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    authExpired: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val room = state.room
    val canMutate = MobileScope.isMobileOwner(scope) &&
        !estopActive &&
        hostMode != HostMode.QUARANTINE &&
        hostMode != HostMode.ADOPTING
    val canStartDelivery = state.delivery != null && state.delivery?.roomId == state.roomId && state.pending == null
    val connectionLost = state.isConnectionLost || HomeBriefingHelpers.isConnectivityError(state.errorMessage)
    val canEditMembers = canMutate && !authExpired && !state.isAccessForbidden
    val currentEditMembers by rememberUpdatedState(onEditMembers)
    DisposableEffect(state.roomId) {
        onDispose { currentEditMembers?.invoke(false) }
    }
    val composerFocusRequester = remember(room?.roomId) { FocusRequester() }

    val botsById = remember(installedBots) { installedBots.associateBy { it.botId } }
    val memberBots = remember(room?.members, room?.memberDetails, room?.isRunning, room?.turnOwner, installedBots, estopActive) {
        val memberIds = room?.members.orEmpty().ifEmpty {
            room?.memberDetails.orEmpty().map { it.botId }
        }
        memberIds.map { id ->
            roomParticipant(id, botsById[id], room, estopActive)
        }.toImmutableList()
    }
    val activeMemberBots = remember(memberBots) { memberBots.filter { it.isActiveMember } }
    val activeMemberBotIds = remember(activeMemberBots) { activeMemberBots.mapTo(mutableSetOf()) { it.botId } }

    var liveNowMs by remember(room?.roomId, state.activeProgress?.botId, state.activeProgress?.chainId) {
        mutableStateOf(maxOf(nowMs, System.currentTimeMillis()))
    }
    val progressStartedAtMs = remember(room?.roomId, state.activeProgress?.botId, state.activeProgress?.chainId) {
        state.activeProgress?.updatedAtEpochMs?.takeIf { it > 0L } ?: maxOf(nowMs, System.currentTimeMillis())
    }
    val visibleAwaitingSinceMs = state.awaitingReplySinceMs?.takeIf {
        !RoomThreadReducer.isAwaitingReplyExpired(it, liveNowMs)
    }
    val isLiveActive = room?.isRunning == true || state.activeProgress != null || visibleAwaitingSinceMs != null
    LaunchedEffect(isLiveActive, room?.roomId) {
        if (!isLiveActive) {
            liveNowMs = maxOf(nowMs, System.currentTimeMillis())
            return@LaunchedEffect
        }
        while (true) {
            liveNowMs = System.currentTimeMillis()
            delay(1_000L)
        }
    }

    val lifecycleOwner = LocalLifecycleOwner.current
    val currentOnRetry by rememberUpdatedState(onRetry)
    DisposableEffect(lifecycleOwner, room?.roomId) {
        var sawStop = false
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_STOP -> sawStop = true
                Lifecycle.Event.ON_RESUME -> if (sawStop) {
                    sawStop = false
                    currentOnRetry()
                }
                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    val workingCard = remember(state.activeProgress, visibleAwaitingSinceMs, room, memberBots, liveNowMs, progressStartedAtMs) {
        val progress = state.activeProgress
        val awaitingSinceMs = visibleAwaitingSinceMs
        when {
            progress != null -> buildRoomProgressWorkingCard(
                progress = progress,
                nowMs = liveNowMs,
                startedAtMs = progressStartedAtMs,
                identitySeed = memberBots.firstOrNull { it.botId == progress.botId }?.avatarSeed ?: progress.botId,
            )
            awaitingSinceMs != null && room != null -> buildRoomAwaitingWorkingCard(
                roomId = room.roomId,
                sinceMs = awaitingSinceMs,
                nowMs = liveNowMs,
            )
            else -> null
        }
    }

    val stoppableProgress = state.activeProgress?.takeIf {
        onStopBot != null && canMutate && !state.isStopping && it.botId.isNotBlank()
    }
    var confirmingStopBotId by rememberSaveable(
        room?.roomId,
        stoppableProgress?.chainId,
        stoppableProgress?.hop,
        stoppableProgress?.botId,
    ) { mutableStateOf<String?>(null) }
    stoppableProgress?.takeIf { it.botId == confirmingStopBotId }?.let { progress ->
        NaraAlert(
            spec = NaraAlertSpec(
                title = "${progress.displayName.ifBlank { progress.botId }} 봇을 멈출까요?",
                body = "지금 응답 중인 이 봇의 실행을 멈춥니다. 다음 봇으로 넘어가지 않고 그룹 대화도 함께 멈추며, 나중에 다시 이어서 실행할 수 있습니다.",
                confirmLabel = "이 봇 멈추기",
                cancelLabel = "취소",
                onConfirm = {
                    confirmingStopBotId = null
                    onStopBot?.invoke(progress.botId)
                },
                onDismiss = { confirmingStopBotId = null },
            ),
            onConfirm = {
                confirmingStopBotId = null
                onStopBot?.invoke(progress.botId)
            },
            onDismiss = { confirmingStopBotId = null },
        )
    }

    val roomParticipantNames = remember(memberBots, installedBots) {
        buildMap {
            installedBots.forEach { bot ->
                if (bot.displayName.isNotBlank()) put(bot.botId, bot.displayName)
            }
            memberBots.forEach { member ->
                if (member.displayName.isNotBlank()) put(member.botId, member.displayName)
            }
        }
    }
    val roomTurnJumpItems = remember(room?.messages, roomParticipantNames) {
        extractRoomTurnJumpItems(room?.messages.orEmpty(), roomParticipantNames)
    }
    val roomTranscriptEntries = remember(room?.messages, roomParticipantNames) {
        room?.messages.orEmpty().mapNotNull { msg ->
            if (msg.isPassSignal || msg.content.isBlank()) return@mapNotNull null
            val role = when {
                msg.isUser -> "user"
                msg.isSystem -> "system"
                else -> "assistant"
            }
            val speaker = when {
                msg.isUser -> "나"
                msg.isSystem -> "시스템"
                else -> {
                    val senderId = msg.senderBotId?.trim().orEmpty()
                    roomParticipantNames[senderId]?.takeIf { it.isNotBlank() } ?: senderId.ifBlank { "봇" }
                }
            }
            val time = if (msg.createdAtEpochMs > 0L) {
                runCatching {
                    java.time.Instant.ofEpochMilli(msg.createdAtEpochMs)
                        .atZone(java.time.ZoneId.systemDefault())
                        .format(java.time.format.DateTimeFormatter.ofPattern("HH:mm"))
                }.getOrDefault("")
            } else {
                ""
            }
            NaraTranscriptEntry(
                role = role,
                speaker = speaker,
                time = time,
                text = msg.content,
            )
        }
    }
    val messageToastHostState = remember { SnackbarHostState() }
    val messageToastScope = rememberCoroutineScope()
    val showMessageToast: (Boolean, String) -> Unit = { ok, msg ->
        messageToastScope.launch {
            showNaraMessageToast(messageToastHostState, msg, isError = !ok)
        }
    }
    val roomConversationKey = room?.roomId ?: state.roomId.orEmpty()
    val roomTurnJumpScopeKey = remember(roomConversationKey) {
        turnJumpScopeForRoom(roomConversationKey)
    }
    val turnJumpBookmarkStore = LocalTurnJumpBookmarkStore.current
    LaunchedEffect(state.isAccessForbidden, roomTurnJumpScopeKey) {
        if (state.isAccessForbidden && isValidTurnJumpScopeKey(roomTurnJumpScopeKey)) {
            turnJumpBookmarkStore.clearScope(roomTurnJumpScopeKey)
        }
    }
    val canShowRoomTurnJumpRail = room != null &&
        room.roomId.isNotBlank() &&
        room.roomId == state.roomId &&
        !state.isAccessForbidden &&
        !authExpired
    Column(modifier = modifier.fillMaxSize().background(tokens.bg).imePadding()) {
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
        ChatScreenList(
            conversationKey = roomConversationKey,
            hasMessages = room != null && (room.messages.isNotEmpty() || workingCard != null || state.isSending),
            modifier = Modifier.fillMaxSize(),
            bottomPadding = AgentFlowSpacing.s5u,
            overlayContent = { listState, resolveKeyIndex, onBeforeJump ->
                if (canShowRoomTurnJumpRail) {
                    NaraTurnJumpRail(
                        items = roomTurnJumpItems,
                        listState = listState,
                        scopeKey = roomTurnJumpScopeKey,
                        conversationKey = roomConversationKey,
                        authExpired = authExpired,
                        scopeRevoked = state.isAccessForbidden,
                        resolveItemIndex = { item -> resolveKeyIndex("rmsg-${item.id}") },
                        scrollKeyForItem = { item -> "rmsg-${item.id}" },
                        onBeforeJump = onBeforeJump,
                    )
                }
            },
        ) {
            item(key = "back", contentType = "back") {
                NaraHead(
                    title = room?.name ?: "그룹 대화",
                    subtitle = null,
                    onBack = onBack,
                    actions = if (room != null && canEditMembers && onEditMembers != null) {
                        listOf(
                            NaraHeadAction(
                                contentDescription = "멤버 편집",
                                icon = DsIcons.EditNote,
                                onClick = { onEditMembers(true) },
                            ),
                        )
                    } else {
                        emptyList()
                    },
                )
            }
            if (room == null) {
                item(key = "room-loading-or-error", contentType = "empty") {
                    if (state.isLoading) {
                        ConversationLoadingSkeleton()
                    } else {
                        EmptyStateCard(
                            title = "그룹 대화를 찾을 수 없습니다",
                            body = state.errorMessage?.let(::formatUserFacingNetworkError)
                                ?: "다시 시도하거나 목록으로 돌아가세요.",
                            actionLabel = "다시 시도",
                            onAction = onRetry,
                        )
                    }
                }
                return@ChatScreenList
            }
            item(key = "room-header", contentType = "room-header") {
                RoomHeaderSection(
                    room = room,
                    participants = memberBots,
                )
            }
            val haltReason = room.haltReason
            val hasHaltedOwnerCard = room.ownerCards.any {
                (it.kind == RoomOwnerCardKind.HALTED_LOOP || it.kind == RoomOwnerCardKind.HALTED_BUDGET) &&
                    it.isActionable(liveNowMs)
            }
            val haltReasonOnCard = room.ownerCards.any {
                (it.kind == RoomOwnerCardKind.HALTED_LOOP || it.kind == RoomOwnerCardKind.HALTED_BUDGET) &&
                    it.isActionable(liveNowMs) && it.reasonKo.isNotBlank()
            }
            if (!haltReason.isNullOrBlank() && !haltReasonOnCard) {
                item(key = "room-halt-reason", contentType = "notice") {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        NoticeBox(
                            title = when {
                                room.isHaltedBudget -> "토큰 예산 한도로 멈췄습니다"
                                room.isManualHalt -> "그룹 대화를 직접 멈췄습니다"
                                else -> "그룹 대화가 멈췄습니다"
                            },
                            body = roomHaltReasonKo(haltReason),
                            tone = if (room.isManualHalt) NoticeTone.INFO else NoticeTone.WARN,
                        )
                        if (room.canResume && !hasHaltedOwnerCard && canMutate && canStartDelivery) {
                            PrimaryActionButton(
                                label = if (state.isSending) "재개하는 중…" else "다시 이어서 실행",
                                onClick = { onResumeRoom(null) },
                                enabled = !state.isSending,
                            )
                        }
                    }
                }
            }
            val commitHandoff = state.pendingCommitHandoff
            if (commitHandoff != null) {
                item(key = "room-commit-handoff", contentType = "notice") {
                    RoomCommitHandoffCard(
                        execution = commitHandoff,
                        onDismiss = onDismissCommitHandoff,
                    )
                }
            }
            if (room.ownerCards.isNotEmpty()) {
                items(
                    items = room.ownerCards,
                    key = { "rcard-" + it.cardId },
                    contentType = { "rcard-" + it.kind.wire },
                ) { card ->
                    val effectiveStatus = card.effectiveStatus(liveNowMs)
                    val botDisplayName = remember(card.botId, memberBots) {
                        card.botId?.let { id -> memberBots.firstOrNull { it.botId == id }?.displayName ?: id }
                    }
                    val onResume = remember(onResumeRoom) { { onResumeRoom(null) } }
                    val onCommitOption = remember(card, onCommitOwnerCard) {
                        { option: RoomOwnerCardOption ->
                            onCommitOwnerCard(
                                card,
                                option.actionKind,
                                option.optionId,
                                option.params.takeIf { it.isNotEmpty() },
                            )
                        }
                    }
                    val onDismissCard = remember(card, onCommitOwnerCard) {
                        { onCommitOwnerCard(card, RoomCardActionKind.DISMISS, null, null) }
                    }
                    RoomOwnerCardView(
                        card = card,
                        botDisplayName = botDisplayName,
                        effectiveStatus = effectiveStatus,
                        canMutate = canMutate,
                        canResumeRoom = room.canResume && canStartDelivery,
                        isRoomEstopped = room.isEstopped,
                        isCommitting = card.cardId in state.committingCardIds,
                        isResuming = state.isSending,
                        onResume = onResume,
                        onCommitOption = onCommitOption,
                        onDismissCard = onDismissCard,
                        modifier = Modifier.hidesScrollToEnd(card.isActionable(liveNowMs)),
                    )
                }
            }
            val roomErrorMessage = state.errorMessage
            if (roomErrorMessage != null && !connectionLost) {
                item(key = "room-error", contentType = "notice") {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        NoticeBox(
                            title = "그룹 대화 알림",
                            body = formatUserFacingNetworkError(roomErrorMessage),
                            tone = NoticeTone.DANGER,
                        )
                        SecondaryActionButton(
                            label = if (state.isLoading) "다시 시도하는 중…" else "다시 시도",
                            onClick = onRetry,
                            enabled = !state.isLoading,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
            }
            if (room.messages.isEmpty()) {
                item(key = "room-empty-messages", contentType = if (state.isLoading) "loading" else "notice") {
                    if (state.isLoading) {
                        ConversationLoadingSkeleton()
                    } else {
                        NoticeBox(
                            title = "그룹 대화를 시작해 보세요",
                            body = "@봇 이름으로 특정 봇을 지정하거나 메시지를 보내면 참여 봇들이 순서대로 답합니다.",
                        )
                    }
                }
            } else {
                if (state.hasMoreMessages) {
                    item(key = "room-load-older", contentType = "load-older") {
                        OlderMessagesButton(
                            isLoading = state.isLoadingOlderMessages,
                            hasFailed = state.olderMessagesLoadFailed,
                            onLoad = onLoadOlderMessages,
                        )
                    }
                }
                items(
                    items = room.messages,
                    key = { "rmsg-" + it.messageId },
                    contentType = { "rmsg-" + it.senderRole },
                ) { message ->
                    RoomMessageRow(
                        message = message,
                        participant = message.senderBotId?.let { botId ->
                            memberBots.firstOrNull { it.botId == botId }
                                ?: botsById[botId]?.let { bot ->
                                    RoomParticipantInfo(
                                        botId = bot.botId,
                                        displayName = bot.displayName,
                                        handle = bot.slug,
                                        avatarSeed = bot.identitySeed,
                                        characterState = bot.characterState,
                                        providerModelBadge = formatProviderModelBadge(bot.provider, bot.model),
                                        isActiveMember = bot.botId in activeMemberBotIds,
                                    )
                                }
                        },
                        activeMemberBotIds = activeMemberBotIds,
                        onReplyToBot = if (canMutate && room.canSendMessage) {
                            { botId, botName ->
                                onReplyToBot(botId, botName)
                                runCatching { composerFocusRequester.requestFocus() }
                            }
                        } else {
                            null
                        },
                        transcriptEntries = roomTranscriptEntries,
                        onFollowUpQuote = if (canMutate && !connectionLost && room.canSendMessage) {
                            { quote ->
                                onEditInput(appendQuotedReply(state.composerInput, quote))
                                runCatching { composerFocusRequester.requestFocus() }
                            }
                        } else {
                            null
                        },
                        onToast = showMessageToast,
                    )
                    room.replyProgress?.pairs?.forEach { pair ->
                        if (pair.originMessageId == message.messageId) {
                            val name = memberBots.firstOrNull { it.botId == pair.recipientId }?.displayName
                                ?: botsById[pair.recipientId]?.displayName ?: pair.recipientId
                            Text(pair.label(name), style = MaterialTheme.typography.labelSmall, color = tokens.fg2)
                        }
                    }
                    val id = message.heldClientMessageId
                    val context = state.delivery
                    if (id != null && context != null && context.roomId == message.roomId && room.roomId == context.roomId) {
                        HeldExecutionCard(
                            status = state.heldExecutions[id],
                            enabled = canMutate && canStartDelivery && !state.isLoading && !state.isSending && onCheckExecution != null,
                        ) { resume -> onCheckExecution?.invoke(context, id, resume) }
                    }
                }
            }
            if (state.isSending) {
                item(key = "room-uploading-card", contentType = "working-card") {
                    AttachmentUploadProgressCard(
                        scopeKey = room.roomId,
                        attachmentCount = state.sendingAttachmentCount,
                    )
                }
            }
            if (workingCard != null) {
                item(key = "room-working-card", contentType = "working-card") {
                    WorkingCard(
                        model = workingCard,
                        onStop = stoppableProgress?.let { progress -> { confirmingStopBotId = progress.botId } },
                    )
                }
            }
            if (room.isCompleted) {
                item(key = "room-completed-followup", contentType = "notice") {
                    NoticeBox(
                        title = "이번 라운드가 완료되었습니다",
                        body = "후속 메시지를 보내면 같은 그룹 대화에서 이어서 진행할 수 있습니다.",
                        tone = NoticeTone.INFO,
                    )
                }
            }
        }
        NaraMessageToastHost(
            hostState = messageToastHostState,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
        )
        }
        if (room != null && connectionLost) {
            ConversationDisconnectedNote(
                hasDraft = state.composerInput.isNotBlank() || state.attachments.isNotEmpty(),
                isReconnecting = state.isLoading,
                onReconnect = onRetry,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
            )
        }
        val pending = state.pending?.takeIf { state.delivery != null && state.delivery?.roomId == state.roomId }
        if (pending != null) {
            NoticeBox(
                title = pending.notice,
                body = if (pending.canRetry) "대화 내역을 확인하세요. 기록을 지우면 이 요청을 다시 보낼 수 없습니다."
                    else "대화 내역을 확인하세요. 보류 기록을 지운 뒤 새 메시지를 작성할 수 있습니다.",
                tone = NoticeTone.WARN,
            )
            if (pending.canRetry && canMutate) {
                val resumableToken = (state.heldExecutions[pending.id] as? HeldExecutionState.Resumable)?.token
                PrimaryActionButton(
                    if (resumableToken != null) "다시 실행" else "전송 상태 확인",
                    {
                        if (resumableToken != null) {
                            onResumeDelivery(pending, resumableToken)
                        } else {
                            onRetryDelivery(pending)
                        }
                    },
                    enabled = !state.isSending,
                )
            }
            SecondaryActionButton("기록 지우기", { onDiscardDelivery(pending) }, enabled = !state.isSending)
        } else if (room != null && room.canSendMessage) {
            if (!canMutate) {
                NoticeBox(
                    title = "지금은 메시지를 보낼 수 없습니다",
                    body = when {
                        !MobileScope.isMobileOwner(scope) -> "보기만 권한으로 연결된 기기입니다. 대화 내용만 볼 수 있습니다."
                        estopActive -> "전체 봇 멈춤이 켜져 있습니다. 멈춤을 해제하면 다시 보낼 수 있습니다."
                        else -> "현재 호스트 상태(${hostMode.labelKo})에서는 보낼 수 없습니다."
                    },
                    modifier = Modifier
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u)
                        .testTag("room-composer-locked"),
                )
            }
            val hasPendingAskOwner = room.pendingAskOwnerCard(liveNowMs) != null
            RoomComposerBar(
                roomKey = room.roomId,
                enabled = canMutate,
                input = state.composerInput,
                attachments = state.attachments,
                isSending = state.isSending,
                canSend = canStartDelivery &&
                    canMutate &&
                    !connectionLost &&
                    !state.isLoading &&
                    (state.composerInput.isNotBlank() || state.attachments.isNotEmpty()) &&
                    !state.isSending,
                isRunning = isLiveActive,
                isStopping = state.isStopping,
                isCompleted = room.isCompleted,
                hasPendingAskOwner = hasPendingAskOwner,
                selectedSendMode = state.selectedSendMode,
                replyTarget = state.replyTarget,
                workspaceLabel = room.workspaceLabel,
                focusRequester = composerFocusRequester,
                deepDrillEnabled = state.deepDrill,
                participants = activeMemberBots,
                onEdit = onEditInput,
                onSelectSendMode = onSelectSendMode,
                onSelectReplyTarget = onSelectReplyTarget,
                onToggleDeepDrill = onToggleDeepDrill,
                onAddAttachment = onAddAttachment,
                onRemoveAttachment = onRemoveAttachment,
                onAttachmentError = onAttachmentError,
                onInsertMention = onInsertMention,
                onSend = onSendMessage,
                onStop = resolveRoomComposerStopAction(
                    canMutate = canMutate,
                    isStopping = state.isStopping,
                    onStopRoom = onStopRoom,
                ),
            )
        }
    }

    val read = state.memberRead
    if (read != null && room != null && read.opening.roomId == room.roomId && onEditMembers != null) {
        key(read.request) {
            val draft = read.source
            val close = { onEditMembers(false) }
            if (draft == null) {
                NaraSheet(
                    title = "그룹 멤버 편집",
                    sheetId = "room-members:${room.roomId}",
                    onDismiss = close,
                ) {
                    Text(
                        if (read.failed) "멤버를 불러오지 못했어요." else "최신 멤버를 확인하고 있어요.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg2,
                    )
                    if (read.failed && canEditMembers) {
                        TextAction(
                            label = "다시 시도",
                            onClick = { onEditMembers(true) },
                            modifier = Modifier.align(Alignment.End).widthIn(min = NaraTouchMetrics.touchTarget),
                        )
                    }
                }
            } else {
                RoomMembersEditSheet(
                    room = room,
                    draft = draft,
                    request = read.request,
                    installedBots = installedBots,
                    estopActive = estopActive,
                    canEdit = canEditMembers,
                    isSaving = state.isUpdating,
                    saveRevision = state.memberSaveRevision,
                    saveError = state.memberSaveError,
                    stale = read.changed || draft.editSource() != room.editSource() || state.needsMemberRefresh ||
                        state.conflictingTurnSeq == draft.turnSeq,
                    onDismiss = close,
                    onSave = onUpdateRoom,
                )
            }
        }
    }
}

@Immutable
internal data class RoomParticipantInfo(
    val botId: String,
    val displayName: String,
    val handle: String,
    val avatarSeed: String,
    val characterState: BotCharacterState,
    val providerModelBadge: String?,
    val isActiveMember: Boolean = true,
)

private fun roomParticipant(
    id: String,
    installed: BotSummary?,
    room: RoomSummary?,
    estopActive: Boolean,
): RoomParticipantInfo {
    val detail = room?.memberDetails?.firstOrNull { it.botId == id }
    val inactiveDetail = detail?.state.equals("paused", ignoreCase = true) ||
        detail?.state.equals("archived", ignoreCase = true) ||
        detail?.state.equals("disabled", ignoreCase = true)
    val active = !inactiveDetail && installed?.isPaused != true
    return RoomParticipantInfo(
        botId = id,
        displayName = installed?.displayName ?: detail?.displayName ?: id,
        handle = installed?.slug?.takeIf { it.isNotBlank() } ?: id,
        avatarSeed = BotIdentity.resolveSeed(installed?.identitySeed ?: detail?.avatarSeed, id),
        characterState = roomMemberState(id, installed, room, estopActive),
        providerModelBadge = detail?.providerModelBadge
            ?: formatProviderModelBadge(installed?.provider, installed?.model),
        isActiveMember = active,
    )
}

private fun roomMemberState(
    id: String,
    installed: BotSummary?,
    room: RoomSummary?,
    estopActive: Boolean,
): BotCharacterState {
    val detail = room?.memberDetails?.firstOrNull { it.botId == id }
    val states = listOfNotNull(detail?.state, installed?.stateRaw).map { it.trim().lowercase() }
    return when {
        estopActive || "estopped" in states || installed?.characterState == BotCharacterState.ESTOPPED ->
            BotCharacterState.ESTOPPED
        installed?.characterState == BotCharacterState.PAUSED || installed?.isPaused == true ||
            states.any { it == "paused" || it == "archived" || it == "disabled" } -> BotCharacterState.PAUSED
        room?.isRunning == true && room.turnOwner == id -> BotCharacterState.WORKING
        else -> installed?.characterState ?: BotCharacterState.IDLE
    }
}

internal fun buildRoomProgressWorkingCard(
    progress: RoomProgressState,
    nowMs: Long,
    startedAtMs: Long,
    identitySeed: String = progress.botId,
): WorkingCardModel {
    val silentMs = if (progress.updatedAtEpochMs > 0L) {
        (nowMs - progress.updatedAtEpochMs).coerceAtLeast(0L)
    } else {
        0L
    }
    val isLate = silentMs >= WORKING_LATE_THRESHOLD_MS
    val status = if (isLate) WorkingStatus.LATE else WorkingStatus.RUNNING
    val stage = when (progress.phase.trim().lowercase()) {
        "writing", "streaming", "output" -> WorkingStage.WRITING
        "tool", "tools", "executing", "running_tool" -> WorkingStage.USING_TOOL
        else -> WorkingStage.THINKING
    }
    val stepLabel = progress.label.trim().takeIf { it.isNotEmpty() }
        ?: if (progress.maxHops > 0) {
            "${progress.hop}/${progress.maxHops}단계 응답 준비 중"
        } else {
            WorkingCopy.STEP_DEFAULT_THINKING
        }
    val detailBadge = progress.providerModelBadge.orEmpty()
    val elapsedMs = (nowMs - startedAtMs).coerceAtLeast(0L)
    return WorkingCardModel(
        id = "room-progress-${progress.roomId}-${progress.botId}",
        bot = WorkingBotSubject.fromSeed(progress.displayName.ifBlank { progress.botId }, identitySeed),
        plain = false,
        stage = stage,
        status = status,
        elapsedMs = elapsedMs,
        steps = listOf(
            WorkingStep(
                id = "room-progress-step-${progress.botId}",
                kind = WorkingStepKind.GENERIC,
                label = WorkingCopy.sanitizeStepLabel(stepLabel),
                detail = detailBadge,
                state = WorkingStepState.RUNNING,
            ),
        ),
        note = if (isLate) {
            WorkingCopy.lateNote((silentMs / 1000L).coerceAtLeast(WORKING_LATE_THRESHOLD_MS / 1000L))
        } else {
            null
        },
        liveHeartbeatLabel = progress.label.trim().takeIf { it.isNotEmpty() },
    )
}

internal const val ROOM_AWAITING_REPLY_LABEL = "응답 준비 중…"

internal fun roomBotMessageBlocks(content: String): List<MarkdownBlock> =
    MarkdownParser.parseBlocks(content, MENTION_REGEX)

internal fun buildRoomAwaitingWorkingCard(
    roomId: String,
    sinceMs: Long,
    nowMs: Long,
): WorkingCardModel {
    val elapsedMs = (nowMs - sinceMs).coerceAtLeast(0L)
    val isLate = elapsedMs >= WORKING_LATE_THRESHOLD_MS
    return WorkingCardModel(
        id = "room-awaiting-$roomId",
        stage = WorkingStage.THINKING,
        status = if (isLate) WorkingStatus.LATE else WorkingStatus.RUNNING,
        elapsedMs = elapsedMs,
        steps = listOf(
            WorkingStep(
                id = "room-awaiting-step-$roomId",
                kind = WorkingStepKind.GENERIC,
                label = ROOM_AWAITING_REPLY_LABEL,
                state = WorkingStepState.RUNNING,
            ),
        ),
        note = if (isLate) WorkingCopy.lateNote(elapsedMs / 1000L) else null,
        liveHeartbeatLabel = ROOM_AWAITING_REPLY_LABEL,
    )
}

internal fun resolveRoomComposerStopAction(
    canMutate: Boolean,
    isStopping: Boolean,
    onStopRoom: () -> Unit,
): (() -> Unit)? = if (canMutate && !isStopping) onStopRoom else null

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RoomHeaderSection(
    room: RoomSummary,
    participants: List<RoomParticipantInfo>,
) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            room.replyProgress?.let { progress ->
                Text(progress.label, style = MaterialTheme.typography.labelSmall, color = tokens.fg2)
            }
        }
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            StatusPill(room.stateLabelKo, room.stateTone)
            StatusPill(room.modeLabelKo, tokens.fg2)
            if (room.maxHops > 0) {
                MonoTag("${room.effectiveHopCount}/${room.maxHops}단계")
            }
            if (room.hasTokenBudget) {
                val budgetLabel = formatTokenBudgetLabel(
                    used = room.activeChainTokensUsed,
                    budget = room.activeChainTokenBudget,
                )
                if (room.isHaltedBudget) {
                    StatusPill(budgetLabel, StatusTone.FAILED)
                } else {
                    MonoTag(budgetLabel)
                }
            }
        }
        if (participants.isNotEmpty()) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                participants.forEach { member ->
                    val isSpeaking = room.isRunning && room.turnOwner == member.botId &&
                        member.characterState == BotCharacterState.WORKING
                    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
                    Row(
                        modifier = Modifier
                            .background(tokens.s2, pillShape)
                            .border(
                                AgentFlowBorder.hairline,
                                if (isSpeaking) tokens.running else tokens.line,
                                pillShape,
                            )
                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        BotAvatar(
                            seed = member.avatarSeed,
                            state = member.characterState,
                            size = AgentFlowComponentSize.avatarSm,
                            ground = tokens.s2,
                        )
                        Text(
                            text = member.displayName,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        member.providerModelBadge?.let { badge ->
                            Text(
                                text = badge,
                                style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                                color = tokens.fg3,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}

internal fun formatTokenBudgetLabel(used: Long, budget: Long): String =
    "토큰 %,d / %,d".format(used.coerceAtLeast(0L), budget.coerceAtLeast(0L))

@Composable
private fun RoomCommitHandoffCard(
    execution: RoomCardCommitExecution,
    onDismiss: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val prefill = execution.prefill
    val title = when (execution.actionKind) {
        RoomCardActionKind.START_CODING_NEW_BRANCH -> "새 브랜치 작업 초안이 준비되었습니다"
        RoomCardActionKind.CREATE_NEW_PROJECT -> "새 프로젝트 초안이 준비되었습니다"
        else -> "데스크톱 확인이 필요합니다"
    }
    val detailLines = buildList {
        execution.afRunId?.takeIf { it.isNotBlank() }?.let { add("실행 ID: $it") }
        prefill?.projectName?.takeIf { it.isNotBlank() }?.let { add("대상 프로젝트: $it") }
        prefill?.branchName?.takeIf { it.isNotBlank() }?.let { add("제안 브랜치: $it") }
        prefill?.name?.takeIf { it.isNotBlank() }?.let { add("프로젝트 이름: $it") }
        prefill?.task?.takeIf { it.isNotBlank() }?.let { add(it) }
        prefill?.summary?.takeIf { it.isNotBlank() }?.let { add(it) }
    }
    val copyableText = prefill?.task ?: prefill?.starterPrompt ?: prefill?.summary
    DsCard(modifier = Modifier.hidesScrollToEnd(true)) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg,
                    modifier = Modifier.weight(1f),
                )
                if (!copyableText.isNullOrBlank()) {
                    CopyTextButton(text = copyableText)
                }
            }
            Text(
                text = execution.settledFeedbackKo,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
            )
            detailLines.forEach { line ->
                Text(
                    text = line,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
            SecondaryActionButton(
                label = "확인",
                onClick = onDismiss,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RoomOwnerCardView(
    card: RoomOwnerCard,
    botDisplayName: String?,
    effectiveStatus: RoomOwnerCardStatus,
    canMutate: Boolean,
    canResumeRoom: Boolean,
    isRoomEstopped: Boolean,
    isCommitting: Boolean,
    isResuming: Boolean,
    onResume: () -> Unit,
    onCommitOption: (RoomOwnerCardOption) -> Unit,
    onDismissCard: () -> Unit,
    modifier: Modifier = Modifier,
    onOpenUrl: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val isSettled = effectiveStatus.isSettled
    val statusTone = when (effectiveStatus) {
        RoomOwnerCardStatus.PENDING -> StatusTone.NEEDS
        RoomOwnerCardStatus.COMMITTED -> StatusTone.DONE
        RoomOwnerCardStatus.DISMISSED -> StatusTone.IDLE
        RoomOwnerCardStatus.EXPIRED -> StatusTone.FAILED
    }
    val evidenceState = card.evidenceState
    val optionLabels = remember(card.options) {
        card.options.associate { DecisionEvidenceSanitizer.cleanText(it.optionId) to it.actionKind.labelKo }.toImmutableMap()
    }
    val recommendation = card.evidence.recommendation
    val recOptionId = recommendation?.optionId?.let(DecisionEvidenceSanitizer::cleanText)
    val triangulation = card.evidence.triangulation
    val splitOptionIds = remember(triangulation) { triangulation?.splitOptionIds ?: persistentSetOf() }
    val actionOptions = remember(card.options) { card.options.filter { it.actionKind != RoomCardActionKind.DISMISS }.toImmutableList() }

    DsCard(modifier = modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                itemVerticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = card.titleKo,
                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg,
                )
                StatusPill(effectiveStatus.labelKo, statusTone)
                if (botDisplayName != null) {
                    MonoTag(botDisplayName)
                }
            }
            val cardPrompt = card.prompt
            if (!cardPrompt.isNullOrBlank()) {
                Text(
                    text = cardPrompt,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg,
                )
            }
            if (card.reasonKo.isNotBlank()) {
                Text(
                    text = card.reasonKo,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
            when (evidenceState) {
                RoomCardEvidenceState.MISSING_EVIDENCE -> DecisionMissingEvidenceRow(Modifier.fillMaxWidth())
                RoomCardEvidenceState.PRESENT -> {
                    DecisionCardEvidenceHeader(Modifier.fillMaxWidth())
                    if (recommendation != null) DecisionRecommendationBanner(recommendation, optionLabels[recOptionId], Modifier.fillMaxWidth(), onOpenUrl)
                    DecisionTriangulationSection(triangulation, Modifier.fillMaxWidth(), optionLabels)
                    if (card.kind != RoomOwnerCardKind.ACTION_PROPOSAL) {
                        DecisionUnverifiedSection(card.evidence.unverified, Modifier.fillMaxWidth(), card.evidence.unverifiedOverflow, optionLabels, card.evidence.groundingSkipped)
                    }
                }
                RoomCardEvidenceState.LEGACY -> Unit
            }
            if ((isSettled || !canMutate) && card.kind == RoomOwnerCardKind.ACTION_PROPOSAL && evidenceState == RoomCardEvidenceState.PRESENT) {
                RoomActionProposalOptionsBlock(actionOptions, true, false, false, recOptionId, splitOptionIds, onCommitOption, onOpenUrl = onOpenUrl)
                DecisionUnverifiedSection(card.evidence.unverified, Modifier.fillMaxWidth(), card.evidence.unverifiedOverflow, optionLabels, card.evidence.groundingSkipped)
            }
            if (isSettled) {
                val settledActionLabel = RoomCardActionKind.fromWire(card.committedAction)?.settledLabelKo
                val settledSummary = if (settledActionLabel != null && settledActionLabel != effectiveStatus.labelKo) {
                    "${effectiveStatus.labelKo} · $settledActionLabel"
                } else {
                    effectiveStatus.labelKo
                }
                MonoTag(settledSummary)
            } else if (!canMutate) {
                Text(
                    text = "보기 전용 기기에서는 실행하거나 재개할 수 없습니다.",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            } else {
                when (card.kind) {
                    RoomOwnerCardKind.HALTED_LOOP,
                    RoomOwnerCardKind.HALTED_BUDGET -> {
                        if (canResumeRoom) {
                            PrimaryActionButton(
                                label = if (isResuming) "재개하는 중…" else "다시 이어서 실행",
                                onClick = onResume,
                                enabled = !isResuming,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        } else {
                            Text(
                                text = if (isRoomEstopped) {
                                    "전체 정지가 해제된 뒤 다시 실행할 수 있습니다."
                                } else {
                                    "현재 상태에서는 다시 실행할 수 없습니다."
                                },
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg3,
                            )
                        }
                    }

                    RoomOwnerCardKind.ACTION_PROPOSAL -> {
                        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
                            RoomActionProposalOptionsBlock(actionOptions, evidenceState == RoomCardEvidenceState.PRESENT, true, isCommitting, recOptionId, splitOptionIds, onCommitOption, onOpenUrl = onOpenUrl)
                            if (evidenceState == RoomCardEvidenceState.PRESENT) {
                                DecisionUnverifiedSection(card.evidence.unverified, Modifier.fillMaxWidth(), card.evidence.unverifiedOverflow, optionLabels, card.evidence.groundingSkipped)
                            }
                            SecondaryActionButton(
                                label = if (isCommitting) "처리 중…" else "닫기",
                                onClick = onDismissCard,
                                enabled = !isCommitting,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }

                    RoomOwnerCardKind.ASK_OWNER -> {
                        Text(
                            text = "아래 입력창에 답변을 보내면 대화가 이어집니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg2,
                        )
                    }

                    RoomOwnerCardKind.UNKNOWN -> Unit
                }
            }
        }
    }
}

@Composable
private fun RoomActionProposalOptionsBlock(
    actionOptions: ImmutableList<RoomOwnerCardOption>,
    evidencePresent: Boolean,
    actionable: Boolean,
    isCommitting: Boolean,
    recommendedOptionId: String?,
    splitOptionIds: ImmutableSet<String>,
    onCommitOption: (RoomOwnerCardOption) -> Unit,
    modifier: Modifier = Modifier,
    onOpenUrl: ((String) -> Unit)? = null,
) {
    if (actionOptions.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        actionOptions.forEachIndexed { idx, option ->
            val canonical = option.actionKind.labelKo
            val btnLabel = if (isCommitting) "처리 중…" else canonical
            val cleanLabel = DecisionEvidenceSanitizer.cleanText(option.label)
            val cleanDesc = DecisionEvidenceSanitizer.cleanText(option.description)
            val secondary = listOfNotNull(cleanLabel.takeIf { it.isNotEmpty() && it != canonical }, cleanDesc.takeIf(String::isNotEmpty)).joinToString(" · ")
            val onOptionClick = remember(option, onCommitOption) { { onCommitOption(option) } }
            if (evidencePresent) {
                val cleanOptId = DecisionEvidenceSanitizer.cleanText(option.optionId)
                val isRec = recommendedOptionId == cleanOptId
                val isSplit = cleanOptId in splitOptionIds
                DecisionOptionCard(
                    titleContent = {
                        when {
                            !actionable -> Text(canonical, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            idx == 0 -> PrimaryActionButton(btnLabel, onOptionClick, enabled = !isCommitting)
                            else -> SecondaryActionButton(btnLabel, onOptionClick, enabled = !isCommitting)
                        }
                    },
                    claims = option.claims,
                    modifier = Modifier.fillMaxWidth(),
                    supportingContent = secondary.takeIf(String::isNotEmpty)?.let { s -> { Text(s, style = MaterialTheme.typography.labelSmall, color = tokens.fg3) } },
                    trailingBadgeContent = if (isRec || isSplit) { { DecisionCardDefaults.OptionBadges(isRec, isSplit) } } else null,
                    onOpenUrl = onOpenUrl,
                )
            } else if (actionable) {
                if (idx == 0) PrimaryActionButton(btnLabel, onOptionClick, enabled = !isCommitting)
                else SecondaryActionButton(btnLabel, onOptionClick, enabled = !isCommitting)
                if (secondary.isNotEmpty()) Text(secondary, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RoomMessageRow(
    message: RoomMessage,
    participant: RoomParticipantInfo?,
    activeMemberBotIds: Set<String> = emptySet(),
    onReplyToBot: ((botId: String, botName: String) -> Unit)? = null,
    transcriptEntries: List<NaraTranscriptEntry> = emptyList(),
    onFollowUpQuote: ((String) -> Unit)? = null,
    onToast: ((ok: Boolean, message: String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    when {
        message.isUser -> {
            val bubbleShape = RoundedCornerShape(AgentFlowRadius.lg)
            val annotated = remember(message.content, tokens.running) {
                buildAnnotatedString {
                    var cursor = 0
                    for (match in MENTION_REGEX.findAll(message.content)) {
                        if (match.range.first > cursor) {
                            append(message.content.substring(cursor, match.range.first))
                        }
                        withStyle(
                            SpanStyle(
                                color = tokens.running,
                                fontWeight = FontWeight.SemiBold,
                            ),
                        ) {
                            append(match.value)
                        }
                        cursor = match.range.last + 1
                    }
                    if (cursor < message.content.length) {
                        append(message.content.substring(cursor))
                    }
                }
            }
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                ) {
                    Box(
                        modifier = Modifier
                            .widthIn(max = AgentFlowComponentSize.composerPanel)
                            .clip(bubbleShape)
                            .background(tokens.s2, bubbleShape)
                            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
                    ) {
                        SelectionContainer {
                            Text(
                                text = annotated,
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg,
                            )
                        }
                    }
                }
                if (message.content.isNotBlank()) {
                    SentMessageCopyButton(
                        text = message.content,
                        messageId = message.messageId,
                        onCopyResult = { ok, msg -> onToast?.invoke(ok, msg) },
                    )
                }
            }
        }
        message.isSystem -> {
            NoticeBox(title = "그룹 안내", body = message.content)
        }
        message.isPassSignal -> {
            val senderName = participant?.displayName ?: message.senderBotId ?: "봇"
            NoticeBox(
                title = "$senderName 차례 넘김",
                body = "추가 의견이 없어 다음 차례로 넘어갔습니다.",
            )
        }
        else -> {
            val senderName = participant?.displayName ?: message.senderBotId ?: "봇"
            val seed = participant?.avatarSeed ?: message.senderBotId ?: message.messageId
            val badge = message.providerModelBadge ?: participant?.providerModelBadge
            val clipboard = LocalClipboard.current
            val copyScope = rememberCoroutineScope()
            val selectionController = rememberNaraSelectionController()
            val notifyToast: (Boolean, String) -> Unit = { ok, msg -> onToast?.invoke(ok, msg) }
            val menuGroups = if (message.content.isNotBlank()) {
                buildList {
                    if (onFollowUpQuote != null) {
                        add(
                            NaraAnswerMenuGroup(
                                title = "이어서 하기",
                                items = listOf(
                                    NaraAnswerMenuItem(
                                        id = "msg-quote",
                                        label = "이 답변으로 이어 묻기",
                                        onClick = {
                                            if (selectionController.hasActiveSelection) {
                                                selectionController.captureSelectedText { selected ->
                                                    selectionController.hide()
                                                    onFollowUpQuote(selected)
                                                    notifyToast(true, NaraMessageActionCopy.QUOTE_SELECTED_TOAST)
                                                }
                                            } else {
                                                onFollowUpQuote(message.content)
                                                notifyToast(true, NaraMessageActionCopy.QUOTE_FULL_TOAST)
                                            }
                                        },
                                    ),
                                ),
                            ),
                        )
                    }
                    val entries = transcriptEntries.ifEmpty {
                        listOf(
                            NaraTranscriptEntry(
                                role = "assistant",
                                speaker = senderName,
                                text = message.content,
                            ),
                        )
                    }
                    add(
                        NaraAnswerMenuGroup(
                            title = "복사하기",
                            items = listOf(
                                NaraAnswerMenuItem(
                                    id = "msg-sel",
                                    label = "선택 영역 복사",
                                    enabled = selectionController.hasActiveSelection,
                                    onClick = {
                                        selectionController.copySelectedText()
                                        selectionController.hide()
                                    },
                                ),
                                NaraAnswerMenuItem(
                                    id = "msg-copy",
                                    label = "답변 복사",
                                    onClick = {
                                        copyScope.launch {
                                            copyTextHonestly(clipboard, message.content, notifyToast)
                                        }
                                    },
                                ),
                                NaraAnswerMenuItem(
                                    id = "msg-md",
                                    label = "대화 전체 · Markdown",
                                    onClick = {
                                        copyScope.launch {
                                            copyTextHonestly(clipboard, formatTranscriptMarkdown(entries), notifyToast)
                                        }
                                    },
                                ),
                                NaraAnswerMenuItem(
                                    id = "msg-json",
                                    label = "대화 전체 · JSON",
                                    onClick = {
                                        copyScope.launch {
                                            copyTextHonestly(clipboard, formatTranscriptJson(entries), notifyToast)
                                        }
                                    },
                                ),
                            ),
                        ),
                    )
                }
            } else {
                emptyList()
            }
            NaraAnswerActionSurface(
                messageId = message.messageId,
                groups = menuGroups,
                selectionActive = selectionController.hasActiveSelection,
                onMenuOpened = { selectionController.snapshotSelection() },
                onMenuClosed = { selectionController.clearMenuSnapshot() },
            ) {
                DsCard {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        NaraBotFace(
                            seed = seed,
                            state = if (message.isFailed) BotCharacterState.BLOCKED else BotCharacterState.IDLE,
                            size = AgentFlowComponentSize.avatarMd,
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                itemVerticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = senderName,
                                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                                    color = tokens.fg,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                message.durationBadgeKo?.let { durationLabel ->
                                    MonoTag(durationLabel)
                                }
                                if (badge != null) {
                                    MonoTag(badge)
                                }
                                if (message.hop > 0) {
                                    MonoTag("${message.hop}단계")
                                }
                                if (message.isFailed) {
                                    StatusPill("실패", StatusTone.FAILED)
                                }
                            }
                        }
                        val replyBotId = message.senderBotId?.trim()?.takeIf { it.isNotEmpty() }
                        val canQuickReply = message.senderRole.equals("assistant", ignoreCase = true) &&
                            replyBotId != null &&
                            replyBotId in activeMemberBotIds &&
                            onReplyToBot != null
                        if (canQuickReply) {
                            RoomQuickReplyButton(
                                botName = senderName,
                                onClick = { onReplyToBot(replyBotId, senderName) },
                            )
                        }
                    }
                    if (message.content.isNotBlank()) {
                        NaraSelectionQuoteScope(
                            controller = selectionController,
                            onQuoteSelected = onFollowUpQuote?.let { quote ->
                                { selected ->
                                    quote(selected)
                                    notifyToast(true, NaraMessageActionCopy.QUOTE_SELECTED_TOAST)
                                }
                            },
                            onSideChatSelected = null,
                            onCopyResult = notifyToast,
                        ) {
                            MarkdownBlocks(
                                blocks = remember(message.content) { roomBotMessageBlocks(message.content) },
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg,
                            )
                        }
                    }
                    BotToolActivityStrip(activities = message.toolEvents)
                    if (!message.handoffTo.isNullOrBlank()) {
                        val handoffText = buildString {
                            append("다음 차례 전달 → @${message.handoffTo}")
                            message.handoffSummary?.takeIf { it.isNotBlank() }?.let { append(" · $it") }
                        }
                        Text(
                            text = handoffText,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun RoomQuickReplyButton(
    botName: String,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val chipShape = RoundedCornerShape(AgentFlowRadius.sm)
    Box(
        modifier = Modifier
            .sizeIn(minWidth = NaraTouchMetrics.minTouchTarget, minHeight = NaraTouchMetrics.minTouchTarget)
            .clip(chipShape)
            .clickable(
                role = Role.Button,
                onClickLabel = "$botName 에게 답장",
                onClick = onClick,
            )
            .semantics { contentDescription = "이 봇에게 답장" },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .background(tokens.s2, chipShape)
                .border(AgentFlowBorder.hairline, tokens.line, chipShape)
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = "↩",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg2,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@Composable
private fun RoomReplyTargetPicker(
    replyTarget: RoomReplyTarget,
    participants: List<RoomParticipantInfo>,
    enabled: Boolean,
    onSelect: (RoomReplyTarget) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by remember { mutableStateOf(false) }
    val isTargeted = replyTarget !is RoomReplyTarget.Auto

    Box(modifier = modifier) {
        ComposerPickerChip(
            label = replyTarget.chipLabelKo,
            actionLabel = "답장 대상 선택",
            enabled = enabled,
            background = if (isTargeted) tokens.liftControl else Color.Transparent,
            highlighted = isTargeted,
            onClick = { expanded = true },
        )
        DropdownMenu(
            expanded = expanded,
            onDismissRequest = { expanded = false },
            containerColor = tokens.s2,
            shape = RoundedCornerShape(AgentFlowRadius.lg),
            border = BorderStroke(AgentFlowBorder.hairline, tokens.line2),
        ) {
            DropdownMenuItem(
                text = {
                    Text(
                        text = "자동",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                trailingIcon = if (replyTarget is RoomReplyTarget.Auto) {
                    {
                        Icon(
                            imageVector = DsIcons.Check,
                            contentDescription = "선택됨",
                            tint = tokens.running,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                } else {
                    null
                },
                onClick = {
                    onSelect(RoomReplyTarget.Auto)
                    expanded = false
                },
            )
            DropdownMenuItem(
                text = {
                    Text(
                        text = "모든 봇",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                trailingIcon = if (replyTarget is RoomReplyTarget.All) {
                    {
                        Icon(
                            imageVector = DsIcons.Check,
                            contentDescription = "선택됨",
                            tint = tokens.running,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                } else {
                    null
                },
                onClick = {
                    onSelect(RoomReplyTarget.All)
                    expanded = false
                },
            )
            participants.forEach { member ->
                val selected = (replyTarget as? RoomReplyTarget.Bot)?.botId == member.botId
                DropdownMenuItem(
                    text = {
                        Text(
                            text = member.displayName,
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    trailingIcon = if (selected) {
                        {
                            Icon(
                                imageVector = DsIcons.Check,
                                contentDescription = "선택됨",
                                tint = tokens.running,
                                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                            )
                        }
                    } else {
                        null
                    },
                    onClick = {
                        onSelect(RoomReplyTarget.Bot(botId = member.botId, botName = member.displayName))
                        expanded = false
                    },
                )
            }
        }
    }
}

private val INTERNAL_ROOM_ID_REGEX = Regex(
    "^(?:room[_-]?)?[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$|^room[_-][0-9a-f]{16,}$",
    RegexOption.IGNORE_CASE,
)

private val SANITIZED_HEX_SUFFIX_REGEX = Regex("^[0-9a-f]{8}$", RegexOption.IGNORE_CASE)

private fun isSanitizedRoomIdSegment(candidate: String, roomId: String): Boolean {
    val cleaned = roomId
        .filter { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }
        .take(48)
    if (cleaned.isEmpty()) {
        return candidate.equals("default", ignoreCase = true)
    }
    if (cleaned.equals(roomId, ignoreCase = true)) {
        return candidate.equals(cleaned, ignoreCase = true)
    }
    val prefix = "$cleaned-"
    if (!candidate.startsWith(prefix, ignoreCase = true)) {
        return false
    }
    return SANITIZED_HEX_SUFFIX_REGEX.matches(candidate.substring(prefix.length))
}

internal fun resolveUserFacingRoomWorkspaceLabel(
    workspaceLabel: String?,
    roomId: String? = null,
): String? {
    val trimmed = workspaceLabel?.trim()?.takeIf { it.isNotEmpty() } ?: return null
    val normalizedRoomId = roomId?.trim()?.takeIf { it.isNotEmpty() }
    if (normalizedRoomId != null && (
            trimmed.equals(normalizedRoomId, ignoreCase = true) ||
                isSanitizedRoomIdSegment(trimmed, normalizedRoomId)
        )
    ) {
        return null
    }
    if (INTERNAL_ROOM_ID_REGEX.matches(trimmed)) {
        return null
    }
    return trimmed
}

@Composable
internal fun RoomWorkspaceFooter(
    workspaceLabel: String,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .semantics(mergeDescendants = true) {
                contentDescription = "작업 공간: $workspaceLabel"
            }
            .padding(horizontal = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = DsIcons.Folder,
            contentDescription = null,
            tint = tokens.fg3,
            modifier = Modifier.size(AgentFlowComponentSize.iconSm),
        )
        Text(
            text = workspaceLabel,
            style = MaterialTheme.typography.labelSmall,
            color = tokens.fg3,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
    }
}

internal fun resolveRoomMentionCandidates(
    participants: List<RoomParticipantInfo>,
    mentionQuery: String?,
): List<RoomParticipantInfo> {
    if (mentionQuery == null) return emptyList()
    val query = mentionQuery.trim().lowercase()
    if (query.isEmpty()) return participants
    return participants.filter {
        it.displayName.lowercase().contains(query) ||
            it.displayName.filterNot(Char::isWhitespace).lowercase().contains(query) ||
            it.handle.lowercase().contains(query) ||
            it.botId.lowercase().contains(query)
    }
}

@Composable
private fun RoomComposerBar(
    roomKey: String,
    enabled: Boolean,
    input: String,
    attachments: ImmutableList<ChatAttachmentDraft>,
    isSending: Boolean,
    canSend: Boolean,
    isRunning: Boolean,
    isStopping: Boolean = false,
    isCompleted: Boolean,
    hasPendingAskOwner: Boolean,
    selectedSendMode: RoomSendMode,
    replyTarget: RoomReplyTarget,
    workspaceLabel: String?,
    focusRequester: FocusRequester,
    deepDrillEnabled: Boolean = false,
    participants: List<RoomParticipantInfo>,
    onEdit: (String) -> Unit,
    onSelectSendMode: (RoomSendMode) -> Unit,
    onSelectReplyTarget: (RoomReplyTarget) -> Unit,
    onToggleDeepDrill: () -> Unit = {},
    onAddAttachment: (ChatAttachmentDraft) -> Unit,
    onRemoveAttachment: (String) -> Unit,
    onAttachmentError: (String) -> Unit,
    onInsertMention: (String) -> Unit,
    onSend: () -> Unit,
    onStop: (() -> Unit)? = null,
) {
    var showAttachmentSheet by remember(roomKey) { mutableStateOf(false) }
    val picker = rememberChatAttachmentPicker(
        onAttachmentReady = onAddAttachment,
        onError = onAttachmentError,
    )
    val mentionQuery = remember(input) { RoomThreadReducer.extractAtMentionQuery(input) }
    val mentionCandidates = remember(participants, mentionQuery) {
        resolveRoomMentionCandidates(participants, mentionQuery)
    }
    Column(modifier = Modifier.fillMaxWidth()) {
        if (isRunning && enabled) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RoomSendMode.entries.forEach { mode ->
                    FilterPill(
                        label = mode.labelKo,
                        selected = selectedSendMode == mode,
                        onClick = { onSelectSendMode(mode) },
                    )
                }
            }
        }
        if (enabled) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                FilterPill(
                    label = if (deepDrillEnabled) "딥 드릴 ON" else "딥 드릴",
                    selected = deepDrillEnabled,
                    onClick = onToggleDeepDrill,
                )
                mentionCandidates.forEach { candidate ->
                    FilterPill(
                        label = "@${candidate.displayName}",
                        selected = true,
                        onClick = { onInsertMention(candidate.handle) },
                    )
                }
            }
        }
        val cleanWorkspaceLabel = remember(workspaceLabel, roomKey) {
            resolveUserFacingRoomWorkspaceLabel(
                workspaceLabel = workspaceLabel,
                roomId = roomKey,
            )
        }
        UnifiedChatComposer(
            value = input,
            placeholder = when {
                hasPendingAskOwner -> "확인이 필요한 질문에 답변하세요…"
                isRunning && selectedSendMode == RoomSendMode.STEER -> "진행 중인 대화에 방향 추가 (@봇 멘션)"
                isRunning && selectedSendMode == RoomSendMode.QUEUE -> "현재 작업이 끝나면 보낼 메시지"
                isRunning -> "멈추고 새 지시 보내기 (@봇 멘션)"
                isCompleted -> "후속 메시지를 보내 이어가기 (@봇 멘션)"
                else -> "그룹에 메시지 보내기, @로 봇 멘션"
            },
            canSend = canSend,
            enabled = enabled,
            isSending = isSending,
            onEdit = onEdit,
            onSend = onSend,
            isRunning = isRunning,
            isStopping = isStopping,
            onStop = onStop,
            onOpenPlus = { showAttachmentSheet = true },
            onPickPhoto = picker.launchPhotoPicker,
            showModelPicker = false,
            usageSessionId = "room:$roomKey",
            voiceReply = replyTarget,
            attachments = attachments,
            onRemoveAttachment = onRemoveAttachment,
            focusRequester = focusRequester,
            leadingActionSlot = {
                RoomReplyTargetPicker(
                    replyTarget = replyTarget,
                    participants = participants,
                    enabled = enabled && !isSending,
                    onSelect = onSelectReplyTarget,
                    modifier = Modifier.weight(1f, fill = false),
                )
            },
            footerSlot = cleanWorkspaceLabel?.let { label ->
                {
                    RoomWorkspaceFooter(
                        workspaceLabel = label,
                        modifier = Modifier.testTag("room-workspace-footer"),
                    )
                }
            },
        )
        if (showAttachmentSheet) {
            ChatAttachmentSheet(
                onDismiss = { showAttachmentSheet = false },
                onTakePhoto = picker.launchCamera,
                onPickPhoto = picker.launchPhotoPicker,
                onPickFile = picker.launchFilePicker,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CreateRoomSheet(
    installedBots: ImmutableList<BotSummary>,
    isCreating: Boolean,
    onDismiss: () -> Unit,
    onCreate: (name: String, botIds: List<String>, mode: String) -> Unit,
    authExpired: Boolean = false,
    estopActive: Boolean,
    allowEdit: Boolean,
    onReconnect: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val eligibleBots = remember(installedBots) {
        installedBots.filter(::isRoomEligibleBot)
    }
    var roomName by remember { mutableStateOf("") }
    var selectedMode by remember { mutableStateOf("coordinator") }
    var selectedBotIds by remember {
        mutableStateOf(eligibleBots.take(2).map { it.botId }.toSet())
    }
    var botSelectionInitialized by remember {
        mutableStateOf(eligibleBots.isNotEmpty())
    }
    LaunchedEffect(eligibleBots) {
        if (!botSelectionInitialized && eligibleBots.isNotEmpty()) {
            selectedBotIds = eligibleBots.take(2).map { it.botId }.toSet()
            botSelectionInitialized = true
        }
    }
    val ordered = eligibleBots.map { it.botId }.filter { it in selectedBotIds }
    val canSubmit = allowEdit && !estopActive && !authExpired && !isCreating && ordered.size >= 2

    NaraSheet(
        title = "새 그룹 대화",
        sheetId = "create-room",
        onDismiss = onDismiss,
        primaryLabel = if (isCreating) "만드는 중…" else "그룹 대화 만들기",
        primaryEnabled = canSubmit,
        onPrimary = {
            if (!canSubmit) return@NaraSheet
            val fallbackName = eligibleBots
                .filter { it.botId in selectedBotIds }
                .take(2)
                .joinToString(" · ") { it.displayName }
                .ifBlank { "새 그룹 대화" }
            onCreate(roomName.trim().ifBlank { fallbackName }, ordered, selectedMode)
        },
    ) {
        if (authExpired) {
            NaraReconnectionNote(
                draftCleared = false,
                onReconnect = onReconnect ?: onDismiss,
            )
        }
        RoomEditorSheetBody(
            subtitle = "설치된 봇 2명 이상을 골라 함께 대화할 그룹을 만듭니다.",
            roomName = roomName,
            onRoomNameChange = { roomName = it },
            selectedMode = selectedMode,
            onSelectMode = { selectedMode = it },
            participants = eligibleBots.map { roomParticipant(it.botId, it, null, estopActive) },
            selectedBotIds = if (authExpired) selectedBotIds else ordered.toSet(),
            showRecommendedPresets = true,
            onApplyPreset = { preset ->
                roomName = preset.title
                selectedMode = preset.mode
                if (!authExpired && ordered.size < 2) {
                    selectedBotIds = eligibleBots.take(4).map { it.botId }.toSet()
                }
            },
            onToggleBot = { botId ->
                selectedBotIds = if (botId in selectedBotIds) {
                    selectedBotIds - botId
                } else {
                    selectedBotIds + botId
                }
            },
            modifier = Modifier.weight(1f, fill = false),
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RoomMembersEditSheet(
    room: RoomSummary,
    draft: RoomSummary,
    request: Long,
    installedBots: ImmutableList<BotSummary>,
    estopActive: Boolean,
    canEdit: Boolean,
    isSaving: Boolean,
    saveRevision: Long,
    saveError: String?,
    stale: Boolean,
    onDismiss: () -> Unit,
    onSave: (RoomMemberEdit) -> Unit,
) {
    val source = remember(request) { draft.editSource() }
    val initialMembers = source.members
    var roomName by remember(request) { mutableStateOf(source.name) }
    var selectedMode by remember(room.roomId) {
        mutableStateOf(CANONICAL_ROOM_MODE_OPTIONS.firstOrNull { it.first == source.mode }?.first.orEmpty())
    }
    var selectedBotIds by remember(room.roomId) { mutableStateOf(initialMembers.toSet()) }
    var submittedRevision by remember(room.roomId) { mutableStateOf<Long?>(null) }
    var unchangedSinceSubmit by remember(room.roomId, roomName, selectedMode, selectedBotIds) {
        mutableStateOf(false)
    }
    val completed = submittedRevision?.let { it != saveRevision } == true
    val saved = completed && saveError == null && unchangedSinceSubmit
    LaunchedEffect(saved) {
        if (saved) onDismiss()
    }
    val byId = installedBots.associateBy { it.botId }
    val eligibleIds = installedBots.filter(::isRoomEligibleBot).map { it.botId }
    val visibleIds = (initialMembers + eligibleIds + selectedBotIds).distinct()
    val ordered = visibleIds.filter { it in selectedBotIds }
    val unavailable = ordered.filter { id ->
        val bot = byId[id]
        val detail = room.memberDetails.firstOrNull { it.botId == id }
        (bot != null && !isRoomEligibleBot(bot)) || !isRoomEligible(bot?.slug.orEmpty(), detail?.role.orEmpty())
    }
    val canSubmit = canEdit && !stale && unavailable.isEmpty() && ordered.size >= 2 && !isSaving && !saved
    NaraSheet(
        title = "그룹 멤버 편집",
        sheetId = "room-members:${room.roomId}",
        onDismiss = onDismiss,
        primaryLabel = if (isSaving) "저장 중…" else "변경 사항 저장",
        primaryEnabled = canSubmit,
        onPrimary = {
            if (!canSubmit) return@NaraSheet
            val modeToSend = selectedMode.takeIf { mode ->
                CANONICAL_ROOM_MODE_OPTIONS.any { it.first == mode }
            }
            submittedRevision = saveRevision
            unchangedSinceSubmit = true
            onSave(
                RoomMemberEdit(
                    source = source,
                    request = request,
                    name = roomName.trim().takeIf { it.isNotEmpty() && it != source.name },
                    botIds = ordered.takeIf { it != source.members },
                    mode = modeToSend?.takeIf { it != source.mode },
                ),
            )
        },
    ) {
        if (!isSaving && !saved && stale) {
            NoticeBox(
                title = if (completed && saveError != null) "그룹 대화를 저장하지 못했어요" else "편집 중 그룹 대화가 바뀌었어요",
                body = "입력한 내용은 이 창에 남아 있어요. 필요한 내용을 복사한 뒤 닫고 다시 열어 최신 내용을 확인해 주세요.",
                tone = NoticeTone.WARN,
            )
        } else if (!isSaving && completed && saveError != null) {
            NoticeBox(
                title = "그룹 대화를 저장하지 못했어요",
                body = formatUserFacingNetworkError(saveError),
                tone = NoticeTone.DANGER,
            )
        } else if (unavailable.isNotEmpty()) {
            NoticeBox(
                title = "그룹에 참여할 수 없는 봇이 있어요",
                body = unavailable.joinToString(", ") { roomParticipant(it, byId[it], room, estopActive).displayName } +
                    " 선택을 해제한 뒤 저장해 주세요.",
                tone = NoticeTone.WARN,
            )
        }
        RoomEditorSheetBody(
            subtitle = "참여 봇은 최소 2명 이상 유지해야 합니다.",
            roomName = roomName,
            onRoomNameChange = { roomName = it },
            selectedMode = selectedMode,
            onSelectMode = { selectedMode = it },
            participants = visibleIds.map { roomParticipant(it, byId[it], room, estopActive) },
            selectedBotIds = selectedBotIds,
            onToggleBot = { botId ->
                selectedBotIds = if (botId in selectedBotIds) {
                    selectedBotIds - botId
                } else {
                    selectedBotIds + botId
                }
            },
            modifier = Modifier.weight(1f, fill = false),
        )
    }
}

@Composable
private fun RoomEditorSheetBody(
    subtitle: String,
    roomName: String,
    onRoomNameChange: (String) -> Unit,
    selectedMode: String,
    onSelectMode: (String) -> Unit,
    participants: List<RoomParticipantInfo>,
    selectedBotIds: Set<String>,
    showRecommendedPresets: Boolean = false,
    onApplyPreset: (RecommendedRoomPreset) -> Unit = {},
    onToggleBot: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val inputShape = RoundedCornerShape(AgentFlowRadius.lg)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .sheetScrollBarrier()
            .verticalScroll(rememberScrollState())
            .imePadding()
            .padding(bottom = AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        if (showRecommendedPresets) {
            SectionLabel("추천 그룹")
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                RECOMMENDED_ROOM_PRESETS.forEach { preset ->
                    FilterPill(
                        label = preset.title,
                        selected = roomName.trim() == preset.title,
                        onClick = { onApplyPreset(preset) },
                    )
                }
            }
        }
        SectionLabel("대화 이름")
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.touchTarget)
                .clip(inputShape)
                .background(tokens.sunk, inputShape)
                .border(AgentFlowBorder.hairline, tokens.line2, inputShape)
                .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s3u),
            contentAlignment = Alignment.CenterStart,
        ) {
            if (roomName.isEmpty()) {
                Text(
                    text = "예: 주간 릴리스 검토",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg4,
                )
            }
            BasicTextField(
                value = roomName,
                onValueChange = onRoomNameChange,
                modifier = Modifier.fillMaxWidth(),
                textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                cursorBrush = SolidColor(tokens.fg),
                singleLine = true,
            )
        }
        SectionLabel("진행 방식")
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            CANONICAL_ROOM_MODE_OPTIONS.forEach { (modeKey, modeLabel) ->
                FilterPill(
                    label = modeLabel,
                    selected = selectedMode == modeKey,
                    onClick = { onSelectMode(modeKey) },
                )
            }
        }
        SectionLabel("참여 봇 선택 (${selectedBotIds.size}명 선택됨 · 최소 2명)")
        if (participants.size < 2) {
            NoticeBox(
                title = "설치된 봇이 2명 미만입니다",
                body = "그룹 대화에 참여할 수 있는 봇이 2명 이상 필요해요.",
                tone = NoticeTone.WARN,
            )
        }
        if (participants.isNotEmpty()) {
            participants.forEach { bot ->
                val isSelected = bot.botId in selectedBotIds
                DsCard(
                    selected = isSelected,
                    onClick = { onToggleBot(bot.botId) },
                    contentPadding = 12,
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        BotAvatar(
                            seed = bot.avatarSeed,
                            state = bot.characterState,
                            size = AgentFlowComponentSize.avatarMd,
                            ground = if (isSelected) tokens.s2 else tokens.lift,
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                        ) {
                            Text(bot.displayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            bot.providerModelBadge?.let { badge ->
                                Text(
                                    text = badge,
                                    style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                                    color = tokens.fg3,
                                )
                            }
                        }
                        StatusPill(
                            text = if (isSelected) "참여" else "선택",
                            tone = if (isSelected) StatusTone.DONE else StatusTone.IDLE,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun HeldExecutionCard(status: HeldExecutionState?, enabled: Boolean, request: (Boolean) -> Unit) {
    if (status is HeldExecutionState.Accepted) return
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Text(
                "보낸 사람 정보를 확인된 계정으로 수정해 자동 실행을 보류했어요.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
            )
            val detail = when (status) {
                is HeldExecutionState.Unknown -> "상태를 확인할 수 없어요. 다시 확인해 주세요."
                is HeldExecutionState.Waiting -> "접수 대기 중이에요."
                is HeldExecutionState.Checking -> "상태 확인 중"
                else -> null
            }
            if (detail != null) Text(detail, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
            if (status !is HeldExecutionState.Checking) {
                val resume = status is HeldExecutionState.Resumable
                SecondaryActionButton(if (resume) "다시 실행" else "상태 확인", { request(resume) }, enabled = enabled)
            }
        }
    }
}
