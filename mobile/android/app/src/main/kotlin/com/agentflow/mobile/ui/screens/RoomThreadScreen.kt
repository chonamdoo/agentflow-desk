package com.agentflow.mobile.ui.screens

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
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.components.BotToolActivityStrip
import com.agentflow.mobile.core.designsystem.components.CopyTextButton
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.TextAction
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
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.components.VoiceListeningStrip
import com.agentflow.mobile.ui.components.VoiceMicButton
import com.agentflow.mobile.ui.components.VoiceStatusBanner
import com.agentflow.mobile.ui.components.isListening
import com.agentflow.mobile.ui.components.rememberVoiceInputController
import com.agentflow.mobile.core.model.RoomMessage
import com.agentflow.mobile.core.model.RoomProgressState
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.formatProviderModelBadge
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.ui.components.ScreenList
import kotlinx.collections.immutable.ImmutableList
import kotlinx.coroutines.delay

internal val CANONICAL_ROOM_MODE_OPTIONS: List<Pair<String, String>> = listOf(
    "coordinator" to "진행자 중심",
    "pipeline" to "순차 협업",
    "standup" to "스탠드업",
)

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
    onInsertMention: (String) -> Unit,
    onSendMessage: () -> Unit,
    onUpdateRoom: (name: String?, botIds: List<String>?, mode: String?) -> Unit,
    onStopRoom: () -> Unit,
    onRetry: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val room = state.room
    val canMutate = MobileScope.isMobileOwner(scope) &&
        !estopActive &&
        hostMode != HostMode.QUARANTINE &&
        hostMode != HostMode.ADOPTING
    var showEditMembersSheet by remember { mutableStateOf(false) }

    val botsById = remember(installedBots) { installedBots.associateBy { it.botId } }
    val memberBots = remember(room, installedBots) {
        val memberIds = room?.members.orEmpty().ifEmpty {
            room?.memberDetails.orEmpty().map { it.botId }
        }
        memberIds.map { id ->
            val installed = botsById[id]
            val detail = room?.memberDetails?.firstOrNull { it.botId == id }
            RoomParticipantInfo(
                botId = id,
                displayName = installed?.displayName ?: detail?.displayName ?: id,
                handle = installed?.slug?.takeIf { it.isNotBlank() } ?: id,
                avatarSeed = installed?.identitySeed ?: detail?.avatarSeed ?: id,
                characterState = installed?.characterState ?: BotCharacterState.IDLE,
                providerModelBadge = detail?.providerModelBadge
                    ?: formatProviderModelBadge(installed?.provider, installed?.model),
            )
        }
    }

    var liveNowMs by remember(room?.roomId, state.activeProgress?.botId, state.activeProgress?.chainId) {
        mutableStateOf(maxOf(nowMs, System.currentTimeMillis()))
    }
    val progressStartedAtMs = remember(room?.roomId, state.activeProgress?.botId, state.activeProgress?.chainId) {
        state.activeProgress?.updatedAtEpochMs?.takeIf { it > 0L } ?: maxOf(nowMs, System.currentTimeMillis())
    }
    val isLiveActive = room?.isRunning == true || state.activeProgress != null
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

    val workingCard = remember(state.activeProgress, room, liveNowMs, progressStartedAtMs) {
        state.activeProgress?.let { progress ->
            buildRoomProgressWorkingCard(
                progress = progress,
                nowMs = liveNowMs,
                startedAtMs = progressStartedAtMs,
            )
        }
    }

    Column(modifier = modifier.fillMaxSize().background(tokens.bg).imePadding()) {
        ScreenList(
            modifier = Modifier.weight(1f),
            bottomPadding = 20.dp,
            applyImePadding = false,
        ) {
            item(key = "back", contentType = "back") {
                BackHeader(
                    onBack = onBack,
                    label = "봇",
                    trailing = if (room != null && canMutate) {
                        {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                TextAction(
                                    label = "멤버 편집",
                                    onClick = { showEditMembersSheet = true },
                                )
                            }
                        }
                    } else {
                        null
                    },
                )
            }
            if (room == null) {
                item(key = "room-loading-or-error", contentType = "empty") {
                    if (state.isLoading) {
                        NoticeBox(
                            title = "그룹 대화를 불러오는 중입니다",
                            body = "참여 봇과 대화 내역을 가져오고 있습니다.",
                            emphasized = false,
                        )
                    } else {
                        EmptyStateCard(
                            title = "그룹 대화를 찾을 수 없습니다",
                            body = state.errorMessage ?: "다시 시도하거나 목록으로 돌아가세요.",
                            actionLabel = "다시 시도",
                            onAction = onRetry,
                        )
                    }
                }
                return@ScreenList
            }
            item(key = "room-header", contentType = "room-header") {
                RoomHeaderSection(
                    room = room,
                    participants = memberBots,
                    canStop = canMutate && room.isRunning && !state.isStopping,
                    isStopping = state.isStopping,
                    onStopRoom = onStopRoom,
                )
            }
            val haltReason = room.haltReason
            if (!haltReason.isNullOrBlank()) {
                item(key = "room-halt-reason", contentType = "notice") {
                    NoticeBox(
                        title = "그룹 대화가 멈췄습니다",
                        body = haltReason,
                        tone = NoticeTone.WARN,
                    )
                }
            }
            val roomErrorMessage = state.errorMessage
            if (roomErrorMessage != null) {
                item(key = "room-error", contentType = "notice") {
                    NoticeBox(
                        title = "그룹 대화 알림",
                        body = roomErrorMessage,
                        tone = NoticeTone.DANGER,
                    )
                }
            }
            if (workingCard != null) {
                item(key = "room-working-card", contentType = "working-card") {
                    WorkingCard(
                        model = workingCard,
                        onStop = if (canMutate && !state.isStopping) onStopRoom else null,
                    )
                }
            }
            if (room.messages.isEmpty()) {
                item(key = "room-empty-messages", contentType = "notice") {
                    NoticeBox(
                        title = "그룹 대화를 시작해 보세요",
                        body = "@봇 이름으로 특정 봇을 지정하거나 메시지를 보내면 참여 봇들이 순서대로 답합니다.",
                        emphasized = false,
                    )
                }
            } else {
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
                                    )
                                }
                        },
                    )
                }
            }
            if (room.isCompleted) {
                item(key = "room-completed-followup", contentType = "notice") {
                    NoticeBox(
                        title = "이번 라운드가 완료되었습니다",
                        body = "후속 메시지를 보내면 같은 그룹 대화에서 이어서 진행할 수 있습니다.",
                        tone = NoticeTone.INFO,
                        emphasized = false,
                    )
                }
            }
        }
        if (room != null && room.canSendMessage) {
            RoomComposerBar(
                input = state.composerInput,
                isSending = state.isSending,
                canSend = canMutate && state.composerInput.isNotBlank() && !state.isSending,
                isCompleted = room.isCompleted,
                participants = memberBots,
                onEdit = onEditInput,
                onInsertMention = onInsertMention,
                onSend = onSendMessage,
            )
        }
    }

    if (showEditMembersSheet && room != null) {
        RoomMembersEditSheet(
            room = room,
            installedBots = installedBots,
            isSaving = state.isUpdating,
            onDismiss = { showEditMembersSheet = false },
            onSave = { nextName, nextBotIds, nextMode ->
                onUpdateRoom(nextName, nextBotIds, nextMode)
                showEditMembersSheet = false
            },
        )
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
)

