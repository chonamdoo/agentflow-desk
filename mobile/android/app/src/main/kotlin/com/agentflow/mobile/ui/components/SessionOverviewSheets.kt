package com.agentflow.mobile.ui.components

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraFlow
import com.agentflow.mobile.core.designsystem.components.nara.NaraFlowStep
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraOut
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionFlowStep
import com.agentflow.mobile.core.model.SessionFlowStepState
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionOverviewFormatter

internal fun SessionFlowStepState.toNaraLoadState(): NaraLoadState = when (this) {
    SessionFlowStepState.PENDING -> NaraLoadState.READY
    SessionFlowStepState.RUNNING -> NaraLoadState.RUNNING
    SessionFlowStepState.WAITING -> NaraLoadState.WAITING
    SessionFlowStepState.FAILED -> NaraLoadState.FAILED
    SessionFlowStepState.DONE -> NaraLoadState.DONE
}

internal fun List<SessionFlowStep>.toNaraFlowSteps(): List<NaraFlowStep> = map {
    NaraFlowStep(
        title = it.title,
        owner = it.owner,
        state = it.state.toNaraLoadState(),
    )
}

@Composable
fun OverviewHostSwitcherSheet(
    profiles: List<HostProfile>,
    activeHostId: String?,
    onSwitchHost: (String) -> Unit,
    onManageConnections: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    isBusy: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    var pendingHostId by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(isBusy, activeHostId, pendingHostId) {
        if (pendingHostId != null && !isBusy && activeHostId == pendingHostId) {
            pendingHostId = null
            onDismiss()
        }
    }
    NaraSheet(
        title = "실행 컴퓨터 전환",
        sheetId = "overview-host-switcher-sheet",
        onDismiss = { if (!isBusy) onDismiss() },
        modifier = modifier,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(bottom = AgentFlowSpacing.s2u)
                .testTag("overview-host-switcher-sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            profiles.forEach { profile ->
                val isCurrent = profile.id == activeHostId
                NaraRow(
                    title = executionHostLabel(profile),
                    subtitle = profile.baseUrl,
                    selected = isCurrent,
                    trailing = if (isBusy && !isCurrent) "전환 중" else if (isCurrent) "선택됨" else null,
                    leading = {
                        Icon(
                            imageVector = DsIcons.Device,
                            contentDescription = null,
                            tint = if (isCurrent) tokens.fg else tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    },
                    onClick = if (isBusy) {
                        null
                    } else {
                        {
                            if (isCurrent) {
                                onDismiss()
                            } else {
                                pendingHostId = profile.id
                                onSwitchHost(profile.id)
                            }
                        }
                    },
                    modifier = Modifier.testTag("overview-host-option-${profile.id}"),
                )
            }
            NaraRow(
                title = "연결 관리 · 새 컴퓨터 연결",
                leading = {
                    Icon(
                        imageVector = DsIcons.Plus,
                        contentDescription = null,
                        tint = tokens.fg2,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                },
                onClick = if (isBusy) {
                    null
                } else {
                    {
                        onDismiss()
                        onManageConnections()
                    }
                },
                modifier = Modifier.testTag("overview-host-manage"),
            )
        }
    }
}

@Composable
fun SessionFlowSheet(
    steps: List<SessionFlowStep>,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    NaraSheet(
        title = "진행 흐름",
        sheetId = "overview-flow-sheet",
        onDismiss = onDismiss,
        modifier = modifier,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(bottom = AgentFlowSpacing.s2u)
                .testTag("overview-flow-sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            if (steps.size < 2) {
                NaraRow(
                    title = "진행 흐름 정보가 아직 없어요.",
                    state = NaraLoadState.EMPTY,
                    modifier = Modifier.testTag("overview-flow-empty"),
                )
            } else {
                NaraFlow(steps = steps.toNaraFlowSteps())
            }
        }
    }
}

