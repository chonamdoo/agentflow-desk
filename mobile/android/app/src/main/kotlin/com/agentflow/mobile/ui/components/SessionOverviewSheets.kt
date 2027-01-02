package com.agentflow.mobile.ui.components

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraActivityAgentRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentDetailBody
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentItemStatus
import com.agentflow.mobile.core.designsystem.components.nara.NaraAgentRowItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDanger
import com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDangerItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDangerModel
import com.agentflow.mobile.core.designsystem.components.nara.NaraFlow
import com.agentflow.mobile.core.designsystem.components.nara.NaraFlowStep
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraOut
import com.agentflow.mobile.core.designsystem.components.nara.NaraOverlay
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraStraightDivider
import com.agentflow.mobile.core.designsystem.components.nara.NaraThreadScheduleRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraThreadScheduleRowModel
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.rememberLiveAgentElapsedSubtitle
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionAgentItem
import com.agentflow.mobile.core.model.SessionAgentTarget
import com.agentflow.mobile.core.model.SessionAgentsPage
import com.agentflow.mobile.core.model.SessionAgentsScope
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionFlowStep
import com.agentflow.mobile.core.model.SessionFlowStepState
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.core.model.SessionScheduleDraft
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot
import com.agentflow.mobile.core.model.U19HostDisplayFormatter
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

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
            val allNames = profiles.map { executionHostLabel(it) }
            profiles.forEach { profile ->
                val isCurrent = profile.id == activeHostId
                val label = U19HostDisplayFormatter.formatHostLabel(
                    name = executionHostLabel(profile),
                    hostId = profile.id,
                    allNames = allNames,
                )
                NaraRow(
                    title = label,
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

private val scheduleRunFormatter: DateTimeFormatter =
    DateTimeFormatter.ofPattern("M월 d일 HH:mm", Locale.KOREA)

private fun formatScheduleRunTime(epochMs: Long, timezone: String): String =
    runCatching {
        val zone = timezone.takeIf { it.isNotBlank() }?.let { ZoneId.of(it) } ?: ZoneId.systemDefault()
        Instant.ofEpochMilli(epochMs).atZone(zone).format(scheduleRunFormatter)
    }.getOrDefault("")

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SessionSchedulesSheet(
    snapshot: SessionSchedulesSnapshot,
    busyId: String?,
    errorMessage: String?,
    onConfirmDraft: (SessionScheduleDraft) -> Unit,
    onCancelDraft: (SessionScheduleDraft) -> Unit,
    onPauseSchedule: (SessionScheduleItem) -> Unit,
    onResumeSchedule: (SessionScheduleItem) -> Unit,
    onRunScheduleNow: (SessionScheduleItem) -> Unit,
    onDeleteSchedule: (SessionScheduleItem) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    errorTitle: String? = null,
    isLoading: Boolean = false,
    loadError: String? = null,
    reloadFailedAfterWrite: Boolean = false,
    onRetryLoad: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val cardShape = RoundedCornerShape(AgentFlowRadius.lg)
    NaraSheet(
        title = "스레드 자동화",
        sheetId = "overview-schedules-sheet",
        onDismiss = onDismiss,
        modifier = modifier,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(bottom = AgentFlowSpacing.s2u)
                .testTag("overview-schedules-sheet"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            if (!loadError.isNullOrBlank()) {
                val showWriteSucceededReloadHint = reloadFailedAfterWrite && errorMessage.isNullOrBlank()
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    NaraNote(
                        title = if (showWriteSucceededReloadHint) {
                            "요청은 반영됐지만 목록을 새로고침하지 못했어요"
                        } else {
                            "스레드 자동화를 불러오지 못했어요"
                        },
                        reason = loadError,
                        isError = !showWriteSucceededReloadHint,
                        modifier = Modifier.testTag("overview-schedules-load-error"),
                    )
                    if (onRetryLoad != null) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.End,
                        ) {
                            ScheduleInlineAction(
                                label = "다시 시도",
                                color = tokens.running,
                                enabled = !isLoading && busyId == null,
                                onClick = onRetryLoad,
                                modifier = Modifier.testTag("overview-schedules-retry"),
                            )
                        }
                    }
                }
            }
            val duplicateGlobalPauseError = !snapshot.automationsEnabled &&
                !errorMessage.isNullOrBlank() &&
                (errorMessage.contains("자동화", ignoreCase = true) ||
                    errorMessage.contains("일시중지", ignoreCase = true) ||
                    errorMessage.contains("멈춰", ignoreCase = true) ||
                    errorMessage.contains("중지", ignoreCase = true))
            if (!errorMessage.isNullOrBlank() && !duplicateGlobalPauseError) {
                NaraNote(
                    title = errorTitle?.takeIf { it.isNotBlank() } ?: "자동화 요청을 처리하지 못했어요",
                    reason = errorMessage,
                    isError = true,
                    modifier = Modifier.testTag("overview-schedules-error"),
                )
            }
            val canStopOrDeleteOnly = !snapshot.canManage && snapshot.schedules.any { item ->
                "pause" in item.allowedActions || "delete" in item.allowedActions
            }
            if (!snapshot.automationsEnabled) {
                NaraNote(
                    title = if (duplicateGlobalPauseError) {
                        errorTitle?.takeIf { it.isNotBlank() } ?: "자동화가 잠시 멈춰 있어요"
                    } else {
                        "자동화가 잠시 멈춰 있어요"
                    },
                    reason = if (duplicateGlobalPauseError && !errorMessage.isNullOrBlank()) {
                        errorMessage
                    } else {
                        "전체 자동화가 일시중지 상태라 새 예약 실행이 보류돼요."
                    },
                    isError = duplicateGlobalPauseError,
                    modifier = Modifier.testTag(
                        if (duplicateGlobalPauseError) {
                            "overview-schedules-error"
                        } else {
                            "overview-schedules-global-pause"
                        },
                    ),
                )
            } else if (canStopOrDeleteOnly) {
                NaraNote(
                    title = "일시정지·삭제만 가능해요",
                    reason = "이 대화에서는 새 예약을 켤 수 없고, 기존 예약의 일시정지나 삭제만 할 수 있어요.",
                    isError = false,
                )
            } else if (!snapshot.canManage && snapshot.totalCount > 0) {
                NaraNote(
                    title = "읽기 전용 상태예요",
                    reason = "현재 권한에서는 예약 상태를 확인만 할 수 있어요.",
                    isError = false,
                )
            }
            snapshot.drafts.forEach { draft ->
                val isBusy = busyId != null
                val autonomyDisplay = SessionOverviewFormatter.formatScheduleAutonomy(draft.autonomy)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(cardShape)
                        .background(tokens.s1, cardShape)
                        .border(AgentFlowBorder.hairline, tokens.line, cardShape)
                        .padding(AgentFlowSpacing.s3u)
                        .testTag("schedule-draft-${draft.id}"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = draft.title,
                            style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                            color = tokens.fg,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Text(
                            text = if (draft.state == "needs_input") "정보 필요" else "확인 전",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    }
                    if (draft.promptMd.isNotBlank()) {
                        Text(
                            text = draft.promptMd,
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg2,
                            maxLines = 3,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    val timingLine = listOfNotNull(
                        draft.cadenceSummary.takeIf { it.isNotBlank() },
                        draft.timezone.takeIf { it.isNotBlank() },
                    ).joinToString(" · ")
                    if (timingLine.isNotEmpty()) {
                        Text(
                            text = timingLine,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg2,
                        )
                    }
                    Text(
                        text = if (autonomyDisplay != null) "권한 · $autonomyDisplay" else "권한 · 확인 안 됨",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg2,
                        modifier = Modifier.testTag("schedule-draft-autonomy-${draft.id}"),
                    )
                    if (draft.state == "needs_input" || draft.questions.isNotEmpty()) {
                        val questionLines = if (draft.questions.isNotEmpty()) {
                            draft.questions.map { SessionOverviewFormatter.formatScheduleQuestionReason(it.reason) }.distinct()
                        } else {
                            listOf("언제 반복할지 대화에서 다시 알려 주세요.")
                        }
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(AgentFlowRadius.md))
                                .background(tokens.s2)
                                .padding(AgentFlowSpacing.s2u)
                                .testTag("schedule-draft-questions-${draft.id}"),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            questionLines.forEach { line ->
                                Text(
                                    text = line,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = tokens.fg,
                                )
                            }
                        }
                    }
                    if (draft.nextRunsMs.isNotEmpty() && SessionOverviewFormatter.isValidTimezone(draft.timezone)) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            draft.nextRunsMs.take(3).forEach { runMs ->
                                val formatted = formatScheduleRunTime(runMs, draft.timezone)
                                if (formatted.isNotEmpty()) {
                                    Text(
                                        text = formatted,
                                        style = MaterialTheme.typography.labelSmall,
                                        color = tokens.fg2,
                                        modifier = Modifier
                                            .clip(RoundedCornerShape(AgentFlowRadius.sm))
                                            .background(tokens.s2)
                                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s0_5u),
                                    )
                                }
                            }
                        }
                    }
                    if (snapshot.canManage && draft.revision.isNotBlank()) {
                        FlowRow(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            ScheduleInlineAction(
                                label = "취소",
                                color = tokens.fg2,
                                enabled = !isBusy,
                                onClick = { onCancelDraft(draft) },
                                modifier = Modifier.testTag("schedule-draft-cancel-${draft.id}"),
                            )
                            if (draft.isReady) {
                                ScheduleInlineAction(
                                    label = if (busyId == draft.id) "처리 중…" else "확인 후 켜기",
                                    color = tokens.running,
                                    enabled = !isBusy,
                                    onClick = { onConfirmDraft(draft) },
                                    modifier = Modifier.testTag("schedule-draft-confirm-${draft.id}"),
                                )
                            }
                        }
                    }
                }
            }
            var pendingDeleteSchedule by remember { mutableStateOf<SessionScheduleItem?>(null) }
            snapshot.schedules.forEachIndexed { index, item ->
                if (index > 0) {
                    NaraStraightDivider()
                }
                val isBusy = busyId != null
                val nextRunsFormatted = item.nextRunsMs.take(3)
                    .map { formatScheduleRunTime(it, item.timezone) }
                    .filter { it.isNotEmpty() }
                val nextRunText = nextRunsFormatted.firstOrNull().orEmpty()
                val statusSummary = buildList {
                    if (item.cadenceSummary.isNotBlank()) add(item.cadenceSummary)
                    when {
                        item.isPaused -> add("꺼짐")
                        !snapshot.automationsEnabled -> add("전체 자동화 꺼짐")
                        nextRunText.isNotEmpty() -> add("다음 $nextRunText")
                        else -> add("활성")
                    }
                }.joinToString(" · ")
                val autonomyDisplay = SessionOverviewFormatter.formatScheduleAutonomy(item.autonomy)
                val canRun = "run" in item.allowedActions && item.revision.isNotBlank()
                val canPause = "pause" in item.allowedActions && item.revision.isNotBlank()
                val canResume = "resume" in item.allowedActions && item.revision.isNotBlank()
                val canDelete = "delete" in item.allowedActions && item.revision.isNotBlank()
                NaraThreadScheduleRow(
                    model = NaraThreadScheduleRowModel(
                        scheduleId = item.id,
                        name = item.title,
                        statusSummary = statusSummary,
                        enabled = !item.isPaused,
                        autonomyLabel = autonomyDisplay,
                        timezoneLabel = item.timezone.takeIf { it.isNotBlank() },
                        nextRuns = nextRunsFormatted,
                        canEdit = false,
                        canRunNow = canRun,
                        canToggle = canPause || canResume,
                        canDelete = canDelete,
                        isBusy = isBusy,
                    ),
                    onRunNow = if (canRun) { { onRunScheduleNow(item) } } else null,
                    onToggleEnabled = if (canPause || canResume) {
                        { enabled ->
                            if (enabled && canResume) {
                                onResumeSchedule(item)
                            } else if (!enabled && canPause) {
                                onPauseSchedule(item)
                            }
                        }
                    } else {
                        null
                    },
                    onDelete = if (canDelete) { { pendingDeleteSchedule = item } } else null,
                )
            }
            pendingDeleteSchedule?.let { target ->
                NaraConfirmDanger(
                    model = NaraConfirmDangerModel(
                        title = "예약을 삭제할까요?",
                        summary = "${target.title} 예약의 이후 실행만 취소돼요.",
                        items = listOfNotNull(
                            target.cadenceSummary.takeIf { it.isNotBlank() }?.let { NaraConfirmDangerItem("주기", it) },
                            target.timezone.takeIf { it.isNotBlank() }?.let { NaraConfirmDangerItem("시간대", it) },
                        ),
                        footnote = "대화 기록과 완료 이력은 남아요.",
                        confirmLabel = "예약 삭제",
                        cancelLabel = "취소",
                        testTag = "schedule-delete-confirm-${target.id}",
                    ),
                    onConfirm = {
                        pendingDeleteSchedule = null
                        onDeleteSchedule(target)
                    },
                    onCancel = { pendingDeleteSchedule = null },
                )
            }
            if (isLoading && snapshot.drafts.isEmpty() && snapshot.schedules.isEmpty() && loadError.isNullOrBlank()) {
                NaraRow(
                    title = "스레드 자동화를 불러오는 중…",
                    state = NaraLoadState.RUNNING,
                    modifier = Modifier.testTag("overview-schedules-loading"),
                )
            } else if (snapshot.drafts.isEmpty() && snapshot.schedules.isEmpty() && loadError.isNullOrBlank()) {
                NaraRow(
                    title = "이 스레드에 예약된 자동화가 없어요.",
                    state = NaraLoadState.EMPTY,
                )
            }
        }
    }
}

