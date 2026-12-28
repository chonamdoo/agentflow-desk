package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraFileViewer
import com.agentflow.mobile.core.designsystem.components.nara.NaraLightboxItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraLightboxSource
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraMediaLightbox
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraOverlay
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraView
import com.agentflow.mobile.core.model.FileMetaResponse
import com.agentflow.mobile.core.model.FileViewerContent
import com.agentflow.mobile.core.model.FileViewerLimits
import com.agentflow.mobile.core.model.FileViewerPhase
import com.agentflow.mobile.core.model.FileViewerState
import com.agentflow.mobile.core.model.ViewerKind
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.DiffLineKind
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.ParallelReviewProgress
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.RunDiffLine
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.UnifiedPatchParser
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.formatUserFacingUnreachableBody
import com.agentflow.mobile.domain.mvi.DiffMode
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf

private const val MAX_RENDERED_LINES = 400

@Composable
fun EvidenceListScreen(
    title: String,
    targets: List<EvidenceTarget>,
    connected: Boolean,
    authExpired: Boolean = false,
    errorMessage: String? = null,
    onRetry: () -> Unit = {},
    onOpenPairing: () -> Unit = {},
    onOpen: (EvidenceTarget) -> Unit,
    modifier: Modifier = Modifier,
    projects: List<RegisteredProject> = emptyList(),
    onOpenSession: (ProjectSessionSummary, RegisteredProject) -> Unit = { _, _ -> },
    resumableSessions: ImmutableList<ResumableSession> = persistentListOf(),
    resumingSessionIds: ImmutableSet<String> = persistentSetOf(),
    canResumeSessions: Boolean = true,
    onResumeSession: (String) -> Unit = {},
    onOpenDrawer: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val byProject = targets.groupBy { it.projectId }
    var selectedProjectId by remember { mutableStateOf<String?>(null) }
    val activeSelection = selectedProjectId?.takeIf { sel ->
        projects.any { it.projectId == sel } || byProject.containsKey(sel)
    }
    val registeredIds = projects.map { it.projectId }.toSet()
    val orphanProjectIds = byProject.keys.filter { it !in registeredIds }
    val visibleProjects = if (activeSelection == null) {
        projects
    } else {
        projects.filter { it.projectId == activeSelection }
    }
    val visibleOrphanIds = if (activeSelection == null) {
        orphanProjectIds
    } else {
        orphanProjectIds.filter { it == activeSelection }
    }

    ScreenList(modifier = modifier) {
        item {
            if (onOpenDrawer != null) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    FloatingDrawerButton(
                        onClick = onOpenDrawer,
                        modifier = Modifier.testTag("project-drawer-button"),
                    )
                    ScreenTitle(
                        title,
                        subtitle = "등록된 프로젝트와 대화 · 작업 결과를 봅니다.",
                        modifier = Modifier.weight(1f),
                    )
                }
            } else {
                ScreenTitle(title, subtitle = "등록된 프로젝트와 대화 · 작업 결과를 봅니다.")
            }
        }
        if (!connected) {
            item {
                EmptyStateCard(
                    title = "연결된 Nara가 없습니다",
                    body = "기기를 연결하면 등록된 프로젝트와 작업 · PR 변경 내용을 볼 수 있습니다.",
                    actionLabel = "기기 연결",
                    onAction = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (authExpired) {
            item {
                NaraReconnectionNote(
                    draftCleared = false,
                    onReconnect = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (errorMessage != null && targets.isEmpty() && projects.isEmpty()) {
            item {
                EmptyStateCard(
                    title = "Nara에 연결할 수 없습니다",
                    body = formatUserFacingUnreachableBody(errorMessage),
                    actionLabel = "다시 시도",
                    onAction = onRetry,
                    secondaryActionLabel = "기기 연결",
                    onSecondaryAction = onOpenPairing,
                )
            }
            return@ScreenList
        }
        if (projects.size > 1) {
            item(key = "project-filter-row") {
                Row(
                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FilterPill(
                        label = "전체",
                        selected = activeSelection == null,
                        onClick = { selectedProjectId = null },
                    )
                    projects.forEach { project ->
                        val itemCount = project.sessions.size + byProject[project.projectId].orEmpty().size
                        val chipLabel = if (itemCount > 0) "${project.name} $itemCount" else project.name
                        FilterPill(
                            label = chipLabel,
                            selected = activeSelection == project.projectId,
                            onClick = { selectedProjectId = project.projectId },
                        )
                    }
                }
            }
        }
        if (resumableSessions.isNotEmpty()) {
            items(resumableSessions.size, key = { "ev-resume-" + resumableSessions[it].id }) { index ->
                val session = resumableSessions[index]
                RestartRecoveryCard(
                    session = session,
                    isResuming = session.id in resumingSessionIds,
                    canResume = canResumeSessions,
                    onResume = { onResumeSession(session.id) },
                )
            }
        }
        if (projects.isEmpty() && targets.isEmpty()) {
            item {
                EmptyStateCard(
                    title = "등록된 프로젝트나 진행 중인 작업이 없습니다",
                    body = "데스크톱에서 프로젝트를 등록하거나 대화를 시작하면 여기에 표시됩니다.",
                )
            }
        }
        visibleProjects.forEach { project ->
            val projectTargets = byProject[project.projectId].orEmpty()
            item(key = "proj-${project.projectId}") {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                    SectionLabel(project.name)
                    if (project.path.isNotBlank()) {
                        Text(
                            text = project.path,
                            style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg4,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            if (project.sessions.isEmpty() && projectTargets.isEmpty()) {
                item(key = "proj-empty-${project.projectId}") {
                    DsCard {
                        Text(
                            "아직 시작된 대화나 작업이 없습니다",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                }
            }
            items(project.sessions.size, key = { "sess-${project.projectId}-${project.sessions[it].sessionId}" }) { index ->
                val session = project.sessions[index]
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                    NaraRow(
                        title = session.displayTitle,
                        subtitle = listOfNotNull("대화", session.provider, session.model).joinToString(" · "),
                        trailing = session.statusLabelKo,
                        onClick = { onOpenSession(session, project) },
                    )
                    session.linkedCardState?.let { CardStateBadge(it) }
                }
            }
            items(projectTargets.size, key = { "run-${project.projectId}-${projectTargets[it].runId}" }) { index ->
                val target = projectTargets[index]
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                    NaraRow(
                        title = target.title,
                        subtitle = listOfNotNull(
                            target.headSha?.take(7),
                            target.actions.firstOrNull()?.label,
                            target.parallelReview?.quorumSummaryLabel(),
                        ).joinToString(" · ").ifBlank { null },
                        trailing = target.cardState.labelKo,
                        trailingIsWaitingCount = target.cardState == com.agentflow.mobile.core.model.CardState.NEEDS_YOU,
                        onClick = { onOpen(target) },
                    )
                    target.stopReason?.let { AttachStopReasonText(it) }
                    if (target.parallelReview?.isSingleIndependence == true) MonoTag("단일 리뷰")
                }
            }
        }
        visibleOrphanIds.forEach { projectId ->
            val projectTargets = byProject[projectId].orEmpty()
            item(key = "proj-orphan-$projectId") { SectionLabel(projectId) }
            items(projectTargets.size, key = { "run-orphan-$projectId-${projectTargets[it].runId}" }) { index ->
                val target = projectTargets[index]
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                    NaraRow(
                        title = target.title,
                        subtitle = listOfNotNull(
                            target.headSha?.take(7),
                            target.actions.firstOrNull()?.label,
                            target.parallelReview?.quorumSummaryLabel(),
                        ).joinToString(" · ").ifBlank { null },
                        trailing = target.cardState.labelKo,
                        trailingIsWaitingCount = target.cardState == com.agentflow.mobile.core.model.CardState.NEEDS_YOU,
                        onClick = { onOpen(target) },
                    )
                    target.stopReason?.let { AttachStopReasonText(it) }
                    if (target.parallelReview?.isSingleIndependence == true) MonoTag("단일 리뷰")
                }
            }
        }
    }
}

@Composable
fun EvidenceDetailScreen(
    target: EvidenceTarget?,
    unlocked: Boolean,
    state: EvidenceViewModel.State,
    onUnlock: () -> Unit,
    onSetMode: (DiffMode) -> Unit,
    onAct: (AfActionRef, AfActionAnswer) -> Unit,
    onLoadImage: (VisualEvidence) -> Unit,
    onRetry: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    workActionsBlocked: String? = null,
    onRereadWork: () -> Unit = {},
) {
    val tokens = AgentFlowTokens.colors
    var previewVisual by remember(target?.runId) { mutableStateOf<VisualEvidence?>(null) }
    var previewDiffFile by remember(target?.runId) { mutableStateOf<RunDiffFile?>(null) }
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "프로젝트") }
        if (target == null) {
            item { NoticeBox("이 작업은 더 이상 목록에 없습니다", "최신 상태에서 다시 확인하세요.") }
            return@ScreenList
        }
        item {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                ScreenTitle(target.title, subtitle = target.projectId)
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    CardStateBadge(target.cardState)
                    target.headSha?.let { MonoTag(it.take(7)) }
                }
            }
        }
        target.stopReason?.let { item(key = "stop-reason") { AttachStopReasonText(it) } }
        target.parallelReview?.let { review ->
            item(key = "parallel-review-${review.runId}") {
                ParallelReviewProgressCard(review)
            }
        }
        if (!unlocked) {
            item {
                NoticeBox(
                    title = "지문 인증 후 열 수 있습니다",
                    body = if (BiometricAuthGate.isStrongAvailable(androidx.compose.ui.platform.LocalContext.current)) {
                        "Diff와 검증 증거는 지문 인증 뒤에만 보입니다."
                    } else {
                        "이 기기에 지문이 등록돼 있지 않습니다. 설정 앱에서 지문을 등록한 뒤 다시 여세요."
                    },
                    icon = DsIcons.Fingerprint,
                    tone = NoticeTone.WARN,
                )
            }
            item { PrimaryActionButton("지문으로 열기", onUnlock, Modifier.fillMaxWidth(), icon = DsIcons.Fingerprint) }
            return@ScreenList
        }
        when (val detail = state.detail) {
            Loadable.Idle, Loadable.Loading -> item { Text("불러오는 중", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3) }
            is Loadable.Failed -> {
                item { NoticeBox("작업 증거를 불러오지 못했습니다", detail.message, tone = NoticeTone.DANGER) }
                item { PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth()) }
            }
            is Loadable.Loaded -> evidenceBody(
                detail.value,
                target.actions,
                workActionsBlocked,
                state,
                onSetMode,
                onAct,
                onRereadWork,
                onLoadImage,
                onPreviewVisual = { previewVisual = it },
                onPreviewDiffFile = { previewDiffFile = it },
            )
        }
    }
    previewDiffFile?.let { diffFile ->
        val rawText = remember(diffFile) {
            diffFile.lines.joinToString("\n") { line ->
                val marker = when (line.kind) {
                    DiffLineKind.ADD -> "+"
                    DiffLineKind.DELETE -> "-"
                    DiffLineKind.CONTEXT -> " "
                }
                "$marker ${line.content}"
            }
        }
        val meta = remember(diffFile, rawText) {
            FileMetaResponse(
                exists = true,
                path = diffFile.path,
                name = diffFile.path.substringAfterLast('/'),
                sizeBytes = rawText.toByteArray(Charsets.UTF_8).size.toLong(),
                etag = "diff-${diffFile.path.hashCode()}",
                viewerKind = ViewerKind.CODE,
                mimeType = "text/x-diff",
                isExecutable = false,
                previewable = true,
                maxPreviewBytes = FileViewerLimits.MAX_TEXT_PREVIEW_BYTES,
            )
        }
        NaraOverlay(
            title = meta.name,
            subtitle = diffFile.path,
            overlayId = "evidence-file:${diffFile.path}",
            onDismiss = { previewDiffFile = null },
        ) {
            NaraFileViewer(
                state = FileViewerState(
                    viewerId = "evidence-diff-viewer",
                    activePath = meta.path,
                    activeEtag = meta.etag,
                    meta = meta,
                    phase = FileViewerPhase.Ready,
                    content = FileViewerContent.TextPayload(text = rawText),
                    canShare = false,
                ),
                modifier = Modifier.fillMaxWidth().weight(1f, fill = false),
            )
        }
    }
    previewVisual?.let { v ->
        val loadedDetail = (state.detail as? Loadable.Loaded)?.value
        val visuals = loadedDetail?.visual.orEmpty().ifEmpty { listOf(v) }
        val initialIdx = visuals.indexOfFirst { it.artifactId == v.artifactId }.coerceAtLeast(0)
        val lightboxItems = visuals.map { item ->
            val imgState = state.images[item.artifactId]
            val source = when (imgState) {
                is EvidenceViewModel.ImageState.Loaded -> NaraLightboxSource.LoadedBitmap(imgState.bitmap)
                is EvidenceViewModel.ImageState.Failed -> NaraLightboxSource.Failed(imgState.message)
                else -> NaraLightboxSource.Loading
            }
            NaraLightboxItem(
                id = item.artifactId,
                name = item.kindLabel,
                viewerKind = ViewerKind.IMAGE,
                source = source,
            )
        }
        NaraMediaLightbox(
            items = lightboxItems,
            initialIndex = initialIdx,
            onDismiss = { previewVisual = null },
            onIndexChanged = { idx ->
                visuals.getOrNull(idx)?.let { item ->
                    if (state.images[item.artifactId] == null) {
                        onLoadImage(item)
                    }
                }
            },
        )
    }
}

