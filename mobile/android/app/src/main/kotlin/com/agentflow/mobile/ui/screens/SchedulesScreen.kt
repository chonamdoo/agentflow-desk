package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotControlPolicy
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.components.ConnectionExpiredLine
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.viewmodel.SchedulesUiState
import kotlinx.collections.immutable.ImmutableList

private const val FEATURE_COMPARE_DEEP_DRILL_PROMPT =
    "대상 저장소들의 최근 변경을 단순 이슈 목록으로 나열하지 말고, 실제로 새로 추가된 기능·UX·아키텍처 개선을 중심으로 비교 분석해 주세요.\n\n" +
        "1. 저장소별 새로 추가된 핵심 기능과 해결하려는 문제\n" +
        "2. 현재 AgentFlow 구현과 비교한 기능·UX 격차\n" +
        "3. AgentFlow에 반영해야 할 구체적 개선 제안 TOP 3 (도입 이유 · 예상 변경 파일/모듈 · 구현 단계 · 검증 기준)\n" +
        "4. 주의할 회귀·보안·운영 교훈"

@Composable
fun SchedulesScreen(
    state: SchedulesUiState,
    bots: ImmutableList<BotSummary>,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    nowMs: Long,
    onRefresh: () -> Unit,
    onQuickInputChange: (String) -> Unit,
    onSelectQuickBot: (String) -> Unit,
    onSetQuickDeepDrill: (Boolean) -> Unit,
    onParseQuickInput: () -> Unit,
    onSubmitQuickCreate: (String) -> Unit,
    onCreateRoutine: (String, RoutineWriteSpec, () -> Unit) -> Unit,
    onUpdateRoutine: (String, String, RoutineWriteSpec, () -> Unit) -> Unit,
    onToggleRoutinePaused: (String, String, Boolean) -> Unit,
    onDeleteRoutine: (String, String) -> Unit,
    onRunRoutineNow: (String, String) -> Unit,
    onOpenBot: (String) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onReconnectExpired: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val canManage = BotControlPolicy.canManageRoutines(scope, estopActive, hostMode)
    val canRunNow = BotControlPolicy.canRunRoutineNow(scope, estopActive, hostMode)
    val showControls = MobileScope.isMobileOwner(scope)
    val defaultBotId = state.quickSelectedBotId.ifBlank { bots.firstOrNull()?.botId.orEmpty() }

    var showCreateSheet by remember { mutableStateOf(false) }
    var editingRoutine by remember { mutableStateOf<BotRoutineSummary?>(null) }
    var pendingDelete by remember(onReconnectExpired == null) { mutableStateOf<BotRoutineSummary?>(null) }
    var pendingRun by remember(onReconnectExpired == null) { mutableStateOf<BotRoutineSummary?>(null) }

    ScreenList(modifier = modifier.testTag("schedules-screen"), horizontalPadding = AgentFlowSpacing.s2u) {
        item(key = "back", contentType = "header") {
            BackHeader(
                onBack = onBack,
                trailing = {
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        TextAction(label = "새로고침", onClick = onRefresh)
                        if (canManage && bots.isNotEmpty()) {
                            TextAction(
                                label = "+ 추가",
                                onClick = { showCreateSheet = true },
                                modifier = Modifier.testTag("schedules-add-button"),
                            )
                        }
                    }
                },
            )
        }
        if (onReconnectExpired != null) {
            item(key = "connection-expired") { ConnectionExpiredLine(onReconnectExpired) }
        }
        item(key = "title", contentType = "title") {
            val activeCount = state.routines.count { !it.paused }
            ScreenTitle(
                text = "예약 스케줄",
                subtitle = "활성 ${activeCount}건 · 전체 ${state.routines.size}건",
            )
        }
        if (hostMode == HostMode.BOOT_HOLD) {
            item(key = "boot-hold", contentType = "notice") {
                NoticeBox(
                    title = "재개 대기 중 예약 실행 보류",
                    body = "호스트를 재개하기 전에는 예약된 작업이 자동으로 실행되지 않습니다.",
                    tone = NoticeTone.WARN,
                )
            }
        }
        if (state.errorMessage != null && onReconnectExpired == null) {
            item(key = "error", contentType = "notice") {
                NoticeBox(
                    title = "스케줄을 불러오지 못했습니다",
                    body = state.errorMessage,
                    tone = NoticeTone.WARN,
                )
            }
        }
        if (!state.isLoading && state.errorMessage == null) {
            item(key = "calendar", contentType = "calendar") {
                ScheduleCalendar(nowMs, state.timezone, state.upcoming)
            }
        }
        if (showControls && bots.isNotEmpty()) {
            item(key = "quick-add", contentType = "quick-add") {
                DsCard {
                    Text(
                        "말로 빠르게 스케줄 만들기",
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.fg,
                    )
                    OutlinedTextField(
                        value = state.quickInput,
                        onValueChange = onQuickInputChange,
                        placeholder = {
                            Text(
                                "예: 매일 밤 10시 딥드릴로 업스트림 기능 비교 분석",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                            )
                        },
                        singleLine = false,
                        minLines = 2,
                        maxLines = 4,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("schedules-quick-input"),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedTextColor = tokens.fg,
                            unfocusedTextColor = tokens.fg,
                            focusedBorderColor = tokens.fg2,
                            unfocusedBorderColor = tokens.line,
                        ),
                    )
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        bots.forEach { bot ->
                            val selected = bot.botId == defaultBotId
                            ScheduleChoiceChip(
                                label = bot.displayName,
                                selected = selected,
                                onClick = { onSelectQuickBot(bot.botId) },
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                "딥 드릴 (2단계 심화 분석)",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg,
                            )
                            Text(
                                "1단계 전문가 재작성 뒤 2단계 심층 실행",
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.fg3,
                            )
                        }
                        DsSwitch(
                            checked = state.quickDeepDrill,
                            onCheckedChange = onSetQuickDeepDrill,
                            enabled = canManage,
                        )
                    }
                    state.parsedDraft?.let { draft ->
                        val summaryLine = draft.scheduleSummary.ifBlank { draft.cron ?: draft.scheduleMode }
                        val previewDeepDrill = if (state.userToggledDeepDrill) {
                            state.quickDeepDrill
                        } else {
                            draft.deepDrill || state.quickDeepDrill
                        }
                        NoticeBox(
                            title = "해석된 일정 · $summaryLine" + if (previewDeepDrill) " · 딥 드릴" else "",
                            body = draft.title,
                            tone = NoticeTone.INFO,
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        SecondaryActionButton(
                            label = if (state.isParsingQuickInput) "해석 중…" else "미리보기",
                            onClick = onParseQuickInput,
                            enabled = canManage && state.quickInput.isNotBlank() && !state.isParsingQuickInput,
                            modifier = Modifier.weight(1f),
                        )
                        PrimaryActionButton(
                            label = if (state.isSubmittingQuickCreate) "등록 중…" else "바로 등록",
                            onClick = { onSubmitQuickCreate(defaultBotId) },
                            enabled = canManage &&
                                state.quickInput.isNotBlank() &&
                                defaultBotId.isNotBlank() &&
                                !state.isSubmittingQuickCreate,
                            modifier = Modifier
                                .weight(1f)
                                .testTag("schedules-quick-submit"),
                        )
                    }
                }
            }
        }
        if (state.upcoming.isNotEmpty()) {
            item(key = "upcoming-label", contentType = "section") { SectionLabel("예정된 실행") }
            items(
                items = state.upcoming.take(8),
                key = { "up-${it.botId}-${it.routineId}-${it.scheduledAtEpochMs}" },
                contentType = { "upcoming-row" },
            ) { item ->
                val isRunning = item.status.equals("running", ignoreCase = true)
                DsCard(onClick = { onOpenBot(item.botId) }) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                        ) {
                            Text(item.title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            val timeLabel = if (isRunning) {
                                "${item.botName} · 실행 중"
                            } else {
                                val diffMin = ((item.scheduledAtEpochMs - nowMs) / 60_000L).coerceAtLeast(0)
                                "${item.botName} · ${UiFormat.clock(item.scheduledAtEpochMs)} (${diffMin}분 뒤)"
                            }
                            Text(timeLabel, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                        }
                        StatusPill(
                            text = if (isRunning) "실행 중" else "예정",
                            tone = if (isRunning) StatusTone.RUNNING else StatusTone.IDLE,
                        )
                    }
                }
            }
        }
        item(key = "all-routines-label", contentType = "section") { SectionLabel("전체 봇 스케줄") }
        if (state.routines.isEmpty() && !state.isLoading) {
            item(key = "empty-routines", contentType = "empty") {
                EmptyStateCard(
                    title = "등록된 스케줄이 없습니다",
                    body = "위 입력창에 자연어로 입력하거나 '+ 추가'를 눌러 봇 스케줄을 만들어 보세요.",
                    actionLabel = if (canManage && bots.isNotEmpty()) "새 스케줄 만들기" else "새로고침",
                    onAction = {
                        if (canManage && bots.isNotEmpty()) {
                            showCreateSheet = true
                        } else {
                            onRefresh()
                        }
                    },
                )
            }
        } else {
            items(
                items = state.routines,
                key = { "sched-rt-${it.botId}-${it.routineId}" },
                contentType = { "routine-card" },
            ) { routine ->
                val isBusy = routine.routineId in state.busyRoutineIds
                val canToggle = BotControlPolicy.canToggleRoutine(
                    scope = scope,
                    estopActive = estopActive,
                    hostMode = hostMode,
                    currentlyPaused = routine.paused,
                )
                ScheduleRoutineCard(
                    routine = routine,
                    nowMs = nowMs,
                    showControls = showControls,
                    canToggle = canToggle,
                    canManage = canManage,
                    canRunNow = canRunNow,
                    isBusy = isBusy,
                    onOpenBot = { onOpenBot(routine.botId) },
                    onToggle = { onToggleRoutinePaused(routine.botId, routine.routineId, !routine.paused) },
                    onRunNow = { pendingRun = routine },
                    onEdit = { editingRoutine = routine },
                    onDelete = { pendingDelete = routine },
                )
            }
        }
    }

    if (showCreateSheet) {
        RoutineEditorSheet(
            titleLabel = "새 스케줄 만들기",
            bots = bots,
            initialBotId = defaultBotId,
            lockBot = false,
            initialRoutine = null,
            isSaving = state.isSavingEditor,
            onDismiss = { showCreateSheet = false },
            onSubmit = { botId, spec ->
                onCreateRoutine(botId, spec) { showCreateSheet = false }
            },
        )
    }

    editingRoutine?.let { routine ->
        RoutineEditorSheet(
            titleLabel = "스케줄 편집",
            bots = bots,
            initialBotId = routine.botId,
            lockBot = true,
            initialRoutine = routine,
            isSaving = state.isSavingEditor,
            onDismiss = { editingRoutine = null },
            onSubmit = { botId, spec ->
                onUpdateRoutine(botId, routine.routineId, spec) { editingRoutine = null }
            },
        )
    }

    pendingDelete?.let { target ->
        AlertDialog(
            onDismissRequest = { pendingDelete = null },
            title = { Text("스케줄 삭제") },
            text = { Text("'${target.title}' 스케줄을 삭제할까요?") },
            confirmButton = {
                TextButton(
                    onClick = {
                        onDeleteRoutine(target.botId, target.routineId)
                        pendingDelete = null
                    },
                ) {
                    Text("삭제", color = tokens.failed)
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingDelete = null }) {
                    Text("취소")
                }
            },
        )
    }

    pendingRun?.let { target ->
        RoutinePreRunNoticeDialog(
            routine = target,
            onConfirm = {
                onRunRoutineNow(target.botId, target.routineId)
                pendingRun = null
            },
            onDismiss = { pendingRun = null },
        )
    }
}

