package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import com.agentflow.mobile.core.designsystem.components.ChoiceStrip
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.CodingFlow
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.util.UUID
import kotlinx.coroutines.launch

private enum class FlowStep { VIEW, START, EDIT }

private val flowSlug = Regex("[a-z0-9][a-z0-9-]{0,63}")
private val flowIdLine = Regex("(?m)^id\\s*:.*$")

private fun withFlowId(yaml: String, id: String): String =
    if (flowIdLine.containsMatchIn(yaml)) flowIdLine.replaceFirst(yaml, "id: $id") else "id: $id\n$yaml"

@Composable
internal fun CodingFlowSection(host: HostProfile, workspace: WorkspaceViewModel, projects: List<RegisteredProject>) {
    val writable = MobileScope.isMobileOwner(host.scope)
    var projectId by remember(host.id) { mutableStateOf(projects.firstOrNull()?.projectId) }
    val project = projects.firstOrNull { it.projectId == projectId } ?: projects.firstOrNull()
    var reload by remember { mutableIntStateOf(0) }
    var selected by remember(project?.projectId) { mutableStateOf<CodingFlow?>(null) }
    var notice by remember(project?.projectId) { mutableStateOf<String?>(null) }

    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
        if (project == null) {
            Text("등록된 프로젝트가 없습니다. 프로젝트를 추가하면 작업 흐름을 고를 수 있어요.")
            return@Column
        }
        if (projects.size > 1) {
            ChoiceStrip(projects, project, { it.name }, { projectId = it.projectId })
        }
        if (!writable) {
            NoticeBox("읽기 전용 연결", "이 연결에서는 작업 흐름을 시작하거나 편집할 수 없어요.")
        }
        notice?.let { Text(it, modifier = Modifier.testTag("coding_flow_notice")) }
        key(host.id, project.projectId, reload) {
            var result by remember { mutableStateOf<Result<List<CodingFlow>>?>(null) }
            LaunchedEffect(Unit) { result = workspace.codingFlows(host, project.projectId) }
            val response = result
            when {
                response == null -> Text("불러오는 중")
                response.isFailure -> SettingsRow(
                    response.exceptionOrNull()?.message ?: "작업 흐름을 불러오지 못했습니다",
                    subtitle = "다시 시도",
                    onClick = { reload++ },
                )
                response.getOrThrow().isEmpty() -> Text("작업 흐름이 없습니다.")
                else -> response.getOrThrow().forEach { flow ->
                    SettingsRow(
                        flow.label,
                        subtitle = listOf(
                            if (flow.readOnly) "기본 흐름" else "내 흐름",
                            flow.summary,
                            when {
                                !flow.valid -> "오류가 있어 시작할 수 없어요"
                                !flow.selectable -> flow.blockedReason.ifBlank { "지금은 시작할 수 없어요" }
                                else -> ""
                            },
                        ).filter { it.isNotBlank() }.joinToString("\n"),
                        onClick = { selected = flow },
                    )
                }
            }
        }
    }
    val flow = selected
    if (flow != null && project != null) {
        CodingFlowSheet(
            host = host,
            workspace = workspace,
            projectId = project.projectId,
            flow = flow,
            writable = writable,
            close = { selected = null },
            done = { message ->
                selected = null
                notice = message
                reload++
            },
        )
    }
}