private fun androidx.compose.foundation.lazy.LazyListScope.evidenceBody(
    detail: EvidenceDetail,
    actions: List<AfActionRef>,
    workActionsBlocked: String?,
    state: EvidenceViewModel.State,
    onSetMode: (DiffMode) -> Unit,
    onAct: (AfActionRef, AfActionAnswer) -> Unit,
    onRereadWork: () -> Unit,
    onLoadImage: (VisualEvidence) -> Unit,
    onPreviewVisual: (VisualEvidence) -> Unit,
    onPreviewDiffFile: (RunDiffFile) -> Unit,
) {
    detail.riskBriefing?.let { item(key = "diff-risk-briefing") { DiffRiskNote(it) } }
    if (detail.files.isEmpty()) {
        item {
            NaraNote(
                title = "표시할 Diff가 없습니다",
                reason = detail.diffUnavailableReason ?: "이 작업에는 연결된 변경 내용이 없습니다.",
            )
        }
    } else {
        item {
            NaraView(
                name = "${detail.files.size}개 파일",
                subtitle = if (state.mode == DiffMode.UNIFIED) "Unified" else "Split",
                state = NaraLoadState.READY,
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalAlignment = Alignment.CenterVertically) {
                    FilterPill("Unified", state.mode == DiffMode.UNIFIED, { onSetMode(DiffMode.UNIFIED) })
                    FilterPill("Split", state.mode == DiffMode.SPLIT, { onSetMode(DiffMode.SPLIT) })
                }
            }
        }
    }
    items(detail.files.size, key = { "file-" + detail.files[it].path }) { index ->
        DiffCard(detail.files[index], state.mode, onOpenViewer = { onPreviewDiffFile(detail.files[index]) })
    }
    item { SectionLabel("시각 증거") }
    if (detail.visual.isEmpty()) {
        item { NaraNote(title = "서명된 시각 증거가 없습니다", reason = "검증 캡처가 남으면 여기에 표시됩니다.") }
    }
    items(detail.visual.size, key = { "vis-" + detail.visual[it].artifactId }) { index ->
        val v = detail.visual[index]
        androidx.compose.runtime.LaunchedEffect(v.artifactId) { onLoadImage(v) }
        val imageState = state.images[v.artifactId]
        DsCard(
            onClick = {
                if (imageState is EvidenceViewModel.ImageState.Loaded) {
                    onPreviewVisual(v)
                } else {
                    onLoadImage(v)
                }
            },
        ) {
            when (imageState) {
                is EvidenceViewModel.ImageState.Loaded -> {
                    Image(
                        bitmap = imageState.bitmap,
                        contentDescription = "시각 증거 · ${v.kindLabel}",
                        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(AgentFlowLegacyRadius.dp10)),
                        contentScale = ContentScale.FillWidth,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalAlignment = Alignment.CenterVertically) {
                        StatusPill("무결성 확인됨", StatusTone.DONE)
                        MonoTag("크게 보기")
                    }
                }
                is EvidenceViewModel.ImageState.Failed -> {
                    NaraNote(title = "이미지를 표시하지 못했습니다", reason = imageState.message, isError = true)
                }
                else -> {
                    Text("이미지를 불러오는 중", style = MaterialTheme.typography.bodyMedium, color = AgentFlowTokens.colors.fg3)
                }
            }
            KeyValueRow("종류", v.kindLabel)
            if (v.capturedAt.isNotBlank()) KeyValueRow("캡처", v.capturedAt)
        }
    }
    item { SectionLabel("검증 결과") }
    item {
        val facts = detail.runDone
        if (facts == null) {
            NoticeBox(
                PrimaryUiLabels.PENDING_VERIFICATION,
                "서버가 변경 검증을 마치기 전에는 완료 상태로 표시하지 않습니다.",
            )
        } else {
            AuthoritySummaryCard(
                headerTitle = PrimaryUiLabels.verificationLabel(facts.verified),
                labelWidth = 92,
                entries = buildList {
                    add(AuthorityEntry("상태", DeskMappers.mapCardState(facts.cardState).labelKo))
                    add(AuthorityEntry("검증", if (facts.verified) PrimaryUiLabels.VERIFIED_DONE else PrimaryUiLabels.PENDING_VERIFICATION))
                    facts.headCommitSha?.let { add(AuthorityEntry("커밋", it.take(7))) }
                },
            )
        }
    }
    workActions(actions, state.attempts[detail.target.runId], workActionsBlocked, onRereadWork, onAct)
    item {
        val facts = detail.runDone
        CollapsibleDiagnosticsCard(
            entries = buildList {
                add(AuthorityEntry("projectId", detail.target.projectId))
                add(AuthorityEntry("runId", facts?.afRunId ?: detail.target.runId))
                detail.target.sessionId?.let { add(AuthorityEntry("sessionId", it)) }
                add(AuthorityEntry("완료 검증", if (facts?.verified == true) "완료 검증됨" else "검증 대기 중"))
                add(AuthorityEntry("card_state", facts?.cardState ?: detail.target.cardState.name))
                (facts?.headCommitSha ?: detail.target.headSha)?.let { add(AuthorityEntry("headCommitSha", it.take(12))) }
                detail.visual.forEachIndexed { idx, v ->
                    add(AuthorityEntry("visual[${idx + 1}].sha256", v.sha256.take(16)))
                }
            },
        )
    }
}

