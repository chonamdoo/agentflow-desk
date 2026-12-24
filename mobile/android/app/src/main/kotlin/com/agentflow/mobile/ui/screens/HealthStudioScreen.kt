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
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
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
    onCloseSettings: (() -> Unit)? = null,
    onReconnectExpired: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    SettingsLayerList(
        onCloseSettings,
        modifier,
        onBack,
        standaloneLabel = "뒤로",
        listModifier = Modifier.testTag("health-studio-screen"),
        onReconnectExpired = onReconnectExpired,
        action = {
            if (connected) {
                HeaderActionButton(
                    icon = DsIcons.Retry,
                    label = if (state.isRefreshing) "갱신 중" else "새로고침",
                    contentDescription = "운영 점검 새로고침",
                    onClick = onRefreshAll,
                    modifier = Modifier.testTag("health-studio-refresh-btn"),
                )
            }
        },
    ) {
        item(key = "title") {
            ScreenTitle(
                text = "봇·스킬 운영 점검",
                subtitle = "봇의 실행 상태와 비용을 확인하고, 문제가 생긴 작업을 안전하게 점검·개선하는 화면입니다.",
            )
        }

        if (!connected) {
            item(key = "unpaired") {
                EmptyStateCard(
                    title = "연결된 Desk가 없습니다",
                    body = "데스크톱과 기기를 연결하면 봇 실행 상태와 비용, 문제 재현, 스킬 자동 개선을 볼 수 있습니다.",
                    actionLabel = "기기 연결",
                    onAction = onOpenPairing,
                )
            }
            return@SettingsLayerList
        }

        item(key = "tabs") {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .testTag("health-studio-tabs"),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
                showFailure = onReconnectExpired == null,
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
                showFailure = onReconnectExpired == null,
            )
            HealthStudioTab.HILL_CLIMB -> hillClimbTabItems(
                state = state,
                onRetry = onRetryHillClimb,
                loadingTextColor = tokens.fg3,
                showFailure = onReconnectExpired == null,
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
    showFailure: Boolean,
) {
    item(key = "bot-health-intro") {
        NoticeBox(
            title = "봇·스킬 상태 안내",
            body = "최근 기간 동안 각 봇이 얼마나 안정적으로 완료됐는지, 캐시를 얼마나 재사용했는지, 비용이 얼마나 들었는지 한눈에 확인합니다.",
            tone = NoticeTone.INFO,
            emphasized = false,
            modifier = Modifier.testTag("health-studio-bot-intro"),
        )
    }

    item(key = "window-selector") {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .testTag("health-studio-window-chips"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
                    text = "봇·스킬 상태 정보를 불러오는 중입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = loadingTextColor,
                    modifier = Modifier.testTag("health-studio-bot-loading"),
                )
            }
        }
        is Loadable.Failed -> {
            if (showFailure) item(key = "health-error") {
                NoticeBox(
                    title = "봇·스킬 상태 정보를 불러오지 못했습니다",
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
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        StudioStatCard(
                            label = "주의·실패",
                            value = attentionCount.toString(),
                            detail = "주의 ${totals.degradedBots}, 실패 ${totals.failingBots}",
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
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        StudioStatCard(
                            label = "추정 비용",
                            value = formatUsd(report.totalEstimatedCostUsd),
                            detail = "기록된 사용량 기준",
                            modifier = Modifier.weight(1f).testTag("health-stat-cost"),
                        )
                        StudioStatCard(
                            label = "고정 스킬",
                            value = totals.totalPinnedSkills.toString(),
                            detail = "기본 제공 ${report.bundledSkillCount}종",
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

            item(key = "section-bots") { SectionLabel("봇별 실행 상태") }

            item(key = "bot-filters") {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .testTag("health-status-filters"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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

            item(key = "section-skills") { SectionLabel("스킬별 배포·상태 현황") }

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
    showFailure: Boolean,
) {
    item(key = "repro-safety-notice") {
        NoticeBox(
            title = "승인·거절은 맥 데스크톱에서만 진행합니다",
            body = "앱이나 서비스에 문제가 생겼을 때, 최근 변경 전후를 비교해 문제를 다시 확인하는 점검 계획을 미리 만들어 둡니다. 모바일에서는 초안 작성과 목록 조회만 지원하며 코드나 실행 기록을 자동으로 바꾸지 않습니다. 민감한 정보는 저장 전에 가려지며, 재현 결과가 완료 판정이나 코드 병합 승인을 대신하지 않습니다.",
            tone = NoticeTone.INFO,
            icon = DsIcons.Shield,
            modifier = Modifier.testTag("oncall-repro-safety-banner"),
        )
    }

    if (state.reproCapabilityUnavailable) {
        item(key = "repro-capability-off") {
            NoticeBox(
                title = "문제 재현 기능이 꺼져 있습니다",
                body = "현재 호스트에서 문제 재현 기능이 비활성화되어 있습니다. 맥 데스크톱 설정에서 기능을 켠 뒤 새로고침해 주세요.",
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
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    StudioStatCard(
                        label = "전체 점검 계획",
                        value = loadedReport.total.toString(),
                        detail = "저장된 계획",
                        modifier = Modifier.weight(1f).testTag("repro-stat-total"),
                    )
                    StudioStatCard(
                        label = "확인 대기",
                        value = loadedReport.awaitingApproval.toString(),
                        detail = "직접 검토 필요",
                        modifier = Modifier.weight(1f).testTag("repro-stat-awaiting"),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    StudioStatCard(
                        label = "승인 완료",
                        value = loadedReport.approved.toString(),
                        detail = "승인 기록됨",
                        modifier = Modifier.weight(1f).testTag("repro-stat-approved"),
                    )
                    StudioStatCard(
                        label = "거절됨",
                        value = loadedReport.rejected.toString(),
                        detail = "보류·거절",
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
            showFailure = showFailure,
        )
    }

    item(key = "repro-runs-section") { SectionLabel("점검 계획 목록") }

    when (val loadable = state.reproRuns) {
        Loadable.Idle, Loadable.Loading -> {
            item(key = "repro-loading") {
                Text(
                    text = "점검 계획 목록을 불러오는 중입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = loadingTextColor,
                    modifier = Modifier.testTag("oncall-repro-loading"),
                )
            }
        }
        is Loadable.Failed -> {
            if (showFailure && !state.reproCapabilityUnavailable) {
                item(key = "repro-error") {
                    NoticeBox(
                        title = "점검 계획 목록을 불러오지 못했습니다",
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
                        title = "아직 만든 점검 계획이 없습니다",
                        body = "위 양식에 문제 내용과 비교할 버전을 입력한 뒤 '점검 계획 만들기'를 눌러 시작해 보세요.",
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
    showFailure: Boolean,
) {
    val hardCap = (state.hillClimbRuns as? Loadable.Loaded)?.value?.hardMaxRoundsCap
        ?: HillClimbRunsReport.HARD_MAX_ROUNDS_CAP

    item(key = "hill-policy-banner") {
        NoticeBox(
            title = "실제 봇 적용은 맥 데스크톱에서 직접 승인해야 합니다",
            body = "봇이 쓰는 스킬(작업 지침)을 유료 AI 호출 없이 오프라인 시험으로 최대 ${hardCap}회까지 단계별로 다듬어 비교하는 기능입니다. 시험 점수가 올라도 맥 데스크톱에서 사용자가 직접 승인하기 전까지 실제 봇에 적용된 버전은 바뀌지 않습니다.",
            tone = NoticeTone.INFO,
            icon = DsIcons.Shield,
            modifier = Modifier.testTag("hill-climb-policy-banner"),
        )
    }

    when (val loadable = state.hillClimbRuns) {
        Loadable.Idle, Loadable.Loading -> {
            item(key = "hill-loading") {
                Text(
                    text = "스킬 자동 개선 시험 기록을 불러오는 중입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = loadingTextColor,
                    modifier = Modifier.testTag("health-studio-hill-climb-loading"),
                )
            }
        }
        is Loadable.Failed -> {
            if (showFailure) item(key = "hill-error") {
                NoticeBox(
                    title = "스킬 자동 개선 시험 기록을 불러오지 못했습니다",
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
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        StudioStatCard(
                            label = "전체 시험",
                            value = report.totalRuns.toString(),
                            detail = "오프라인 기록",
                            modifier = Modifier.weight(1f).testTag("hill-climb-stat-total"),
                        )
                        StudioStatCard(
                            label = "개선 성공",
                            value = report.passingRuns.toString(),
                            detail = "점수 향상 확인",
                            modifier = Modifier.weight(1f).testTag("hill-climb-stat-passing"),
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        StudioStatCard(
                            label = "직접 검토 필요",
                            value = report.escalatedRuns.toString(),
                            detail = "${report.hardMaxRoundsCap}회 제한 도달",
                            modifier = Modifier.weight(1f).testTag("hill-climb-stat-escalated"),
                        )
                        StudioStatCard(
                            label = "최대 반복 횟수",
                            value = "${report.hardMaxRoundsCap}회",
                            detail = "자동 중단 기준",
                            modifier = Modifier.weight(1f).testTag("hill-climb-stat-cap"),
                        )
                    }
                }
            }

            if (report.runs.isEmpty()) {
                item(key = "hill-empty") {
                    EmptyStateCard(
                        title = "아직 실행한 스킬 개선 시험이 없습니다",
                        body = "고정된 시험 기준으로 오프라인 스킬 개선을 실행하면 단계별 점수 변화와 승인 대기 결과가 이곳에 모입니다.",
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
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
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
            valueLabel = "${formatPercent(bot.successRate)} (${bot.doneCount} 완료, ${bot.failedCount} 실패, ${bot.openCount} 진행 중)",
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
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
                    MonoTag(if (skill.bundledPresent) "기본 제공" else "로컬 전용")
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
    showFailure: Boolean,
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
        Text("최근 변경 비교 점검 계획 만들기", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
        Text(
            text = "확인할 영역, 비교할 버전, 문제 내용을 입력하면 민감한 정보를 가린 뒤 읽기 전용 점검 계획 초안을 만듭니다. 유료 AI 호출 없이 무료로 실행됩니다.",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
        )

        Text("확인할 영역", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .testTag("oncall-repro-surface-selector"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
            label = { Text("오류 신호·로그 (선택, 시크릿 자동 마스킹)") },
            placeholder = { Text("오류 메시지나 상태 코드 로그를 붙여 넣으면 핵심 신호를 추출합니다.") },
            minLines = 2,
            maxLines = 4,
            textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
            colors = fieldColors,
            modifier = Modifier.fillMaxWidth().testTag("oncall-repro-log-input"),
        )

        val inlineError = form.validationError ?: form.submitError.takeIf { showFailure }
        if (inlineError != null) {
            NoticeBox(
                title = "입력 또는 요청을 확인해 주세요",
                body = inlineError,
                tone = NoticeTone.DANGER,
                modifier = Modifier.testTag("oncall-repro-form-error"),
            )
        }

        Text(
            text = "읽기 전용 점검 계획 초안이며 유료 AI 호출 없이 무료로 만들어집니다.",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
        )

        PrimaryActionButton(
            label = if (form.isSubmitting) "점검 계획 만드는 중…" else "점검 계획 만들기",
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
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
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
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                        plan.decisionActor?.let { KeyValueRow("처리 주체", it) }
                        plan.decisionReason?.let { KeyValueRow("결정 사유", it) }
                        plan.decidedAt?.let { KeyValueRow("처리 시각", it) }
                    }
                }
            }

            if (plan.signals.hasAnySignal) {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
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
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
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
                        val approvalSuffix = if (step.requiresApproval) ", 승인 필요" else ""
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(AgentFlowRadius.md))
                                .background(tokens.s2)
                                .border(
                                    AgentFlowBorder.hairline,
                                    if (step.readOnly) tokens.line else tokens.failed.copy(alpha = 0.45f),
                                    RoundedCornerShape(AgentFlowRadius.md),
                                )
                                .padding(AgentFlowSpacing.s2_5u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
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
                                    text = "최대 ${step.maxDurationSec}초, $stepModeLabel$approvalSuffix",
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
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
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
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            StatusPill(
                text = "향상폭 ${formatLiftPoints(run.skillLift)}",
                tone = if (run.skillLift > 0.0) StatusTone.DONE else StatusTone.IDLE,
            )
            MonoTag("블라인드 A/B · ${run.blindAbWinnerLabelKo}")
        }

        StudioMetricBar(
            label = "기준 점수 → 최고 점수",
            valueLabel = "${formatScorePercent(run.baselineScore)} → ${formatScorePercent(run.bestScore)}",
            fraction = bestFraction,
            barColor = tokens.toneColor(run.verdict.tone),
        )

        if (run.rounds.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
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
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s2_5u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "라운드 ${round.roundNumber}: ${round.candidateLabel}",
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
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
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
                .border(AgentFlowBorder.hairline, tokens.line, shape),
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