@Composable
fun RoutinePreRunNoticeDialog(
    routine: BotRoutineSummary,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val scheduleText = routine.scheduleSummary?.takeIf { it.isNotBlank() }
        ?: routine.cron?.takeIf { it.isNotBlank() }?.let { "일정 · $it" }
        ?: "수동 실행"
    val promptPreview = routine.promptMd?.trim()?.takeIf { it.isNotBlank() }?.let { raw ->
        if (raw.length > 140) raw.take(140) + "…" else raw
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        modifier = Modifier.testTag("routine-prerun-notice-dialog"),
        containerColor = tokens.s2,
        titleContentColor = tokens.fg,
        textContentColor = tokens.fg2,
        title = { Text("예약 스케줄 지금 실행") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                val targetHeader = if (routine.botName.isNotBlank()) {
                    "${routine.botName} · ${routine.title}"
                } else {
                    routine.title
                }
                Text(
                    text = targetHeader,
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg,
                )
                Text(
                    text = scheduleText,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
                NoticeBox(
                    title = "실행 전 안내",
                    body = buildString {
                        append("데스크톱 호스트에서 즉시 1회 실행되며 기존 정기 예약 일정은 그대로 유지됩니다.")
                        if (routine.deepDrill) {
                            append(" 딥 드릴이 켜져 있어 1단계 전문가 재작성 뒤 2단계 심층 분석을 실행합니다.")
                        }
                        if (routine.paused) {
                            append(" 현재 일시 멈춤 상태지만 1회 즉시 실행은 진행됩니다.")
                        }
                    },
                    tone = if (routine.deepDrill || routine.paused) NoticeTone.WARN else NoticeTone.INFO,
                )
                if (promptPreview != null) {
                    Text(
                        text = promptPreview,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = onConfirm,
                modifier = Modifier.testTag("routine-prerun-confirm"),
            ) {
                Text("지금 실행", color = tokens.fg)
            }
        },
        dismissButton = {
            TextButton(
                onClick = onDismiss,
                modifier = Modifier.testTag("routine-prerun-cancel"),
            ) {
                Text("취소", color = tokens.fg2)
            }
        },
    )
}

@Composable
fun ScheduleRoutineCard(
    routine: BotRoutineSummary,
    nowMs: Long,
    showControls: Boolean,
    canToggle: Boolean,
    canManage: Boolean,
    canRunNow: Boolean,
    isBusy: Boolean,
    onOpenBot: (() -> Unit)? = null,
    onToggle: () -> Unit,
    onRunNow: () -> Unit,
    onEdit: () -> Unit,
    onDelete: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(onClick = onOpenBot) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp3),
            ) {
                if (routine.botName.isNotBlank()) {
                    Text(
                        routine.botName,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
                Text(routine.title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                val scheduleText = routine.scheduleSummary?.takeIf { it.isNotBlank() }
                    ?: routine.nextRunAtEpochMs?.let { nextMs ->
                        val diffMin = ((nextMs - nowMs) / 60_000L).coerceAtLeast(0)
                        "다음 실행 ${UiFormat.clock(nextMs)} (${diffMin}분 뒤)"
                    }
                    ?: routine.cron?.let { "일정 · $it" }
                    ?: "수동 · 대기"
                Text(scheduleText, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                val nextRunMs = routine.nextRunAtEpochMs
                if (nextRunMs != null && !routine.scheduleSummary.isNullOrBlank()) {
                    val diffMin = ((nextRunMs - nowMs) / 60_000L).coerceAtLeast(0)
                    Text(
                        "다음 실행 ${UiFormat.clock(nextRunMs)} (${diffMin}분 뒤)",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            }
            Column(
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                StatusPill(routine.statusLabelKo, routine.statusTone)
                if (routine.deepDrill) {
                    StatusPill("딥 드릴", StatusTone.RUNNING)
                }
            }
        }
        if (showControls) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                PrimaryActionButton(
                    label = if (isBusy) "처리 중…" else "지금 실행",
                    onClick = onRunNow,
                    enabled = canRunNow && !isBusy,
                    modifier = Modifier.weight(1f),
                )
                SecondaryActionButton(
                    label = if (routine.paused) "다시 켜기" else "일시 멈춤",
                    onClick = onToggle,
                    enabled = canToggle && !isBusy,
                    modifier = Modifier.weight(1f),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                SecondaryActionButton(
                    label = "편집",
                    onClick = onEdit,
                    enabled = canManage && !isBusy,
                    modifier = Modifier.weight(1f),
                )
                SecondaryActionButton(
                    label = "삭제",
                    onClick = onDelete,
                    enabled = canManage && !isBusy,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun RoutineEditorSheet(
    titleLabel: String,
    bots: ImmutableList<BotSummary>,
    initialBotId: String,
    lockBot: Boolean,
    initialRoutine: BotRoutineSummary?,
    isSaving: Boolean,
    onDismiss: () -> Unit,
    onSubmit: (String, RoutineWriteSpec) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var selectedBotId by remember(initialBotId) { mutableStateOf(initialBotId) }
    var title by remember(initialRoutine) { mutableStateOf(initialRoutine?.title.orEmpty()) }
    var scheduleMode by remember(initialRoutine) {
        mutableStateOf(initialRoutine?.scheduleMode?.ifBlank { "daily" } ?: "daily")
    }
    var timeOfDay by remember(initialRoutine) {
        mutableStateOf(initialRoutine?.timeOfDay?.ifBlank { "22:00" } ?: "22:00")
    }
    var cron by remember(initialRoutine) { mutableStateOf(initialRoutine?.cron.orEmpty()) }
    var selectedWeekdays by remember(initialRoutine) {
        val initial = initialRoutine?.daysOfWeek?.filter { it in 0..6 }?.toSet().orEmpty()
        mutableStateOf(initial.ifEmpty { setOf(1) })
    }
    val preservedDayOfMonth = remember(initialRoutine) { initialRoutine?.dayOfMonth }
    var deepDrill by remember(initialRoutine) { mutableStateOf(initialRoutine?.deepDrill ?: true) }
    var promptMd by remember(initialRoutine) { mutableStateOf(initialRoutine?.promptMd.orEmpty()) }

    val modes = listOf(
        "daily" to "매일",
        "weekdays" to "평일",
        "weekly" to "매주",
        "monthly" to "매월",
        "custom" to "직접 cron",
    )
    val weekdayChoices = listOf(
        1 to "월",
        2 to "화",
        3 to "수",
        4 to "목",
        5 to "금",
        6 to "토",
        0 to "일",
    )

    AgentFlowModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        sheetGesturesEnabled = false,
        dragHandle = null,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .sheetScrollBarrier()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .imePadding()
                .padding(horizontal = AgentFlowSpacing.s5u, vertical = AgentFlowSpacing.s4u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(titleLabel, style = MaterialTheme.typography.titleLarge, color = tokens.fg)
                TextAction(label = "닫기", onClick = onDismiss)
            }
            if (!lockBot && bots.isNotEmpty()) {
                Text("대상 봇", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    bots.forEach { bot ->
                        ScheduleChoiceChip(
                            label = bot.displayName,
                            selected = bot.botId == selectedBotId,
                            onClick = { selectedBotId = bot.botId },
                        )
                    }
                }
            }
            OutlinedTextField(
                value = title,
                onValueChange = { title = it },
                label = { Text("스케줄 이름") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Text("반복 주기", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                modes.forEach { (modeKey, modeLabel) ->
                    ScheduleChoiceChip(
                        label = modeLabel,
                        selected = scheduleMode == modeKey,
                        onClick = { scheduleMode = modeKey },
                    )
                }
            }
            if (scheduleMode == "weekly") {
                Text("실행 요일", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    weekdayChoices.forEach { (dayNum, dayLabel) ->
                        val active = dayNum in selectedWeekdays
                        ScheduleChoiceChip(
                            label = dayLabel,
                            selected = active,
                            onClick = {
                                selectedWeekdays = if (active) {
                                    if (selectedWeekdays.size > 1) selectedWeekdays - dayNum else selectedWeekdays
                                } else {
                                    selectedWeekdays + dayNum
                                }
                            },
                        )
                    }
                }
            }
            if (scheduleMode == "custom") {
                OutlinedTextField(
                    value = cron,
                    onValueChange = { cron = it },
                    label = { Text("Cron 식 (예: 0 22 * * *)") },
                    singleLine = true,
                    textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.fillMaxWidth(),
                )
            } else {
                OutlinedTextField(
                    value = timeOfDay,
                    onValueChange = { timeOfDay = it },
                    label = { Text("실행 시각 (HH:MM, 24시간)") },
                    singleLine = true,
                    textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("딥 드릴 (2단계 심화 분석)", style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                    Text(
                        "단순 요약 대신 1단계 프롬프트 심화 후 2단계 비교·제안 생성",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
                DsSwitch(checked = deepDrill, onCheckedChange = { deepDrill = it })
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("실행 지시", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                TextAction(
                    label = "기능 비교 딥드릴 프리셋",
                    onClick = {
                        promptMd = FEATURE_COMPARE_DEEP_DRILL_PROMPT
                        deepDrill = true
                        if (title.isBlank()) {
                            title = "기능 추가 비교 · 반영 제안"
                        }
                    },
                )
            }
            OutlinedTextField(
                value = promptMd,
                onValueChange = { promptMd = it },
                placeholder = { Text("예약 시각에 봇에게 보낼 지시 내용을 입력하세요") },
                minLines = 4,
                maxLines = 8,
                modifier = Modifier.fillMaxWidth(),
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = AgentFlowSpacing.s4u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                SecondaryActionButton(
                    label = "취소",
                    onClick = onDismiss,
                    modifier = Modifier.weight(1f),
                )
                PrimaryActionButton(
                    label = if (isSaving) "저장 중…" else "저장",
                    onClick = {
                        val effectiveDays = when (scheduleMode) {
                            "weekly" -> selectedWeekdays.sorted().ifEmpty { listOf(1) }
                            "weekdays" -> listOf(1, 2, 3, 4, 5)
                            else -> null
                        }
                        val effectiveDom = if (scheduleMode == "monthly") {
                            preservedDayOfMonth ?: 1
                        } else {
                            null
                        }
                        val effectiveCron = if (scheduleMode == "custom") {
                            cron.trim().ifBlank { null }
                        } else {
                            buildCronFromPreset(scheduleMode, timeOfDay, effectiveDays, effectiveDom)
                        }
                        onSubmit(
                            selectedBotId,
                            RoutineWriteSpec(
                                title = title.trim().ifBlank { promptMd.trim().take(48).ifBlank { "예약 스케줄" } },
                                promptMd = promptMd.trim().ifBlank { title.trim() },
                                scheduleMode = scheduleMode,
                                timeOfDay = if (scheduleMode == "custom") null else timeOfDay.trim(),
                                daysOfWeek = effectiveDays,
                                dayOfMonth = effectiveDom,
                                cron = effectiveCron,
                                timezone = initialRoutine?.timezone ?: "Asia/Seoul",
                                deepDrill = deepDrill,
                                paused = initialRoutine?.paused ?: false,
                            ),
                        )
                    },
                    enabled = !isSaving &&
                        selectedBotId.isNotBlank() &&
                        (title.isNotBlank() || promptMd.isNotBlank()),
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

private fun buildCronFromPreset(
    mode: String,
    timeOfDay: String,
    daysOfWeek: List<Int>?,
    dayOfMonth: Int?,
): String? {
    val parts = timeOfDay.trim().split(":")
    val hour = parts.getOrNull(0)?.toIntOrNull()?.coerceIn(0, 23) ?: return null
    val minute = parts.getOrNull(1)?.toIntOrNull()?.coerceIn(0, 59) ?: 0
    return when (mode) {
        "weekdays" -> "$minute $hour * * 1-5"
        "weekly" -> {
            val csv = daysOfWeek?.filter { it in 0..6 }?.distinct()?.sorted()?.takeIf { it.isNotEmpty() }
                ?.joinToString(",") ?: "1"
            "$minute $hour * * $csv"
        }
        "monthly" -> "$minute $hour ${(dayOfMonth ?: 1).coerceIn(1, 31)} * *"
        else -> "$minute $hour * * *"
    }
}

@Composable
private fun ScheduleChoiceChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    Box(
        modifier = Modifier
            .heightIn(min = 34.dp)
            .clip(shape)
            .background(if (selected) tokens.fg else tokens.s2, shape)
            .border(AgentFlowBorder.hairline, if (selected) tokens.fg else tokens.line, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = if (selected) tokens.bg else tokens.fg2,
        )
    }
}
