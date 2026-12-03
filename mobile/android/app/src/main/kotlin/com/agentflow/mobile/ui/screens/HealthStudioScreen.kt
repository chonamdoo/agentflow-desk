package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.HeaderActionButton
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotHealthEntry
import com.agentflow.mobile.core.model.BotSkillHealthSummary
import com.agentflow.mobile.core.model.HealthWindowOption
import com.agentflow.mobile.core.model.HillClimbRoundSummary
import com.agentflow.mobile.core.model.HillClimbRunSummary
import com.agentflow.mobile.core.model.HillClimbRunsReport
import com.agentflow.mobile.core.model.OncallReproPlan
import com.agentflow.mobile.core.model.OncallReproRunsReport
import com.agentflow.mobile.core.model.ReproApprovalStatus
import com.agentflow.mobile.core.model.ReproSurface
import com.agentflow.mobile.core.model.SkillHealthEntry
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.BotHealthFilter
import com.agentflow.mobile.viewmodel.HealthStudioTab
import com.agentflow.mobile.viewmodel.HealthStudioUiState
import com.agentflow.mobile.viewmodel.ReproPlanFormState
import java.util.Locale
import kotlin.math.roundToInt

@Composable
fun HealthStudioScreen(
    state: HealthStudioUiState,
    connected: Boolean,
    onSelectTab: (HealthStudioTab) -> Unit,
    onSelectWindow: (HealthWindowOption) -> Unit,
    onSelectBotFilter: (BotHealthFilter) -> Unit,
    onRefreshAll: () -> Unit,
    onRetryHealth: () -> Unit,
    onRetryRepro: () -> Unit,
    onRetryHillClimb: () -> Unit,
    onSelectReproPlan: (String) -> Unit,
    onUpdateTitle: (String) -> Unit,
    onUpdateIncidentSummary: (String) -> Unit,
    onUpdateErrorLog: (String) -> Unit,
    onUpdateSurface: (ReproSurface) -> Unit,
    onUpdateBaselineRef: (String) -> Unit,
    onUpdateTargetRef: (String) -> Unit,
    onUpdateAffectedRoute: (String) -> Unit,
    onSubmitReproPlan: () -> Unit,
    onOpenPairing: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier.testTag("health-studio-screen"), spacing = 12.dp) {
        item(key = "header") {
            BackHeader(
                onBack = onBack,
                label = "뒤로",
                trailing = {
                    if (connected) {
                        HeaderActionButton(
                            icon = DsIcons.Retry,
                            label = if (state.isRefreshing) "갱신 중" else "새로고침",
                            contentDescription = "건강 스튜디오 새로고침",
                            onClick = onRefreshAll,
                            modifier = Modifier.testTag("health-studio-refresh-btn"),
                        )
                    }
                },
            )
        }

        item(key = "title") {
            ScreenTitle(
                text = "봇·스킬 건강 스튜디오",
                subtitle = "봇 성공률, 온콜 재현 계획 초안, 힐클라이밍 실험 결과를 확인합니다.",
            )
        }

        if (!connected) {
            item(key = "unpaired") {
                EmptyStateCard(
                    title = "연결된 Desk가 없습니다",
                    body = "데스크톱과 기기를 연결하면 봇 건강 지표와 재현 계획을 볼 수 있습니다.",
                    actionLabel = "기기 연결",
                    onAction = onOpenPairing,
                )
            }
            return@ScreenList
        }

        item(key = "tabs") {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .testTag("health-studio-tabs"),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                HealthStudioTab.entries.forEach { tab ->
                    val badgeSuffix = if (tab == HealthStudioTab.ONCALL_REPRO && state.awaitingApprovalCount > 0) {
                        " (${state.awaitingApprovalCount})"
                    } else {
                        ""
                    }
                    FilterPill(
                        label = tab.labelKo + badgeSuffix,
                        selected = state.activeTab == tab,
                        onClick = { onSelectTab(tab) },
                        modifier = Modifier.testTag(tab.testTag),
                    )
                }
            }
        }

        when (state.activeTab) {
            HealthStudioTab.BOT_HEALTH -> botHealthTabItems(
                state = state,
                onSelectWindow = onSelectWindow,
                onSelectBotFilter = onSelectBotFilter,
                onRetry = onRetryHealth,
                loadingTextColor = tokens.fg3,
            )
            HealthStudioTab.ONCALL_REPRO -> oncallReproTabItems(
                state = state,
                onSelectPlan = onSelectReproPlan,
                onUpdateTitle = onUpdateTitle,
                onUpdateIncidentSummary = onUpdateIncidentSummary,
                onUpdateErrorLog = onUpdateErrorLog,
                onUpdateSurface = onUpdateSurface,
                onUpdateBaselineRef = onUpdateBaselineRef,
                onUpdateTargetRef = onUpdateTargetRef,
                onUpdateAffectedRoute = onUpdateAffectedRoute,
                onSubmitReproPlan = onSubmitReproPlan,
                onRetry = onRetryRepro,
                loadingTextColor = tokens.fg3,
            )
            HealthStudioTab.HILL_CLIMB -> hillClimbTabItems(
                state = state,
                onRetry = onRetryHillClimb,
                loadingTextColor = tokens.fg3,
            )
        }
    }
}