@Composable
fun SessionAgentsSheet(
    scope: SessionAgentsScope,
    page: SessionAgentsPage?,
    items: List<SessionAgentItem>,
    isLoading: Boolean,
    isLoadingMore: Boolean,
    errorMessage: String?,
    staleReloadNotice: String?,
    onSelectScope: (SessionAgentsScope) -> Unit,
    onLoadMore: () -> Unit,
    onRetry: () -> Unit,
    onOpenTarget: ((SessionAgentTarget) -> Unit)?,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    isOffline: Boolean = false,
    stoppableItemIdsByKey: Map<String, String> = emptyMap(),
    stoppingItemIds: Set<String> = emptySet(),
    onStopAgent: ((String) -> Unit)? = null,
) {
    NaraSheet(
        title = "작업 중인 에이전트",
        sheetId = "overview-agents-sheet",
        onDismiss = onDismiss,
        modifier = modifier,
    ) {
        SessionAgentsSheetBody(
            scope = scope,
            page = page,
            items = items,
            isLoading = isLoading,
            isLoadingMore = isLoadingMore,
            errorMessage = errorMessage,
            staleReloadNotice = staleReloadNotice,
            onSelectScope = onSelectScope,
            onLoadMore = onLoadMore,
            onRetry = onRetry,
            onOpenTarget = onOpenTarget,
            isOffline = isOffline,
            stoppableItemIdsByKey = stoppableItemIdsByKey,
            stoppingItemIds = stoppingItemIds,
            onStopAgent = onStopAgent,
            modifier = Modifier
                .verticalScroll(rememberScrollState())
                .padding(bottom = AgentFlowSpacing.s2u),
        )
    }
}

