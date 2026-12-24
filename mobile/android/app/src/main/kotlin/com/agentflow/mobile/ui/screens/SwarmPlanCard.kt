package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.SwarmPlan
import com.agentflow.mobile.core.model.SwarmPlanSlice
import com.agentflow.mobile.core.model.SwarmPlanSliceEdit
import com.agentflow.mobile.core.model.SwarmPlanWorkflow
import com.agentflow.mobile.viewmodel.SWARM_PLAN_READ_ONLY
import com.agentflow.mobile.viewmodel.SwarmPlanUiState
import com.agentflow.mobile.viewmodel.SwarmPlanViewModel
import kotlinx.coroutines.flow.Flow

private const val MISSING_TASK = "작업 지시가 없습니다. 거절한 뒤 새 계획을 요청하세요."

private val ProjectSessionSummary.planProjectId: String?
    get() = projectId.takeIf { role == "pm" && !isArchived && it.isNotBlank() }

@Composable
fun FollowSwarmPlans(
    host: HostProfile?,
    session: ProjectSessionSummary?,
    changes: Flow<String>,
    viewModel: SwarmPlanViewModel,
) {
    val sessionId = session?.sessionId
    val projectId = session?.planProjectId
    LaunchedEffect(host, sessionId, projectId) {
        viewModel.bind(host, projectId)
        changes.collect { if (it == sessionId) viewModel.refresh() }
    }
    LaunchedEffect(session?.updatedAt) { viewModel.refresh() }
}

@Composable
fun swarmPlanSlot(
    viewModel: SwarmPlanViewModel,
    session: ProjectSessionSummary?,
): (@Composable (blockedReason: String?) -> Unit)? {
    val state by viewModel.state.collectAsState()
    val projectId = session?.planProjectId ?: return null
    if (state.projectId != projectId) return null
    if (state.plans.isEmpty() && state.notice == null && state.loadError == null) return null
    return { blockedReason -> SwarmPlanSection(state, blockedReason, viewModel) }
}

internal fun swarmPlanBlockedReason(lock: ProjectSessionComposerLockReason?): String? = when (lock) {
    null, ProjectSessionComposerLockReason.ESTOP -> null
    ProjectSessionComposerLockReason.HOST_MAINTENANCE -> "호스트 점검 중에는 계획을 결정할 수 없습니다."
    ProjectSessionComposerLockReason.AUTH_EXPIRED -> "기기 인증이 만료됐거나 해제됐습니다. 기기를 다시 연결해 주세요."
    ProjectSessionComposerLockReason.OFFLINE -> "연결이 끊겨 결정할 수 없습니다. 연결한 뒤 다시 시도해 주세요."
    ProjectSessionComposerLockReason.SYNCING -> "대화 상태를 확인하고 있습니다…"
    ProjectSessionComposerLockReason.READ_ONLY -> SWARM_PLAN_READ_ONLY
}

@Composable
private fun SwarmPlanSection(state: SwarmPlanUiState, blockedReason: String?, viewModel: SwarmPlanViewModel) {
    Column(
        modifier = Modifier.fillMaxWidth().testTag("swarm-plan-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        state.notice?.let {
            NoticeBox(
                title = "계획 처리 결과",
                body = it.text,
                tone = if (it.isError) NoticeTone.WARN else NoticeTone.INFO,
                modifier = Modifier.testTag("swarm-plan-notice"),
            )
        }
        state.loadError?.let {
            NoticeBox(title = "계획", body = it, tone = NoticeTone.DANGER, modifier = Modifier.testTag("swarm-plan-load-error"))
            SecondaryActionButton("다시 불러오기", viewModel::refresh, Modifier.fillMaxWidth().testTag("swarm-plan-reload"))
        }
        val blocked = blockedReason ?: state.loadError?.let { "계획을 다시 불러온 뒤 결정할 수 있습니다." }
        state.plans.forEach { plan ->
            SwarmPlanCard(
                plan = plan,
                busy = plan.batchId in state.busyBatchIds,
                blockedReason = blocked,
                onApprove = { compositionsShown -> viewModel.approve(plan, compositionsShown) },
                onReject = { viewModel.reject(plan) },
                onRevise = { edits -> viewModel.revise(plan, edits) },
                onRetry = { sliceRef -> viewModel.retry(plan, sliceRef) },
            )
        }
    }
}

private enum class PlanOverlay { NONE, REVISE, REJECT }