private fun LazyListScope.botHealthTabItems(
    state: HealthStudioUiState,
    onSelectWindow: (HealthWindowOption) -> Unit,
    onSelectBotFilter: (BotHealthFilter) -> Unit,
    onRetry: () -> Unit,
    loadingTextColor: Color,
) {
    item(key = "window-selector") {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .testTag("health-studio-window-chips"),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            HealthWindowOption.entries.forEach { option ->
                FilterPill(
                    label = option.labelKo,
                    selected = state.selectedWindow == option,
                    onClick = { onSelectWindow(option) },
                    modifier = Modifier.testTag("health-window-${option.testTagSuffix}"),
                )
            }
        }
    }

    when (val loadable = state.healthSummary) {
        Loadable.Idle, Loadable.Loading -> {
            item(key = "health-loading") {
                Text(
                    text = "봇·스킬 건강 정보를 불러오는 중입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = loadingTextColor,
                    modifier = Modifier.testTag("health-studio-bot-loading"),
                )
            }
        }
        is Loadable.Failed -> {
            item(key = "health-error") {
                NoticeBox(
                    title = "봇·스킬 건강 정보를 불러오지 못했습니다",
                    body = loadable.message,
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("health-studio-bot-error"),
                )
            }
            item(key = "health-retry") {
                PrimaryActionButton(
                    label = "다시 시도",
                    onClick = onRetry,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
        is Loadable.Loaded -> {
            val report = loadable.value
            val totals = report.summary
            val attentionCount = totals.degradedBots + totals.failingBots

            item(key = "health-kpis") {
                Column(
                    modifier = Modifier.testTag("health-studio-bot-panel"),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StudioStatCard(
                            label = "전체 봇",
                            value = totals.totalBots.toString(),
                            detail = "최근 ${report.windowDays}일",
                            modifier = Modifier.weight(1f).testTag("health-stat-total-bots"),
                        )
                        StudioStatCard(
                            label = "정상",
                            value = totals.healthyBots.toString(),
                            detail = "쉬는 중 ${totals.idleBots}",
                            modifier = Modifier.weight(1f).testTag("health-stat-healthy-bots"),
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StudioStatCard(
                            label = "주의·실패",
                            value = attentionCount.toString(),
                            detail = "주의 ${totals.degradedBots} · 실패 ${totals.failingBots}",
                            modifier = Modifier.weight(1f).testTag("health-stat-attention-bots"),
                        )
                        StudioStatCard(
                            label = "캐시 적중률",
                            value = formatPercent(totals.overallCacheHitRatio),
                            detail = "입력 토큰 기준",
                            modifier = Modifier.weight(1f).testTag("health-stat-cache-hit"),
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StudioStatCard(
                            label = "추정 비용",
                            value = formatUsd(report.totalEstimatedCostUsd),
                            detail = "사용 기록 집계",
                            modifier = Modifier.weight(1f).testTag("health-stat-cost"),
                        )
                        StudioStatCard(
                            label = "고정 스킬",
                            value = totals.totalPinnedSkills.toString(),
                            detail = "기본 번들 ${report.bundledSkillCount}종",
                            modifier = Modifier.weight(1f).testTag("health-stat-skills"),
                        )
                    }
                }
            }

            if (report.attentionBots.isNotEmpty() || totals.openOrphanedMessages > 0L || report.failingSkills.isNotEmpty()) {
                item(key = "health-failure-patterns") {
                    FailurePatternCard(report = report)
                }
            }

            item(key = "section-bots") { SectionLabel("봇별 실행 건강") }

            item(key = "bot-filters") {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .testTag("health-status-filters"),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    BotHealthFilter.entries.forEach { filter ->
                        FilterPill(
                            label = filter.labelKo,
                            selected = state.botHealthFilter == filter,
                            onClick = { onSelectBotFilter(filter) },
                            modifier = Modifier.testTag(filter.testTag),
                        )
                    }
                }
            }

            val visibleBots = state.filteredBots
            if (visibleBots.isEmpty()) {
                item(key = "empty-bots") {
                    NoticeBox(
                        title = "해당 상태의 봇이 없습니다",
                        body = "다른 상태 필터나 집계 기간을 선택해 확인해 보세요.",
                        emphasized = false,
                    )
                }
            } else {
                items(
                    count = visibleBots.size,
                    key = { idx -> "bot-health-${visibleBots[idx].botId}" },
                ) { idx ->
                    BotHealthCard(bot = visibleBots[idx])
                }
            }

            item(key = "section-skills") { SectionLabel("스킬별 배포·건강 현황") }

            if (report.skills.isEmpty()) {
                item(key = "empty-skills") {
                    NoticeBox(
                        title = "고정된 스킬이 아직 없습니다",
                        body = "봇에 스킬을 고정하면 배포 상태와 정상·실패 분포가 여기에 표시됩니다.",
                        emphasized = false,
                    )
                }
            } else {
                items(
                    count = report.skills.size,
                    key = { idx -> "skill-health-${report.skills[idx].skillId}" },
                ) { idx ->
                    SkillHealthCard(skill = report.skills[idx])
                }
            }

            item(key = "health-diagnostics") {
                CollapsibleDiagnosticsCard(
                    title = "진단 정보",
                    subtitle = "스키마 버전·생성 시각·미완료 메시지",
                    entries = listOf(
                        AuthorityEntry("스키마", report.schemaVersion),
                        AuthorityEntry("생성 시각", report.generatedAt.ifBlank { "—" }),
                        AuthorityEntry("미완료 메시지", "${totals.openOrphanedMessages}건"),
                    ),
                    modifier = Modifier.testTag("health-studio-diagnostics"),
                )
            }
        }
    }
}

private fun LazyListScope.oncallReproTabItems(
    state: HealthStudioUiState,
    onSelectPlan: (String) -> Unit,
    onUpdateTitle: (String) -> Unit,
    onUpdateIncidentSummary: (String) -> Unit,
    onUpdateErrorLog: (String) -> Unit,
    onUpdateSurface: (ReproSurface) -> Unit,
    onUpdateBaselineRef: (String) -> Unit,
    onUpdateTargetRef: (String) -> Unit,
    onUpdateAffectedRoute: (String) -> Unit,
    onSubmitReproPlan: () -> Unit,
    onRetry: () -> Unit,
    loadingTextColor: Color,
) {
    item(key = "repro-safety-notice") {
        NoticeBox(
            title = "소유자 승인은 맥 데스크톱에서만 진행합니다",
            body = "모바일에서는 읽기 전용 재현 계획 초안을 만들고 목록을 확인할 수 있습니다. 계획 승인·거절과 실행은 맥 데스크톱 소유자 세션에서만 처리하며, 민감 정보는 저장 전에 자동으로 가려집니다.",
            tone = NoticeTone.INFO,
            icon = DsIcons.Shield,
            modifier = Modifier.testTag("oncall-repro-safety-banner"),
        )
    }

    if (state.reproCapabilityUnavailable) {
        item(key = "repro-capability-off") {
            NoticeBox(
                title = "온콜 자동 재현 기능이 꺼져 있습니다",
                body = "현재 호스트에서 온콜 자동 재현 기능이 비활성화되어 있습니다. 맥 데스크톱 설정에서 기능을 켠 뒤 새로고침해 주세요.",
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("oncall-repro-capability-off-banner"),
            )
        }
    }

    if (state.isReadOnlyScope || state.reproReadOnlyBlocked) {
        item(key = "repro-readonly-notice") {
            NoticeBox(
                title = "보기 전용 권한으로 연결되어 있습니다",
                body = "이 기기에서는 기존 재현 계획 목록과 증거 요약만 확인할 수 있습니다. 새 재현 계획 초안을 만들려면 승인·검토 권한으로 다시 연결해 주세요.",
                tone = NoticeTone.WARN,
                icon = DsIcons.Lock,
                modifier = Modifier.testTag("oncall-repro-readonly-banner"),
            )
        }
    }

    val loadedReport = (state.reproRuns as? Loadable.Loaded)?.value
    if (loadedReport != null) {
        item(key = "repro-kpis") {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    StudioStatCard(
                        label = "전체 계획",
                        value = loadedReport.total.toString(),
                        modifier = Modifier.weight(1f).testTag("repro-stat-total"),
                    )
                    StudioStatCard(
                        label = "승인 대기",
                        value = loadedReport.awaitingApproval.toString(),
                        modifier = Modifier.weight(1f).testTag("repro-stat-awaiting"),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    StudioStatCard(
                        label = "계획 승인됨",
                        value = loadedReport.approved.toString(),
                        modifier = Modifier.weight(1f).testTag("repro-stat-approved"),
                    )
                    StudioStatCard(
                        label = "거절됨",
                        value = loadedReport.rejected.toString(),
                        modifier = Modifier.weight(1f).testTag("repro-stat-rejected"),
                    )
                }
            }
        }
    }

    item(key = "repro-draft-form") {
        OncallReproDraftCard(
            form = state.form,
            canSubmit = state.canCreateReproPlan,
            onUpdateTitle = onUpdateTitle,
            onUpdateIncidentSummary = onUpdateIncidentSummary,
            onUpdateErrorLog = onUpdateErrorLog,
            onUpdateSurface = onUpdateSurface,
            onUpdateBaselineRef = onUpdateBaselineRef,
            onUpdateTargetRef = onUpdateTargetRef,
            onUpdateAffectedRoute = onUpdateAffectedRoute,
            onSubmit = onSubmitReproPlan,
        )
    }

    item(key = "repro-runs-section") { SectionLabel("재현 계획 목록") }

    when (val loadable = state.reproRuns) {
        Loadable.Idle, Loadable.Loading -> {
            item(key = "repro-loading") {
                Text(
                    text = "온콜 재현 목록을 불러오는 중입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = loadingTextColor,
                    modifier = Modifier.testTag("oncall-repro-loading"),
                )
            }
        }
        is Loadable.Failed -> {
            if (!state.reproCapabilityUnavailable) {
                item(key = "repro-error") {
                    NoticeBox(
                        title = "온콜 재현 목록을 불러오지 못했습니다",
                        body = loadable.message,
                        tone = NoticeTone.DANGER,
                        modifier = Modifier.testTag("oncall-repro-error"),
                    )
                }
            }
            item(key = "repro-retry") {
                PrimaryActionButton(
                    label = "다시 시도",
                    onClick = onRetry,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
        is Loadable.Loaded -> {
            val runs = loadable.value.runs
            if (runs.isEmpty()) {
                item(key = "repro-empty") {
                    EmptyStateCard(
                        title = "저장된 온콜 재현 계획이 없습니다",
                        body = "위 양식에 장애 내용과 비교할 커밋을 입력하면 읽기 전용 재현 계획 초안을 만듭니다.",
                        modifier = Modifier.testTag("oncall-repro-empty"),
                    )
                }
            } else {
                items(
                    count = runs.size,
                    key = { idx -> "repro-run-${runs[idx].planId}" },
                ) { idx ->
                    val plan = runs[idx]
                    val isSelected = state.selectedReproPlan?.planId == plan.planId
                    OncallReproRunCard(
                        plan = plan,
                        expanded = isSelected,
                        onSelect = { onSelectPlan(plan.planId) },
                    )
                }
            }
        }
    }
}

private fun LazyListScope.hillClimbTabItems(
    state: HealthStudioUiState,
    onRetry: () -> Unit,
    loadingTextColor: Color,
) {
    val hardCap = (state.hillClimbRuns as? Loadable.Loaded)?.value?.hardMaxRoundsCap
        ?: HillClimbRunsReport.HARD_MAX_ROUNDS_CAP

    item(key = "hill-policy-banner") {
        NoticeBox(
            title = "배포 고정 버전 교체는 맥 데스크톱 소유자 승인이 필요합니다",
            body = "힐클라이밍은 오프라인 기준으로 최대 ${hardCap}라운드까지만 개선 여부를 비교합니다. 가림 비교(A/B)에서 점수가 올라도 맥 데스크톱에서 소유자가 승인하기 전까지 배포 고정 버전은 바뀌지 않습니다.",
            tone = NoticeTone.INFO,
            icon = DsIcons.Shield,
            modifier = Modifier.testTag("hill-climb-policy-banner"),
        )
    }

    when (val loadable = state.hillClimbRuns) {
        Loadable.Idle, Loadable.Loading -> {
            item(key = "hill-loading") {
                Text(
                    text = "힐클라이밍 실행 기록을 불러오는 중입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = loadingTextColor,
                    modifier = Modifier.testTag("health-studio-hill-climb-loading"),
                )
            }
        }
        is Loadable.Failed -> {
            item(key = "hill-error") {
                NoticeBox(
                    title = "힐클라이밍 기록을 불러오지 못했습니다",
                    body = loadable.message,
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("health-studio-hill-climb-error"),
                )
            }
            item(key = "hill-retry") {
                PrimaryActionButton(
                    label = "다시 시도",
                    onClick = onRetry,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
        is Loadable.Loaded -> {
            val report = loadable.value
            item(key = "hill-kpis") {
                Column(
                    modifier = Modifier.testTag("health-studio-hill-climb-panel"),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StudioStatCard(
                            label = "총 실험",
                            value = report.totalRuns.toString(),
                            modifier = Modifier.weight(1f).testTag("hill-climb-stat-total"),
                        )
                        StudioStatCard(
                            label = "개선 통과",
                            value = report.passingRuns.toString(),
                            modifier = Modifier.weight(1f).testTag("hill-climb-stat-passing"),
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        StudioStatCard(
                            label = "재검토 필요",
                            value = report.escalatedRuns.toString(),
                            modifier = Modifier.weight(1f).testTag("hill-climb-stat-escalated"),
                        )
                        StudioStatCard(
                            label = "라운드 상한",
                            value = "${report.hardMaxRoundsCap}회",
                            detail = "고정 상한",
                            modifier = Modifier.weight(1f).testTag("hill-climb-stat-cap"),
                        )
                    }
                }
            }

            if (report.runs.isEmpty()) {
                item(key = "hill-empty") {
                    EmptyStateCard(
                        title = "아직 힐클라이밍 실행 기록이 없습니다",
                        body = "맥 데스크톱에서 고정 평가셋으로 가림 비교(A/B) 개선 실험을 실행하면 결과가 여기에 집계됩니다.",
                        modifier = Modifier.testTag("hill-climb-empty"),
                    )
                }
            } else {
                item(key = "hill-list-section") { SectionLabel("스킬 개선 실험 목록") }
                items(
                    count = report.runs.size,
                    key = { idx -> "hill-run-${report.runs[idx].runId}" },
                ) { idx ->
                    HillClimbRunCard(run = report.runs[idx])
                }
            }
        }
    }
}

@Composable
private fun StudioStatCard(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    detail: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = modifier, contentPadding = 12) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = tokens.fg3,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = value,
            style = MaterialTheme.typography.headlineSmall.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (detail != null) {
            Text(
                text = detail,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun FailurePatternCard(report: BotSkillHealthSummary) {
    val tokens = AgentFlowTokens.colors
    val failingNames = report.attentionBots.take(3).joinToString(", ") { it.displayName }
    val skillIssues = report.failingSkills.take(3).joinToString(", ") { it.skillId }
    DsCard(
        modifier = Modifier.testTag("health-failure-patterns-card"),
        borderColorOverride = tokens.needs.copy(alpha = 0.35f),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("주요 실패·주의 패턴", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            StatusPill(
                text = "점검 필요",
                tone = if (report.summary.failingBots > 0) StatusTone.FAILED else StatusTone.NEEDS,
            )
        }
        if (report.attentionBots.isNotEmpty()) {
            KeyValueRow(
                label = "주의·실패 봇",
                value = "${report.attentionBots.size}개 ($failingNames)",
                labelWidth = 96,
            )
        }
        if (report.summary.openOrphanedMessages > 0L) {
            KeyValueRow(
                label = "미완료 응답",
                value = "${report.summary.openOrphanedMessages}건",
                labelWidth = 96,
            )
        }
        if (report.failingSkills.isNotEmpty()) {
            KeyValueRow(
                label = "확인 필요 스킬",
                value = "${report.failingSkills.size}종 ($skillIssues)",
                labelWidth = 96,
            )
        }
    }
}

@Composable
private fun BotHealthCard(bot: BotHealthEntry) {
    val tokens = AgentFlowTokens.colors
    val successFraction = bot.successRate?.toFloat() ?: 0f
    val cacheFraction = bot.cacheHitRatio?.toFloat() ?: 0f
    DsCard(modifier = Modifier.testTag("health-bot-card-${bot.botId}")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = bot.displayName,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "고정 스킬 ${bot.pinnedSkillCount}개, 턴 ${bot.usageTurns}회",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            StatusPill(
                text = bot.healthStatus.labelKo,
                tone = bot.healthStatus.tone,
                modifier = Modifier.testTag("health-bot-status-${bot.botId}"),
            )
        }

        StudioMetricBar(
            label = "완료율",
            valueLabel = "${formatPercent(bot.successRate)} (${bot.doneCount} 완료 · ${bot.failedCount} 실패 · ${bot.openCount} 진행 중)",
            fraction = successFraction,
            barColor = tokens.toneColor(bot.healthStatus.tone),
        )

        StudioMetricBar(
            label = "캐시 적중률",
            valueLabel = formatPercent(bot.cacheHitRatio),
            fraction = cacheFraction,
            barColor = tokens.running,
        )

        KeyValueRow(label = "추정 비용", value = formatUsd(bot.estimatedCostUsd))
        KeyValueRow(
            label = "입력·캐시 토큰",
            value = "${formatTokenCount(bot.inputTokens)} / ${formatTokenCount(bot.cacheReadTokens)}",
        )
    }
}

@Composable
private fun SkillHealthCard(skill: SkillHealthEntry) {
    val tokens = AgentFlowTokens.colors
    val skillTone = when {
        skill.failingBots > 0 -> StatusTone.FAILED
        !skill.bundledPresent -> StatusTone.NEEDS
        else -> StatusTone.DONE
    }
    val skillStatusLabel = when {
        skill.failingBots > 0 -> "실패 ${skill.failingBots}"
        skill.bundledPresent -> "안정"
        else -> "확인 필요"
    }
    DsCard(modifier = Modifier.testTag("health-skill-card-${skill.skillId}")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = skill.skillId,
                        style = MaterialTheme.typography.titleMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    MonoTag(if (skill.bundledPresent) "기본 번들" else "로컬 전용")
                }
                Text(
                    text = "연결 봇 ${skill.pinnedBotCount}개, 활성 ${skill.activeBots.size}개, 정상 ${skill.healthyBots}개, 실패 ${skill.failingBots}개",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            StatusPill(text = skillStatusLabel, tone = skillTone)
        }
    }
}

@Composable
private fun OncallReproDraftCard(
    form: ReproPlanFormState,
    canSubmit: Boolean,
    onUpdateTitle: (String) -> Unit,
    onUpdateIncidentSummary: (String) -> Unit,
    onUpdateErrorLog: (String) -> Unit,
    onUpdateSurface: (ReproSurface) -> Unit,
    onUpdateBaselineRef: (String) -> Unit,
    onUpdateTargetRef: (String) -> Unit,
    onUpdateAffectedRoute: (String) -> Unit,
    onSubmit: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedTextColor = tokens.fg,
        unfocusedTextColor = tokens.fg,
        disabledTextColor = tokens.fg4,
        focusedContainerColor = tokens.s2,
        unfocusedContainerColor = tokens.s2,
        disabledContainerColor = tokens.sunk,
        focusedBorderColor = tokens.fg,
        unfocusedBorderColor = tokens.line2,
        disabledBorderColor = tokens.line,
        focusedLabelColor = tokens.fg2,
        unfocusedLabelColor = tokens.fg3,
        cursorColor = tokens.fg,
    )
    val enabled = canSubmit && !form.isSubmitting

    DsCard(modifier = Modifier.testTag("oncall-repro-form")) {
        Text("새 온콜 재현 계획 초안", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
        Text(
            text = "실행 환경, 비교할 커밋, 장애 신호를 입력하면 민감 정보를 가린 뒤 읽기 전용 재현 단계 초안을 요청합니다.",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
        )

        Text("실행 환경", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .testTag("oncall-repro-surface-selector"),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ReproSurface.entries.forEach { surface ->
                FilterPill(
                    label = surface.labelKo,
                    selected = form.surface == surface,
                    onClick = { if (enabled) onUpdateSurface(surface) },
                    modifier = Modifier.testTag("oncall-repro-surface-${surface.wire}"),
                )
            }
        }

        OutlinedTextField(
            value = form.title,
            onValueChange = onUpdateTitle,
            enabled = enabled,
            label = { Text("장애 제목") },
            placeholder = { Text("예: 봇 대화 화면에서 503 오류 발생") },
            singleLine = true,
            colors = fieldColors,
            modifier = Modifier.fillMaxWidth().testTag("oncall-repro-title-input"),
        )

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedTextField(
                value = form.baselineRef,
                onValueChange = onUpdateBaselineRef,
                enabled = enabled,
                label = { Text("기준 커밋") },
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                colors = fieldColors,
                modifier = Modifier.weight(1f).testTag("oncall-repro-baseline-input"),
            )
            OutlinedTextField(
                value = form.targetRef,
                onValueChange = onUpdateTargetRef,
                enabled = enabled,
                label = { Text("비교 대상") },
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                colors = fieldColors,
                modifier = Modifier.weight(1f).testTag("oncall-repro-target-input"),
            )
        }

        OutlinedTextField(
            value = form.affectedRoute,
            onValueChange = onUpdateAffectedRoute,
            enabled = enabled,
            label = { Text("영향 경로 (선택)") },
            placeholder = { Text("/bots 또는 /api/bots/health-summary") },
            singleLine = true,
            textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
            colors = fieldColors,
            modifier = Modifier.fillMaxWidth().testTag("oncall-repro-route-input"),
        )

        OutlinedTextField(
            value = form.incidentSummary,
            onValueChange = onUpdateIncidentSummary,
            enabled = enabled,
            label = { Text("장애 요약") },
            placeholder = { Text("발생 조건, 기대 동작, 실제 증상을 적어 주세요.") },
            minLines = 2,
            maxLines = 4,
            colors = fieldColors,
            modifier = Modifier.fillMaxWidth().testTag("oncall-repro-summary-input"),
        )

        OutlinedTextField(
            value = form.errorLog,
            onValueChange = onUpdateErrorLog,
            enabled = enabled,
            label = { Text("오류 신호·로그 (선택 · 시크릿 자동 마스킹)") },
            placeholder = { Text("오류 메시지나 상태 코드 로그를 붙여 넣으면 핵심 신호를 추출합니다.") },
            minLines = 2,
            maxLines = 4,
            textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
            colors = fieldColors,
            modifier = Modifier.fillMaxWidth().testTag("oncall-repro-log-input"),
        )

        val inlineError = form.validationError ?: form.submitError
        if (inlineError != null) {
            NoticeBox(
                title = "입력 또는 요청을 확인해 주세요",
                body = inlineError,
                tone = NoticeTone.DANGER,
                modifier = Modifier.testTag("oncall-repro-form-error"),
            )
        }

        Text(
            text = "읽기 전용 초안 요청이며 유료 모델 호출 없이 서버에서 생성됩니다.",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
        )

        PrimaryActionButton(
            label = if (form.isSubmitting) "계획 초안 생성 중…" else "재현 계획 초안 만들기",
            onClick = onSubmit,
            enabled = enabled,
            modifier = Modifier.fillMaxWidth().testTag("oncall-repro-submit-btn"),
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun OncallReproRunCard(
    plan: OncallReproPlan,
    expanded: Boolean,
    onSelect: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(
        onClick = onSelect,
        selected = expanded,
        modifier = Modifier.testTag("oncall-repro-item-${plan.planId}"),
    ) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            StatusPill(
                text = plan.approvalStatus.labelKo,
                tone = plan.approvalStatus.tone,
                modifier = Modifier.testTag("oncall-repro-status-${plan.planId}"),
            )
            StatusPill(
                text = "심각도 ${plan.severity.labelKo}",
                tone = plan.severity.tone,
            )
            MonoTag(plan.surface.labelKo)
            if (plan.evidenceReceipt.redactionApplied) {
                StatusPill(
                    text = "시크릿 ${plan.evidenceReceipt.redactedFieldCount}건 마스킹됨",
                    tone = StatusTone.DONE,
                )
            }
            if (plan.evidenceReceipt.autoMutate) {
                StatusPill(
                    text = "자동 수정 주의",
                    tone = StatusTone.FAILED,
                    modifier = Modifier.testTag("oncall-repro-automutate-warning-${plan.planId}"),
                )
            }
            if (plan.evidenceReceipt.paidLlmCalls > 0) {
                StatusPill(
                    text = "유료 호출 ${plan.evidenceReceipt.paidLlmCalls}회",
                    tone = StatusTone.NEEDS,
                    modifier = Modifier.testTag("oncall-repro-paid-warning-${plan.planId}"),
                )
            }
        }

        Text(
            text = plan.title.ifBlank { "제목 없는 재현 계획" },
            style = MaterialTheme.typography.titleMedium,
            color = tokens.fg,
        )

        if (plan.incidentSummary.isNotBlank()) {
            Text(
                text = plan.incidentSummary,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
                maxLines = if (expanded) 8 else 2,
                overflow = TextOverflow.Ellipsis,
            )
        }

        Text(
            text = "${plan.baselineRef} → ${plan.targetRef} · ${plan.steps.size}단계",
            style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg3,
        )

        if (expanded) {
            HorizontalDivider(color = tokens.line)

            when (plan.approvalStatus) {
                ReproApprovalStatus.AWAITING_OWNER_APPROVAL -> {
                    NoticeBox(
                        title = "맥 데스크톱 소유자 승인 대기 중",
                        body = "이 재현 계획의 승인·거절은 맥 데스크톱 소유자 세션에서만 처리할 수 있습니다.",
                        tone = NoticeTone.WARN,
                        icon = DsIcons.Lock,
                        modifier = Modifier.testTag("oncall-repro-desktop-only-notice"),
                    )
                }
                ReproApprovalStatus.APPROVED_FOR_SANDBOX, ReproApprovalStatus.REJECTED -> {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        plan.decisionActor?.let { KeyValueRow("처리 주체", it) }
                        plan.decisionReason?.let { KeyValueRow("결정 사유", it) }
                        plan.decidedAt?.let { KeyValueRow("처리 시각", it) }
                    }
                }
            }

            if (plan.signals.hasAnySignal) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("추출된 장애 신호", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
                    if (plan.signals.httpStatuses.isNotEmpty()) {
                        KeyValueRow("상태 코드", plan.signals.httpStatuses.joinToString(", "))
                    }
                    if (plan.signals.errorClasses.isNotEmpty()) {
                        KeyValueRow("오류 유형", plan.signals.errorClasses.joinToString(", "))
                    }
                    if (plan.signals.routes.isNotEmpty()) {
                        KeyValueRow("감지 경로", plan.signals.routes.joinToString(", "))
                    }
                }
            }

            if (plan.evidenceReceipt.autoMutate) {
                NoticeBox(
                    title = "자동 수정 표시가 켜져 있습니다",
                    body = "이 계획에는 자동 수정 허용 표시가 포함되어 있습니다. 실행 전 맥 데스크톱에서 단계 내용을 반드시 확인해 주세요.",
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("oncall-repro-automutate-banner-${plan.planId}"),
                )
            }

            if (!plan.evidenceReceipt.notAfRunDone) {
                NoticeBox(
                    title = "완료 판정 경계 확인이 필요합니다",
                    body = "재현 결과만으로 작업 완료를 대신할 수 없다는 표시가 빠져 있습니다. 맥 데스크톱에서 실행 기록을 확인해 주세요.",
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("oncall-repro-rundone-warning-${plan.planId}"),
                )
            }

            if (plan.steps.isNotEmpty()) {
                val hasMutatingStep = plan.steps.any { !it.readOnly }
                Column(
                    modifier = Modifier.testTag("oncall-repro-steps"),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = if (hasMutatingStep) {
                            "재현 단계 (${plan.steps.size}, 변경 가능 단계 포함)"
                        } else {
                            "읽기 전용 재현 단계 (${plan.steps.size})"
                        },
                        style = MaterialTheme.typography.labelLarge,
                        color = if (hasMutatingStep) tokens.accessibleToneTextColor(StatusTone.FAILED) else tokens.fg2,
                    )
                    if (hasMutatingStep) {
                        NoticeBox(
                            title = "읽기 전용이 아닌 단계가 포함되어 있습니다",
                            body = "일부 단계가 상태를 바꿀 수 있도록 표시되어 있습니다. 맥 데스크톱에서 각 단계를 검토한 뒤 승인해 주세요.",
                            tone = NoticeTone.DANGER,
                            modifier = Modifier.testTag("oncall-repro-mutating-step-banner-${plan.planId}"),
                        )
                    }
                    plan.steps.forEach { step ->
                        val stepModeLabel = if (step.readOnly) "읽기 전용" else "변경 가능"
                        val approvalSuffix = if (step.requiresApproval) " · 승인 필요" else ""
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(AgentFlowRadius.md))
                                .background(tokens.s2)
                                .border(
                                    1.dp,
                                    if (step.readOnly) tokens.line else tokens.failed.copy(alpha = 0.45f),
                                    RoundedCornerShape(AgentFlowRadius.md),
                                )
                                .padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = "${step.stepIndex}. ${step.title}",
                                    style = MaterialTheme.typography.labelLarge,
                                    color = tokens.fg,
                                    modifier = Modifier.weight(1f),
                                )
                                Text(
                                    text = "최대 ${step.maxDurationSec}초 · $stepModeLabel$approvalSuffix",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = if (step.readOnly) tokens.fg3 else tokens.accessibleToneTextColor(StatusTone.FAILED),
                                )
                            }
                            if (step.actionSummary.isNotBlank()) {
                                Text(
                                    text = step.actionSummary,
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.fg3,
                                )
                            }
                        }
                    }
                }
            }

            CollapsibleDiagnosticsCard(
                title = "진단 및 증거 영수증",
                subtitle = "계획 식별자·사양 해시·검증 범위",
                entries = buildList {
                    add(AuthorityEntry("계획 ID", plan.planId))
                    add(AuthorityEntry("사양 해시", plan.evidenceReceipt.specSha256.ifBlank { "—" }))
                    add(AuthorityEntry("유료 모델 호출", "${plan.evidenceReceipt.paidLlmCalls}회"))
                    add(AuthorityEntry("자동 수정 여부", if (plan.evidenceReceipt.autoMutate) "허용됨(주의)" else "차단됨"))
                    add(AuthorityEntry("완료 판정 분리", if (plan.evidenceReceipt.notAfRunDone) "유지됨" else "확인 필요"))
                    add(AuthorityEntry("마스킹 필드", "${plan.evidenceReceipt.redactedFieldCount}건"))
                    if (plan.evidenceReceipt.verifiedScope.isNotEmpty()) {
                        add(AuthorityEntry("검증 완료 범위", plan.evidenceReceipt.verifiedScope.joinToString(", ")))
                    }
                    if (plan.evidenceReceipt.unverifiedScope.isNotEmpty()) {
                        add(AuthorityEntry("미검증 범위", plan.evidenceReceipt.unverifiedScope.joinToString(", ")))
                    }
                },
                modifier = Modifier.testTag("oncall-repro-diagnostics-${plan.planId}"),
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HillClimbRunCard(run: HillClimbRunSummary) {
    val tokens = AgentFlowTokens.colors
    val bestFraction = run.bestScore.toFloat().coerceIn(0f, 1f)
    DsCard(modifier = Modifier.testTag("hill-climb-card-${run.runId}")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = "${run.skillId} · ${formatSkillVersion(run.skillVersion)}",
                    style = MaterialTheme.typography.titleMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "실행 라운드 ${run.roundsExecuted} / ${run.maxRounds} (누적 ${run.cumulativeRoundsUsed} / ${run.hardMaxRoundsCap})",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            StatusPill(
                text = run.verdict.labelKo,
                tone = run.verdict.tone,
            )
        }

        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            StatusPill(
                text = "향상폭 ${formatLiftPoints(run.skillLift)}",
                tone = if (run.skillLift > 0.0) StatusTone.DONE else StatusTone.IDLE,
            )
            MonoTag("가림 비교(A/B) · ${run.blindAbWinnerLabelKo}")
        }

        StudioMetricBar(
            label = "기준 점수 → 최고 점수",
            valueLabel = "${formatScorePercent(run.baselineScore)} → ${formatScorePercent(run.bestScore)}",
            fraction = bestFraction,
            barColor = tokens.toneColor(run.verdict.tone),
        )

        if (run.rounds.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("라운드별 점수 변화", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
                run.rounds.forEach { round ->
                    HillClimbRoundRow(round = round)
                }
            }
        }

        if (run.requiresOwnerApprovalToSwapPin) {
            NoticeBox(
                title = "소유자 승인 전까지 고정 버전이 유지됩니다",
                body = "배포 고정 버전 교체는 맥 데스크톱 소유자 세션에서만 확정할 수 있습니다.",
                tone = NoticeTone.INFO,
                icon = DsIcons.Lock,
                emphasized = false,
            )
        }

        CollapsibleDiagnosticsCard(
            title = "진단 정보",
            subtitle = "실행 식별자·벤치마크 해시·원시 판정",
            entries = listOf(
                AuthorityEntry("실행 ID", run.runId),
                AuthorityEntry("원시 판정", run.rawVerdict),
                AuthorityEntry("벤치마크 해시", run.benchmarkSha256 ?: "—"),
                AuthorityEntry("유료 모델 호출", "${run.paidLlmCalls}회"),
            ),
            modifier = Modifier.testTag("hill-climb-diagnostics-${run.runId}"),
        )
    }
}

@Composable
private fun HillClimbRoundRow(round: HillClimbRoundSummary) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s2, shape)
            .border(1.dp, tokens.line, shape)
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "라운드 ${round.roundNumber} · ${round.candidateLabel}",
                style = MaterialTheme.typography.labelLarge,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            StatusPill(
                text = if (round.accepted) "채택" else "기각",
                tone = if (round.accepted) StatusTone.DONE else StatusTone.REFUSAL,
            )
        }
        Text(
            text = "${formatScorePercent(round.incumbentScore)} → ${formatScorePercent(round.candidateScore)} (${formatLiftPoints(round.scoreDelta)})",
            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg2,
        )
        if (round.reason.isNotBlank()) {
            Text(
                text = round.reason,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }
    }
}

