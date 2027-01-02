package com.agentflow.mobile.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.ChoiceStrip
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.WorkflowRunSnapshot
import com.agentflow.mobile.core.model.WorkflowRunStatus
import com.agentflow.mobile.core.model.WorkflowRunStepsDetail
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.model.WorkflowStepExecution
import com.agentflow.mobile.core.model.WorkflowStepKindRecord
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.launch

internal fun workflowRunProgressLabel(
    run: WorkflowRunSummary,
    steps: List<WorkflowStepKindRecord>? = null,
): String {
    val activeDelegation = run.delegation?.takeIf { it.stepIndex == run.currentStepIndex }
    return when (run.status) {
        WorkflowRunStatus.CANCELLED -> "취소됨"
        WorkflowRunStatus.FAILED -> if (activeDelegation != null) "코딩 위임 실패" else run.status.labelKo
        WorkflowRunStatus.NEEDS_YOU -> "확인 필요"
        WorkflowRunStatus.WAITING_HANDOFF -> "승인 대기"
        WorkflowRunStatus.RUNNING -> when {
            activeDelegation == null -> "실행 중"
            activeDelegation.verificationPending -> "코딩 완료 검증 대기"
            else -> when (activeDelegation.delegationStatus.trim().uppercase()) {
                "PENDING" -> "코딩 위임 제출 준비"
                "SUBMITTED", "RUNNING" -> "코딩 실행 중"
                "NEEDS_YOU" -> "확인 필요"
                else -> "실행 중"
            }
        }
        WorkflowRunStatus.SUCCEEDED -> {
            val verified = run.verifiedStepIndexes
            val delegation = run.delegation
            if (verified == null) {
                run.status.labelKo
            } else if (verified.isEmpty() || run.stepCount <= 0 || verified.any { it !in 0 until run.stepCount }) {
                "기록상 완료 · 코딩 검증 미확인"
            } else {
                val verifiedSet = verified.toSet()
                val delegationVerified = delegation == null || delegation.stepIndex in verifiedSet
                if (!delegationVerified) {
                    "기록상 완료 · 코딩 검증 미확인"
                } else if (steps != null) {
                    val delegateSteps = steps.filter {
                        it.kind.equals("delegate_af", ignoreCase = true) &&
                            it.status.equals("succeeded", ignoreCase = true)
                    }
                    if (delegateSteps.isNotEmpty() && delegateSteps.all { it.stepIndex in verifiedSet }) {
                        "코딩 검증 완료"
                    } else {
                        "기록상 완료 · 코딩 검증 미확인"
                    }
                } else if (verifiedSet.size == run.stepCount) {
                    "코딩 검증 완료"
                } else {
                    "기록상 완료 · 코딩 검증 미확인"
                }
            }
        }
        WorkflowRunStatus.PENDING -> run.status.labelKo
    }
}

internal fun workflowStepKindLabelKo(kind: String): String = when (kind.trim().lowercase()) {
    "check" -> "조건 확인"
    "file" -> "파일 읽기"
    "tabular_query" -> "표 조회"
    "extract" -> "값 추출"
    "connector_read" -> "연결 조회"
    "decide_rule" -> "분기 규칙"
    "code" -> "코드 실행"
    "ai" -> "AI 판단"
    "bot_turn" -> "봇 작업"
    "review" -> "검토"
    "ask_owner" -> "사용자 확인"
    "delegate_af" -> "코딩 위임"
    "connector_write", "send" -> "외부 전송"
    else -> kind.trim().ifEmpty { "단계" }
}