@Composable
fun SwarmPlanCard(
    plan: SwarmPlan,
    busy: Boolean,
    blockedReason: String?,
    onApprove: (compositionsShown: Boolean) -> Unit,
    onReject: () -> Unit,
    onRevise: (List<SwarmPlanSliceEdit>) -> Unit,
    onRetry: (sliceRef: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var overlay by rememberSaveable(plan.batchId, plan.planSha) { mutableStateOf(PlanOverlay.NONE) }
    val canDecide = !busy && blockedReason == null
    val unknownCount = plan.slices.count { it.status == "unknown" }
    DsCard(modifier.testTag("swarm-plan-${plan.batchId}")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(planTitle(plan.state), style = MaterialTheme.typography.titleSmall, color = tokens.fg, modifier = Modifier.weight(1f))
            val (label, tone) = planBadge(plan.state)
            StatusPill(label, tone)
        }
        if (plan.state == "conflict") {
            Text("겹치는 변경 또는 범위 이탈이 감지되었습니다.", style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
        }
        if (unknownCount > 0) {
            Text(
                "실행 여부가 미상인 작업이 ${unknownCount}건 있습니다. 중복 실행을 막기 위해 자동으로 다시 시도하지 않습니다.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
            )
        }
        plan.slices.forEach { slice -> SwarmPlanSliceBlock(slice, plan.isProposed, canDecide, onRetry) }
        blockedReason?.let {
            Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg3, modifier = Modifier.testTag("swarm-plan-blocked"))
        }
        if (busy) Text("처리 중…", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
        if (plan.isProposed) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                PrimaryActionButton(
                    label = "승인",
                    onClick = { onApprove(plan.hasWorkflow) },
                    modifier = Modifier.weight(1f).testTag("swarm-plan-approve"),
                    enabled = canDecide && !plan.hasMissingTask,
                )
                SecondaryActionButton(
                    label = "거절",
                    onClick = { overlay = PlanOverlay.REJECT },
                    modifier = Modifier.weight(1f).testTag("swarm-plan-reject"),
                    enabled = canDecide,
                )
            }
            TextButton(
                onClick = { overlay = PlanOverlay.REVISE },
                enabled = canDecide,
                modifier = Modifier.testTag("swarm-plan-revise"),
            ) { Text("수정") }
        }
    }
    if (!plan.isProposed) return
    when (overlay) {
        PlanOverlay.NONE -> Unit
        PlanOverlay.REJECT -> AlertDialog(
            onDismissRequest = { overlay = PlanOverlay.NONE },
            title = { Text("이 계획을 거절할까요?") },
            text = { Text("작업을 시작하지 않고 계획을 닫습니다.") },
            confirmButton = {
                TextButton(
                    onClick = {
                        overlay = PlanOverlay.NONE
                        onReject()
                    },
                    enabled = canDecide,
                    modifier = Modifier.testTag("swarm-plan-reject-confirm"),
                ) { Text("거절", color = tokens.failed) }
            },
            dismissButton = { TextButton(onClick = { overlay = PlanOverlay.NONE }) { Text("취소") } },
        )
        PlanOverlay.REVISE -> SwarmPlanReviseSheet(
            plan = plan,
            canSave = canDecide,
            onDismiss = { overlay = PlanOverlay.NONE },
            onSave = {
                overlay = PlanOverlay.NONE
                onRevise(it)
            },
        )
    }
}