@Composable
private fun CodingFlowSheet(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    projectId: String,
    flow: CodingFlow,
    writable: Boolean,
    close: () -> Unit,
    done: (String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    var step by remember(flow.id) { mutableStateOf(FlowStep.VIEW) }
    var title by remember(flow.id) { mutableStateOf("") }
    var task by remember(flow.id) { mutableStateOf("") }
    var yaml by remember(flow.id) { mutableStateOf(if (flow.readOnly && flow.cloneYaml.isNotBlank()) flow.cloneYaml else flow.yaml) }
    var copyId by remember(flow.id) { mutableStateOf("${flow.id}-copy") }
    val requestId = remember(flow.id, title, task) { UUID.randomUUID().toString() }
    var busy by remember { mutableStateOf(false) }
    var error by remember(flow.id, step) { mutableStateOf<String?>(null) }

    fun submit() {
        busy = true
        error = null
        scope.launch {
            val result = if (step == FlowStep.START) {
                workspace.startCodingFlow(host, projectId, title.trim(), task.trim(), flow.selector, requestId)
            } else if (flow.readOnly) {
                workspace.saveCodingFlow(host, projectId, copyId.trim(), withFlowId(yaml, copyId.trim()), null)
            } else {
                workspace.saveCodingFlow(host, projectId, flow.id, yaml, flow.sha256.ifEmpty { null })
            }
            busy = false
            result.fold(
                { done(if (step == FlowStep.START) "작업을 시작했어요. 실행 기록에서 확인하세요." else "작업 흐름을 저장했어요.") },
                { error = it.message ?: "요청을 처리하지 못했습니다." },
            )
        }
    }

    val ready = when (step) {
        FlowStep.VIEW -> writable && flow.valid && flow.selectable
        FlowStep.START -> title.isNotBlank() && task.isNotBlank()
        FlowStep.EDIT -> yaml.isNotBlank() && (!flow.readOnly || flowSlug.matches(copyId.trim()))
    }
    NaraSheet(
        title = flow.label,
        sheetId = "coding-flow",
        onDismiss = close,
        primaryLabel = when {
            !writable -> null
            busy -> "보내는 중…"
            step == FlowStep.VIEW -> "이 흐름으로 시작"
            step == FlowStep.START -> "작업 시작"
            else -> "저장"
        },
        primaryEnabled = ready && !busy,
        onPrimary = { if (step == FlowStep.VIEW) step = FlowStep.START else submit() },
        modifier = Modifier.imePadding(),
    ) {
        Column(
            modifier = Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            error?.let { NoticeBox("처리하지 못했어요", it, modifier = Modifier.testTag("coding_flow_error")) }
            when (step) {
                FlowStep.VIEW -> {
                    if (!flow.selectable && flow.blockedReason.isNotBlank()) {
                        NoticeBox("이 흐름은 시작할 수 없어요", flow.blockedReason, modifier = Modifier.testTag("coding_flow_blocked"))
                    }
                    if (flow.summary.isNotBlank()) Text(flow.summary)
                    if (flow.yaml.isNotBlank()) {
                        SelectionContainer {
                            Text(flow.yaml, style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace))
                        }
                    }
                    if (writable && flow.yaml.isNotBlank() && (!flow.readOnly || flow.cloneable)) {
                        SecondaryActionButton(
                            if (flow.readOnly) "복제해서 편집" else "흐름 편집",
                            { step = FlowStep.EDIT },
                            Modifier.fillMaxWidth().testTag("coding_flow_edit"),
                        )
                    }
                }
                FlowStep.START -> {
                    OutlinedTextField(title, { title = it }, Modifier.fillMaxWidth().testTag("coding_flow_title"), singleLine = true, label = { Text("작업 제목") })
                    OutlinedTextField(task, { task = it }, Modifier.fillMaxWidth().testTag("coding_flow_task"), label = { Text("할 일") })
                    TextButton({ step = FlowStep.VIEW }) { Text("뒤로") }
                }
                FlowStep.EDIT -> {
                    if (flow.readOnly) {
                        OutlinedTextField(copyId, { copyId = it }, Modifier.fillMaxWidth().testTag("coding_flow_copy_id"), singleLine = true, label = { Text("새 흐름 ID (영문 소문자·숫자·-)") })
                    }
                    OutlinedTextField(
                        yaml,
                        { yaml = it },
                        Modifier.fillMaxWidth().testTag("coding_flow_yaml"),
                        textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        label = { Text("YAML") },
                    )
                    TextButton({ step = FlowStep.VIEW }) { Text("뒤로") }
                }
            }
        }
    }
}
