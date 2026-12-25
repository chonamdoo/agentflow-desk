package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.ProjectBot
import com.agentflow.mobile.domain.repository.ProjectGithubCount
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.viewmodel.ProjectOverviewViewModel
import java.time.OffsetDateTime
import kotlinx.coroutines.launch

internal class ProjectOverviewFigures(
    val issues: Result<ProjectGithubCount>?,
    val pulls: Result<ProjectGithubCount>?,
    val bots: Result<List<ProjectBot>>?,
    val reload: () -> Unit,
)

@Composable
internal fun rememberProjectOverview(
    viewModel: ProjectOverviewViewModel?,
    host: HostProfile,
    project: RegisteredProject?,
): ProjectOverviewFigures {
    val projectId = project?.projectId
    var attempt by remember(host, projectId) { mutableStateOf(0) }
    var issues by remember(host, projectId, attempt) { mutableStateOf<Result<ProjectGithubCount>?>(null) }
    var pulls by remember(host, projectId, attempt) { mutableStateOf<Result<ProjectGithubCount>?>(null) }
    var bots by remember(host, projectId, attempt) { mutableStateOf<Result<List<ProjectBot>>?>(null) }
    LaunchedEffect(viewModel, host, projectId, project?.githubConnected, attempt) {
        val repository = viewModel?.repository ?: return@LaunchedEffect
        if (project == null) return@LaunchedEffect
        launch { issues = repository.openIssues(host, project.projectId, project.githubConnected) }
        launch { pulls = repository.openPulls(host, project.projectId, project.githubConnected) }
        launch { bots = repository.bots(host, project.projectId) }
    }
    return ProjectOverviewFigures(issues, pulls, bots) { attempt++ }
}

@Composable
internal fun ProjectOverviewCounts(figures: ProjectOverviewFigures) {
    Column {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
            CountCard("열린 이슈", figures.issues, Modifier.weight(1f).testTag("overview-issues"))
            CountCard("열린 PR", figures.pulls, Modifier.weight(1f).testTag("overview-pulls"))
        }
        if (needsReload(figures.issues) || needsReload(figures.pulls)) {
            TextButton(figures.reload, Modifier.testTag("overview-reload")) { Text("다시 읽기") }
        }
    }
}

@Composable
internal fun ProjectBotRows(figures: ProjectOverviewFigures) {
    val result = figures.bots
    val bots = result?.getOrNull()
    Column {
        SettingsRow(
            "담당 봇 목록",
            modifier = Modifier.testTag("overview-bots"),
            subtitle = when {
                result == null -> "읽는 중"
                bots == null -> "읽지 못함 · ${result.exceptionOrNull()?.message.orEmpty()} · 눌러서 다시 읽기"
                else -> "담당 봇 ${bots.size}개"
            },
            onClick = figures.reload.takeIf { result?.isFailure == true },
        )
        bots?.forEach { bot ->
            SettingsRow(bot.name, subtitle = listOfNotNull(bot.role, botStateLabel(bot.state)).joinToString(" · "))
        }
    }
}

@Composable
private fun CountCard(label: String, result: Result<ProjectGithubCount>?, modifier: Modifier) {
    val (value, note) = countText(result)
    DsCard(modifier) {
        Text(label, style = MaterialTheme.typography.labelMedium)
        Text(value, style = MaterialTheme.typography.titleLarge)
        note?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
    }
}

private fun needsReload(result: Result<ProjectGithubCount>?): Boolean {
    if (result == null) return false
    val count = result.getOrNull()
    return count !is ProjectGithubCount.Counted || count.syncFailed
}

private fun countText(result: Result<ProjectGithubCount>?): Pair<String, String?> {
    if (result == null) return "읽는 중" to null
    return result.fold(
        onSuccess = { count ->
            when (count) {
                is ProjectGithubCount.NotConnected -> "GitHub 연결 없음" to notConnectedNote(count)
                ProjectGithubCount.NeverSynced -> "가져온 적 없음" to "연결된 컴퓨터가 아직 GitHub에서 가져오지 않았습니다."
                is ProjectGithubCount.SyncFailed -> "가져오지 못함" to count.reason
                is ProjectGithubCount.Counted -> countedText(count)
            }
        },
        onFailure = { "읽지 못함" to it.message },
    )
}

private fun notConnectedNote(count: ProjectGithubCount.NotConnected): String? {
    val previous = count.previous ?: return count.reason
    val (value, note) = countedText(previous)
    return listOfNotNull(count.reason, "연결 해제 전 예전 값: $value", note).joinToString(" · ")
}

private fun countedText(count: ProjectGithubCount.Counted): Pair<String, String?> {
    val value = when {
        !count.atLeast -> "${count.open}개"
        count.open == 0 -> "알 수 없음"
        else -> "${count.open}개 이상"
    }
    val note = listOfNotNull(
        "일부만 가져온 목록입니다.".takeIf { count.atLeast },
        "마지막 가져오기 실패".takeIf { count.syncFailed },
        count.syncedAt?.let(::fetchedAge),
    ).joinToString(" ").ifEmpty { null }
    return value to note
}

private fun fetchedAge(syncedAt: String): String? = runCatching {
    val fetched = OffsetDateTime.parse(syncedAt).toInstant().toEpochMilli()
    "${UiFormat.relativeAgo(System.currentTimeMillis(), fetched)} 확인"
}.getOrNull()

private fun botStateLabel(state: String): String? = when (state.lowercase()) {
    "active" -> "활성"
    "paused" -> "일시 정지"
    "estopped" -> "긴급 정지"
    else -> state.ifBlank { null }
}