@Composable
internal fun WorkflowRunReplaySection(
    run: WorkflowRunSummary,
    snapshot: WorkflowRunSnapshot? = run.snapshot,
    steps: List<WorkflowStepExecution> = run.steps,
    loading: Boolean = false,
    errorMessage: String? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val rowShape = RoundedCornerShape(AgentFlowRadius.md)
    val latestExecutionByStep = remember(steps) {
        buildMap<Int, WorkflowStepExecution> {
            steps.forEach { step -> put(step.stepIndex, step) }
        }
    }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("workflow-replay-${run.workflowRunId}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (loading) {
            Text("실행 단계 불러오는 중…", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
            return@Column
        }
        if (!errorMessage.isNullOrBlank()) {
            Text(errorMessage, style = MaterialTheme.typography.bodySmall, color = tokens.failed)
            return@Column
        }
        if (snapshot != null) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("workflow-replay-snapshot-${run.workflowRunId}"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Text(
                    text = "v${snapshot.version} 당시 구성 기준 (${snapshot.nodes.size}단계)",
                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg2,
                )
                snapshot.nodes.forEach { node ->
                    val exec = latestExecutionByStep[node.stepIndex]
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(rowShape)
                            .background(tokens.s2, rowShape)
                            .border(AgentFlowBorder.hairline, tokens.line, rowShape)
                            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u)
                            .testTag("workflow-replay-node-${node.nodeId}"),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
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
                                    text = "${node.stepIndex + 1}. ${node.displayName}",
                                    style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                                    color = tokens.fg,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = buildList {
                                        add(workflowStepKindLabelKo(node.kind))
                                        node.outputKey?.let { add("출력: $it") }
                                        if (node.thenNextIndex != null || node.elseNextIndex != null) {
                                            add("분기 → ${node.thenNextIndex?.plus(1) ?: "-"} / ${node.elseNextIndex?.plus(1) ?: "-"}")
                                        }
                                    }.joinToString(" · "),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = tokens.fg3,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            StatusPill(node.displayState.labelKo, node.displayState.tone)
                        }
                        val detail = exec?.outputSummary?.takeIf { it.isNotBlank() }
                            ?: exec?.reasonCode?.takeIf { it.isNotBlank() }
                        if (detail != null) {
                            Text(
                                text = detail,
                                style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                                color = tokens.fg3,
                                maxLines = 3,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        } else if (steps.isNotEmpty()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("workflow-replay-fallback-${run.workflowRunId}"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Text(
                    text = "실행 단계 목록 (${steps.size}건)",
                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg2,
                )
                steps.forEach { step ->
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(rowShape)
                            .background(tokens.s2, rowShape)
                            .border(AgentFlowBorder.hairline, tokens.line, rowShape)
                            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u)
                            .testTag("workflow-replay-step-${step.stepIndex}-${step.attempt}"),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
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
                                    text = "${step.stepIndex + 1}. ${step.displayName}",
                                    style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                                    color = tokens.fg,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = workflowStepKindLabelKo(step.kind),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = tokens.fg3,
                                )
                            }
                            StatusPill(step.displayState.labelKo, step.displayState.tone)
                        }
                        val detail = step.outputSummary.takeIf { it.isNotBlank() }
                            ?: step.reasonCode?.takeIf { it.isNotBlank() }
                        if (detail != null) {
                            Text(
                                text = detail,
                                style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                                color = tokens.fg3,
                                maxLines = 3,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        } else {
            Text(
                text = "기록된 실행 단계가 없습니다.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
    }
}

@Composable
internal fun FlowBrowser(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    projects: List<RegisteredProject>,
    bots: List<BotSummary>,
    close: () -> Unit,
    openBots: () -> Unit,
    schedules: () -> Unit,
    newTask: () -> Unit,
    modifier: Modifier,
    onCloseSettings: (() -> Unit)? = null,
    realtimeEvents: Flow<DeskRealtimeEvent>? = null,
) {
    var tab by remember { mutableStateOf("코딩 작업 흐름") }
    var active by remember { mutableStateOf<String?>(null) }
    val bot = bots.firstOrNull { it.botId == active }
    var retry by remember { mutableStateOf(0) }
    var runs by remember(tab, retry) { mutableStateOf<Result<List<WorkflowRunSummary>>?>(null) }
    var flows by remember(tab, bot?.botId, retry) { mutableStateOf<Result<List<BotFlow>>?>(null) }
    val replayScope = rememberCoroutineScope()
    val expandedRunIds = remember { mutableStateMapOf<String, Boolean>() }
    val replayDetails = remember { mutableStateMapOf<String, Result<WorkflowRunStepsDetail>>() }
    val loadingReplayIds = remember { mutableStateMapOf<String, Boolean>() }
    LaunchedEffect(tab, bot?.botId, retry) {
        if (tab == "실행 기록") runs = workspace.flowRuns(host)
        if (tab == "봇 작업 흐름" && bot != null) flows = workspace.flows(host, bot.botId)
    }
    LaunchedEffect(realtimeEvents, tab, bot?.botId, host) {
        realtimeEvents?.collect { event ->
            val relevant = when (event) {
                is DeskRealtimeEvent.Reconnected -> event.reason != "ws_connected"
                is DeskRealtimeEvent.WorkflowChanged ->
                    tab == "실행 기록" ||
                        (tab == "봇 작업 흐름" && bot != null && (event.botId == null || event.botId == bot.botId))
                else -> false
            }
            if (!relevant) return@collect
            if (tab == "실행 기록") {
                val next = workspace.flowRuns(host)
                if (runs?.isSuccess != true || next.isSuccess) runs = next
            } else if (tab == "봇 작업 흐름" && bot != null) {
                val next = workspace.flows(host, bot.botId)
                if (flows?.isSuccess != true || next.isSuccess) flows = next
            }
        }
    }
    BackHandler(bot != null && tab == "봇 작업 흐름") { active = null }
    key(tab, bot?.botId) {
        SettingsLayerList(onCloseSettings, modifier, close) {
            item { ScreenTitle("작업 흐름", subtitle = "단계와 실행 순서를 관리합니다.") }
            item { ChoiceStrip(listOf("코딩 작업 흐름", "봇 작업 흐름", "실행 기록"), tab, { it }, { tab = it }) }
            when (tab) {
                "코딩 작업 흐름" -> item { CodingFlowSection(host, workspace, projects) }
                "봇 작업 흐름" -> {
                    if (bot == null) {
                        items(bots) { item ->
                            DsCard {
                                SettingsRow(item.displayName, subtitle = item.role, onClick = { active = item.botId })
                            }
                        }
                        item { SettingsRow("봇 대화 열기", onClick = openBots) }
                        item { SettingsRow("반복 작업", subtitle = "자동화 관리", onClick = schedules) }
                    } else {
                        item { SettingsRow(bot.displayName, subtitle = "봇 목록으로", onClick = { active = null }) }
                        item { LoadHint(flows, "등록된 작업 흐름이 없습니다.") { retry++ } }
                        items(flows?.getOrNull().orEmpty()) { flow ->
                            SettingsRow(flow.name, subtitle = (if (flow.enabled) "사용 중" else "사용 안 함") + "\n" + flow.description)
                        }
                    }
                }
                else -> {
                    item { LoadHint(runs, "아직 실행 기록이 없습니다") { retry++ } }
                    items(runs?.getOrNull().orEmpty(), key = { it.workflowRunId }) { run ->
                        val expanded = expandedRunIds[run.workflowRunId] == true
                        val detailResult = replayDetails[run.workflowRunId]
                        val detail = detailResult?.getOrNull()
                        val loadingReplay = loadingReplayIds[run.workflowRunId] == true
                        DsCard {
                            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text(run.displayTitle, style = MaterialTheme.typography.titleSmall)
                                        Text(
                                            "${run.runVersionLabel} · ${bots.firstOrNull { it.botId == run.botId }?.displayName ?: run.botId}",
                                            style = MaterialTheme.typography.labelMedium,
                                            color = AgentFlowTokens.colors.fg3,
                                        )
                                    }
                                    StatusPill(workflowRunProgressLabel(run), run.status.tone)
                                }
                                Text(
                                    "완료한 단계 ${run.completedSteps} / ${run.stepCount}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = AgentFlowTokens.colors.fg2,
                                )
                                SecondaryActionButton(
                                    label = if (expanded) "단계 접기" else "실행 상세 보기",
                                    onClick = {
                                        val nextOpen = !expanded
                                        expandedRunIds[run.workflowRunId] = nextOpen
                                        if (nextOpen && !loadingReplay && detailResult?.isSuccess != true) {
                                            loadingReplayIds[run.workflowRunId] = true
                                            replayScope.launch {
                                                replayDetails[run.workflowRunId] = workspace.flowRunSteps(host, run.workflowRunId)
                                                loadingReplayIds[run.workflowRunId] = false
                                            }
                                        }
                                    },
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .testTag("flow-browser-replay-toggle-${run.workflowRunId}"),
                                )
                                if (expanded) {
                                    WorkflowRunReplaySection(
                                        run = detail?.workflowRun ?: run,
                                        snapshot = detail?.snapshot ?: run.snapshot,
                                        steps = detail?.steps ?: run.steps,
                                        loading = loadingReplay,
                                        errorMessage = detailResult?.exceptionOrNull()?.message,
                                    )
                                }
                            }
                        }
                    }
                    if (projects.isNotEmpty()) item { SecondaryActionButton("새 작업", newTask) }
                }
            }
        }
    }
}

