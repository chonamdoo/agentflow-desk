package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.AgentFlowSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.domain.repository.EmptyProjectOutcome
import com.agentflow.mobile.viewmodel.EmptyProjectUiState
import com.agentflow.mobile.viewmodel.EmptyProjectViewModel

internal enum class AddProjectMethod(val label: String) { FOLDER("컴퓨터의 폴더"), BLANK("빈 프로젝트") }

internal fun addProjectBlockedReason(online: Boolean, writable: Boolean): String? = when {
    !online -> "컴퓨터에 연결하지 못했어요. 연결을 확인한 뒤 다시 시도해 주세요."
    !writable -> "이 휴대폰은 보기 전용으로 연결돼 있어요. 컴퓨터에서 권한을 바꿔 다시 연결해 주세요."
    else -> null
}

@Composable
internal fun AddProjectBlockedReason(reason: String?) {
    if (reason != null) {
        Text(reason, Modifier.testTag("add-project-blocked"), style = MaterialTheme.typography.bodySmall)
    }
}

@Composable
internal fun EmptyProjectCreated(model: EmptyProjectViewModel?, open: (String) -> Unit) {
    val id = model?.state?.createdId
    val latestOpen by rememberUpdatedState(open)
    LaunchedEffect(id) {
        if (model != null && id != null) {
            model.close()
            latestOpen(id)
        }
    }
}

@Composable
internal fun AddProjectMethods(method: AddProjectMethod, enabled: Boolean, blockedReason: String?, choose: (AddProjectMethod) -> Unit) {
    AgentFlowSegmentedTabs(AddProjectMethod.entries, method, { it.label }, { if (enabled) choose(it) })
    AddProjectBlockedReason(blockedReason)
}

@Composable
internal fun EmptyProjectFields(state: EmptyProjectUiState, onEdit: (String) -> Unit, onCheckList: (String) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
        OutlinedTextField(
            value = state.name,
            onValueChange = onEdit,
            modifier = Modifier.fillMaxWidth().testTag("empty-project-name"),
            enabled = !state.busy,
            singleLine = true,
            label = { Text("프로젝트 이름") },
            placeholder = { Text("예: 봄 모집 캠페인") },
        )
        Text("글, 디자인, 광고처럼 코드가 없는 일도 이 프로젝트에서 해요.", style = MaterialTheme.typography.bodySmall)
        Text("추가해도 작업은 시작되지 않아요. 첫 메시지를 보내면 시작해요.", style = MaterialTheme.typography.bodySmall)
        val announced = Modifier.semantics { liveRegion = LiveRegionMode.Polite }
        when (val problem = state.problem) {
            is EmptyProjectOutcome.Refused ->
                NoticeBox("프로젝트를 만들지 못했어요", problem.reason, announced.testTag("empty-project-refused"), NoticeTone.DANGER)
            is EmptyProjectOutcome.Unconfirmed -> {
                NoticeBox(
                    "만들어졌는지 확인하지 못했어요",
                    listOfNotNull(problem.detail, "이미 만들어졌을 수 있어요. 다시 만들기 전에 프로젝트 목록을 확인해 주세요.").joinToString("\n"),
                    announced.testTag("empty-project-unconfirmed"),
                    NoticeTone.WARN,
                )
                TextButton({ onCheckList(state.name.trim()) }, Modifier.testTag("empty-project-check-list")) { Text("목록 새로 읽기") }
            }
            null -> Unit
        }
    }
}

@Composable
internal fun EmptyProjectSubmit(state: EmptyProjectUiState, writable: Boolean, onCreate: () -> Unit) {
    TextButton(onCreate, Modifier.testTag("empty-project-create"), enabled = writable && state.canCreate) {
        Text(if (state.busy) "만드는 중…" else "만들기")
    }
}