@Composable
private fun SwarmPlanSliceBlock(
    slice: SwarmPlanSlice,
    proposed: Boolean,
    canDecide: Boolean,
    onRetry: (String) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val mono = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s3u)
            .testTag("swarm-slice-${slice.ref}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Text(slice.ref, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
        Text(
            listOf(
                slice.provider.ifBlank { "프로바이더 없음" },
                slice.model.ifBlank { "모델 없음" },
                slice.effort ?: "강도 지정 없음",
            ).joinToString(" · "),
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg2,
        )
        if (!proposed) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val (label, tone) = sliceBadge(slice.status)
                StatusPill(label, tone)
                if (slice.attemptCount > 1) {
                    Text("시도 #${slice.attemptCount}", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                }
            }
        }
        Text(slice.task ?: MISSING_TASK, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
        SwarmPlanWorkflowBlock(slice.ref, slice.workflow)
        Text("파일: ${slice.ownedPaths.joinToString(", ").ifBlank { "지정 없음" }}", style = mono, color = tokens.fg3)
        Text("검사 명령: ${slice.acceptanceCommand.ifBlank { "없음" }}", style = mono, color = tokens.fg3)
        if (proposed) return@Column
        if (slice.status == "unknown") {
            Text(
                if (slice.retryable) {
                    "보드에서 실행 기록이 확인되지 않았습니다. 필요하면 직접 다시 시도하세요."
                } else {
                    "보드에서 미확인 요청이 대기 중이어서 다시 시도가 잠겨 있습니다."
                },
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        if (slice.canRetry) {
            SecondaryActionButton(
                label = "다시 시도",
                onClick = { onRetry(slice.ref) },
                modifier = Modifier.fillMaxWidth().testTag("swarm-retry-${slice.ref}"),
                enabled = canDecide,
            )
        }
    }
}

@Composable
private fun SwarmPlanWorkflowBlock(sliceRef: String, workflow: SwarmPlanWorkflow?) {
    val tokens = AgentFlowTokens.colors
    if (workflow == null) {
        Text("작업 흐름 없음", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
        return
    }
    val ending = when (workflow.disposition) {
        "report" -> "보고서로 끝남"
        "pr" -> "PR로 끝남"
        null, "" -> "끝나는 방식 없음"
        else -> workflow.disposition
    }
    Column(Modifier.testTag("swarm-workflow-$sliceRef")) {
        Text(
            "작업 흐름: ${workflow.label.ifBlank { "이름 없음" }} · $ending",
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg2,
        )
        Text(
            "${workflow.selector.ifBlank { "파일 이름 없음" }} · ${workflow.sha256.take(12).ifBlank { "sha256 없음" }}",
            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg3,
        )
    }
}

private val SliceEditsSaver = listSaver<List<SwarmPlanSliceEdit>, Any>(
    save = { edits -> edits.flatMap { listOf(it.ref, it.task, it.provider, it.model, it.effort, it.removeWorkflow) } },
    restore = { saved ->
        saved.chunked(6).map {
            SwarmPlanSliceEdit(it[0] as String, it[1] as String, it[2] as String, it[3] as String, it[4] as String, it[5] as Boolean)
        }
    },
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SwarmPlanReviseSheet(
    plan: SwarmPlan,
    canSave: Boolean,
    onDismiss: () -> Unit,
    onSave: (List<SwarmPlanSliceEdit>) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var edits by rememberSaveable(plan.batchId, plan.planSha, stateSaver = SliceEditsSaver) {
        mutableStateOf(plan.slices.map(SwarmPlanSliceEdit::of))
    }
    val complete = edits.all { it.isComplete }
    val changed = edits.zip(plan.slices).any { (edit, slice) -> edit.changes(slice) }
    AgentFlowModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u)
                .testTag("swarm-plan-revise-sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Text("계획 수정", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            edits.forEachIndexed { index, edit ->
                val update = { next: SwarmPlanSliceEdit ->
                    edits = edits.mapIndexed { position, current -> if (position == index) next else current }
                }
                Text(edit.ref, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                OutlinedTextField(
                    value = edit.task,
                    onValueChange = { update(edit.copy(task = it)) },
                    label = { Text("작업 지시") },
                    minLines = 2,
                    maxLines = 6,
                    modifier = Modifier.fillMaxWidth().testTag("swarm-edit-task-${edit.ref}"),
                )
                OutlinedTextField(
                    value = edit.provider,
                    onValueChange = { update(edit.copy(provider = it)) },
                    label = { Text("프로바이더") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth().testTag("swarm-edit-provider-${edit.ref}"),
                )
                OutlinedTextField(
                    value = edit.model,
                    onValueChange = { update(edit.copy(model = it)) },
                    label = { Text("모델") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth().testTag("swarm-edit-model-${edit.ref}"),
                )
                OutlinedTextField(
                    value = edit.effort,
                    onValueChange = { update(edit.copy(effort = it)) },
                    label = { Text("강도 (비우면 지정 없음)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth().testTag("swarm-edit-effort-${edit.ref}"),
                )
                plan.slices.getOrNull(index)?.workflow?.let { workflow ->
                    Text(
                        if (edit.removeWorkflow) "작업 흐름: 뺌" else "작업 흐름: ${workflow.label.ifBlank { "이름 없음" }}",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg2,
                    )
                    TextButton(
                        onClick = { update(edit.copy(removeWorkflow = !edit.removeWorkflow)) },
                        modifier = Modifier.testTag("swarm-edit-workflow-${edit.ref}"),
                    ) { Text(if (edit.removeWorkflow) "작업 흐름 다시 넣기" else "작업 흐름 빼기") }
                }
            }
            if (!complete) {
                Text(
                    "작업 지시, 프로바이더, 모델을 모두 채워야 저장할 수 있습니다.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
            PrimaryActionButton(
                label = "저장",
                onClick = { onSave(edits) },
                modifier = Modifier.fillMaxWidth().testTag("swarm-plan-revise-save"),
                enabled = canSave && complete && changed,
            )
            SecondaryActionButton("취소", onDismiss, Modifier.fillMaxWidth())
        }
    }
}

private fun planTitle(state: String) = when (state) {
    "active" -> "배정된 워커"
    "partial_failure" -> "워커 배치 부분 실패"
    "conflict" -> "워커 배치 범위 충돌"
    else -> "워커 계획 검토"
}

private fun planBadge(state: String) = when (state) {
    "active" -> "실행 중" to StatusTone.RUNNING
    "partial_failure" -> "부분 실패" to StatusTone.FAILED
    "conflict" -> "범위 충돌" to StatusTone.REFUSAL
    else -> "검토 대기" to StatusTone.NEEDS
}

private fun sliceBadge(status: String) = when (status) {
    "proposed" -> "제안됨" to StatusTone.IDLE
    "running" -> "실행 중" to StatusTone.RUNNING
    "done" -> "완료" to StatusTone.DONE
    "merged" -> "머지됨" to StatusTone.MERGED
    "failed" -> "실패" to StatusTone.FAILED
    "withdrawn" -> "미실행" to StatusTone.FAILED
    "cancelled" -> "취소됨" to StatusTone.IDLE
    "unknown" -> "미상" to StatusTone.NEEDS
    else -> status.ifBlank { "상태 없음" } to StatusTone.IDLE
}
