package com.agentflow.mobile.ui.screens

import android.content.ClipData
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.CopyTextButton
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.components.rememberGenUiFormValues
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.MarkdownText
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.ui.components.ChatAttachmentSheet
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.rememberChatAttachmentPicker
import com.agentflow.mobile.viewmodel.ProjectSessionRecallActions
import com.agentflow.mobile.viewmodel.ProjectSessionStarterActions
import com.agentflow.mobile.viewmodel.ProjectSessionSubagentActions
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions

internal enum class ProjectSessionComposerLockReason {
    ESTOP,
    HOST_MAINTENANCE,
    AUTH_EXPIRED,
    OFFLINE,
    SYNCING,
    READ_ONLY,
}

internal fun resolveProjectSessionComposerLockReason(
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    authExpired: Boolean = false,
    isOffline: Boolean = false,
    sessionSynced: Boolean = true,
): ProjectSessionComposerLockReason? = when {
    estopActive -> ProjectSessionComposerLockReason.ESTOP
    hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING ->
        ProjectSessionComposerLockReason.HOST_MAINTENANCE
    authExpired -> ProjectSessionComposerLockReason.AUTH_EXPIRED
    isOffline -> ProjectSessionComposerLockReason.OFFLINE
    !sessionSynced -> ProjectSessionComposerLockReason.SYNCING
    !MobileScope.isMobileOwner(scope) -> ProjectSessionComposerLockReason.READ_ONLY
    else -> null
}

internal fun projectSessionLockNoticeText(reason: ProjectSessionComposerLockReason): String = when (reason) {
    ProjectSessionComposerLockReason.ESTOP -> "전체 정지 중에는 메시지를 보낼 수 없습니다."
    ProjectSessionComposerLockReason.HOST_MAINTENANCE -> "호스트 점검 중에는 메시지를 보낼 수 없습니다."
    ProjectSessionComposerLockReason.AUTH_EXPIRED -> "기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요."
    ProjectSessionComposerLockReason.OFFLINE -> "오프라인 상태에서는 메시지를 보낼 수 없습니다. 연결 후 다시 시도해 주세요."
    ProjectSessionComposerLockReason.SYNCING -> "대화 상태를 확인하고 있습니다…"
    ProjectSessionComposerLockReason.READ_ONLY -> "보기만 권한에서는 메시지를 보낼 수 없습니다."
}

