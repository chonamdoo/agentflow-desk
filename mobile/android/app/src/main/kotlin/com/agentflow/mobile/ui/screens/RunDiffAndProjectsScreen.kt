package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.RemoteAttachmentImage
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.DiffLineKind
import com.agentflow.mobile.core.model.ProjectSummary
import com.agentflow.mobile.core.model.SessionSummary

@Composable
fun RunDiffScreen(
    session: SessionSummary?,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = session?.title ?: "런 Diff · 증거",
                    style = MaterialTheme.typography.headlineSmall,
                    color = tokens.fg,
                    modifier = Modifier.weight(1f),
                )
                SecondaryActionButton(label = "뒤로", onClick = onBack)
            }
        }

        if (session == null) {
            item {
                Text("선택한 런 데이터를 찾을 수 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            }
            return@LazyColumn
        }

        item {
            AuthoritySummaryCard(
                headerTitle = "AgentFlow 검증 영수증 · 원장 기록",
                entries = buildList {
                    add(AuthorityEntry("session_id", session.sessionId))
                    add(AuthorityEntry("git_sha", session.gitSha))
                    session.sealedSha256?.let { add(AuthorityEntry("sealed_sha256", it)) }
                    if (session.verifiedScope.isNotEmpty()) {
                        add(AuthorityEntry("verified", session.verifiedScope.joinToString(", ")))
                    }
                    if (session.unverifiedScope.isNotEmpty()) {
                        add(AuthorityEntry("unverified", session.unverifiedScope.joinToString(", ")))
                    }
                },
                footer = { CardStateBadge(state = session.cardState) },
            )
        }

        if (session.botSummaryProse.isNotBlank()) {
            item {
                BotProseCard(text = session.botSummaryProse)
            }
        }

        items(session.attachmentUrls) { url ->
            RemoteAttachmentImage(
                url = url,
                contentDescription = session.title,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(180.dp),
            )
        }

        items(session.diffs, key = { it.path }) { diffFile ->
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(tokens.sunk)
                    .border(1.dp, tokens.line, RoundedCornerShape(12.dp)),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.s1)
                        .padding(horizontal = 12.dp, vertical = 9.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = diffFile.path,
                        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg,
                        modifier = Modifier.weight(1f),
                    )
                    Text(
                        text = "+${diffFile.additions} -${diffFile.deletions}",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
                diffFile.lines.forEach { line ->
                    val rowBg = when (line.kind) {
                        DiffLineKind.ADD -> tokens.diffAdd.copy(alpha = 0.14f)
                        DiffLineKind.DELETE -> tokens.diffDel.copy(alpha = 0.14f)
                        DiffLineKind.CONTEXT -> tokens.sunk
                    }
                    val textColor = when (line.kind) {
                        DiffLineKind.ADD -> tokens.diffAdd
                        DiffLineKind.DELETE -> tokens.diffDel
                        DiffLineKind.CONTEXT -> tokens.fg2
                    }
                    val sign = when (line.kind) {
                        DiffLineKind.ADD -> "+"
                        DiffLineKind.DELETE -> "-"
                        DiffLineKind.CONTEXT -> " "
                    }
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(rowBg)
                            .padding(horizontal = 10.dp, vertical = 3.dp),
                    ) {
                        Text(
                            text = "${line.lineNumber?.toString()?.padStart(3) ?: "   "} $sign ${line.content}",
                            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                            color = textColor,
                        )
                        line.reviewNote?.let { note ->
                            Text(
                                text = note,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg2,
                                modifier = Modifier
                                    .padding(top = 4.dp, bottom = 4.dp)
                                    .background(tokens.s2, RoundedCornerShape(8.dp))
                                    .padding(8.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun ProjectsScreen(
    projects: List<ProjectSummary>,
    onOpenRunDiff: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text("프로젝트 & 이슈", style = MaterialTheme.typography.headlineSmall, color = tokens.fg)
                Text(
                    "위임 카드는 읽기 전용 링크만 제공하며 봇 카드에서 직접 병합하지 않습니다",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }

        items(projects, key = { it.projectId }) { project ->
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1, RoundedCornerShape(16.dp))
                    .border(1.dp, tokens.line, RoundedCornerShape(16.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column {
                        Text(project.name, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        Text(
                            "${project.branch} · ${project.path}",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg3,
                        )
                    }
                    CardStateBadge(state = project.cardState)
                }

                project.issues.forEach { issue ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .background(tokens.s2)
                            .border(1.dp, tokens.line, RoundedCornerShape(10.dp))
                            .clickable(enabled = issue.runId != null) {
                                issue.runId?.let(onOpenRunDiff)
                            }
                            .padding(10.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                "${issue.issueId} · ${issue.title}",
                                style = MaterialTheme.typography.labelLarge,
                                color = tokens.fg,
                            )
                            issue.delegatedBotName?.let { botName ->
                                Text(
                                    "위임: $botName (읽기 전용 링크)",
                                    style = MaterialTheme.typography.labelMedium,
                                    color = tokens.fg3,
                                )
                            }
                        }
                        CardStateBadge(state = issue.cardState)
                    }
                }
            }
        }
    }
}
