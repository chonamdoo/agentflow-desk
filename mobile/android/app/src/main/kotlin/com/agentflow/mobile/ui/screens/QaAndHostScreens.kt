package com.agentflow.mobile.ui.screens

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.ConnectionExpiredNotice
import com.agentflow.mobile.ui.components.ConnectionExpiredButton
import com.agentflow.mobile.ui.components.ConnectionExpiredLine
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.DesktopConnectionState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.QaActionPolicy
import com.agentflow.mobile.core.model.QaArtifact
import com.agentflow.mobile.core.model.QaAttempt
import com.agentflow.mobile.core.model.QaBindingChain
import com.agentflow.mobile.core.model.QaBlockedReason
import com.agentflow.mobile.core.model.QaJobState
import com.agentflow.mobile.core.model.QaManualCheckPolicy
import com.agentflow.mobile.core.model.QaOverallStatus
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequest
import com.agentflow.mobile.core.model.QaRequestState
import com.agentflow.mobile.core.model.QaVerdict
import com.agentflow.mobile.core.model.RemoteAbortCopy
import com.agentflow.mobile.core.model.RemoteAlivePolicy
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.QaAndHostUiState
import com.agentflow.mobile.viewmodel.QaAndHostViewModel
import com.agentflow.mobile.viewmodel.QaListFilter

private fun Modifier.dashedBorder(color: Color, radius: Dp): Modifier = drawBehind {
    val px = radius.toPx()
    drawRoundRect(
        color = color,
        cornerRadius = CornerRadius(px, px),
        style = Stroke(
            width = 1.dp.toPx(),
            pathEffect = PathEffect.dashPathEffect(floatArrayOf(10f, 8f), 0f),
        ),
    )
}

private fun Modifier.lift1Shadow(
    shape: Shape,
    isDark: Boolean,
    scale: Float = 1f,
    elevation: Dp = 2.dp,
): Modifier {
    val shadowColor = if (isDark) Color.Black.copy(alpha = 0.55f) else AgentFlowLightColors.fg.copy(alpha = 0.14f)
    return graphicsLayer {
        scaleX = scale
        scaleY = scale
        shadowElevation = elevation.toPx()
        this.shape = shape
        clip = false
        ambientShadowColor = shadowColor
        spotShadowColor = shadowColor
    }
}

@Composable
fun HostModeBanner(
    status: HostStatus?,
    scope: String,
    isResuming: Boolean,
    onResume: () -> Unit,
    onOpenDetail: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val current = status ?: return
    if (current.mode == HostMode.NORMAL && !RemoteAlivePolicy.shouldShow(current)) return
    val tokens = AgentFlowTokens.colors
    when (current.mode) {
        HostMode.BOOT_HOLD -> {
            val shape = RoundedCornerShape(AgentFlowRadius.lg)
            val interactionSource = remember { MutableInteractionSource() }
            val pressed by interactionSource.collectIsPressedAsState()
            val scale by animateFloatAsState(
                targetValue = if (pressed) AgentFlowMotion.PRESS_SCALE else 1f,
                animationSpec = AgentFlowMotion.springSpec(),
                label = "host-banner-press",
            )
            Column(
                modifier = modifier
                    .fillMaxWidth()
                    .lift1Shadow(
                        shape = shape,
                        isDark = tokens.isDark,
                        scale = scale,
                        elevation = if (pressed) 1.dp else 2.dp,
                    )
                    .clip(shape)
                    .background(tokens.s1, shape)
                    .background(tokens.needs.copy(alpha = 0.09f), shape)
                    .innerTopHighlight(
                        highlightColor = tokens.hl,
                        shape = shape,
                        borderColor = tokens.needs.copy(alpha = 0.44f),
                    )
                    .clickable(
                        interactionSource = interactionSource,
                        indication = null,
                        role = Role.Button,
                        onClick = onOpenDetail,
                    )
                    .padding(AgentFlowLegacySpacing.dp15),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            DsIcons.GlyphPaused,
                            contentDescription = null,
                            tint = tokens.accessibleToneTextColor(StatusTone.NEEDS),
                            modifier = Modifier.size(14.dp),
                        )
                        Text(
                            "재개 대기",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.accessibleToneTextColor(StatusTone.NEEDS),
                        )
                    }
                    Text("원격 VM", style = MaterialTheme.typography.labelSmall, color = tokens.fg4)
                }
                Text(
                    "재부팅 뒤 멈춰 있습니다",
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.accessibleToneTextColor(StatusTone.NEEDS),
                )
                Text(
                    "조회와 승인은 지금도 됩니다. 저절로 움직이는 것만 멈춰 있습니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
                if (QaActionPolicy.canResumeHost(scope, current)) {
                    PrimaryActionButton(
                        label = if (isResuming) "재개 요청 중" else "재개",
                        onClick = onResume,
                        enabled = !isResuming,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
        HostMode.QUARANTINE -> {
            NoticeBox(
                modifier = modifier,
                title = "호스트 격리 · Tailscale Serve 오프라인",
                body = "/data가 읽기 전용으로 마운트돼 서버와 Serve가 꺼져 있습니다. VM에서 복원 인수(adopt)를 완료해야 합니다.",
                tone = NoticeTone.DANGER,
            )
        }
        HostMode.ADOPTING -> {
            NoticeBox(
                modifier = modifier,
                title = "복원 인수 진행 중",
                body = "VM에서 복원 정화가 진행 중입니다. 끝나면 재개 대기 상태로 전환됩니다.",
                tone = NoticeTone.WARN,
            )
        }
        HostMode.NORMAL -> {
            if (RemoteAlivePolicy.shouldShow(current)) {
                DsCard(modifier = modifier, onClick = onOpenDetail) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                            Text("데스크톱만 끊겼습니다", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            Text(
                                "VM · 폰 · QA 노드는 연결 유지 중입니다. 자세한 상태를 봅니다.",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                            )
                        }
                        StatusPill("연결됨", StatusTone.DONE)
                    }
                }
            }
        }
    }
}

