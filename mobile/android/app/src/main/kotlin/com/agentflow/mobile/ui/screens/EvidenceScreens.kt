package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.Image
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.DiffLineKind
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.RunDiffLine
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.UnifiedPatchParser
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.domain.mvi.ActionButtonState
import com.agentflow.mobile.domain.mvi.DiffMode
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.EvidenceViewModel

private const val MAX_RENDERED_LINES = 400

/** 증거 tab: every run the ledger shows, newest ledger order. Opening one needs a biometric check. */
@Composable
fun EvidenceListScreen(
    targets: List<EvidenceTarget>,
    connected: Boolean,
    onOpen: (EvidenceTarget) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item { ScreenTitle("증거", subtitle = "run의 Diff와 검증 결과를 읽기 전용으로 봅니다.") }
        if (!connected) {
            item { NoticeBox("Desk 호스트에 연결돼 있지 않습니다", "연결하면 run 목록이 나타납니다.") }
            return@ScreenList
        }
        if (targets.isEmpty()) {
            item { NoticeBox("아직 볼 수 있는 run이 없습니다", "af 원장에 run이 생기면 여기에 나타납니다.") }
        }
        items(targets.size, key = { targets[it].runId }) { index ->
            val target = targets[index]
            DsCard(onClick = { onOpen(target) }) {
                Text(target.title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                Text(
                    "${target.projectId} · ${target.runId}",
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CardStateBadge(target.cardState)
                    target.headSha?.let { MonoTag(it.take(7)) }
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
    onAct: (AfActionRef) -> Unit,
    onLoadImage: (VisualEvidence) -> Unit,
    onRetry: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "증거") }
        if (target == null) {
            item { NoticeBox("이 run은 더 이상 원장에 없습니다", "다음 스냅샷에서 다시 확인하세요.") }
            return@ScreenList
        }
        item {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ScreenTitle("${target.title} 증거")
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CardStateBadge(target.cardState)
                    MonoTag(target.runId)
                }
            }
        }
        if (!unlocked) {
            item {
                NoticeBox(
                    title = "지문 인증 후 열 수 있습니다",
                    body = if (BiometricAuthGate.isStrongAvailable(androidx.compose.ui.platform.LocalContext.current)) {
                        "Diff와 증거는 지문 인증 뒤에만 보입니다."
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
                item { NoticeBox("증거를 불러오지 못했습니다", detail.message, tone = NoticeTone.DANGER) }
                item { PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth()) }
            }
            is Loadable.Loaded -> evidenceBody(detail.value, state, onSetMode, onAct, onLoadImage)
        }
    }
}