@Composable
private fun StudioMetricBar(
    label: String,
    valueLabel: String,
    fraction: Float,
    barColor: Color,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(label, style = MaterialTheme.typography.labelLarge, color = tokens.fg3)
            Text(
                text = valueLabel,
                style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg,
            )
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(8.dp)
                .clip(shape)
                .background(tokens.sunk, shape)
                .border(1.dp, tokens.line, shape),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(fraction.coerceIn(0f, 1f))
                    .height(8.dp)
                    .background(barColor, shape),
            )
        }
    }
}

internal fun formatPercent(ratio: Double?): String {
    if (ratio == null || !ratio.isFinite()) return "—"
    val rounded = (ratio * 1000.0).roundToInt() / 10.0
    return if (rounded % 1.0 == 0.0) "${rounded.toInt()}%" else String.format(Locale.US, "%.1f%%", rounded)
}

internal fun formatScorePercent(score: Double): String {
    if (!score.isFinite()) return "—"
    val rounded = (score * 1000.0).roundToInt() / 10.0
    return String.format(Locale.US, "%.1f%%", rounded)
}

internal fun formatLiftPoints(delta: Double): String {
    if (!delta.isFinite()) return "0.0%p"
    val pts = (delta * 1000.0).roundToInt() / 10.0
    val prefix = if (pts > 0.0) "+" else ""
    return String.format(Locale.US, "%s%.1f%%p", prefix, pts)
}

internal fun formatUsd(amount: Double): String {
    if (!amount.isFinite() || amount <= 0.0) return "$0.00"
    return if (amount < 0.01) {
        String.format(Locale.US, "$%.4f", amount)
    } else {
        String.format(Locale.US, "$%.2f", amount)
    }
}

internal fun formatTokenCount(count: Long): String {
    if (count <= 0L) return "0"
    return when {
        count >= 1_000_000L -> String.format(Locale.US, "%.1fM", count / 1_000_000.0)
        count >= 1_000L -> String.format(Locale.US, "%.1fK", count / 1_000.0)
        else -> count.toString()
    }
}

internal fun formatSkillVersion(version: String): String {
    val trimmed = version.trim()
    if (trimmed.isEmpty() || trimmed.equals("pinned", ignoreCase = true)) return "고정 버전"
    return if (trimmed.startsWith("v", ignoreCase = true)) trimmed else "v$trimmed"
}