@Composable
fun HostModeDetailScreen(
    hostName: String,
    status: HostStatus?,
    scope: String,
    isResuming: Boolean,
    onResume: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    qaNodeOnline: Boolean? = null,
    pendingApprovalCount: Int = 0,
    pendingQaCount: Int = 0,
    onOpenApprovals: (() -> Unit)? = null,
    onOpenQaList: (() -> Unit)? = null,
    desktopConnectionState: DesktopConnectionState = status?.desktopConnectionState ?: DesktopConnectionState.UNKNOWN,
) {
    val tokens = AgentFlowTokens.colors
    val mode = status?.mode ?: HostMode.NORMAL
    ScreenList(modifier = modifier) {
        item {
            BackHeader(
                onBack = onBack,
                label = "뒤로",
                trailing = { StatusPill(mode.labelKo, mode.tone) },
            )
        }
        item {
            ScreenTitle(
                text = hostName.ifBlank { "원격 VM" },
                subtitle = "호스트 모드 · ${mode.wire}",
            )
        }
        when (mode) {
            HostMode.BOOT_HOLD -> {
                item {
                    val shape = RoundedCornerShape(AgentFlowRadius.lg)
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .lift1Shadow(shape = shape, isDark = tokens.isDark)
                            .clip(shape)
                            .background(tokens.s1, shape)
                            .background(tokens.needs.copy(alpha = 0.09f), shape)
                            .innerTopHighlight(
                                highlightColor = tokens.hl,
                                shape = shape,
                                borderColor = tokens.needs.copy(alpha = 0.44f),
                            )
                            .padding(AgentFlowLegacySpacing.dp15),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                DsIcons.GlyphPaused,
                                contentDescription = null,
                                tint = tokens.accessibleToneTextColor(StatusTone.NEEDS),
                                modifier = Modifier.size(16.dp),
                            )
                            Text(
                                "재개 대기",
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.accessibleToneTextColor(StatusTone.NEEDS),
                            )
                        }
                        Text(
                            "재부팅 뒤 멈춰 있습니다",
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.accessibleToneTextColor(StatusTone.NEEDS),
                        )
                        Text(
                            "조회와 승인은 지금도 됩니다. 저절로 움직이는 것만 멈춰 있어요 — 루틴, 봇 복구, 미디어 되묻기.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg2,
                        )
                    }
                }
                item { SectionLabel("재개하면 돌아오는 것") }
                item {
                    DsCard {
                        listOf(
                            "봇 플랫폼 복구" to "단계를 다시 대기열에",
                            "미디어 복구" to "바깥 서비스에 되묻기",
                            "봇 트리거 큐" to "봇 작업 진행",
                            "루틴 디스패치" to "일정이 깨어남",
                        ).forEachIndexed { idx, (title, sub) ->
                            if (idx > 0) HorizontalDivider(color = tokens.line)
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(DsIcons.GlyphPaused, contentDescription = null, tint = tokens.needs, modifier = Modifier.size(16.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(title, style = MaterialTheme.typography.labelLarge, color = tokens.fg)
                                    Text(sub, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                                }
                            }
                        }
                    }
                }
                if (QaActionPolicy.canResumeHost(scope, status)) {
                    item {
                        PrimaryActionButton(
                            label = if (isResuming) "재개 요청 중" else "재개",
                            onClick = onResume,
                            enabled = !isResuming,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    item {
                        SecondaryActionButton("그대로 두기", onBack, Modifier.fillMaxWidth())
                    }
                    item {
                        Text(
                            "재개하면 서버가 다시 뜹니다. 데스크톱은 붙기를 처음부터 다시 하고, 이 폰 세션은 그대로 남습니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                } else {
                    item {
                        NoticeBox(
                            title = "보기만 권한입니다",
                            body = "읽기 전용 프로필에서는 호스트 재개 버튼이 표시되지 않으며 서버도 403으로 거절합니다.",
                            tone = NoticeTone.DANGER,
                        )
                    }
                }
                item {
                    DsCard {
                        Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u), verticalAlignment = Alignment.Top) {
                            Icon(DsIcons.Info, contentDescription = null, tint = tokens.fg4, modifier = Modifier.size(18.dp))
                            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                                Text("오류가 아닙니다", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
                                Text(
                                    "재부팅하면 늘 여기로 옵니다. 복원한 디스크가 스스로 어제 일을 이어 하는 걸 막는 장치예요.",
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.fg3,
                                )
                            }
                        }
                    }
                }
            }
            HostMode.QUARANTINE -> {
                item {
                    NoticeBox(
                        title = "호스트 격리 · Tailscale Serve 오프라인",
                        body = "볼륨 결속이 어긋나 /data가 읽기 전용으로 마운트됐습니다. 데스크 서버와 Tailscale Serve가 꺼져 있으며 VM에서 adopt 절차를 마쳐야 합니다.",
                        tone = NoticeTone.DANGER,
                    )
                }
            }
            HostMode.ADOPTING -> {
                item {
                    NoticeBox(
                        title = "복원 인수 진행 중",
                        body = "복원 정화가 끝나면 재개 대기 상태로 올라옵니다. 그 전에는 재개할 수 없습니다.",
                        tone = NoticeTone.WARN,
                    )
                }
            }
            HostMode.NORMAL -> {
                when {
                    status == null -> {
                        item {
                            NoticeBox(
                                title = "연결 상태 미확인",
                                body = "호스트 연결 상태를 아직 확인하지 못했습니다.",
                                icon = DsIcons.Info,
                            )
                        }
                    }
                    RemoteAlivePolicy.shouldShow(mode, desktopConnectionState) -> {
                        item {
                            RemoteAlivePanel(
                                qaNodeOnline = qaNodeOnline,
                                pendingApprovalCount = pendingApprovalCount,
                                pendingQaCount = pendingQaCount,
                                onOpenApprovals = onOpenApprovals,
                                onOpenQaList = onOpenQaList,
                            )
                        }
                    }
                    desktopConnectionState == DesktopConnectionState.CONNECTED -> {
                        item {
                            NoticeBox(
                                title = "정상 동작 중",
                                body = "원격 VM 호스트가 정상 모드로 실행 중입니다.",
                                icon = DsIcons.CheckCircle,
                            )
                        }
                    }
                    else -> {
                        item {
                            NoticeBox(
                                title = "데스크톱 연결 상태 미확인",
                                body = "원격 VM 호스트는 정상 모드이지만 데스크톱 연결 여부는 아직 확인되지 않았습니다.",
                                icon = DsIcons.Info,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun RemoteAlivePanel(
    qaNodeOnline: Boolean? = null,
    pendingApprovalCount: Int = 0,
    pendingQaCount: Int = 0,
    onOpenApprovals: (() -> Unit)? = null,
    onOpenQaList: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val summary = remember(qaNodeOnline) { RemoteAlivePolicy.build(qaNodeOnline) }
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        DsCard {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(DsIcons.Info, contentDescription = null, tint = tokens.fg4, modifier = Modifier.size(16.dp))
                Text(summary.titleKo, style = MaterialTheme.typography.labelLarge, color = tokens.fg3)
            }
            Text(summary.bodyKo, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
            summary.rows.forEachIndexed { idx, row ->
                if (idx > 0) HorizontalDivider(color = tokens.line)
                Row(
                    modifier = Modifier.fillMaxWidth().padding(vertical = AgentFlowSpacing.s1u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(if (row.alive) tokens.done else tokens.fg4),
                    )
                    Text(row.subjectKo, style = MaterialTheme.typography.bodyMedium, color = tokens.fg, modifier = Modifier.weight(1f))
                    Text(
                        row.statusKo,
                        style = MaterialTheme.typography.labelMedium,
                        color = if (row.alive) tokens.accessibleToneTextColor(StatusTone.DONE) else tokens.fg4,
                    )
                }
            }
        }
        if (pendingApprovalCount > 0 || pendingQaCount > 0) {
            SectionLabel("지금 나를 기다리는 것")
            if (pendingApprovalCount > 0) {
                DsCard(onClick = onOpenApprovals) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(DsIcons.Warning, contentDescription = null, tint = tokens.needs, modifier = Modifier.size(18.dp))
                            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                                Text("승인 대기 확인", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                                Text("${pendingApprovalCount}건이 결정을 기다리고 있습니다", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                            }
                        }
                        if (onOpenApprovals != null) {
                            Icon(DsIcons.Chevron, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(18.dp))
                        }
                    }
                }
            }
            if (pendingQaCount > 0) {
                DsCard(onClick = onOpenQaList) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(DsIcons.Shield, contentDescription = null, tint = tokens.needs, modifier = Modifier.size(18.dp))
                            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                                Text("모바일 QA 승인 대기", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                                Text("${pendingQaCount}건이 승인을 기다리고 있습니다", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                            }
                        }
                        if (onOpenQaList != null) {
                            Icon(DsIcons.Chevron, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(18.dp))
                        }
                    }
                }
            }
        }
        NoticeBox(
            title = summary.guardTitleKo,
            body = summary.guardBodyKo,
            icon = DsIcons.Lock,
            tone = NoticeTone.DANGER,
        )
    }
}

@Composable
fun QaEntryCard(
    pendingApprovalCount: Int,
    onOpenQaList: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = modifier, onClick = onOpenQaList) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                Text("모바일 QA", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                Text(
                    "승인 대기 요청과 플랫폼별 검증 결과·증거를 봅니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            if (pendingApprovalCount > 0) {
                StatusPill("승인 대기 $pendingApprovalCount", StatusTone.NEEDS)
            } else {
                Icon(DsIcons.Chevron, contentDescription = "모바일 QA 열기", tint = tokens.fg3, modifier = Modifier.size(20.dp))
            }
        }
    }
}

@Composable
fun QaListScreen(
    state: QaAndHostUiState,
    connected: Boolean,
    onSelectFilter: (QaListFilter) -> Unit,
    onRefresh: () -> Unit,
    onResumeHost: () -> Unit,
    onOpenHostDetail: () -> Unit,
    onOpenRequest: (QaRequest) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onReconnectExpired: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val allRequests = (state.requests as? Loadable.Loaded)?.value.orEmpty()
    val filtered = when (state.filter) {
        QaListFilter.ALL -> allRequests
        QaListFilter.NEEDS_APPROVAL -> allRequests.filter { it.state == QaRequestState.DRAFT && !it.isDiscarded }
        QaListFilter.UNFINISHED -> allRequests.filter { !it.isDiscarded && it.overallVerdict != QaOverallStatus.PASS }
    }

    ScreenList(modifier = modifier) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                BackHeader(
                    onBack = onBack,
                    label = "뒤로",
                    trailing = if (state.pendingApprovalCount > 0 || onReconnectExpired != null) {
                        {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (state.pendingApprovalCount > 0) {
                                    StatusPill("${state.pendingApprovalCount}", StatusTone.NEEDS)
                                }
                                if (onReconnectExpired != null) ConnectionExpiredButton(onReconnectExpired)
                            }
                        }
                    } else {
                        null
                    },
                )
                if (onReconnectExpired != null) ConnectionExpiredLine(onReconnectExpired)
            }
        }
        item { ScreenTitle("모바일 QA") }
        item {
            HostModeBanner(
                status = state.hostStatus,
                scope = state.activeScope,
                isResuming = state.isResumingHost,
                onResume = onResumeHost,
                onOpenDetail = onOpenHostDetail,
            )
        }
        if (!connected) {
            item {
                EmptyStateCard(
                    title = "연결된 Desk가 없습니다",
                    body = "호스트에 연결하면 모바일 QA 요청과 결과를 볼 수 있습니다.",
                )
            }
            return@ScreenList
        }
        item {
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                QaListFilter.entries.forEach { filter ->
                    val count = when (filter) {
                        QaListFilter.ALL -> allRequests.size
                        QaListFilter.NEEDS_APPROVAL -> allRequests.count { it.state == QaRequestState.DRAFT && !it.isDiscarded }
                        QaListFilter.UNFINISHED -> allRequests.count { !it.isDiscarded && it.overallVerdict != QaOverallStatus.PASS }
                    }
                    FilterPill(
                        label = "${filter.labelKo} $count",
                        selected = filter == state.filter,
                        onClick = { onSelectFilter(filter) },
                    )
                }
            }
        }
        if (state.isQaNodeOffline) {
            item {
                NoticeBox(
                    title = "QA 노드 오프라인",
                    body = "요청은 접수됩니다. 노드가 돌아와야 실행됩니다",
                    tone = NoticeTone.INFO,
                    emphasized = false,
                )
            }
        } else if (state.qaNodeOnline == true) {
            item {
                NoticeBox(
                    title = "QA 노드 연결됨",
                    body = "Mac QA 노드가 승인된 작업을 당겨갈 수 있습니다.",
                    icon = DsIcons.CheckCircle,
                    tone = NoticeTone.INFO,
                    emphasized = false,
                )
            }
        }
        val nodesWithSimulators = state.nodes.filter { it.simulators.isNotEmpty() }
        if (nodesWithSimulators.isNotEmpty()) {
            items(nodesWithSimulators.size, key = { "qa-node-sim-" + nodesWithSimulators[it].nodeId }) { idx ->
                val node = nodesWithSimulators[idx]
                DsCard(contentPadding = 12) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "${node.label} 시뮬레이터 · 기기",
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.fg,
                        )
                        StatusPill(
                            text = if (node.online) "온라인" else "오프라인",
                            tone = if (node.online) StatusTone.DONE else StatusTone.IDLE,
                        )
                    }
                    @OptIn(ExperimentalLayoutApi::class)
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    ) {
                        node.simulators.forEach { sim ->
                            val active = sim.state.equals("booted", ignoreCase = true) ||
                                sim.state.equals("online", ignoreCase = true) ||
                                sim.state.equals("running", ignoreCase = true)
                            StatusPill(
                                text = sim.displayLabel,
                                tone = if (active) StatusTone.DONE else StatusTone.IDLE,
                            )
                        }
                    }
                }
            }
        }
        when (val loadable = state.requests) {
            Loadable.Idle, Loadable.Loading -> item {
                Text("QA 요청 목록을 불러오는 중입니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            }
            is Loadable.Failed -> {
                if (onReconnectExpired == null || loadable.message != ConnectionExpiredNotice.MESSAGE_KO) {
                    item { NoticeBox("QA 요청을 불러오지 못했습니다", loadable.message, tone = NoticeTone.DANGER) }
                }
                item { PrimaryActionButton("다시 시도", onRefresh, Modifier.fillMaxWidth()) }
            }
            is Loadable.Loaded -> {
                if (filtered.isEmpty()) {
                    item {
                        EmptyStateCard(
                            title = "표시할 QA 요청이 없습니다",
                            body = "데스크톱에서 QA 요청을 만들면 여기에서 승인하고 결과를 확인할 수 있습니다.",
                        )
                    }
                }
                items(filtered.size, key = { filtered[it].requestId }) { index ->
                    val req = filtered[index]
                    DsCard(onClick = { onOpenRequest(req) }) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(req.cardKey, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            when {
                                req.isDiscarded -> StatusPill("버려짐", StatusTone.IDLE)
                                req.state == QaRequestState.DRAFT -> StatusPill("승인 대기", StatusTone.NEEDS)
                                else -> QaOverallBadge(req.overallVerdict)
                            }
                        }
                        Text(
                            "${req.commitSha.take(7)} · ${req.requiredPlatforms.joinToString(", ") { it.wire }}",
                            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg3,
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                "${req.suiteId} ${req.suiteVersion}",
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.fg4,
                            )
                            if (req.participants.isNotEmpty()) {
                                MonoTag("참여 봇 ${req.participants.size}")
                            }
                        }
                    }
                }
            }
        }
        item {
            NoticeBox(
                title = "여기서 새 요청을 만들지 않습니다",
                body = "커밋과 suite를 고르는 일은 데스크톱에서 합니다. 폰은 승인하고 결과를 봅니다.",
                icon = DsIcons.Info,
                tone = NoticeTone.DANGER,
            )
        }
    }
}