@Composable
private fun DiffCard(file: RunDiffFile, mode: DiffMode, onOpenViewer: () -> Unit = {}) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.sunk, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(tokens.s1)
                .clickable(onClick = onOpenViewer)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowLegacySpacing.dp9),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                file.path,
                style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg,
                modifier = Modifier.weight(1f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            MonoTag("파일 보기", modifier = Modifier.padding(end = AgentFlowSpacing.s0_5u))
            DiffCountChip("+${file.additions}", tokens.diffAdd)
            DiffCountChip("−${file.deletions}", tokens.diffDel)
        }
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        val lines = file.lines.take(MAX_RENDERED_LINES)
        Column(modifier = Modifier.horizontalScroll(rememberScrollState()).padding(vertical = AgentFlowSpacing.s1_5u)) {
            if (mode == DiffMode.UNIFIED) {
                lines.forEach { DiffLineRow(it) }
            } else {
                UnifiedPatchParser.toSplitRows(lines).forEach { row ->
                    Row {
                        DiffLineRow(row.left, splitColumn = true)
                        DiffLineRow(row.right, splitColumn = true)
                    }
                }
            }
        }
        if (file.lines.size > MAX_RENDERED_LINES) {
            Text(
                "… ${file.lines.size - MAX_RENDERED_LINES}줄 더 있습니다",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                modifier = Modifier.padding(AgentFlowSpacing.s3u),
            )
        }
    }
}

