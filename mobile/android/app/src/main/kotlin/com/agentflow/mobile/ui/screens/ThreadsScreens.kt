package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.BandedFrame
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.GenUiFormFields
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.rememberGenUiFormValues
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiFormPlacement
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiLayout
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.ThreadBot
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.FormSubmitState
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.ui.components.ScreenList

@Composable
fun ThreadsScreen(
    bots: List<ThreadBot>,
    rooms: List<RoomSummary>,
    connected: Boolean,
    errorMessage: String? = null,
    onRetry: () -> Unit = {},
    onOpenPairing: () -> Unit = {},
    onOpenBot: (ThreadBot) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item { ScreenTitle("봇", subtitle = "여러 프로젝트에서 함께 쓰는 봇과 그룹 대화입니다.") }
        if (!connected) {
            item {
                EmptyStateCard(
                    title = "연결된 Desk가 없습니다",
                    body = "기기를 연결하면 봇 대화와 그룹 대화가 여기에 표시됩니다.",
                    actionLabel = "기기 연결",
                    onAction = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (errorMessage != null && bots.isEmpty() && rooms.isEmpty()) {
            item {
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
        item { SectionLabel("봇") }
        if (bots.isEmpty()) {
            item {
                EmptyStateCard(
                    title = "봇이 없습니다",
                    body = "Desk에 등록된 봇이 생기면 여기에 표시됩니다.",
                )
            }
        }
        items(bots.size, key = { "bot-" + bots[it].botId }) { index ->
            val bot = bots[index]
            DsCard(onClick = { onOpenBot(bot) }) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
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
        item { SectionLabel("그룹 대화") }
        if (rooms.isEmpty()) {
            item { NoticeBox("열린 그룹 대화가 없습니다", "", emphasized = false) }
        }
        items(rooms.size, key = { "room-" + rooms[it].roomId }) { index ->
            val room = rooms[index]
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

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BotThreadScreen(
    bot: BotSummary?,
    live: BotLiveUiState,
    approvals: List<BotApprovalItem>,
    inbox: InboxUiState,
    nowMs: Long,
    dispatchInbox: (InboxUiIntent) -> Unit,
    formStates: Map<String, FormSubmitState>,
    onSubmitForm: (GenUiGateResult.Allowed, Map<String, String>) -> Unit,
    onOpenApproval: (String) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val stream = live.streamState
    val allowed = live.genUiBlocks.filterIsInstance<GenUiGateResult.Allowed>()
    val openBlocks = allowed.filter { !it.isSubmitted }
    val inlineForm = openBlocks.firstOrNull {
        it.kind == GenUiAllowedKind.FORM &&
            GenUiLayout.formPlacement(it.payload.fields.size) == GenUiFormPlacement.INLINE_WITH_KEYBOARD_BAR
    }
    val inlineValues = inlineForm?.let { rememberGenUiFormValues(it.id, it.payload.fields) }
    var sheetFormId by remember { mutableStateOf<String?>(null) }
    val sentValues = remember { mutableStateMapOf<String, Map<String, String>>() }
    fun submit(block: GenUiGateResult.Allowed, values: Map<String, String>) {
        sentValues[block.id] = values.toMap()
        onSubmitForm(block, values.toMap())
    }
    val sheetForm = openBlocks.firstOrNull { it.id == sheetFormId }
    androidx.compose.runtime.LaunchedEffect(sheetFormId, formStates[sheetFormId]) {
        if (sheetFormId != null && formStates[sheetFormId] is FormSubmitState.Accepted) sheetFormId = null
    }

    Column(modifier = modifier.fillMaxSize().background(tokens.bg).imePadding()) {
        ScreenList(modifier = Modifier.weight(1f)) {
            item { BackHeader(onBack = onBack, label = "봇") }
            if (bot == null) {
                item { NoticeBox("이 봇은 더 이상 목록에 없습니다", "") }
                return@ScreenList
            }
            item {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                    BotAvatar(seed = bot.identitySeed, state = bot.characterState, size = 48.dp, ground = tokens.bg)
                    Column {
                        ScreenTitle(bot.displayName)
                        Text(bot.characterState.labelKo, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                    }
                }
            }
            item {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CardStateBadge(bot.cardState)
                    when (stream.connectionStatus) {
                        AgUiConnectionStatus.LIVE -> StatusPill("실시간", StatusTone.DONE)
                        AgUiConnectionStatus.RECONNECTING -> StatusPill("다시 연결 중", StatusTone.NEEDS)
                        AgUiConnectionStatus.FAILED -> StatusPill("연결 끊김", StatusTone.REFUSAL)
                        AgUiConnectionStatus.CONNECTING -> StatusPill("연결 중", tokens.fg3)
                        AgUiConnectionStatus.IDLE -> StatusPill("대기", tokens.fg3)
                    }
                }
            }
            stream.lastError?.let { item { NoticeBox("스트림 알림", it, tone = NoticeTone.WARN, emphasized = false) } }
            if (bot.activeRunSummary.isNotBlank()) {
                item {
                    Text(
                        bot.activeRunSummary,
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                }
            }
            allowed.filter { formStates[it.id] is FormSubmitState.Accepted || it.isSubmitted }.forEach { block ->
                item(key = "sent-" + block.id) {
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
                        SecondaryActionButton("승인 카드 열기", { onOpenApproval(approvalId) }, Modifier.fillMaxWidth(), enabled = pending)
                    }
                    }
                }
            }
            if (approvals.isNotEmpty()) {
                item { SectionLabel("확인 대기") }
                items(approvals.size, key = { "apr-" + approvals[it].approvalId }) { index ->
                    ApprovalPanel(approvals[index], inbox, nowMs, dispatchInbox)
                }
                if (allowed.isNotEmpty()) {
                    item {
                        Text(
                            "위는 봇이 그렸고 아래는 앱이 그렸습니다. 띠가 있으면 봇이 그린 화면입니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                }
            }
            items(stream.messages.size, key = { "m-" + stream.messages[it].messageId }) { index ->
                val msg = stream.messages[index]
                BotProseCard(text = msg.content, headerLabel = "${bot.displayName} 봇이 쓴 글 (참고용, 판단 근거 아님)")
            }
            items(stream.toolCalls.size, key = { "t-" + stream.toolCalls[it].toolCallId }) { index ->
                val call = stream.toolCalls[index]
                DsCard(contentPadding = 12) {
                    Text(
                        "${call.toolCallName} · ${if (call.completed) "완료" else "실행 중"}",
                        style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                }
            }
            formStates.entries.firstOrNull { it.value is FormSubmitState.Failed }?.let { (_, failed) ->
                item { NoticeBox("보내지 못했습니다", (failed as FormSubmitState.Failed).message, tone = NoticeTone.DANGER) }
            }
            if (allowed.any { it.payload.progressItems.isNotEmpty() }) {
                item {
                    Text(
                        "화면이 좁아 아바타는 뺐습니다. 이름과 진행 막대만으로 진행 상황을 볼 수 있습니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            }
            val framed = live.genUiBlocks.filter { (it as? GenUiGateResult.Allowed)?.isSubmitted != true }
            items(framed.size, key = { index ->
                when (val block = framed[index]) {
                    is GenUiGateResult.Allowed -> "gen-" + block.id
                    is GenUiGateResult.DegradedToProse -> "gen-" + block.id
                }
            }) { index ->
                GenUiFrame(
                    result = framed[index],
                    formValues = (framed[index] as? GenUiGateResult.Allowed)
                        ?.takeIf { it.id == inlineForm?.id }
                        ?.let { inlineValues },
                    onOpenFormSheet = { sheetFormId = it },
                )
            }
            if (stream.messages.isEmpty() && live.genUiBlocks.isEmpty() && approvals.isEmpty() && stream.toolCalls.isEmpty()) {
                item {
                    NoticeBox(
                        title = "표시할 내용이 없습니다",
                        body = if (bot.activeRunId == null) "이 봇은 지금 실행 중인 작업이 없습니다." else "스트림에서 받은 내용이 아직 없습니다.",
                        emphasized = false,
                    )
                }
            }
            item {
                CollapsibleDiagnosticsCard(
                    entries = buildList {
                        add(AuthorityEntry("botId", bot.botId))
                        add(AuthorityEntry("slug", bot.slug))
                        add(AuthorityEntry("policyEpoch", bot.policyEpoch.toString()))
                        bot.activeRunId?.let { add(AuthorityEntry("activeRunId", it)) }
                    },
                )
            }
        }
        if (inlineForm != null && inlineValues != null && formStates[inlineForm.id] !is FormSubmitState.Accepted) {
            val missing = GenUiLayout.missingRequired(inlineForm.payload.fields, inlineValues)
            val formState = formStates[inlineForm.id] ?: FormSubmitState.Idle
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
                        onClick = { submit(inlineForm, inlineValues) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                } else {
                    PrimaryActionButton("보내기", {}, Modifier.fillMaxWidth(), enabled = false)
                }
            }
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