@Composable
internal fun SessionAgentsSheetBody(
    scope: SessionAgentsScope,
    page: SessionAgentsPage?,
    items: List<SessionAgentItem>,
    isLoading: Boolean,
    isLoadingMore: Boolean,
    errorMessage: String?,
    staleReloadNotice: String?,
    onSelectScope: (SessionAgentsScope) -> Unit,
    onLoadMore: () -> Unit,
    onRetry: () -> Unit,
    onOpenTarget: ((SessionAgentTarget) -> Unit)?,
    modifier: Modifier = Modifier,
    isOffline: Boolean = false,
    stoppableItemIdsByKey: Map<String, String> = emptyMap(),
    stoppingItemIds: Set<String> = emptySet(),
    onStopAgent: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val tabShape = RoundedCornerShape(AgentFlowRadius.md)
    var inspectedAgentKey by remember(scope) { mutableStateOf<String?>(null) }
    var expandedAgentFullScreen by remember(scope) { mutableStateOf(false) }
    val inspectedItem = inspectedAgentKey?.let { key -> items.firstOrNull { it.key == key } }
    val stopByKey: ((String) -> Unit)? = if (onStopAgent != null) {
        { key ->
            stoppableItemIdsByKey[key]?.let(onStopAgent)
        }
    } else {
        null
    }

    fun toUnifiedRow(
        item: SessionAgentItem,
        parentLabel: String?,
    ): NaraAgentRowItem {
        val timeLine = SessionOverviewFormatter.formatAgentTimeRange(
            startedAt = item.startedAt,
            endedAt = item.endedAt,
        )
        val metaLine = listOfNotNull(
            item.status.labelKo,
            item.kind.labelKo,
            item.role?.takeIf { it.isNotBlank() },
            item.attempt?.let { "${it}차 시도" },
            item.provider.takeIf { it.isNotBlank() },
            item.model?.takeIf { it.isNotBlank() },
            item.accountLabel?.takeIf { it.isNotBlank() },
            item.reasonLabelKo(),
        ).joinToString(" · ")
        val detailLines = listOfNotNull(
            item.reasonLabelKo(),
            item.detail?.takeIf { it.isNotBlank() },
        )
        val status = when (item.status.tone) {
            StatusTone.RUNNING -> NaraAgentItemStatus.RUNNING
            StatusTone.FAILED -> NaraAgentItemStatus.FAILED
            StatusTone.DONE -> NaraAgentItemStatus.DONE
            else -> NaraAgentItemStatus.STOPPED
        }
        val fields = buildList {
            add("상태" to item.status.labelKo)
            add("구분" to item.kind.labelKo)
            item.role?.takeIf { it.isNotBlank() }?.let { add("역할" to it) }
            item.provider.takeIf { it.isNotBlank() }?.let { add("제공자" to it) }
            item.model?.takeIf { it.isNotBlank() }?.let { add("모델" to it) }
            timeLine?.let { add("시간" to it) }
            parentLabel?.let { add("상위 작업" to it) }
        }
        val parsedStartedAtMs = item.startedAt?.trim()?.takeIf { it.isNotEmpty() }?.let { raw ->
            runCatching { Instant.parse(raw).toEpochMilli() }.getOrNull()
        }
        val matchedStopItemId = stoppableItemIdsByKey[item.key]
        val isStopping = matchedStopItemId != null && matchedStopItemId in stoppingItemIds
        val canStop = !isOffline && stopByKey != null && matchedStopItemId != null && !isStopping
        return NaraAgentRowItem(
            id = item.key,
            title = item.title,
            status = status,
            meta = metaLine,
            detailFields = fields,
            canStop = canStop,
            isStopping = isStopping,
            botSeed = item.key,
            botName = item.role?.takeIf { it.isNotBlank() } ?: item.kind.labelKo,
            elapsedLabel = timeLine ?: item.status.labelKo,
            startedAtEpochMs = parsedStartedAtMs,
            logLines = detailLines,
            parentLabel = parentLabel,
            timeLabel = timeLine,
            hasUnobservedChildren = item.hasUnobservedChildren,
            rowTestTag = "session-agent-item-${item.key}",
            isNavigable = true,
        )
    }

    if (expandedAgentFullScreen && inspectedItem != null) {
        val rowModel = toUnifiedRow(inspectedItem, null)
        val liveElapsed = rememberLiveAgentElapsedSubtitle(rowModel)
        NaraOverlay(
            title = rowModel.title,
            subtitle = liveElapsed.takeIf { it.isNotBlank() },
            overlayId = "overview-agent-detail:${inspectedItem.key}",
            onDismiss = { expandedAgentFullScreen = false },
            modifier = Modifier.testTag("session-agent-live-fullscreen"),
        ) {
            NaraAgentDetailBody(
                item = rowModel,
                onBackToList = {
                    expandedAgentFullScreen = false
                    inspectedAgentKey = null
                },
                onClose = { expandedAgentFullScreen = false },
                onExpandFullScreen = null,
                onStopAgent = stopByKey,
                showInlineHeader = false,
            )
        }
        return
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("overview-agents-sheet"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
            if (inspectedItem != null) {
                val itemTitleByKey = remember(items) { items.associate { it.key to it.title } }
                val parentLabel = SessionOverviewFormatter.formatAgentParentLabel(
                    parentKey = inspectedItem.parentKey,
                    parentTitle = inspectedItem.parentKey?.let(itemTitleByKey::get),
                )
                val navigableTarget = inspectedItem.target?.takeIf { it.isNavigable }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    Box(
                        modifier = Modifier
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .clip(tabShape)
                            .clickable(role = Role.Button) { inspectedAgentKey = null }
                            .padding(horizontal = AgentFlowSpacing.s2u)
                            .testTag("session-agent-detail-back"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            Icon(
                                imageVector = DsIcons.Back,
                                contentDescription = "에이전트 목록으로 돌아가기",
                                tint = tokens.fg2,
                                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                            )
                            Text(
                                text = "작업 중인 에이전트",
                                style = MaterialTheme.typography.labelLarge,
                                color = tokens.fg2,
                            )
                        }
                    }
                }
                NaraAgentDetailBody(
                    item = toUnifiedRow(inspectedItem, parentLabel),
                    onBackToList = { inspectedAgentKey = null },
                    onExpandFullScreen = {
                        if (navigableTarget != null && onOpenTarget != null) {
                            inspectedAgentKey = null
                            onOpenTarget(navigableTarget)
                        } else {
                            expandedAgentFullScreen = true
                        }
                    },
                    onStopAgent = stopByKey,
                    showInlineHeader = true,
                )
                return@Column
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .clip(tabShape)
                        .background(tokens.s1, tabShape)
                        .border(AgentFlowBorder.hairline, tokens.line, tabShape)
                        .padding(AgentFlowSpacing.s1u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    SessionAgentsScope.entries.forEach { tabScope ->
                        val selected = scope == tabScope
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = NaraTouchMetrics.touchTarget)
                                .clip(tabShape)
                                .background(if (selected) tokens.s2 else tokens.s1, tabShape)
                                .clickable(role = Role.Tab) { onSelectScope(tabScope) }
                                .padding(horizontal = AgentFlowSpacing.s2u)
                                .testTag("session-agents-tab-${tabScope.wire}"),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = tabScope.tabLabelKo,
                                style = MaterialTheme.typography.labelLarge.copy(
                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                ),
                                color = if (selected) tokens.fg else tokens.fg3,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
                Box(
                    modifier = Modifier
                        .heightIn(min = NaraTouchMetrics.touchTarget)
                        .clip(tabShape)
                        .background(tokens.s1, tabShape)
                        .border(AgentFlowBorder.hairline, tokens.line, tabShape)
                        .clickable(enabled = !isOffline && !isLoading && !isLoadingMore, role = Role.Button, onClick = onRetry)
                        .padding(horizontal = AgentFlowSpacing.s2_5u)
                        .testTag("session-agents-refresh"),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "새로고침",
                        style = MaterialTheme.typography.labelMedium,
                        color = if (isOffline || isLoading || isLoadingMore) tokens.fg4 else tokens.fg2,
                        maxLines = 1,
                    )
                }
            }

            val summaryCounts = page?.counts
            if (page != null && !page.isCountUnobservable && summaryCounts != null && summaryCounts.total > 0) {
                val summaryParts = buildList {
                    add("전체 ${summaryCounts.total}")
                    if (summaryCounts.running > 0) add("작업 중 ${summaryCounts.running}")
                    if (summaryCounts.waiting > 0) add("대기 ${summaryCounts.waiting}")
                    if (summaryCounts.blocked > 0) add("막힘 ${summaryCounts.blocked}")
                    if (summaryCounts.done > 0) add("완료 ${summaryCounts.done}")
                    if (summaryCounts.failed > 0) add("실패 ${summaryCounts.failed}")
                    if (summaryCounts.cancelled > 0) add("취소 ${summaryCounts.cancelled}")
                    if (summaryCounts.unconfirmed > 0) add("미확인 ${summaryCounts.unconfirmed}")
                }
                Text(
                    text = summaryParts.joinToString(" · "),
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s1u)
                        .testTag("session-agents-summary-counts"),
                )
            }

            if (page != null && page.isCountUnobservable) {
                val taskSummary = page.taskCounts?.let { tc ->
                    "작업 기록: 작업 중 ${tc.active} · 이전 ${tc.past} · 전체 ${tc.total}"
                }
                val reason = listOfNotNull(
                    page.unobservableBannerReasonKo(),
                    taskSummary,
                ).joinToString("\n").ifBlank { null }
                NaraNote(
                    title = "확인할 수 없음",
                    reason = reason,
                    isError = false,
                    modifier = Modifier.testTag("session-agents-unobservable-note"),
                )
            }

            if (!staleReloadNotice.isNullOrBlank()) {
                NaraNote(
                    title = staleReloadNotice,
                    isError = false,
                    modifier = Modifier.testTag("session-agents-stale-notice"),
                )
            }

            if (!errorMessage.isNullOrBlank()) {
                NaraNote(
                    title = "에이전트 목록을 불러오지 못했어요",
                    reason = errorMessage,
                    actionLabel = "다시 시도",
                    onAction = onRetry,
                    isError = true,
                    modifier = Modifier.testTag("session-agents-error"),
                )
            }

            if (isLoading && items.isEmpty()) {
                NaraRow(
                    title = "에이전트 상태를 확인하는 중…",
                    state = NaraLoadState.LOADING,
                    modifier = Modifier.testTag("session-agents-loading"),
                )
            } else if ((page == null || page.scope != scope) && items.isEmpty() && errorMessage.isNullOrBlank()) {
                val reason = if (isOffline) {
                    "연결이 끊겨 에이전트 상태를 확인하지 못했어요. 다시 연결되면 새로고침해 주세요."
                } else {
                    "아직 에이전트 상태를 확인하지 못했어요. 새로고침해서 다시 확인해 주세요."
                }
                NaraNote(
                    title = "확인할 수 없음",
                    reason = reason,
                    actionLabel = if (isOffline) null else "새로고침",
                    onAction = if (isOffline) null else onRetry,
                    isError = false,
                    modifier = Modifier.testTag("session-agents-unqueried-note"),
                )
            } else if (items.isEmpty() && errorMessage.isNullOrBlank()) {
                val emptyText = when {
                    page?.isCountUnobservable == true -> "표시할 에이전트를 확인할 수 없어요."
                    scope == SessionAgentsScope.ACTIVE -> "작업 중인 에이전트가 없어요."
                    else -> "이전 실행 기록이 없어요."
                }
                NaraRow(
                    title = emptyText,
                    state = NaraLoadState.EMPTY,
                    modifier = Modifier.testTag("session-agents-empty"),
                )
            } else {
                val itemTitleByKey = remember(items) { items.associate { it.key to it.title } }
                items.forEachIndexed { index, item ->
                    if (index > 0) {
                        NaraStraightDivider()
                    }
                    val parentLabel = SessionOverviewFormatter.formatAgentParentLabel(
                        parentKey = item.parentKey,
                        parentTitle = item.parentKey?.let(itemTitleByKey::get),
                    )
                    val rowModel = toUnifiedRow(item, parentLabel)
                    NaraActivityAgentRow(
                        item = rowModel,
                        onOpenDetail = { inspectedAgentKey = item.key },
                        onStopAgent = stopByKey,
                    )
                }
            }

            if (page != null && page.scope == scope && page.nextCursor != null) {
                if (items.isNotEmpty()) {
                    Text(
                        text = "${items.size}+건 표시 중 · 다음 페이지가 더 있어요",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = AgentFlowSpacing.s1u)
                            .testTag("session-agents-pagination-count"),
                    )
                }
                NaraRow(
                    title = if (isLoadingMore) "더 불러오는 중…" else "더 보기",
                    onClick = if (isLoadingMore) null else onLoadMore,
                    modifier = Modifier.testTag("session-agents-load-more"),
                )
            }
        }
}

@Composable
private fun ScheduleInlineAction(
    label: String,
    color: androidx.compose.ui.graphics.Color,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = modifier
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s1_5u),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Medium),
            color = if (enabled) color else tokens.fg4,
        )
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