@Composable
private fun DiffCountChip(label: String, tone: Color) {
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    Text(
        label,
        style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
        color = tone,
        modifier = Modifier
            .background(tone.copy(alpha = 0.13f), pillShape)
            .border(AgentFlowBorder.hairline, tone.copy(alpha = 0.26f), pillShape)
            .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowLegacySpacing.dp1),
    )
}

@Composable
private fun DiffLineRow(line: RunDiffLine?, splitColumn: Boolean = false) {
    val tokens = AgentFlowTokens.colors
    val (bg, fg, marker) = when (line?.kind) {
        DiffLineKind.ADD -> Triple(tokens.diffAdd.copy(alpha = 0.14f), tokens.diffAdd, "+")
        DiffLineKind.DELETE -> Triple(tokens.diffDel.copy(alpha = 0.14f), tokens.diffDel, "−")
        DiffLineKind.CONTEXT -> Triple(Color.Transparent, tokens.fg2, " ")
        null -> Triple(Color.Transparent, tokens.fg4, " ")
    }
    val base = if (splitColumn) Modifier.width(AgentFlowComponentSize.composerPanel / 2) else Modifier
    Row(
        modifier = base.background(bg).padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowLegacySpacing.dp1),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text(
            line?.lineNumber?.toString().orEmpty().padStart(3),
            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg4,
        )
        Text(
            "$marker ${line?.content.orEmpty()}",
            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
            color = fg,
            softWrap = false,
        )
    }
}

