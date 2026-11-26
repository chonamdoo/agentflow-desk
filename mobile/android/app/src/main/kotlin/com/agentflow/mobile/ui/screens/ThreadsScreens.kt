package com.agentflow.mobile.ui.screens

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateMap
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.BandedFrame
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.GenUiFormFields
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.components.rememberGenUiFormValues
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiFormPlacement
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiLayout
import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.ThreadBot
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.FormSubmitState
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.ui.components.ScreenList
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

@Stable
sealed interface BotThreadTimelineRow {
    val id: String
    val contentType: String

    @Immutable
    data class Chat(val message: BotChatMessage) : BotThreadTimelineRow {
        override val id: String = "chat-${message.messageId}"
        override val contentType: String = "chat-${message.role.name}"
    }

    @Immutable
    data class StreamMessage(val messageId: String, val content: String) : BotThreadTimelineRow {
        override val id: String = "m-$messageId"
        override val contentType: String = "stream-message"
    }

    @Immutable
    data class ToolCall(val toolCallId: String, val toolCallName: String, val completed: Boolean) : BotThreadTimelineRow {
        override val id: String = "t-$toolCallId"
        override val contentType: String = "tool-call"
    }
}

@Composable
fun ThreadsScreen(
    bots: ImmutableList<ThreadBot>,
    rooms: ImmutableList<RoomSummary>,
    connected: Boolean,
    authExpired: Boolean = false,
    errorMessage: String? = null,
    onRetry: () -> Unit = {},
    onOpenPairing: () -> Unit = {},
    onOpenBot: (ThreadBot) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item(key = "header", contentType = "title") {
            ScreenTitle("봇", subtitle = "여러 프로젝트에서 함께 쓰는 봇과 그룹 대화입니다.")
        }
        if (!connected) {
            item(key = "unpaired", contentType = "empty") {
                EmptyStateCard(
                    title = "연결된 Desk가 없습니다",
                    body = "기기를 연결하면 봇 대화와 그룹 대화가 여기에 표시됩니다.",
                    actionLabel = "기기 연결",
                    onAction = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (authExpired) {
            item(key = "auth-expired", contentType = "empty") {
                EmptyStateCard(
                    title = "다시 연결이 필요합니다",
                    body = errorMessage ?: "기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요.",
                    actionLabel = "기기 다시 연결",
                    onAction = onOpenPairing,
                    secondaryActionLabel = "다시 시도",
                    onSecondaryAction = onRetry,
                )
            }
            return@ScreenList
        }
        if (errorMessage != null && bots.isEmpty() && rooms.isEmpty()) {
            item(key = "unreachable", contentType = "empty") {
                EmptyStateCard(
                    title = "Desk에 연결할 수 없습니다",
                    body = "$errorMessage\n데스크톱이 켜져 있는지 확인하거나 기기를 다시 연결하세요.",
                    actionLabel = "다시 시도",
                    onAction = onRetry,
                    secondaryActionLabel = "기기 연결",
                    onSecondaryAction = onOpenPairing,
                )
            }
            return@ScreenList
        }
        item(key = "section-bots", contentType = "section") { SectionLabel("봇") }
        if (bots.isEmpty()) {
            item(key = "empty-bots", contentType = "empty") {
                EmptyStateCard(
                    title = "봇이 없습니다",
                    body = "Desk에 등록된 봇이 생기면 여기에 표시됩니다.",
                )
            }
        }
        items(
            items = bots,
            key = { "bot-" + it.botId },
            contentType = { "bot-row" },
        ) { bot ->
            val onClick = remember(bot.botId, onOpenBot) { { onOpenBot(bot) } }
            ThreadBotRow(bot = bot, onClick = onClick)
        }
        item(key = "section-rooms", contentType = "section") { SectionLabel("그룹 대화") }
        if (rooms.isEmpty()) {
            item(key = "empty-rooms", contentType = "notice") {
                NoticeBox("열린 그룹 대화가 없습니다", "", emphasized = false)
            }
        }
        items(
            items = rooms,
            key = { "room-" + it.roomId },
            contentType = { "room-row" },
        ) { room ->
            DsCard {
                Text(room.name, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                Text(
                    room.detailLine,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
    }
}

@Composable
private fun ThreadBotRow(
    bot: ThreadBot,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(onClick = onClick) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BotAvatar(seed = bot.botId, state = bot.characterState, size = 44.dp)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(bot.displayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                Text(
                    bot.subtitle,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            if (bot.pendingCount > 0) StatusPill("확인 ${bot.pendingCount}", StatusTone.NEEDS)
        }
        CardStateBadge(bot.cardState)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BotThreadScreen(
    bot: BotSummary?,
    live: BotLiveUiState,
    composerStateFlow: StateFlow<BotChatComposerState> = remember { MutableStateFlow(BotChatComposerState()) },
    approvals: ImmutableList<BotApprovalItem> = persistentListOf(),
    inbox: InboxUiState,
    nowMs: Long,
    dispatchInbox: (InboxUiIntent) -> Unit,
    formStates: ImmutableMap<String, FormSubmitState>,
    onSubmitForm: (GenUiGateResult.Allowed, Map<String, String>) -> Unit,
    onEditChatInput: (String) -> Unit = {},
    onSendChatMessage: () -> Unit = {},
    canToggleMcp: Boolean = false,
    onToggleMcpInstall: (String, Boolean) -> Unit = { _, _ -> },
    onOpenApproval: (String) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val stream = live.streamState
    val allowed = remember(live.genUiBlocks) {
        live.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>().toImmutableList()
    }
    val openBlocks = remember(allowed) { allowed.filter { !it.isSubmitted } }
    val inlineForm = remember(openBlocks) {
        openBlocks.firstOrNull {
            it.kind == GenUiAllowedKind.FORM &&
                GenUiLayout.formPlacement(it.payload.fields.size) == GenUiFormPlacement.INLINE_WITH_KEYBOARD_BAR
        }
    }
    val inlineValues = inlineForm?.let { rememberGenUiFormValues(it.id, it.payload.fields) }
    var sheetFormId by remember { mutableStateOf<String?>(null) }
    val sentValues = remember { mutableStateMapOf<String, Map<String, String>>() }
    val submit = remember(onSubmitForm) {
        { block: GenUiGateResult.Allowed, values: Map<String, String> ->
            sentValues[block.id] = values.toMap()
            onSubmitForm(block, values.toMap())
        }
    }
    val sheetForm = openBlocks.firstOrNull { it.id == sheetFormId }
    LaunchedEffect(sheetFormId, formStates[sheetFormId]) {
        if (sheetFormId != null && formStates[sheetFormId] is FormSubmitState.Accepted) sheetFormId = null
    }
    val timelineRows = remember(live.chatMessages, stream.messages, stream.toolCalls) {
        buildList<BotThreadTimelineRow> {
            val chatMessageIds = live.chatMessages.mapTo(mutableSetOf()) { it.messageId }
            live.chatMessages.forEach { add(BotThreadTimelineRow.Chat(it)) }
            stream.messages.forEach { msg ->
                if (msg.messageId !in chatMessageIds) {
                    add(BotThreadTimelineRow.StreamMessage(msg.messageId, msg.content))
                }
            }
            stream.toolCalls.forEach { call ->
                add(BotThreadTimelineRow.ToolCall(call.toolCallId, call.toolCallName, call.completed))
            }
        }.toImmutableList()
    }
    val submittedBlocks = remember(allowed, formStates) {
        allowed.filter { formStates[it.id] is FormSubmitState.Accepted || it.isSubmitted }.toImmutableList()
    }
    val framedBlocks = remember(live.genUiBlocks) {
        live.genUiBlocks.filter { (it as? GenUiGateResult.Allowed)?.isSubmitted != true }.toImmutableList()
    }
    val onOpenFormSheet = remember { { id: String -> sheetFormId = id } }

    Column(modifier = modifier.fillMaxSize().background(tokens.bg).imePadding()) {
        BotThreadMessageList(
            bot = bot,
            connectionStatus = stream.connectionStatus,
            streamError = stream.lastError,
            historyError = live.historyError,
            isLoadingHistory = live.isLoadingHistory,
            timelineRows = timelineRows,
            submittedBlocks = submittedBlocks,
            framedBlocks = framedBlocks,
            hasAllowedBlocks = allowed.isNotEmpty(),
            hasProgressItems = remember(allowed) { allowed.any { it.payload.progressItems.isNotEmpty() } },
            approvals = approvals,
            inbox = inbox,
            nowMs = nowMs,
            dispatchInbox = dispatchInbox,
            formStates = formStates,
            sentValues = sentValues,
            inlineFormId = inlineForm?.id,
            inlineValues = inlineValues,
            onOpenFormSheet = onOpenFormSheet,
            onOpenApproval = onOpenApproval,
            mcpInstalls = live.mcpInstalls,
            mcpBusyInstallIds = live.mcpBusyInstallIds,
            mcpError = live.mcpError,
            canToggleMcp = canToggleMcp,
            onToggleMcpInstall = onToggleMcpInstall,
            onBack = onBack,
            modifier = Modifier.weight(1f),
        )
        if (inlineForm != null && inlineValues != null && formStates[inlineForm.id] !is FormSubmitState.Accepted) {
            InlineGenUiSubmitBar(
                inlineForm = inlineForm,
                inlineValues = inlineValues,
                formState = formStates[inlineForm.id] ?: FormSubmitState.Idle,
                onSubmit = { submit(inlineForm, inlineValues) },
            )
        }
        if (bot != null) {
            BotChatComposerSlot(
                composerStateFlow = composerStateFlow,
                placeholder = "${bot.displayName}에게 말하기",
                onEdit = onEditChatInput,
                onSend = onSendChatMessage,
            )
        }
    }

    if (sheetForm != null) {
        val values = rememberGenUiFormValues(sheetForm.id, sheetForm.payload.fields)
        ModalBottomSheet(
            onDismissRequest = { sheetFormId = null },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = tokens.s3,
            shape = RoundedCornerShape(topStart = AgentFlowRadius.sheetTop, topEnd = AgentFlowRadius.sheetTop),
        ) {
            Column(
                modifier = Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp).imePadding(),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                ScreenTitle(sheetForm.title.ifBlank { "정보 입력" })
                Text(
                    "${bot?.displayName.orEmpty()} 봇이 그린 화면",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
                GenUiFormFields(sheetForm.payload.fields, values)
                val sheetState = formStates[sheetForm.id] ?: FormSubmitState.Idle
                (sheetState as? FormSubmitState.Failed)?.let { NoticeBox("보내지 못했습니다", it.message, tone = NoticeTone.DANGER) }
                Text("보내면 승인 카드로 올라갑니다", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                if (GenUiLayout.missingRequired(sheetForm.payload.fields, values).isEmpty()) {
                    PhasedActionButton(
                        label = sheetForm.submitLabel ?: "보내기",
                        phase = when (sheetState) {
                            FormSubmitState.Submitting -> ButtonPhase.SUBMITTING
                            is FormSubmitState.Accepted -> ButtonPhase.WAITING_SNAPSHOT
                            else -> ButtonPhase.IDLE
                        },
                        onClick = { submit(sheetForm, values) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                } else {
                    PrimaryActionButton("보내기", {}, Modifier.fillMaxWidth(), enabled = false)
                }
            }
        }
    }
}

@Composable
private fun BotThreadMessageList(
    bot: BotSummary?,
    connectionStatus: AgUiConnectionStatus,
    streamError: String?,
    historyError: String?,
    isLoadingHistory: Boolean,
    timelineRows: ImmutableList<BotThreadTimelineRow>,
    submittedBlocks: ImmutableList<GenUiGateResult.Allowed>,
    framedBlocks: ImmutableList<GenUiGateResult>,
    hasAllowedBlocks: Boolean,
    hasProgressItems: Boolean,
    approvals: ImmutableList<BotApprovalItem>,
    inbox: InboxUiState,
    nowMs: Long,
    dispatchInbox: (InboxUiIntent) -> Unit,
    formStates: ImmutableMap<String, FormSubmitState>,
    sentValues: SnapshotStateMap<String, Map<String, String>>,
    inlineFormId: String?,
    inlineValues: SnapshotStateMap<String, String>?,
    onOpenFormSheet: (String) -> Unit,
    onOpenApproval: (String) -> Unit,
    mcpInstalls: ImmutableList<McpInstallSummary>,
    mcpBusyInstallIds: Set<String>,
    mcpError: String?,
    canToggleMcp: Boolean,
    onToggleMcpInstall: (String, Boolean) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item(key = "back", contentType = "back") { BackHeader(onBack = onBack, label = "봇") }
        if (bot == null) {
            item(key = "missing-bot", contentType = "notice") {
                NoticeBox("이 봇은 더 이상 목록에 없습니다", "")
            }
            return@ScreenList
        }
        item(key = "bot-header", contentType = "bot-header") {
            BotThreadHeader(bot = bot, connectionStatus = connectionStatus)
        }
        if (streamError != null || historyError != null || bot.activeRunSummary.isNotBlank()) {
            item(key = "streaming-status", contentType = "streaming-status") {
                BotStreamingStatusRow(
                    activeRunSummary = bot.activeRunSummary,
                    streamError = streamError,
                    historyError = historyError,
                )
            }
        }
        items(
            items = submittedBlocks,
            key = { "sent-" + it.id },
            contentType = { "submitted-form" },
        ) { block ->
            val approvalId = (formStates[block.id] as? FormSubmitState.Accepted)?.approvalId
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                BandedFrame(botName = bot.displayName) {
                    Text("보낸 값", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    sentValues[block.id]?.let { values ->
                        block.payload.fields.forEach { field ->
                            val value = (values[field.id] ?: field.value).trim()
                            if (value.isNotEmpty()) KeyValueRow(field.label, value)
                        }
                    }
                    Text("접수됨", style = MaterialTheme.typography.labelLarge, color = tokens.done)
                }
                if (approvalId != null) {
                    val pending = approvals.any { it.approvalId == approvalId }
                    Text(
                        if (pending) "보낸 값이 승인 카드로 올라갔습니다. 아래 승인 대기에서 결정합니다." else "승인 카드가 만들어졌습니다. 다음 스냅샷에서 나타납니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                    val openAction = remember(approvalId, onOpenApproval) { { onOpenApproval(approvalId) } }
                    SecondaryActionButton("승인 카드 열기", openAction, Modifier.fillMaxWidth(), enabled = pending)
                }
            }
        }
        if (approvals.isNotEmpty()) {
            item(key = "approvals-header", contentType = "section") { SectionLabel("확인 대기") }
            items(
                items = approvals,
                key = { "apr-" + it.approvalId },
                contentType = { "approval-panel" },
            ) { approval ->
                ApprovalPanel(approval, inbox, nowMs, dispatchInbox)
            }
            if (hasAllowedBlocks) {
                item(key = "authority-note", contentType = "caption") {
                    Text(
                        "위는 봇이 그렸고 아래는 앱이 그렸습니다. 띠가 있으면 봇이 그린 화면입니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }
        items(
            items = timelineRows,
            key = { it.id },
            contentType = { it.contentType },
        ) { row ->
            BotTimelineRowItem(row = row, botDisplayName = bot.displayName)
        }
        formStates.entries.firstOrNull { it.value is FormSubmitState.Failed }?.let { (blockId, failed) ->
            item(key = "form-err-$blockId", contentType = "notice") {
                NoticeBox("보내지 못했습니다", (failed as FormSubmitState.Failed).message, tone = NoticeTone.DANGER)
            }
        }
        if (hasProgressItems) {
            item(key = "progress-note", contentType = "caption") {
                Text(
                    "화면이 좁아 아바타는 뺐습니다. 이름과 진행 막대만으로 진행 상황을 볼 수 있습니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
        items(
            items = framedBlocks,
            key = { block ->
                when (block) {
                    is GenUiGateResult.Allowed -> "gen-" + block.id
                    is GenUiGateResult.DegradedToProse -> "gen-" + block.id
                }
            },
            contentType = { block ->
                when (block) {
                    is GenUiGateResult.Allowed -> "genui-allowed"
                    is GenUiGateResult.DegradedToProse -> "genui-prose"
                }
            },
        ) { block ->
            GenUiFrame(
                result = block,
                formValues = (block as? GenUiGateResult.Allowed)
                    ?.takeIf { it.id == inlineFormId }
                    ?.let { inlineValues },
                onOpenFormSheet = onOpenFormSheet,
            )
        }
        if (timelineRows.isEmpty() && framedBlocks.isEmpty() && approvals.isEmpty()) {
            item(key = "empty-chat", contentType = "notice") {
                NoticeBox(
                    title = if (isLoadingHistory) "대화를 불러오는 중입니다" else "대화를 시작해 보세요",
                    body = if (isLoadingHistory) {
                        "이전 대화 내역을 확인하고 있습니다."
                    } else {
                        "아래 입력창에서 ${bot.displayName}에게 질문하거나 작업을 바로 요청할 수 있습니다."
                    },
                    emphasized = false,
                )
            }
        }
        if (mcpInstalls.isNotEmpty() || mcpError != null) {
            item(key = "mcp-section", contentType = "section") { SectionLabel("연결된 MCP 도구") }
            if (mcpError != null) {
                item(key = "mcp-error", contentType = "notice") {
                    NoticeBox("MCP 연결 변경 실패", mcpError, tone = NoticeTone.DANGER)
                }
            }
            items(
                items = mcpInstalls,
                key = { "mcp-" + it.installId },
                contentType = { "mcp-row" },
            ) { install ->
                val attached = install.isAttached(bot.botId)
                val busy = install.installId in mcpBusyInstallIds
                DsCard {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(install.titleKo, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            Text(
                                "${install.transport} · ${install.healthLabelKo}",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                            )
                        }
                        DsSwitch(
                            checked = attached,
                            onCheckedChange = { next -> onToggleMcpInstall(install.installId, next) },
                            enabled = canToggleMcp && !busy,
                        )
                    }
                }
            }
            if (!canToggleMcp) {
                item(key = "mcp-readonly-hint", contentType = "notice") {
                    Text(
                        "읽기 전용 기기에서는 MCP 연결을 바꿀 수 없습니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }
        item(key = "diagnostics", contentType = "diagnostics") {
            val entries = remember(bot.botId, bot.slug, bot.policyEpoch, bot.activeRunId) {
                buildList {
                    add(AuthorityEntry("botId", bot.botId))
                    add(AuthorityEntry("slug", bot.slug))
                    add(AuthorityEntry("policyEpoch", bot.policyEpoch.toString()))
                    bot.activeRunId?.let { add(AuthorityEntry("activeRunId", it)) }
                }
            }
            CollapsibleDiagnosticsCard(entries = entries)
        }
    }
}

@Composable
private fun BotThreadHeader(
    bot: BotSummary,
    connectionStatus: AgUiConnectionStatus,
) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BotAvatar(seed = bot.identitySeed, state = bot.characterState, size = 48.dp, ground = tokens.bg)
            Column {
                ScreenTitle(bot.displayName)
                Text(bot.characterState.labelKo, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            CardStateBadge(bot.cardState)
            when (connectionStatus) {
                AgUiConnectionStatus.LIVE -> StatusPill("실시간", StatusTone.DONE)
                AgUiConnectionStatus.RECONNECTING -> StatusPill("다시 연결 중…", StatusTone.NEEDS)
                AgUiConnectionStatus.FAILED -> StatusPill("연결 끊김", StatusTone.REFUSAL)
                AgUiConnectionStatus.CONNECTING -> StatusPill("연결 중", tokens.fg3)
                AgUiConnectionStatus.IDLE -> StatusPill("대기", tokens.fg3)
            }
        }
    }
}

@Composable
private fun BotStreamingStatusRow(
    activeRunSummary: String,
    streamError: String?,
    historyError: String?,
) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        streamError?.let { NoticeBox("스트림 알림", it, tone = NoticeTone.WARN, emphasized = false) }
        historyError?.let { NoticeBox("대화 기록 알림", it, tone = NoticeTone.WARN, emphasized = false) }
        if (activeRunSummary.isNotBlank()) {
            Text(
                activeRunSummary,
                style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg2,
            )
        }
    }
}

@Composable
private fun InlineGenUiSubmitBar(
    inlineForm: GenUiGateResult.Allowed,
    inlineValues: Map<String, String>,
    formState: FormSubmitState,
    onSubmit: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val missing = GenUiLayout.missingRequired(inlineForm.payload.fields, inlineValues)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.s1)
            .border(1.dp, tokens.line)
            .padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text("보내면 승인 카드로 올라갑니다", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        if (missing.isEmpty()) {
            PhasedActionButton(
                label = inlineForm.submitLabel ?: "보내기",
                phase = when (formState) {
                    FormSubmitState.Submitting -> ButtonPhase.SUBMITTING
                    is FormSubmitState.Accepted -> ButtonPhase.WAITING_SNAPSHOT
                    else -> ButtonPhase.IDLE
                },
                onClick = onSubmit,
                modifier = Modifier.fillMaxWidth(),
            )
        } else {
            PrimaryActionButton("보내기", {}, Modifier.fillMaxWidth(), enabled = false)
        }
    }
}

@Composable
private fun BotTimelineRowItem(
    row: BotThreadTimelineRow,
    botDisplayName: String,
) {
    val tokens = AgentFlowTokens.colors
    when (row) {
        is BotThreadTimelineRow.Chat -> BotChatMessageItem(row.message, botDisplayName)
        is BotThreadTimelineRow.StreamMessage -> BotProseCard(
            text = row.content,
            headerLabel = "$botDisplayName 봇이 쓴 글 (참고용, 판단 근거 아님)",
        )
        is BotThreadTimelineRow.ToolCall -> DsCard(contentPadding = 12) {
            Text(
                "${row.toolCallName} · ${if (row.completed) "완료" else "실행 중"}",
                style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg2,
            )
        }
    }
}

@Composable
private fun BotChatMessageItem(
    message: BotChatMessage,
    botDisplayName: String,
) {
    val tokens = AgentFlowTokens.colors
    when (message.role) {
        BotChatRole.USER -> {
            val bubbleShape = RoundedCornerShape(AgentFlowRadius.xl)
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
                    Text(
                        text = message.content,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
            }
        }
        BotChatRole.TOOL -> {
            DsCard(contentPadding = 12) {
                Text(
                    text = message.content,
                    style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg2,
                )
            }
        }
        BotChatRole.SYSTEM -> {
            NoticeBox(title = "안내", body = message.content, emphasized = false)
        }
        BotChatRole.ASSISTANT -> {
            BotProseCard(
                text = message.content,
                headerLabel = "$botDisplayName 봇이 쓴 글 (참고용, 판단 근거 아님)",
            )
        }
    }
}

@Composable
private fun BotChatComposerSlot(
    composerStateFlow: StateFlow<BotChatComposerState>,
    placeholder: String,
    onEdit: (String) -> Unit,
    onSend: () -> Unit,
) {
    val composer by composerStateFlow.collectAsStateWithLifecycle()
    val tokens = AgentFlowTokens.colors
    val canSend = composer.input.isNotBlank() && !composer.isSending
    val inputShape = RoundedCornerShape(AgentFlowRadius.xl)
    val buttonShape = RoundedCornerShape(AgentFlowRadius.lg)
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val sendScaleState = animateFloatAsState(
        targetValue = if (canSend && pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "chat-send-scale",
    )
    Column(modifier = Modifier.fillMaxWidth().background(tokens.s1)) {
        HorizontalDivider(thickness = 1.dp, color = tokens.line)
        composer.errorMessage?.let { error ->
            Box(modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 10.dp)) {
                NoticeBox("메시지를 보내지 못했습니다", error, tone = NoticeTone.DANGER)
            }
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.Bottom,
        ) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 44.dp)
                    .clip(inputShape)
                    .background(tokens.sunk, inputShape)
                    .border(1.dp, tokens.line2, inputShape)
                    .padding(horizontal = 14.dp, vertical = 11.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (composer.input.isEmpty()) {
                    Text(
                        text = placeholder,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg4,
                    )
                }
                BasicTextField(
                    value = composer.input,
                    onValueChange = onEdit,
                    modifier = Modifier.fillMaxWidth(),
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                    cursorBrush = SolidColor(tokens.fg),
                    maxLines = 4,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                    keyboardActions = KeyboardActions(onSend = { if (canSend) onSend() }),
                )
            }
            val sendBg = if (canSend) tokens.action else tokens.s2
            val sendFg = if (canSend) tokens.actionInk else tokens.fg4
            Box(
                modifier = Modifier
                    .graphicsLayer {
                        val scale = sendScaleState.value
                        scaleX = scale
                        scaleY = scale
                    }
                    .size(44.dp)
                    .clip(buttonShape)
                    .background(sendBg, buttonShape)
                    .then(
                        if (canSend) {
                            Modifier.clickable(
                                interactionSource = interactionSource,
                                indication = null,
                                role = Role.Button,
                                onClickLabel = "보내기",
                                onClick = onSend,
                            )
                        } else {
                            Modifier.border(1.dp, tokens.line, buttonShape)
                        },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                if (composer.isSending) {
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
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        }
    }
}