@Composable
fun ProjectSessionScreen(
    state: ProjectSessionUiState,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    authExpired: Boolean = false,
    isOffline: Boolean = false,
    sessionSynced: Boolean = true,
    onEditInput: (String) -> Unit,
    onAddAttachment: (ChatAttachmentDraft) -> Unit = {},
    onRemoveAttachment: (String) -> Unit = {},
    onAttachmentError: (String) -> Unit = {},
    onSendMessage: () -> Unit,
    onChoiceSelected: (String) -> Unit = {},
    onInterrupt: (() -> Unit)? = null,
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>>,
    onSelectModel: (ChatModelOption?) -> Unit,
    onRetry: () -> Unit,
    onBack: () -> Unit,
    workItemsActions: SessionWorkItemsActions = SessionWorkItemsActions(),
    starterActions: ProjectSessionStarterActions = ProjectSessionStarterActions(),
    recallActions: ProjectSessionRecallActions = ProjectSessionRecallActions(),
    subagentActions: ProjectSessionSubagentActions = ProjectSessionSubagentActions(),
    onOpenExistingSession: ((sessionId: String, title: String) -> Unit)? = null,
    compactAction: (@Composable () -> Unit)? = null,
    toolApprovalsSlot: (@Composable () -> Unit)? = null,
    queuedMessagesSlot: (@Composable () -> Unit)? = null,
    parityState: SessionParityUiState = SessionParityUiState(),
    onAnswerQuestion: ((requestId: String, answers: Map<String, List<String>>) -> Unit)? = null,
    onCreateSideChat: ((turnId: String?, question: String?) -> Unit)? = null,
    onTellPm: ((projectId: String, sessionTitle: String, answerText: String) -> Unit)? = null,
    onExportSessionJson: (((String) -> Unit) -> Unit)? = null,
    onDismissAnswerMenuNotice: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val session = state.session
    val effectiveOffline = isOffline ||
        state.isConnectionLost ||
        (!authExpired && HomeBriefingHelpers.isConnectivityError(state.errorMessage))
    val lockReason = resolveProjectSessionComposerLockReason(
        scope = scope,
        estopActive = estopActive,
        hostMode = hostMode,
        authExpired = authExpired,
        isOffline = effectiveOffline,
        sessionSynced = sessionSynced,
    )
    val canSendRole = lockReason == null
    val isTurnActive = !state.isSending &&
        (session?.isActiveTurn == true || !state.liveProgressLabel.isNullOrBlank())
    val canInterrupt = canSendRole && isTurnActive && !state.isInterrupting &&
        state.sessionId.isNotBlank() && session?.isArchived != true && onInterrupt != null
    var confirmingInterrupt by remember(state.sessionId, state.turnStartedAtEpochMs, canInterrupt) {
        mutableStateOf(false)
    }
    if (canInterrupt && confirmingInterrupt) {
        AlertDialog(
            onDismissRequest = { confirmingInterrupt = false },
            title = { Text("이 대화의 작업을 모두 중단할까요?") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    Text(
                        text = session?.title?.takeIf { it.isNotBlank() } ?: state.sessionId,
                        style = MaterialTheme.typography.titleSmall,
                        maxLines = 2,
                        overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                    )
                    Text("이 대화에서 실행 중이거나 대기 중인 요청과 하위 작업을 모두 멈춥니다. 이미 바뀐 파일은 되돌리지 않습니다.")
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    if (confirmingInterrupt) {
                        confirmingInterrupt = false
                        onInterrupt?.invoke()
                    }
                }) {
                    Text("이 대화 작업 중단", color = tokens.failed)
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmingInterrupt = false }) { Text("취소") }
            },
        )
    }
    val hasApprovalNotice = parityState.approvalNotice != null || parityState.approvalsError != null
    val showsApprovalsAtEnd = parityState.toolApprovals.isNotEmpty() ||
        (hasApprovalNotice && parityState.noticeQuestionId == state.lastQuestionId)
    val composerFocusRequester = remember(state.sessionId) { FocusRequester() }
    var todoSheetOpen by rememberSaveable(state.sessionId) { mutableStateOf(false) }
    var lastFocusedRevision by rememberSaveable(state.sessionId) {
        mutableIntStateOf(state.starter.cursorToEndRevision)
    }
    LaunchedEffect(state.sessionId, state.starter.cursorToEndRevision, lockReason) {
        val currentRevision = state.starter.cursorToEndRevision
        if (currentRevision > lastFocusedRevision && lockReason == null) {
            lastFocusedRevision = currentRevision
            runCatching { composerFocusRequester.requestFocus() }
        } else if (currentRevision < lastFocusedRevision) {
            lastFocusedRevision = currentRevision
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .imePadding(),
    ) {
        ChatScreenList(
            conversationKey = state.sessionId,
            hasMessages = state.messages.isNotEmpty(),
            scrollToLatestSignal = state.scrollToLatestSignal,
            modifier = Modifier.weight(1f),
        ) {
            item {
                BackHeader(onBack = onBack, label = "프로젝트")
            }
            item {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    ScreenTitle(
                        text = session?.title ?: "프로젝트 대화",
                        subtitle = state.projectName.takeIf { it.isNotBlank() },
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalAlignment = Alignment.CenterVertically) {
                        StatusPill(
                            text = session?.statusLabelKo ?: "대기",
                            tone = session?.statusTone ?: StatusTone.IDLE,
                        )
                        session?.linkedCardState?.let { CardStateBadge(it) }
                        session?.provider?.let { MonoTag(it) }
                        session?.model?.let { MonoTag(it) }
                    }
                    if (state.sessionId.isNotBlank()) {
                        SecondaryActionButton(
                            label = "이전 지시 찾기",
                            onClick = recallActions.onOpenSearchSheet,
                            modifier = Modifier.testTag("project-session-recall-search-button"),
                        )
                        compactAction?.invoke()
                    }
                }
            }
            if (state.sessionId.isNotBlank()) {
                item(key = "session-work-items") {
                    SessionWorkItemsSection(
                        sessionId = state.sessionId,
                        state = state.workItems,
                        canEdit = canSendRole && session?.isArchived != true,
                        lockReason = lockReason,
                        isArchived = session?.isArchived == true,
                        actions = workItemsActions,
                    )
                }
                if (toolApprovalsSlot != null && !showsApprovalsAtEnd) {
                    item(key = "session-tool-approvals") {
                        toolApprovalsSlot()
                    }
                }
            }
            if (state.subagents.items.isNotEmpty()) {
                item(key = "project-subagents-section") {
                    ProjectSubagentsSection(
                        state = state.subagents,
                        canWrite = canSendRole && session?.isArchived != true,
                        isOffline = effectiveOffline,
                        authExpired = authExpired,
                        isArchived = session?.isArchived == true,
                        actions = subagentActions,
                    )
                }
            }
            if (state.errorMessage != null) {
                item {
                    NoticeBox(
                        title = "대화를 불러오지 못했습니다",
                        body = formatUserFacingNetworkError(state.errorMessage),
                        tone = NoticeTone.DANGER,
                    )
                }
                if (state.messages.isEmpty()) {
                    item {
                        PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth())
                    }
                }
            }
            if (state.isLoading && state.messages.isEmpty()) {
                item {
                    Text(
                        "대화 기록을 불러오는 중…",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            } else if (state.messages.isEmpty() && state.errorMessage == null) {
                if (session?.isArchived == true) {
                    item(key = "archived-empty-state") {
                        EmptyStateCard(
                            title = "보관된 대화입니다",
                            body = "보관된 대화에서는 새 시작 카드를 사용할 수 없습니다.",
                        )
                    }
                } else {
                    item(key = "project-session-next-memories") {
                        NextSessionApprovedMemoriesCard(
                            recall = state.recall,
                            canEdit = canSendRole,
                            isSending = state.isSending,
                            actions = recallActions,
                        )
                    }
                    item(key = "project-session-starter") {
                        ProjectSessionStarterSection(
                            sessionId = state.sessionId,
                            projectName = state.projectName,
                            starter = state.starter,
                            hasActiveDraftOrAttachment = state.inputText.isNotBlank() || state.attachments.isNotEmpty(),
                            isSending = state.isSending,
                            lockReason = lockReason,
                            isOffline = effectiveOffline,
                            authExpired = authExpired,
                            actions = starterActions,
                            onOpenExistingSession = onOpenExistingSession,
                        )
                    }
                }
            }
            items(state.messages.size, key = { state.messages[it].messageId }) { index ->
                val userQuestion = state.messages[index].userQuestion
                if (userQuestion != null) {
                    val requestId = userQuestion.requestId
                    SessionQuestionCard(
                        userQuestion = userQuestion,
                        disabledReason = when {
                            lockReason != null -> projectSessionLockNoticeText(lockReason)
                            session?.isArchived == true -> "보관된 대화에서는 답할 수 없습니다."
                            onAnswerQuestion == null ->
                                projectSessionLockNoticeText(ProjectSessionComposerLockReason.SYNCING)
                            else -> null
                        },
                        isSending = requestId in parityState.answeringRequestIds,
                        isSent = requestId in parityState.answeredRequestIds,
                        errorMessage = parityState.questionErrors[requestId],
                        onAnswer = { answers -> onAnswerQuestion?.invoke(requestId, answers) },
                    )
                    return@items
                }
                val answerBlockedReason = when {
                    lockReason != null -> projectSessionLockNoticeText(lockReason)
                    session?.isArchived == true -> "보관된 대화에서는 사용할 수 없어요."
                    else -> null
                }
                val answerQuoteText = state.messages[index].displayContent.trim().take(2_000)
                SessionMessageRow(
                    state.messages[index],
                    onChoiceSubmit = if (canSendRole && index == state.messages.lastIndex && state.canSubmitChoice) onChoiceSelected else null,
                    sessionId = state.sessionId,
                    isSideChat = session?.isSideChat == true,
                    projectId = session?.projectId,
                    sessionRole = session?.role ?: "agent",
                    sessionTitle = session?.title?.takeIf { it.isNotBlank() } ?: state.sessionId,
                    answerActionEnabled = canSendRole && session?.isArchived != true,
                    answerActionBlockedReason = answerBlockedReason,
                    isAnswerActionBusy = parityState.creatingSideChat || parityState.tellingPm || parityState.exportingSession,
                    onQuoteAnswer = if (canSendRole && session?.isArchived != true && answerQuoteText.isNotEmpty()) {
                        {
                            val quoted = answerQuoteText.lines().joinToString("\n") { "> $it" }
                            val nextDraft = if (state.inputText.isBlank()) "$quoted\n\n" else "$quoted\n\n${state.inputText}"
                            onEditInput(nextDraft)
                        }
                    } else {
                        null
                    },
                    onCreateSideChat = onCreateSideChat,
                    onTellPm = onTellPm,
                    onExportSessionJson = onExportSessionJson,
                )
            }
            reportedTodoItem(state.reportedTodo, onOpenList = { todoSheetOpen = true })
            if (state.sessionId.isNotBlank() && toolApprovalsSlot != null && showsApprovalsAtEnd) {
                item(key = "session-tool-approvals-waiting") {
                    toolApprovalsSlot()
                }
            }
            if (state.isSending) {
                item(key = "uploading-turn-indicator") {
                    var uploadSeconds by remember(state.sessionId, state.sendingAttachmentCount) {
                        mutableLongStateOf(0L)
                    }
                    LaunchedEffect(state.isSending, state.sendingAttachmentCount) {
                        while (true) {
                            delay(1_000L)
                            uploadSeconds += 1L
                        }
                    }
                    val uploadLabel = if (state.sendingAttachmentCount > 0) {
                        "파일 전송 중… (${state.sendingAttachmentCount}개)"
                    } else {
                        "메시지 전송 중…"
                    }
                    val elapsedText = if (uploadSeconds >= 2L) " · ${uploadSeconds}초" else ""
                    DsCard {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(16.dp),
                                strokeWidth = 2.dp,
                                color = tokens.running,
                            )
                            Text(
                                text = "$uploadLabel$elapsedText",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg2,
                            )
                        }
                    }
                }
            } else if (isTurnActive) {
                item(key = "active-turn-indicator") {
                    val fallbackStartMs = remember(state.sessionId, state.messages.size) {
                        System.currentTimeMillis()
                    }
                    val turnStartMs = state.turnStartedAtEpochMs ?: fallbackStartMs
                    var nowMs by remember(state.sessionId, turnStartMs) {
                        mutableLongStateOf(System.currentTimeMillis())
                    }
                    LaunchedEffect(state.sessionId, turnStartMs, isTurnActive) {
                        while (true) {
                            nowMs = System.currentTimeMillis()
                            delay(1_000L)
                        }
                    }
                    val elapsedSeconds = ((nowMs - turnStartMs) / 1_000L).coerceAtLeast(0L)
                    val baseLabel = if (state.isInterrupting) {
                        "이 대화의 작업 중단 요청 중…"
                    } else {
                        state.liveProgressLabel?.takeIf { it.isNotBlank() } ?: "응답을 생성하고 있습니다…"
                    }
                    val elapsedText = when {
                        elapsedSeconds <= 0L -> ""
                        elapsedSeconds < 60L -> " · ${elapsedSeconds}초"
                        else -> " · ${elapsedSeconds / 60}분 ${elapsedSeconds % 60}초"
                    }
                    DsCard {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(16.dp),
                                strokeWidth = 2.dp,
                                color = tokens.running,
                            )
                            Text(
                                text = "$baseLabel$elapsedText",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg2,
                            )
                        }
                    }
                }
            }
        }
        if (parityState.answerMenuNotice != null || parityState.answerMenuError != null) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s1_5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                parityState.answerMenuNotice?.let { msg ->
                    NoticeBox("답변 메뉴", msg, emphasized = false)
                }
                parityState.answerMenuError?.let { err ->
                    NoticeBox("답변 메뉴 실패", err, tone = NoticeTone.DANGER)
                }
                if (onDismissAnswerMenuNotice != null) {
                    TextButton(onClick = onDismissAnswerMenuNotice) { Text("닫기") }
                }
            }
        }
        queuedMessagesSlot?.invoke()
        if (state.isDeleted) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1)
                    .navigationBarsPadding(),
            ) {
                NoticeBox(
                    title = "삭제된 대화예요",
                    body = "다른 기기에서 삭제된 대화라 메시지를 보낼 수 없어요.",
                    tone = NoticeTone.WARN,
                    modifier = Modifier
                        .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2u)
                        .testTag("session-deleted-notice"),
                )
            }
        } else if (lockReason != null) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1)
                    .navigationBarsPadding(),
            ) {
                val lockedSendBlock = state.starter.sendBlockNotice
                if (lockedSendBlock != null) {
                    NoticeBox(
                        title = "이슈 확인 후 전송을 멈췄어요",
                        body = lockedSendBlock,
                        tone = NoticeTone.WARN,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2u)
                            .testTag("starter_send_block_notice"),
                    )
                }
                val lockedRecallBlock = state.recall.sendBlockReason
                if (lockedRecallBlock != null) {
                    NoticeBox(
                        title = "인용·기억 확인 후 전송을 멈췄어요",
                        body = lockedRecallBlock.userFacingMessageKo,
                        tone = NoticeTone.WARN,
                        modifier = Modifier
                            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2u)
                            .testTag("recall-send-block-notice"),
                    )
                }
                HorizontalDivider(thickness = 1.dp, color = tokens.line)
                Text(
                    text = projectSessionLockNoticeText(lockReason),
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
                )
            }
        } else {
            var showAttachmentSheet by remember(state.sessionId) { mutableStateOf(false) }
            val picker = rememberChatAttachmentPicker(
                onAttachmentReady = onAddAttachment,
                onError = onAttachmentError,
            )
            val composerBusy = state.isSending ||
                state.starter.isRevalidatingForSend ||
                state.recall.isVerifyingForSend
            val selectedIssueRef = state.starter.selectedIssueRef
            val showRecallBanner = state.recall.attachedQuotes.isNotEmpty() ||
                state.recall.sendBlockReason != null ||
                state.recall.isVerifyingForSend
            val starterNoticeBanner: (@Composable () -> Unit)? = when {
                state.starter.sendBlockNotice != null -> {
                    {
                        NoticeBox(
                            title = "이슈 확인 후 전송을 멈췄어요",
                            body = state.starter.sendBlockNotice,
                            tone = NoticeTone.WARN,
                            modifier = Modifier.testTag("starter_send_block_notice"),
                        )
                    }
                }
                state.starter.draftNotice != null -> {
                    {
                        NoticeBox(
                            title = "초안 보호",
                            body = state.starter.draftNotice,
                            tone = NoticeTone.INFO,
                            modifier = Modifier.testTag("starter_draft_notice"),
                        )
                    }
                }
                else -> null
            }
            UnifiedChatComposer(
                value = state.inputText,
                placeholder = "프로젝트 대화에 메시지 보내기",
                canSend = !composerBusy && (state.inputText.trim().isNotEmpty() || state.attachments.isNotEmpty()),
                isSending = composerBusy,
                onEdit = onEditInput,
                onSend = onSendMessage,
                isRunning = isTurnActive,
                isStopping = state.isInterrupting,
                onStop = if (canInterrupt) ({ confirmingInterrupt = true }) else null,
                onOpenPlus = { showAttachmentSheet = true },
                modelTargetId = state.sessionId,
                voiceContext = listOf(session?.projectId, scope),
                currentModel = session?.model,
                selectedModel = state.selectedModel,
                showModelPicker = true,
                modelEnabled = !composerBusy && state.sessionId.isNotBlank(),
                onLoadModels = onLoadModels,
                onSelectModel = onSelectModel,
                attachments = state.attachments,
                onRemoveAttachment = onRemoveAttachment,
                errorBanner = starterNoticeBanner,
                focusRequester = composerFocusRequester,
                cursorToEndRevision = state.starter.cursorToEndRevision,
                headerContextSlot = selectedIssueRef?.let { ref ->
                    {
                        SelectedStarterIssueBanner(
                            ref = ref,
                            onClear = starterActions.onClearSelectedIssue,
                        )
                    }
                },
                recallContextSlot = if (showRecallBanner) {
                    {
                        AttachedQuotesComposerBanner(
                            quotes = state.recall.attachedQuotes,
                            sendBlockReason = state.recall.sendBlockReason,
                            isVerifying = state.recall.isVerifyingForSend,
                            isSending = state.isSending,
                            onRemoveQuote = recallActions.onRemoveAttachedQuote,
                            onDismissSendBlock = recallActions.onDismissSendBlock,
                        )
                    }
                } else {
                    null
                },
                onImeComposingChanged = starterActions.onImeComposingChanged,
                directoryTarget = state.sessionId.trim().takeIf { it.isNotEmpty() }?.let { ComposerDirectoryTarget.Session(it) },
            )
            if (showAttachmentSheet) {
                ChatAttachmentSheet(
                    onDismiss = { showAttachmentSheet = false },
                    onTakePhoto = picker.launchCamera,
                    onPickPhoto = picker.launchPhotoPicker,
                    onPickFile = picker.launchFilePicker,
                    onOpenRecallQuote = recallActions.onOpenSearchSheet,
                )
            }
        }
        if (state.recall.isSearchSheetOpen) {
            OwnerRecallSearchSheet(
                recall = state.recall,
                scope = scope,
                isOffline = effectiveOffline,
                authExpired = authExpired,
                targetProjectId = session?.projectId,
                actions = recallActions,
            )
        }
        if (todoSheetOpen) {
            SessionTodoSheet(
                sessionId = state.sessionId,
                state = state.workItems,
                canEdit = canSendRole && session?.isArchived != true,
                lockReason = lockReason,
                isArchived = session?.isArchived == true,
                actions = workItemsActions,
                onDismiss = { todoSheetOpen = false },
            )
        }
    }
}