@Composable
fun QaDetailScreen(
    state: QaAndHostUiState,
    onSelectAttempt: (Int) -> Unit,
    onApprove: (QaRequest) -> Unit,
    onCancel: (String, QaPlatform, Int) -> Unit,
    onRerun: (String, QaPlatform) -> Unit,
    onLoadArtifact: (String, QaPlatform, Int, QaArtifact) -> Unit,
    onRetry: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onDiscard: (QaRequest) -> Unit = {},
    onReconnectExpired: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val scope = state.activeScope
    val loadedReq = (state.detail as? Loadable.Loaded)?.value
    val attemptNumbers = loadedReq?.attemptNumbers().orEmpty()
    val effectiveAttempt = state.selectedAttempt
        ?.takeIf { it in attemptNumbers }
        ?: attemptNumbers.maxOrNull()
        ?: 1

    ScreenList(modifier = modifier) {
        item {
            val statusPill: (@Composable () -> Unit)? = when {
                loadedReq == null -> null
                loadedReq.isDiscarded -> {
                    { StatusPill("버려짐", StatusTone.IDLE) }
                }
                loadedReq.state == QaRequestState.DRAFT -> {
                    { StatusPill("승인", StatusTone.NEEDS) }
                }
                else -> null
            }
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                BackHeader(
                    onBack = onBack,
                    label = "모바일 QA",
                    trailing = if (onReconnectExpired == null) {
                        statusPill
                    } else {
                        {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                statusPill?.invoke()
                                ConnectionExpiredButton(onReconnectExpired)
                            }
                        }
                    },
                )
                if (onReconnectExpired != null) ConnectionExpiredLine(onReconnectExpired)
            }
        }
        when (val detail = state.detail) {
            Loadable.Idle, Loadable.Loading -> {
                item { Text("QA 요청을 불러오는 중입니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3) }
            }
            is Loadable.Failed -> {
                if (onReconnectExpired == null || detail.message != ConnectionExpiredNotice.MESSAGE_KO) {
                    item { NoticeBox("QA 요청을 불러오지 못했습니다", detail.message, tone = NoticeTone.DANGER) }
                }
                item { PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth()) }
            }
            is Loadable.Loaded -> {
                val req = detail.value
                item {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                        ScreenTitle(
                            text = when {
                                req.isDiscarded -> "${req.cardKey} 초안 버려짐"
                                req.state == QaRequestState.DRAFT -> "모바일 QA 승인"
                                else -> "${req.cardKey} QA 결과"
                            },
                            subtitle = "${req.afRun} · ${req.commitSha.take(7)} · attempt $effectiveAttempt",
                        )
                    }
                }
                if (req.nodeOnline == false) {
                    item {
                        NoticeBox(
                            title = "QA 노드 오프라인",
                            body = "요청은 접수됩니다. 노드가 돌아와야 실행됩니다",
                            tone = NoticeTone.INFO,
                            emphasized = false,
                        )
                    }
                }
                if (req.state == QaRequestState.DRAFT && !req.isDiscarded) {
                    val summaryEntries = buildList {
                        add(AuthorityEntry("run", "${req.afRun} · ${req.cardKey}"))
                        add(AuthorityEntry("commit", req.commitSha.take(12)))
                        add(AuthorityEntry("suite", "${req.suiteId} ${req.suiteVersion}"))
                        add(AuthorityEntry("플랫폼", req.requiredPlatforms.joinToString(" · ") { it.label }))
                        if (req.participants.isNotEmpty()) {
                            add(AuthorityEntry("참여 봇", req.participants.joinToString(", ")))
                        }
                        add(AuthorityEntry("sha256", req.payloadSha256.take(16)))
                    }
                    item {
                        AuthoritySummaryCard(
                            headerTitle = "AgentFlow 검증 요약",
                            labelWidth = 86,
                            entries = summaryEntries,
                        )
                    }
                    if (req.effectiveBotNote.isNotBlank()) {
                        item {
                            BotProseCard(
                                text = req.effectiveBotNote,
                                headerLabel = "봇이 쓴 글 (참고용, 판정 입력 아님)",
                            )
                        }
                    }
                    if (QaActionPolicy.canApprove(scope, req)) {
                        item {
                            PrimaryActionButton(
                                label = if (state.isMutating) "승인 요청 중" else "승인하고 실행",
                                onClick = { onApprove(req) },
                                enabled = !state.isMutating && onReconnectExpired == null,
                                icon = DsIcons.Check,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                        if (QaActionPolicy.canDiscard(scope, req)) {
                            item {
                                SecondaryActionButton(
                                    label = "초안 버리기",
                                    onClick = { onDiscard(req) },
                                    enabled = !state.isMutating && onReconnectExpired == null,
                                    icon = DsIcons.Close,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                            }
                        }
                        item {
                            Text(
                                "생체 인증은 붙지 않습니다. 가상 기기에서 테스트를 돌리는 일이라 돈·삭제·자격 증명이 걸리지 않습니다.",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                            )
                        }
                    } else if (!MobileScope.isMobileOwner(scope)) {
                        item {
                            NoticeBox(
                                title = "보기만 권한입니다",
                                body = "읽기 전용 프로필에서는 승인·취소·다시 실행·초안 버리기 버튼이 표시되지 않으며 서버도 거절합니다.",
                                tone = NoticeTone.DANGER,
                            )
                        }
                    }
                    item {
                        NoticeBox(
                            title = "통과해도 머지·완료는 승인되지 않습니다",
                            body = "읽기 전용 프로필에서는 이 버튼 두 개가 아예 없고 서버도 거절합니다.",
                            icon = DsIcons.Shield,
                            tone = NoticeTone.DANGER,
                        )
                    }
                } else if (req.isDiscarded) {
                    item {
                        NoticeBox(
                            title = "버려진 초안입니다",
                            body = "이 QA 요청 초안은 종료되어 승인하거나 다시 실행할 수 없습니다.",
                            tone = NoticeTone.INFO,
                            emphasized = false,
                        )
                    }
                    item {
                        AuthoritySummaryCard(
                            headerTitle = "AgentFlow 검증 요약",
                            labelWidth = 86,
                            entries = listOf(
                                AuthorityEntry("run", "${req.afRun} · ${req.cardKey}"),
                                AuthorityEntry("commit", req.commitSha.take(12)),
                                AuthorityEntry("suite", "${req.suiteId} ${req.suiteVersion}"),
                                AuthorityEntry("플랫폼", req.requiredPlatforms.joinToString(" · ") { it.label }),
                            ),
                        )
                    }
                    item {
                        NoticeBox(
                            title = "통과해도 머지·완료는 승인되지 않습니다",
                            body = "버려진 초안은 실행되지 않으며 후속 승인을 만들지 않습니다.",
                            icon = DsIcons.Shield,
                            tone = NoticeTone.DANGER,
                        )
                    }
                } else {
                    item {
                        val ovShape = RoundedCornerShape(AgentFlowRadius.xl)
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .lift1Shadow(shape = ovShape, isDark = tokens.isDark)
                                .clip(ovShape)
                                .background(tokens.s1, ovShape)
                                .innerTopHighlight(highlightColor = tokens.hl, shape = ovShape, borderColor = tokens.line)
                                .padding(horizontal = AgentFlowLegacySpacing.dp17, vertical = AgentFlowLegacySpacing.dp15),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp13),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            QaOverallBadge(req.overallVerdict)
                            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp3)) {
                                Text(
                                    req.overallVerdict.labelKo,
                                    style = MaterialTheme.typography.headlineSmall.copy(fontWeight = FontWeight.Bold),
                                    color = tokens.fg,
                                )
                                Text(
                                    "하나라도 통과가 아니면 전체 통과가 아닙니다",
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.fg3,
                                )
                            }
                        }
                    }
                    if (req.participants.isNotEmpty()) {
                        item {
                            KeyValueRow("참여 봇", req.participants.joinToString(", "))
                        }
                    }
                    if (attemptNumbers.size > 1) {
                        item {
                            Row(
                                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            ) {
                                attemptNumbers.forEach { num ->
                                    FilterPill(
                                        label = "attempt $num",
                                        selected = num == effectiveAttempt,
                                        onClick = { onSelectAttempt(num) },
                                    )
                                }
                            }
                        }
                    }
                    item { SectionLabel("플랫폼별 결과 · attempt $effectiveAttempt") }
                    req.requiredPlatforms.forEach { platform ->
                        val platformAttempt = req.attemptFor(platform, effectiveAttempt)
                        item(key = "plat-${platform.wire}-$effectiveAttempt") {
                            QaPlatformCard(
                                request = req,
                                platform = platform,
                                attempt = platformAttempt,
                                scope = scope,
                                isMutating = state.isMutating,
                                onCancel = { att -> onCancel(req.requestId, platform, att.attempt) },
                                onRerun = { onRerun(req.requestId, platform) },
                            )
                        }
                        val isolatedArtifacts = req.artifactsFor(platform, effectiveAttempt).filter { it.isImage }
                        if (isolatedArtifacts.isNotEmpty()) {
                            item(key = "art-hdr-${platform.wire}-$effectiveAttempt") {
                                SectionLabel("${platform.label} 캡처 · attempt $effectiveAttempt")
                            }
                            items(
                                count = isolatedArtifacts.size,
                                key = { "art-${platform.wire}-$effectiveAttempt-${isolatedArtifacts[it].artifactId}" },
                            ) { idx ->
                                val artifact = isolatedArtifacts[idx]
                                val key = QaAndHostViewModel.artifactImageKey(req.requestId, platform, effectiveAttempt, artifact.artifactId)
                                LaunchedEffect(key) {
                                    onLoadArtifact(req.requestId, platform, effectiveAttempt, artifact)
                                }
                                QaArtifactCard(
                                    artifact = artifact,
                                    imageState = state.artifactImages[key],
                                )
                            }
                        }
                    }
                    item {
                        NoticeBox(
                            title = "증거는 세션이 있어야 열립니다",
                            body = "캡처는 자동으로 가려지지 않으며 (requestId, platform, attempt) 단위로 격리됩니다.",
                            icon = DsIcons.Lock,
                            tone = NoticeTone.DANGER,
                        )
                    }
                    item {
                        NoticeBox(
                            title = "통과해도 머지·완료는 승인되지 않습니다",
                            body = "생체 인증은 붙지 않습니다. QA 결과는 머지나 완료 승인을 대신하지 않습니다.",
                            icon = DsIcons.Shield,
                            tone = NoticeTone.DANGER,
                        )
                    }
                }
                item {
                    val manualRow = QaManualCheckPolicy.evaluate(req)
                    DsCard(borderColorOverride = tokens.needs.copy(alpha = 0.38f)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(manualRow.labelKo, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            StatusPill("수동 확인", StatusTone.NEEDS)
                        }
                        Text(manualRow.descriptionKo, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                        Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
                            manualRow.requiredChecksKo.forEach { check -> MonoTag(check) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun QaPlatformCard(
    request: QaRequest,
    platform: QaPlatform,
    attempt: QaAttempt?,
    scope: String,
    isMutating: Boolean,
    onCancel: (QaAttempt) -> Unit,
    onRerun: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val isUnknownOpen = attempt?.effectiveStatus() == QaOverallStatus.UNKNOWN
    val containerModifier = if (isUnknownOpen) {
        Modifier
            .fillMaxWidth()
            .dashedBorder(tokens.fg.copy(alpha = 0.26f), AgentFlowRadius.lg)
    } else {
        Modifier
            .fillMaxWidth()
            .lift1Shadow(shape = shape, isDark = tokens.isDark)
            .clip(shape)
            .background(tokens.s1, shape)
            .innerTopHighlight(highlightColor = tokens.hl, shape = shape, borderColor = tokens.line)
    }

    Column(modifier = containerModifier) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowLegacySpacing.dp13),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp11),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                Text(platform.label, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                val deviceLine = attempt?.result?.let { res ->
                    listOf(res.deviceName, res.osVersion).filter { it.isNotBlank() }.joinToString(" · ")
                }.orEmpty().ifBlank { "전용 가상 기기" }
                Text(deviceLine, style = MaterialTheme.typography.labelSmall, color = tokens.fg4)
            }
            if (attempt != null) {
                QaOverallBadge(attempt.effectiveStatus())
            } else {
                QaOverallBadge(QaOverallStatus.QUEUED)
            }
        }
        HorizontalDivider(thickness = 1.dp, color = tokens.line)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowLegacySpacing.dp13),
            verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp9),
        ) {
            attempt?.cancelStatusLabel(nodeOnline = request.nodeOnline ?: false)?.let { cancelLabel ->
                StatusPill(cancelLabel, if (attempt.state == QaJobState.CANCELLED) StatusTone.IDLE else StatusTone.NEEDS)
            }
            val blockedReason = attempt?.blockedReason()
            val rawReasonCode = attempt?.effectiveReasonCode()
            if (blockedReason != null || (!rawReasonCode.isNullOrBlank() && attempt?.effectiveStatus() == QaOverallStatus.BLOCKED)) {
                QaBlockedReasonCard(reason = blockedReason, rawCode = rawReasonCode.orEmpty())
            }
            val res = attempt?.result
            if (res != null) {
                val failureMessage = res.tests.firstOrNull { it.status == QaVerdict.FAIL }?.message
                if (!failureMessage.isNullOrBlank()) {
                    Text(
                        failureMessage,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.accessibleToneTextColor(StatusTone.FAILED),
                    )
                }
                KeyValueRow("필수 테스트", "${res.passedRequiredCount} / ${res.requiredTestIds.size}")
                res.failedStep?.let { KeyValueRow("막힌 단계", it) }
                if (blockedReason == null && rawReasonCode != null) {
                    KeyValueRow("사유", rawReasonCode)
                }
                if (res.artifactSha256.isNotBlank()) {
                    val hashMatchLabel = if (res.hashesMatch) "${res.artifactSha256.take(12)} = 같음" else "해시 불일치"
                    KeyValueRow("산출물 · 설치본", hashMatchLabel)
                }
            } else if (attempt != null) {
                KeyValueRow("작업 상태", attempt.state.labelKo)
            }
            attempt?.effectiveBindingChain(request.commitSha)?.let { chain ->
                QaBindingChainCard(chain = chain)
            }
            if (attempt != null && QaActionPolicy.canCancel(scope, attempt)) {
                DangerActionButton(
                    label = "취소",
                    onClick = { onCancel(attempt) },
                    enabled = !isMutating,
                    icon = DsIcons.Close,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (QaActionPolicy.canRerun(scope, request)) {
                SecondaryActionButton(
                    label = "${platform.label} 다시 실행",
                    onClick = onRerun,
                    enabled = !isMutating,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

@Composable
private fun QaBlockedReasonCard(
    reason: QaBlockedReason?,
    rawCode: String,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val refusalColor = tokens.accessibleToneTextColor(StatusTone.REFUSAL)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.refusal.copy(alpha = 0.10f), shape)
            .border(AgentFlowBorder.hairline, tokens.refusal.copy(alpha = 0.34f), shape)
            .padding(AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = reason?.labelKo ?: rawCode,
                style = MaterialTheme.typography.labelLarge,
                color = refusalColor,
            )
            if (rawCode.isNotBlank()) {
                MonoTag(rawCode)
            }
        }
        if (reason != null) {
            Text(
                text = reason.descriptionKo,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun QaBindingChainCard(chain: QaBindingChain) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val links = remember(chain) { chain.toSixLinks() }
    val statusTone = if (chain.matched) StatusTone.DONE else StatusTone.FAILED
    val borderColor = tokens.toneColor(statusTone).copy(alpha = 0.36f)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, borderColor, shape)
            .padding(AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "6고리 결속 사슬",
                style = MaterialTheme.typography.labelLarge,
                color = tokens.fg2,
            )
            StatusPill(
                text = if (chain.matched) "결속 일치" else "결속 불일치",
                tone = statusTone,
            )
        }
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            links.forEachIndexed { idx, link ->
                val linkTone = if (link.ok) StatusTone.DONE else StatusTone.FAILED
                val linkColor = tokens.accessibleToneTextColor(linkTone)
                val linkBg = tokens.toneColor(linkTone).copy(alpha = 0.12f)
                val linkBorder = tokens.toneColor(linkTone).copy(alpha = 0.35f)
                val pillShape = RoundedCornerShape(AgentFlowRadius.sm)
                Row(
                    modifier = Modifier
                        .background(linkBg, pillShape)
                        .border(AgentFlowBorder.hairline, linkBorder, pillShape)
                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "${link.stepNumber} ${link.titleKo}",
                        style = MaterialTheme.typography.labelSmall,
                        color = linkColor,
                    )
                    Text(
                        text = link.value,
                        style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                    if (idx < links.lastIndex) {
                        Text("→", style = MaterialTheme.typography.labelSmall, color = tokens.fg4)
                    }
                }
            }
        }
    }
}

@Composable
private fun QaArtifactCard(
    artifact: QaArtifact,
    imageState: EvidenceViewModel.ImageState?,
) {
    val tokens = AgentFlowTokens.colors
    DsCard {
        when (imageState) {
            is EvidenceViewModel.ImageState.Loaded -> {
                Image(
                    bitmap = imageState.bitmap,
                    contentDescription = "QA 캡처 · ${artifact.kind}",
                    modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(AgentFlowRadius.md)),
                    contentScale = ContentScale.FillWidth,
                )
                StatusPill("무결성 확인됨", StatusTone.DONE)
            }
            is EvidenceViewModel.ImageState.Failed -> {
                NoticeBox("캡처를 표시하지 못했습니다", imageState.message, tone = NoticeTone.DANGER)
            }
            else -> {
                Text("인증 세션으로 캡처를 불러오는 중입니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            }
        }
        KeyValueRow("종류", artifact.kind)
        KeyValueRow("sha256", artifact.sha256.take(16))
    }
}

@Composable
internal fun QaOverallBadge(status: QaOverallStatus, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val icon = when (status) {
        QaOverallStatus.PASS -> DsIcons.Check
        QaOverallStatus.FAIL -> DsIcons.Close
        QaOverallStatus.BLOCKED -> DsIcons.Shield
        QaOverallStatus.UNKNOWN -> DsIcons.Info
        QaOverallStatus.QUEUED -> DsIcons.GlyphQueued
    }
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    if (status == QaOverallStatus.UNKNOWN) {
        Row(
            modifier = modifier
                .dashedBorder(tokens.fg.copy(alpha = 0.34f), AgentFlowRadius.pill)
                .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowLegacySpacing.dp3),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(icon, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(13.dp))
            Text(status.labelKo, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
        }
        return
    }
    val toneColor = tokens.toneColor(status.tone)
    val textColor = tokens.accessibleToneTextColor(status.tone)
    Row(
        modifier = modifier
            .background(toneColor.copy(alpha = 0.16f), shape)
            .border(AgentFlowBorder.hairline, toneColor.copy(alpha = 0.40f), shape)
            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowLegacySpacing.dp3),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = textColor, modifier = Modifier.size(13.dp))
        Text(status.labelKo, style = MaterialTheme.typography.labelSmall, color = textColor)
    }
}