@Composable
fun SessionArtifactsSheet(
    artifacts: List<SessionArtifactSummary>,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    onOpenArtifact: ((SessionArtifactSummary) -> Unit)? = null,
    preview: SessionArtifactPreview? = null,
    previewLoading: Boolean = false,
    previewError: String? = null,
    onClosePreview: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var blockedArtifact by remember(artifacts) { mutableStateOf<SessionArtifactSummary?>(null) }
    NaraSheet(
        title = "결과",
        sheetId = "overview-artifacts-sheet",
        onDismiss = onDismiss,
        modifier = modifier,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(bottom = AgentFlowSpacing.s2u)
                .testTag("overview-artifacts-sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            blockedArtifact?.let { target ->
                val metaSummary = listOfNotNull(
                    target.kind.takeIf { it.isNotBlank() },
                    target.mediaType.takeIf { it.isNotBlank() },
                    SessionOverviewFormatter.formatArtifactSize(target.sizeBytes),
                    target.createdAt.takeIf { it.isNotBlank() },
                ).joinToString(" · ")
                NaraNote(
                    title = "실행 파일은 바로 열 수 없어요",
                    reason = "${target.name} 파일은 보안상 휴대폰에서 바로 실행하지 않아요.\n$metaSummary",
                    isError = false,
                    modifier = Modifier.testTag("overview-artifact-exec-note"),
                )
            }
            if (preview != null) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(AgentFlowRadius.md))
                        .background(tokens.s1)
                        .padding(AgentFlowSpacing.s3u)
                        .testTag("overview-artifact-preview"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    NaraRow(
                        title = preview.name,
                        subtitle = preview.mediaType.ifBlank { null },
                        trailing = if (onClosePreview != null) "닫기" else null,
                        onClick = onClosePreview,
                    )
                    val imageBytes = preview.imageBytes
                    when {
                        previewLoading -> Text(
                            text = "미리보기를 불러오는 중…",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                        previewError != null -> NaraNote(
                            title = "미리보기를 불러오지 못했어요",
                            reason = previewError,
                            isError = true,
                        )
                        preview.unsupportedReason != null -> NaraNote(
                            title = "미리보기를 지원하지 않아요",
                            reason = preview.unsupportedReason,
                            isError = false,
                        )
                        imageBytes != null -> {
                            val decodeState by produceState<Pair<Boolean, ImageBitmap?>>(
                                initialValue = false to null,
                                key1 = preview.artifactId,
                                key2 = imageBytes,
                            ) {
                                val decoded = withContext(Dispatchers.Default) {
                                    decodeSampledImageBitmap(imageBytes, MAX_PREVIEW_IMAGE_DIMENSION_PX)
                                }
                                value = true to decoded
                            }
                            val (decodedReady, bitmap) = decodeState
                            when {
                                !decodedReady -> Text(
                                    text = "이미지를 불러오는 중…",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = tokens.fg3,
                                )
                                bitmap != null -> Image(
                                    bitmap = bitmap,
                                    contentDescription = preview.name,
                                    contentScale = ContentScale.Fit,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(max = 320.dp)
                                        .clip(RoundedCornerShape(AgentFlowRadius.sm)),
                                )
                                else -> Text(
                                    text = "이미지를 표시할 수 없어요.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = tokens.fg3,
                                )
                            }
                        }
                        preview.textContent != null -> {
                            Text(
                                text = preview.textContent.orEmpty(),
                                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                color = tokens.fg,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            if (preview.truncated) {
                                Text(
                                    text = "앞부분만 미리 보여주고 있어요.",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = tokens.fg3,
                                )
                            }
                        }
                    }
                }
            }
            if (artifacts.isEmpty()) {
                NaraRow(
                    title = "아직 만들어진 결과가 없어요.",
                    state = NaraLoadState.EMPTY,
                )
            } else {
                artifacts.forEach { artifact ->
                    val isExec = SessionOverviewFormatter.isExecutableArtifact(
                        name = artifact.name,
                        mediaType = artifact.mediaType,
                        kind = artifact.kind,
                        serverFlag = artifact.isExecutable,
                    )
                    NaraOut(
                        name = artifact.name,
                        creator = SessionOverviewFormatter.formatArtifactSize(artifact.sizeBytes),
                        badge = artifact.kind.takeIf { it.isNotBlank() },
                        onClick = {
                            if (isExec) {
                                onClosePreview?.invoke()
                                blockedArtifact = artifact
                            } else {
                                blockedArtifact = null
                                onOpenArtifact?.invoke(artifact)
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
    }
}

@Composable
fun SessionGithubSheet(
    github: SessionGithubLinks,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    onOpenUrl: ((String) -> Unit)? = null,
) {
    val uriHandler = LocalUriHandler.current
    val tokens = AgentFlowTokens.colors
    fun openSafely(rawUrl: String): (() -> Unit)? {
        val safeUrl = SessionOverviewFormatter.safeExternalUri(rawUrl) ?: return null
        if (onOpenUrl == null && SessionOverviewFormatter.isLoopbackHost(safeUrl)) return null
        return {
            if (onOpenUrl != null) {
                onOpenUrl(safeUrl)
            } else {
                runCatching { uriHandler.openUri(safeUrl) }
            }
        }
    }
    NaraSheet(
        title = "이슈 · PR",
        sheetId = "overview-github-sheet",
        onDismiss = onDismiss,
        modifier = modifier,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(bottom = AgentFlowSpacing.s2u)
                .testTag("overview-github-sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            github.issue?.let { issue ->
                val action = openSafely(issue.url)
                NaraRow(
                    title = issue.title.ifBlank { "이슈 #${issue.number}" },
                    subtitle = "이슈 #${issue.number}",
                    trailing = if (action != null) "열기" else null,
                    leading = {
                        Icon(
                            imageVector = DsIcons.Info,
                            contentDescription = null,
                            tint = tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    },
                    onClick = action,
                    modifier = Modifier.testTag("overview-github-issue-row"),
                )
            }
            github.pr?.let { pr ->
                val branchText = listOfNotNull(
                    pr.headBranch.takeIf { it.isNotBlank() },
                    pr.baseBranch.takeIf { it.isNotBlank() },
                ).joinToString(" → ")
                val subtitle = listOfNotNull(
                    "PR #${pr.number}",
                    pr.state.takeIf { it.isNotBlank() },
                    branchText.takeIf { it.isNotBlank() },
                ).joinToString(" · ")
                val action = openSafely(pr.url)
                NaraRow(
                    title = pr.title.ifBlank { "PR #${pr.number}" },
                    subtitle = subtitle,
                    trailing = if (action != null) "열기" else null,
                    leading = {
                        Icon(
                            imageVector = DsIcons.GlyphPrOpen,
                            contentDescription = null,
                            tint = tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    },
                    onClick = action,
                    modifier = Modifier.testTag("overview-github-pr-row"),
                )
            }
            if (github.count == 0) {
                NaraRow(
                    title = "연결된 이슈나 PR이 없어요.",
                    state = NaraLoadState.EMPTY,
                )
            }
        }
    }
}

private const val MAX_PREVIEW_IMAGE_DIMENSION_PX = 1600

internal fun computeBitmapSampleSize(
    width: Int,
    height: Int,
    maxDimension: Int = MAX_PREVIEW_IMAGE_DIMENSION_PX,
): Int {
    if (width <= 0 || height <= 0 || maxDimension <= 0) return 1
    var sampleSize = 1
    while (sampleSize < (1 shl 30) &&
        (((width.toLong() + sampleSize - 1) / sampleSize) > maxDimension ||
            ((height.toLong() + sampleSize - 1) / sampleSize) > maxDimension)
    ) {
        sampleSize *= 2
    }
    return sampleSize
}

private fun decodeSampledImageBitmap(bytes: ByteArray, maxDimension: Int): ImageBitmap? =
    runCatching {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@runCatching null
        val options = BitmapFactory.Options().apply {
            inSampleSize = computeBitmapSampleSize(bounds.outWidth, bounds.outHeight, maxDimension)
        }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)?.asImageBitmap()
    }.getOrNull()