internal fun buildRoomProgressWorkingCard(
    progress: RoomProgressState,
    nowMs: Long,
    startedAtMs: Long,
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
        bot = WorkingBotSubject.fromSeed(progress.displayName.ifBlank { progress.botId }, progress.botId),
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

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RoomHeaderSection(
    room: RoomSummary,
    participants: List<RoomParticipantInfo>,
    canStop: Boolean,
    isStopping: Boolean,
    onStopRoom: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                ScreenTitle(room.name)
                Text(
                    text = room.detailLine,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            if (canStop || isStopping) {
                DangerActionButton(
                    label = if (isStopping) "멈추는 중…" else "멈추기",
                    onClick = onStopRoom,
                    enabled = canStop && !isStopping,
                    icon = DsIcons.Stop,
                )
            }
        }
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            StatusPill(room.stateLabelKo, room.stateTone)
            StatusPill(room.modeLabelKo, tokens.fg2)
            if (room.maxHops > 0) {
                MonoTag("${room.effectiveHopCount}/${room.maxHops}단계")
            }
        }
        if (participants.isNotEmpty()) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                participants.forEach { member ->
                    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
                    Row(
                        modifier = Modifier
                            .background(tokens.s2, pillShape)
                            .border(1.dp, tokens.line, pillShape)
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        BotAvatar(
                            seed = member.avatarSeed,
                            state = member.characterState,
                            size = 20.dp,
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

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RoomMessageRow(
    message: RoomMessage,
    participant: RoomParticipantInfo?,
) {
    val tokens = AgentFlowTokens.colors
    when {
        message.isUser -> {
            val bubbleShape = RoundedCornerShape(AgentFlowRadius.xl)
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
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                Box(
                    modifier = Modifier
                        .widthIn(max = 312.dp)
                        .clip(bubbleShape)
                        .background(tokens.s2, bubbleShape)
                        .innerTopHighlight(
                            highlightColor = tokens.hl,
                            shape = bubbleShape,
                            borderColor = tokens.line2,
                        )
                        .padding(horizontal = 14.dp, vertical = 10.dp),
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
        }
        message.isSystem -> {
            NoticeBox(title = "그룹 안내", body = message.content, emphasized = false)
        }
        else -> {
            val senderName = participant?.displayName ?: message.senderBotId ?: "봇"
            val seed = participant?.avatarSeed ?: message.senderBotId ?: message.messageId
            val badge = message.providerModelBadge ?: participant?.providerModelBadge
            val borderOverride = if (message.isFailed) tokens.failed.copy(alpha = 0.40f) else null
            DsCard(borderColorOverride = borderOverride) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    BotAvatar(
                        seed = seed,
                        state = if (message.isFailed) BotCharacterState.BLOCKED else BotCharacterState.IDLE,
                        size = 28.dp,
                    )
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                            itemVerticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = senderName,
                                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                                color = tokens.fg,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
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
                    if (message.content.isNotBlank()) {
                        CopyTextButton(text = message.content)
                    }
                }
                if (message.content.isNotBlank()) {
                    SelectionContainer {
                        Text(
                            text = message.content,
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

@Composable
private fun RoomComposerBar(
    input: String,
    isSending: Boolean,
    canSend: Boolean,
    isCompleted: Boolean,
    participants: List<RoomParticipantInfo>,
    onEdit: (String) -> Unit,
    onInsertMention: (String) -> Unit,
    onSend: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val mentionQuery = remember(input) { RoomThreadReducer.extractAtMentionQuery(input) }
    val mentionCandidates = remember(participants, mentionQuery) {
        if (mentionQuery == null) {
            participants
        } else {
            val q = mentionQuery.trim().lowercase()
            if (q.isEmpty()) {
                participants
            } else {
                participants.filter {
                    it.displayName.lowercase().contains(q) ||
                        it.handle.lowercase().contains(q) ||
                        it.botId.lowercase().contains(q)
                }
            }
        }
    }
    val inputShape = RoundedCornerShape(AgentFlowRadius.xl)
    val buttonShape = RoundedCornerShape(AgentFlowRadius.pill)
    val voiceController = rememberVoiceInputController(
        currentText = input,
        onEdit = onEdit,
    )
    val handleSend = {
        voiceController.stopListening()
        onSend()
    }

    Column(modifier = Modifier.fillMaxWidth().background(tokens.s1).navigationBarsPadding()) {
        HorizontalDivider(thickness = 1.dp, color = tokens.line)
        VoiceStatusBanner(
            state = voiceController.state,
            onOpenSettings = voiceController::openAppSettings,
            onDismiss = voiceController::dismissBanner,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
        )
        VoiceListeningStrip(
            visible = voiceController.state.isListening,
            onStop = voiceController::stopListening,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )
        if (mentionCandidates.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                mentionCandidates.forEach { candidate ->
                    FilterPill(
                        label = "@${candidate.displayName}",
                        selected = mentionQuery != null,
                        onClick = { onInsertMention(candidate.handle) },
                    )
                }
            }
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 12.dp, top = 6.dp, bottom = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.Bottom,
        ) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 48.dp)
                    .clip(inputShape)
                    .background(tokens.sunk, inputShape)
                    .border(1.dp, tokens.line2, inputShape)
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (input.isEmpty()) {
                    Text(
                        text = if (isCompleted) {
                            "후속 메시지를 보내 이어가기 (@봇 멘션)"
                        } else {
                            "그룹에 메시지 보내기 (@봇 멘션)"
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg4,
                    )
                }
                BasicTextField(
                    value = input,
                    onValueChange = { updated ->
                        voiceController.cancelForManualEdit()
                        onEdit(updated)
                    },
                    modifier = Modifier.fillMaxWidth(),
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                    cursorBrush = SolidColor(tokens.fg),
                    maxLines = 4,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                    keyboardActions = KeyboardActions(onSend = { if (canSend) handleSend() }),
                )
            }
            VoiceMicButton(
                isListening = voiceController.state.isListening,
                enabled = !isSending,
                onClick = voiceController::toggleListening,
            )
            val sendBg = if (canSend) tokens.action else tokens.s2
            val sendFg = if (canSend) tokens.actionInk else tokens.fg4
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .clip(buttonShape)
                    .background(sendBg, buttonShape)
                    .then(
                        if (canSend) {
                            Modifier.clickable(
                                role = Role.Button,
                                onClickLabel = "보내기",
                                onClick = handleSend,
                            )
                        } else {
                            Modifier.border(1.dp, tokens.line, buttonShape)
                        },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                if (isSending) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(18.dp),
                        strokeWidth = 2.dp,
                        color = sendFg,
                    )
                } else {
                    Icon(
                        imageVector = Icons.Rounded.ArrowUpward,
                        contentDescription = "보내기",
                        tint = sendFg,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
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
) {
    val tokens = AgentFlowTokens.colors
    var roomName by remember { mutableStateOf("") }
    var selectedMode by remember { mutableStateOf("coordinator") }
    var selectedBotIds by remember(installedBots) {
        mutableStateOf(installedBots.take(2).map { it.botId }.toSet())
    }
    val canSubmit = selectedBotIds.size >= 2 && !isCreating

    AgentFlowModalBottomSheet(onDismissRequest = onDismiss) {
        RoomEditorSheetBody(
            title = "새 그룹 대화",
            subtitle = "설치된 봇 2명 이상을 골라 함께 대화할 그룹을 만듭니다.",
            roomName = roomName,
            onRoomNameChange = { roomName = it },
            selectedMode = selectedMode,
            onSelectMode = { selectedMode = it },
            installedBots = installedBots,
            selectedBotIds = selectedBotIds,
            onToggleBot = { botId ->
                selectedBotIds = if (botId in selectedBotIds) {
                    selectedBotIds - botId
                } else {
                    selectedBotIds + botId
                }
            },
            submitLabel = if (isCreating) "만드는 중…" else "그룹 대화 만들기",
            canSubmit = canSubmit,
            onSubmit = {
                val ordered = installedBots.map { it.botId }.filter { it in selectedBotIds }
                val fallbackName = installedBots
                    .filter { it.botId in selectedBotIds }
                    .take(2)
                    .joinToString(" · ") { it.displayName }
                    .ifBlank { "새 그룹 대화" }
                onCreate(roomName.trim().ifBlank { fallbackName }, ordered, selectedMode)
            },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RoomMembersEditSheet(
    room: RoomSummary,
    installedBots: ImmutableList<BotSummary>,
    isSaving: Boolean,
    onDismiss: () -> Unit,
    onSave: (name: String?, botIds: List<String>, mode: String?) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var roomName by remember(room.roomId, room.name) { mutableStateOf(room.name) }
    val initialCanonicalMode = remember(room.roomId, room.mode) {
        CANONICAL_ROOM_MODE_OPTIONS.firstOrNull { it.first == room.mode }?.first
    }
    var selectedMode by remember(room.roomId, room.mode) {
        mutableStateOf(initialCanonicalMode ?: "")
    }
    var selectedBotIds by remember(room.roomId, room.members) {
        mutableStateOf(room.members.toSet())
    }
    val canSubmit = selectedBotIds.size >= 2 && !isSaving

    AgentFlowModalBottomSheet(onDismissRequest = onDismiss) {
        RoomEditorSheetBody(
            title = "그룹 멤버 편집",
            subtitle = "참여 봇은 최소 2명 이상 유지해야 합니다.",
            roomName = roomName,
            onRoomNameChange = { roomName = it },
            selectedMode = selectedMode,
            onSelectMode = { selectedMode = it },
            installedBots = installedBots,
            selectedBotIds = selectedBotIds,
            onToggleBot = { botId ->
                selectedBotIds = if (botId in selectedBotIds) {
                    selectedBotIds - botId
                } else {
                    selectedBotIds + botId
                }
            },
            submitLabel = if (isSaving) "저장 중…" else "변경 사항 저장",
            canSubmit = canSubmit,
            onSubmit = {
                val ordered = installedBots.map { it.botId }.filter { it in selectedBotIds }
                val modeToSend = selectedMode.takeIf { mode ->
                    CANONICAL_ROOM_MODE_OPTIONS.any { it.first == mode }
                }
                onSave(roomName.trim().takeIf { it.isNotEmpty() }, ordered, modeToSend)
            },
        )
    }
}

@Composable
private fun RoomEditorSheetBody(
    title: String,
    subtitle: String,
    roomName: String,
    onRoomNameChange: (String) -> Unit,
    selectedMode: String,
    onSelectMode: (String) -> Unit,
    installedBots: ImmutableList<BotSummary>,
    selectedBotIds: Set<String>,
    onToggleBot: (String) -> Unit,
    submitLabel: String,
    canSubmit: Boolean,
    onSubmit: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val inputShape = RoundedCornerShape(AgentFlowRadius.lg)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .sheetScrollBarrier()
            .verticalScroll(rememberScrollState())
            .navigationBarsPadding()
            .imePadding()
            .padding(horizontal = 20.dp)
            .padding(bottom = 32.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ScreenTitle(title, subtitle = subtitle)
        SectionLabel("대화 이름")
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clip(inputShape)
                .background(tokens.sunk, inputShape)
                .border(1.dp, tokens.line2, inputShape)
                .padding(horizontal = 14.dp, vertical = 12.dp),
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
            horizontalArrangement = Arrangement.spacedBy(8.dp),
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
        if (installedBots.size < 2) {
            NoticeBox(
                title = "설치된 봇이 2명 미만입니다",
                body = "데스크톱에서 봇을 2명 이상 설치하면 그룹 대화를 만들 수 있습니다.",
                tone = NoticeTone.WARN,
            )
        } else {
            installedBots.forEach { bot ->
                val isSelected = bot.botId in selectedBotIds
                DsCard(
                    selected = isSelected,
                    onClick = { onToggleBot(bot.botId) },
                    contentPadding = 12,
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        BotAvatar(seed = bot.identitySeed, state = bot.characterState, size = 34.dp)
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(bot.displayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            formatProviderModelBadge(bot.provider, bot.model)?.let { badge ->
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
        PrimaryActionButton(
            label = submitLabel,
            onClick = onSubmit,
            enabled = canSubmit,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}
