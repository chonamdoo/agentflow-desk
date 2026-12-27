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
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.repository.DeliveryAction
import com.agentflow.mobile.domain.repository.ProjectPullRequest
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.launch

@Composable
internal fun GitDeliverySection(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    projectId: String,
    sessionId: String,
    status: ProjectRecord.Git,
    notice: String?,
    onNotice: (String?) -> Unit,
    reload: () -> Unit,
) {
    val writable = MobileScope.isMobileOwner(host.scope)
    val scope = rememberCoroutineScope()
    var message by remember(sessionId) { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var confirmMerge by remember(sessionId) { mutableStateOf<String?>(null) }
    var prReload by remember { mutableIntStateOf(0) }

    fun run(action: DeliveryAction, success: String) {
        busy = true
        onNotice(null)
        scope.launch {
            val result = workspace.deliver(host, action)
            busy = false
            confirmMerge = null
            onNotice(result.fold({ success }, { it.message ?: "요청을 처리하지 못했습니다." }))
            if (result.isSuccess) {
                if (action is DeliveryAction.Commit) message = ""
                prReload++
                reload()
            }
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        if (!writable) {
            NoticeBox("읽기 전용 연결", "이 연결에서는 커밋·푸시·병합을 할 수 없어요.")
        } else {
            if (status.files.isNotEmpty()) {
                OutlinedTextField(
                    message,
                    { message = it },
                    Modifier.fillMaxWidth().testTag("git_commit_message"),
                    enabled = !busy,
                    label = { Text("커밋 메시지") },
                )
                SecondaryActionButton(
                    "모든 변경 커밋",
                    { run(DeliveryAction.Commit(sessionId, message.trim()), "커밋했어요.") },
                    Modifier.fillMaxWidth().testTag("git_commit"),
                    enabled = !busy && message.isNotBlank(),
                )
            }
            SecondaryActionButton(
                "푸시",
                { run(DeliveryAction.Push(sessionId), "푸시했어요.") },
                Modifier.fillMaxWidth().testTag("git_push"),
                enabled = !busy,
            )
        }
        notice?.let { Text(it, modifier = Modifier.testTag("git_notice")) }

        Text("열린 PR", style = MaterialTheme.typography.titleMedium)
        if (writable) {
            SecondaryActionButton(
                "GitHub에서 PR 새로 고침",
                { run(DeliveryAction.SyncPullRequests(projectId), "PR 목록을 새로 고쳤어요.") },
                Modifier.fillMaxWidth().testTag("git_pr_sync"),
                enabled = !busy,
            )
        }
        key(host.id, projectId, prReload) {
            var result by remember { mutableStateOf<Result<List<ProjectPullRequest>>?>(null) }
            var opened by remember { mutableStateOf<String?>(null) }
            LaunchedEffect(Unit) { result = workspace.pullRequests(host, projectId) }
            val response = result
            when {
                response == null -> Text("불러오는 중")
                response.isFailure -> Text(response.exceptionOrNull()?.message ?: "PR 목록을 불러오지 못했습니다.")
                response.getOrThrow().isEmpty() -> Text("열린 PR이 없습니다.")
                else -> response.getOrThrow().forEach { pr ->
                    DsCard(modifier = Modifier.testTag("git_pr_${pr.number}"), contentPadding = 12) {
                        Text("#${pr.number} ${pr.title}", style = MaterialTheme.typography.bodyMedium)
                        Text(
                            "${pr.headBranch} → ${pr.baseBranch}",
                            style = MaterialTheme.typography.labelMedium,
                            color = AgentFlowTokens.colors.fg3,
                        )
                        TextButton({ opened = if (opened == pr.id) null else pr.id }) {
                            Text(if (opened == pr.id) "닫기" else "보기", color = AgentFlowTokens.colors.fg)
                        }
                        if (opened == pr.id) {
                            PullRequestDetail(host, workspace, projectId, pr.id) { detail ->
                                if (writable) {
                                    val target = listOf(detail.id, detail.baseBranch, detail.headSha).joinToString("\n")
                                    val confirming = confirmMerge == target
                                    SecondaryActionButton(
                                        if (confirming) "한 번 더 눌러 ${detail.baseBranch}에 병합" else "스쿼시 병합",
                                        {
                                            if (confirming) {
                                                run(DeliveryAction.Merge(projectId, detail.id, detail.headSha), "병합했어요.")
                                            } else {
                                                confirmMerge = target
                                            }
                                        },
                                        Modifier.fillMaxWidth().testTag("git_merge"),
                                        enabled = !busy && detail.headSha.isNotEmpty(),
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PullRequestDetail(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    projectId: String,
    id: String,
    actions: @Composable (ProjectPullRequest) -> Unit,
) {
    var result by remember(id) { mutableStateOf<Result<ProjectPullRequest>?>(null) }
    LaunchedEffect(id) { result = workspace.pullRequest(host, projectId, id) }
    val response = result
    when {
        response == null -> Text("불러오는 중")
        response.isFailure -> Text(response.exceptionOrNull()?.message ?: "PR 정보를 불러오지 못했습니다.")
        else -> {
            val detail = response.getOrThrow()
            Text(
                listOf(
                    "상태 ${detail.state.ifBlank { "미확인" }}",
                    "검사 ${detail.checks.ifBlank { "미확인" }}",
                    "병합 가능 여부 ${detail.mergeable.ifBlank { "미확인" }}",
                ).joinToString("\n"),
                style = MaterialTheme.typography.labelMedium,
            )
            actions(detail)
        }
    }
}
