package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionHtmlArtifacts
import com.agentflow.mobile.viewmodel.SessionHtmlPreviewState

@Composable
internal fun SessionHtmlArtifactCards(
    sessionId: String,
    threadId: String?,
    itemId: String,
    artifacts: List<SessionArtifactSummary>,
    previewsByArtifactId: Map<String, SessionHtmlPreviewState>,
    scopeKey: String,
    modifier: Modifier = Modifier,
) {
    if (sessionId.isBlank() || itemId.isBlank() || artifacts.isEmpty()) return
    val valid = artifacts.filter { artifact ->
        artifact.itemId == itemId &&
            SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(
                artifact = artifact,
                sessionId = sessionId,
                threadId = threadId,
                requireThreadId = true,
            )
    }
    if (valid.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(top = AgentFlowSpacing.s2u)
            .testTag("session-html-artifacts"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        valid.forEach { artifact ->
            val cardKey = "$scopeKey|$sessionId|${threadId.orEmpty()}|$itemId|${artifact.id}"
            key(cardKey) {
                when (val entry = previewsByArtifactId[artifact.id]) {
                    is SessionHtmlPreviewState.Loaded -> {
                        val preview = entry.preview
                        if (preview.artifactId == artifact.id &&
                            preview.sessionId == sessionId &&
                            preview.itemId == itemId
                        ) {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("session-html-artifact"),
                            ) {
                                HtmlResultCard(
                                    pageId = cardKey,
                                    title = preview.title,
                                    rawSource = preview.rawSource,
                                    htmlPreview = preview.htmlPreview,
                                )
                            }
                        } else {
                            NoticeBox(
                                title = "HTML 결과",
                                body = "HTML 결과를 불러오지 못했어요.",
                                tone = NoticeTone.WARN,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("session-html-artifact-error"),
                            )
                        }
                    }
                    is SessionHtmlPreviewState.Error -> {
                        NoticeBox(
                            title = "HTML 결과",
                            body = entry.message,
                            tone = NoticeTone.WARN,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("session-html-artifact-error"),
                        )
                    }
                    SessionHtmlPreviewState.Loading -> {
                        Text(
                            text = "HTML 결과를 확인하고 있어요…",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                            modifier = Modifier
                                .fillMaxWidth()
                                .semantics { liveRegion = LiveRegionMode.Polite }
                                .testTag("session-html-artifact-loading"),
                        )
                    }
                    null -> {
                        NoticeBox(
                            title = "HTML 결과",
                            body = "HTML 결과를 불러오지 못했어요.",
                            tone = NoticeTone.WARN,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("session-html-artifact-error"),
                        )
                    }
                }
            }
        }
    }
}