@Composable
private fun ParallelReviewProgressCard(review: ParallelReviewProgress) {
    val tokens = AgentFlowTokens.colors
    DsCard {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
            Text("병렬 리뷰 · 정족수", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            StatusPill(
                text = review.quorumSummaryLabel(),
                tone = when {
                    review.isQuorumSatisfied -> StatusTone.DONE
                    review.hasChangesRequested || review.hasStaleShaInvalidation || review.hasAuthRevocation -> StatusTone.FAILED
                    else -> StatusTone.NEEDS
                },
            )
        }
        Text(
            review.concurrencyLabel(),
            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg3,
        )
        if (review.isSingleIndependence) {
            MonoTag("단일 리뷰")
        }
        if (review.hasStaleShaInvalidation) {
            NoticeBox(
                title = "커밋 변경으로 이전 리뷰 무효",
                body = "최신 SHA(${review.headSha?.take(7).orEmpty()})와 다른 커밋의 이전 승인은 정족수에 반영되지 않습니다.",
                tone = NoticeTone.WARN,
            )
        }
        if (review.hasAuthRevocation) {
            NoticeBox(
                title = "리뷰 권한이 철회됐습니다",
                body = "해당 승인은 제외됩니다. 계정 권한을 확인하고 다시 검토해 주세요.",
                tone = NoticeTone.WARN,
            )
        }
        if (review.hasQuotaExhaustion) {
            NoticeBox(
                title = "사용량 소진 슬롯 보류",
                body = "사용량 소진·미응답은 자동 승인으로 바뀌지 않습니다.",
                tone = NoticeTone.WARN,
            )
        }
        if (review.slots.isEmpty()) {
            Text("기록된 리뷰 슬롯이 없습니다", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        } else {
            review.slots.forEach { slot ->
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                    Text(
                        slot.displayChipLabel(review.headSha),
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg,
                    )
                    val detailParts = listOfNotNull(
                        slot.accountId?.let { "계정 $it" },
                        slot.reviewedSha?.let { "SHA ${it.take(7)}" },
                        slot.reason,
                        slot.nextCheckAt?.let { "다음 확인 $it" },
                    )
                    if (detailParts.isNotEmpty()) {
                        Text(
                            detailParts.joinToString(" · "),
                            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg3,
                        )
                    }
                }
            }
        }
    }
}