@Composable
fun StopHandoffScreen(
    runId: String,
    exitCode: Int?,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val resolvedCode = exitCode ?: 75
    val copy = RemoteAbortCopy.forExitCode(resolvedCode)
    val warnShape = RoundedCornerShape(AgentFlowRadius.lg)
    val cmdShape = RoundedCornerShape(AgentFlowRadius.md)
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "뒤로") }
        item { ScreenTitle("데스크톱으로 넘겼습니다", subtitle = runId) }
        item {
            if (resolvedCode == 75) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .dashedBorder(tokens.fg.copy(alpha = 0.30f), AgentFlowRadius.lg)
                        .padding(AgentFlowSpacing.s4u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    Text(copy.title, style = MaterialTheme.typography.titleMedium, color = tokens.fg2)
                    Text(copy.body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                    Text(copy.retryGuidance, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                }
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .lift1Shadow(shape = warnShape, isDark = tokens.isDark)
                        .clip(warnShape)
                        .background(tokens.s1, warnShape)
                        .background(tokens.needs.copy(alpha = 0.10f), warnShape)
                        .innerTopHighlight(
                            highlightColor = tokens.hl,
                            shape = warnShape,
                            borderColor = tokens.needs.copy(alpha = 0.46f),
                        )
                        .padding(AgentFlowLegacySpacing.dp15),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    Text(
                        copy.title,
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.accessibleToneTextColor(StatusTone.NEEDS),
                    )
                    Text(copy.body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                    Text(copy.retryGuidance, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                }
            }
        }
        item { SectionLabel("터미널에 붙여넣기") }
        item {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(cmdShape)
                    .background(tokens.sunk, cmdShape)
                    .border(AgentFlowBorder.hairline, tokens.line2, cmdShape)
                    .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowLegacySpacing.dp13),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("$", style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace), color = tokens.fg4)
                Text(
                    "af abort --run $runId",
                    style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg,
                )
            }
        }
        item {
            NoticeBox(
                title = "아직 멈추지 않았을 수 있습니다",
                body = "응답이 끊겨도 미접수로 단정하지 않습니다. 다시 연결된 뒤 보드 상태를 확인하세요.",
                tone = NoticeTone.DANGER,
            )
        }
    }
}