@Composable
private fun LoadHint(result: Result<List<*>>?, empty: String, retry: () -> Unit) {
    when {
        result == null -> Text("불러오는 중")
        result.isFailure -> SettingsRow(result.exceptionOrNull()?.message ?: "목록 조회 실패", subtitle = "다시 시도", onClick = retry)
        result.getOrThrow().isEmpty() -> Text(empty)
    }
}

private val agentSections = linkedMapOf(
    "AGENTS.md" to "프로젝트 작업 지침과 검증 방법",
    "CLAUDE.md" to "에이전트별 작업 지침과 프로젝트 규칙",
    "MCP 서버" to "설치와 권한을 연결 · 채널에서 관리합니다.",
    "적용된 설정" to "새 대화 기본값과 실행 권한",
    "훅" to "도구 사용 전후에 실행하는 작업",
    "스킬" to "설치한 스킬과 운영 점검",
    "메모리" to "프로젝트 대화에서 참조하는 기억",
    "서브 에이전트" to "역할과 도구별 작업 분담",
)

@Composable
internal fun AgentConfiguration(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    projects: List<RegisteredProject>,
    close: () -> Unit,
    tools: () -> Unit,
    health: () -> Unit,
    modifier: Modifier,
    onCloseSettings: (() -> Unit)? = null,
) {
    var section by remember { mutableStateOf("AGENTS.md") }
    var retry by remember { mutableStateOf(0) }
    var installs by remember(section, retry) { mutableStateOf<Result<List<InstalledTool>>?>(null) }
    LaunchedEffect(section, retry) { if (section == "MCP 서버") installs = workspace.installs(host) }
    SettingsLayerList(onCloseSettings, modifier, close) {
        item { ScreenTitle("에이전트 구성") }
        item { ChoiceStrip(agentSections.keys.toList(), section, { it }, { section = it }) }
        item { SectionLabel(section) }
        item { Text(agentSections.getValue(section)) }
        if (section == "MCP 서버") {
            item { SecondaryActionButton("도구 찾기", tools) }
            item { LoadHint(installs, "설치한 MCP 서버가 없습니다.") { retry++ } }
            items(installs?.getOrNull().orEmpty()) { install ->
                SettingsRow(install.title, subtitle = mcpBotScopeLabel(install.botCount))
            }
        } else {
            if (section == "적용된 설정") {
                items(projects) { project ->
                    SettingsRow(project.name, subtitle = listOfNotNull(project.defaultProvider, project.defaultModel, project.autonomy).joinToString(" · ").ifBlank { "기본값" })
                }
            }
            if (section == "스킬") item { SecondaryActionButton("운영 점검", health) }
            item { NoticeBox("데스크톱에서 확인하세요", "이 기기에서는 에이전트 구성 파일을 열거나 수정할 수 없습니다.") }
        }
    }
}