@Composable
internal fun SessionMessageRow(
    message: ProjectSessionMessage,
    onChoiceSubmit: ((String) -> Unit)?,
    sessionId: String = "",
    isSideChat: Boolean = false,
    projectId: String? = null,
    sessionRole: String = "agent",
    sessionTitle: String = "",
    answerActionEnabled: Boolean = false,
    answerActionBlockedReason: String? = null,
    isAnswerActionBusy: Boolean = false,
    onQuoteAnswer: (() -> Unit)? = null,
    onCreateSideChat: ((turnId: String?, question: String?) -> Unit)? = null,
    onTellPm: ((projectId: String, sessionTitle: String, answerText: String) -> Unit)? = null,
    onExportSessionJson: (((String) -> Unit) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    when {
        message.role == BotChatRole.USER -> {
            val bubbleShape = RoundedCornerShape(AgentFlowRadius.xl)
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                when (message.turnStatus?.lowercase()) {
                    "queued" -> StatusPill("대기 중", StatusTone.NEEDS)
                    "cancelled" -> StatusPill("취소됨", StatusTone.IDLE)
                    else -> Unit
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
                            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
                    ) {
                        SelectionContainer {
                            Text(
                                text = message.content,
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg,
                            )
                        }
                    }
                }
            }
        }
        message.isError -> {
            NoticeBox(
                title = "실행 오류",
                body = message.content,
                tone = NoticeTone.DANGER,
            )
        }
        else -> {
            DsCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "어시스턴트",
                        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg3,
                    )
                    if (message.content.isNotBlank()) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            CopyTextButton(text = message.content)
                            if (sessionId.isNotBlank()) {
                                AnswerMenuButton(
                                    message = message,
                                    sessionId = sessionId,
                                    isSideChat = isSideChat,
                                    projectId = projectId,
                                    sessionRole = sessionRole,
                                    sessionTitle = sessionTitle,
                                    actionEnabled = answerActionEnabled,
                                    blockedReason = answerActionBlockedReason,
                                    busy = isAnswerActionBusy,
                                    onQuoteAnswer = onQuoteAnswer,
                                    onCreateSideChat = onCreateSideChat,
                                    onTellPm = onTellPm,
                                    onExportSessionJson = onExportSessionJson,
                                )
                            }
                        }
                    }
                }
                SelectionContainer {
                    MarkdownText(
                        text = message.displayContent,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
                message.genuiBlocks.forEach { block ->
                    SessionChoiceBlock(block = block, onSubmit = onChoiceSubmit)
                }
            }
        }
    }
}