private fun androidx.compose.foundation.lazy.LazyListScope.evidenceBody(
    detail: EvidenceDetail,
    state: EvidenceViewModel.State,
    onSetMode: (DiffMode) -> Unit,
    onAct: (AfActionRef) -> Unit,
    onLoadImage: (VisualEvidence) -> Unit,
) {
    item {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            FilterPill("Unified", state.mode == DiffMode.UNIFIED, { onSetMode(DiffMode.UNIFIED) })
            FilterPill("Split", state.mode == DiffMode.SPLIT, { onSetMode(DiffMode.SPLIT) })
            MonoTag("${detail.files.size} files", Modifier.padding(start = 4.dp))
        }
    }
    if (detail.files.isEmpty()) {
        item {
            NoticeBox(
                title = "표시할 Diff가 없습니다",
                body = detail.diffUnavailableReason ?: "이 run에는 연결된 세션 Diff가 없습니다.",
            )
        }
    }
    items(detail.files.size, key = { "file-" + detail.files[it].path }) { index ->
        DiffCard(detail.files[index], state.mode)
    }
    item { SectionLabel("시각 증거") }
    if (detail.visual.isEmpty()) {
        item { NoticeBox("서명된 시각 증거가 없습니다", "QA가 캡처를 남기면 sha와 함께 나타납니다.", emphasized = false) }
    }
    items(detail.visual.size, key = { "vis-" + detail.visual[it].artifactId }) { index ->
        val v = detail.visual[index]
        androidx.compose.runtime.LaunchedEffect(v.artifactId) { onLoadImage(v) }
        DsCard {
            when (val image = state.images[v.artifactId]) {
                is EvidenceViewModel.ImageState.Loaded -> {
                    Image(
                        bitmap = image.bitmap,
                        contentDescription = "시각 증거 · ${v.kindLabel}",
                        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)),
                        contentScale = ContentScale.FillWidth,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        StatusPill("sha256 일치", StatusTone.DONE)
                    }
                }
                is EvidenceViewModel.ImageState.Failed ->
                    NoticeBox("이미지를 표시하지 못했습니다", image.message, tone = NoticeTone.DANGER)
                else -> Text("이미지를 불러오는 중", style = MaterialTheme.typography.bodyMedium, color = AgentFlowTokens.colors.fg3)
            }
            KeyValueRow("종류", v.kindLabel)
            KeyValueRow("sha256", v.sha256.take(16))
            if (v.capturedAt.isNotBlank()) KeyValueRow("캡처", v.capturedAt)
        }
    }
    item { SectionLabel("run.done") }
    item {
        val facts = detail.runDone
        if (facts == null) {
            NoticeBox("run.done 기록이 없습니다", "서버가 run.done을 기록하기 전에는 완료로 보지 않습니다.", emphasized = false)
        } else {
            AuthoritySummaryCard(
                headerTitle = if (facts.verified) "run.done VERIFIED" else "run.done UNVERIFIED",
                labelWidth = 92,
                entries = buildList {
                    add(AuthorityEntry("afRunId", facts.afRunId))
                    add(AuthorityEntry("card_state", facts.cardState))
                    facts.headCommitSha?.let { add(AuthorityEntry("headCommitSha", it.take(12))) }
                },
            )
        }
    }
    val action = detail.target.actions.firstOrNull()
    if (action != null) {
        item {
            val phase = when (state.action) {
                ActionButtonState.Submitting -> ButtonPhase.SUBMITTING
                is ActionButtonState.Accepted -> ButtonPhase.WAITING_SNAPSHOT
                else -> ButtonPhase.IDLE
            }
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                PhasedActionButton(
                    label = "af act · ${action.label}",
                    phase = phase,
                    onClick = { onAct(action) },
                    modifier = Modifier.fillMaxWidth(),
                )
                (state.action as? ActionButtonState.Refused)?.let {
                    StatusPill("${it.exitCode.code} · ${it.detail}", StatusTone.REFUSAL)
                }
                Text(
                    "모바일은 argv를 만들지 않고 원장이 준 값을 그대로 보냅니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = AgentFlowTokens.colors.fg3,
                )
            }
        }
    }
}

@Composable
private fun DiffCard(file: RunDiffFile, mode: DiffMode) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.sunk, shape)
            .border(1.dp, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().background(tokens.s1).padding(horizontal = 12.dp, vertical = 9.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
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
            DiffCountChip("+${file.additions}", tokens.diffAdd)
            DiffCountChip("−${file.deletions}", tokens.diffDel)
        }
        HorizontalDivider(thickness = 1.dp, color = tokens.line)
        val lines = file.lines.take(MAX_RENDERED_LINES)
        Column(modifier = Modifier.horizontalScroll(rememberScrollState()).padding(vertical = 6.dp)) {
            if (mode == DiffMode.UNIFIED) {
                lines.forEach { DiffLineRow(it) }
            } else {
                UnifiedPatchParser.toSplitRows(lines).forEach { row ->
                    Row {
                        DiffLineRow(row.left, width = 180)
                        DiffLineRow(row.right, width = 180)
                    }
                }
            }
        }
        if (file.lines.size > MAX_RENDERED_LINES) {
            Text(
                "… ${file.lines.size - MAX_RENDERED_LINES}줄 더 있습니다",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                modifier = Modifier.padding(12.dp),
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
            .border(1.dp, tone.copy(alpha = 0.26f), pillShape)
            .padding(horizontal = 6.dp, vertical = 1.dp),
    )
}

@Composable
private fun DiffLineRow(line: RunDiffLine?, width: Int? = null) {
    val tokens = AgentFlowTokens.colors
    val (bg, fg, marker) = when (line?.kind) {
        DiffLineKind.ADD -> Triple(tokens.diffAdd.copy(alpha = 0.14f), tokens.diffAdd, "+")
        DiffLineKind.DELETE -> Triple(tokens.diffDel.copy(alpha = 0.14f), tokens.diffDel, "−")
        DiffLineKind.CONTEXT -> Triple(Color.Transparent, tokens.fg2, " ")
        null -> Triple(Color.Transparent, tokens.fg4, " ")
    }
    val base = if (width != null) Modifier.androidxWidth(width) else Modifier
    Row(
        modifier = base.background(bg).padding(horizontal = 10.dp, vertical = 1.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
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

private fun Modifier.androidxWidth(dp: Int): Modifier = this.then(Modifier.width(dp.dp))