@Composable
private fun AnswerMenuButton(
    message: ProjectSessionMessage,
    sessionId: String,
    isSideChat: Boolean,
    projectId: String?,
    sessionRole: String,
    sessionTitle: String,
    actionEnabled: Boolean,
    blockedReason: String?,
    busy: Boolean,
    onQuoteAnswer: (() -> Unit)?,
    onCreateSideChat: ((turnId: String?, question: String?) -> Unit)?,
    onTellPm: ((projectId: String, sessionTitle: String, answerText: String) -> Unit)?,
    onExportSessionJson: (((String) -> Unit) -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    var expanded by remember(message.messageId) { mutableStateOf(false) }
    var showSideChatDialog by remember(message.messageId) { mutableStateOf(false) }
    var sideChatQuestion by remember(message.messageId) { mutableStateOf("") }
    fun copy(value: String) {
        scope.launch {
            clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("agentflow", value)))
        }
    }
    Box {
        IconButton(
            onClick = { expanded = true },
            modifier = Modifier
                .sizeIn(minWidth = AgentFlowComponentSize.controlMd, minHeight = AgentFlowComponentSize.controlMd)
                .testTag("answer-menu-${message.messageId}"),
        ) {
            Icon(
                imageVector = DsIcons.Dots,
                contentDescription = "답변 메뉴",
                tint = tokens.fg2,
            )
        }
        DropdownMenu(
            expanded = expanded,
            onDismissRequest = { expanded = false },
        ) {
            DropdownMenuItem(
                text = {
                    Column {
                        Text("인용해서 이어 쓰기")
                        if (onQuoteAnswer == null && !blockedReason.isNullOrBlank()) {
                            Text(blockedReason, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
                        }
                    }
                },
                enabled = onQuoteAnswer != null,
                onClick = {
                    expanded = false
                    onQuoteAnswer?.invoke()
                },
            )
            if (onCreateSideChat != null) {
                val sideReason = when {
                    isSideChat -> "곁가지 대화에서는 다시 열 수 없어요."
                    !actionEnabled -> blockedReason
                    else -> null
                }
                DropdownMenuItem(
                    text = {
                        Column {
                            Text("곁가지 질문")
                            if (!sideReason.isNullOrBlank()) {
                                Text(sideReason, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
                            }
                        }
                    },
                    enabled = actionEnabled && !isSideChat && !busy,
                    onClick = {
                        expanded = false
                        showSideChatDialog = true
                    },
                )
            }
            if (!projectId.isNullOrBlank() && sessionRole == "agent" && !isSideChat && onTellPm != null) {
                DropdownMenuItem(
                    text = {
                        Column {
                            Text("PM에게 전달")
                            if (!actionEnabled && !blockedReason.isNullOrBlank()) {
                                Text(blockedReason, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
                            }
                        }
                    },
                    enabled = actionEnabled && !busy,
                    onClick = {
                        expanded = false
                        onTellPm(projectId, sessionTitle, message.content)
                    },
                )
            }
            HorizontalDivider(color = tokens.line)
            DropdownMenuItem(
                text = { Text("답변 복사") },
                onClick = {
                    expanded = false
                    copy(message.content)
                },
            )
            DropdownMenuItem(
                text = { Text("마크다운 복사") },
                onClick = {
                    expanded = false
                    copy(message.displayContent)
                },
            )
            if (onExportSessionJson != null) {
                DropdownMenuItem(
                    text = { Text("JSON 복사") },
                    enabled = !busy,
                    onClick = {
                        expanded = false
                        onExportSessionJson { jsonText -> copy(jsonText) }
                    },
                )
            }
            DropdownMenuItem(
                text = { Text("세션 ID 복사") },
                onClick = {
                    expanded = false
                    copy(sessionId)
                },
            )
        }
    }
    if (showSideChatDialog) {
        AlertDialog(
            onDismissRequest = { showSideChatDialog = false },
            title = { Text("곁가지 질문 열기") },
            text = {
                OutlinedTextField(
                    value = sideChatQuestion,
                    onValueChange = { sideChatQuestion = it },
                    label = { Text("질문 (비워 두면 빈 대화로 열려요)") },
                    modifier = Modifier.fillMaxWidth().testTag("side-chat-question-input"),
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val trimmed = sideChatQuestion.trim().takeIf { it.isNotEmpty() }
                        showSideChatDialog = false
                        sideChatQuestion = ""
                        onCreateSideChat?.invoke(message.turnId, trimmed)
                    },
                    enabled = !busy,
                ) { Text("열기") }
            },
            dismissButton = {
                TextButton(onClick = { showSideChatDialog = false }) { Text("취소") }
            },
        )
    }
}

@Composable
internal fun SessionChoiceBlock(block: GenUiGateResult, onSubmit: ((String) -> Unit)?) {
    val allowed = block as? GenUiGateResult.Allowed
    if (allowed != null && allowed.kind == GenUiAllowedKind.FORM && allowed.payload.sessionInput) {
        val fields = allowed.payload.fields
        val values = rememberGenUiFormValues(allowed.id, fields)
        val active = onSubmit != null && allowed.isOpen
        GenUiFrame(result = allowed, formValues = values, formEnabled = active)
        PrimaryActionButton(
            label = allowed.submitLabel ?: "보내기",
            onClick = {
                if (active) onSubmit?.invoke(buildString {
                    append(allowed.title)
                    for (field in fields) append("\n${field.label}: ${values[field.id].orEmpty().trim()}")
                })
            },
            modifier = Modifier.fillMaxWidth(),
            enabled = active && fields.any { !values[it.id].isNullOrBlank() } &&
                fields.none { it.required && values[it.id].isNullOrBlank() },
        )
        return
    }
    val selectable = allowed != null && allowed.kind == GenUiAllowedKind.SELECT_LIST
    var selectedId by remember(allowed?.id) { mutableStateOf<String?>(null) }
    val isFinished = allowed != null && !allowed.isOpen
    val enabled = selectable && onSubmit != null && !isFinished
    val selected = allowed?.payload?.options?.firstOrNull { it.id == selectedId }
    GenUiFrame(
        result = block,
        selectedOptionId = selected?.id,
        optionsEnabled = enabled,
        onOptionSelected = { _, optionId -> if (enabled) selectedId = optionId },
    )
    if (selectable) {
        PrimaryActionButton(
            label = allowed?.submitLabel ?: "선택",
            onClick = { selected?.let { onSubmit?.invoke(it.displayName) } },
            modifier = Modifier.fillMaxWidth(),
            enabled = enabled && selected != null,
        )
    }
}
