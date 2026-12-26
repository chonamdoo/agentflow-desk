package com.agentflow.mobile.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotBrowserActivityState
import com.agentflow.mobile.core.model.BotBrowserCapabilityState
import com.agentflow.mobile.core.model.BotBrowserStepStatus
import com.agentflow.mobile.core.model.BotBrowserWallAlert
import com.agentflow.mobile.core.model.BotControlPolicy
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.coroutines.flow.StateFlow

@Composable
fun BotBrowserCapabilityRow(
    capability: BotBrowserCapabilityState,
    modifier: Modifier = Modifier,
) {
    if (!capability.readEnabled) return
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusPill(
            text = capability.capabilityPillKo,
            tone = if (capability.interactEnabled) StatusTone.NEEDS else StatusTone.HUMAN,
        )
        StatusPill(
            text = capability.availabilityPillKo,
            color = tokens.fg3,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BotBrowserActivityCard(
    botId: String,
    activity: BotBrowserActivityState,
    dismissedWallKeys: ImmutableSet<String>,
    screenshotsFlow: StateFlow<ImmutableMap<String, EvidenceViewModel.ImageState>>,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    isResolvingWall: Boolean,
    onLoadScreenshot: (String, String) -> Unit,
    onResolveWall: (action: String, runId: String?, wallKey: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (!activity.hasActivity) return
    val tokens = AgentFlowTokens.colors
    val screenshots by screenshotsFlow.collectAsStateWithLifecycle()
    var stepsExpanded by rememberSaveable(botId) { mutableStateOf(false) }
    var previewArtifactId by remember { mutableStateOf<String?>(null) }

    val activeWall = activity.activeWall?.takeUnless { wall ->
        wallKey(wall) in dismissedWallKeys
    }
    val latestArtifactId = activeWall?.artifactId ?: activity.latestScreenshot?.artifactId
    LaunchedEffect(botId, latestArtifactId) {
        if (!latestArtifactId.isNullOrBlank()) {
            onLoadScreenshot(botId, latestArtifactId)
        }
    }

    val latestStep = activity.steps.lastOrNull()
    val statusPill = when {
        activeWall != null -> "확인 필요" to StatusTone.NEEDS
        latestStep != null -> latestStep.status.labelKo to latestStep.status.tone
        else -> "브라우저 활성" to StatusTone.RUNNING
    }

    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
        // Server-authored Authority surface (`s2` + 1px inner top highlight + solid 20% fg hairline, r-lg)
        val authorityShape = RoundedCornerShape(AgentFlowRadius.lg)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(authorityShape)
                .background(tokens.s2, authorityShape)
                .innerTopHighlight(
                    highlightColor = tokens.hl,
                    shape = authorityShape,
                    borderColor = tokens.fg.copy(alpha = 0.20f),
                )
                .padding(AgentFlowSpacing.s3_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    modifier = Modifier.weight(1f),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(DsIcons.Shield, contentDescription = null, tint = tokens.fg2, modifier = Modifier.size(AgentFlowComponentSize.iconMd))
                    Text(
                        text = "NARA 검증 요약 · 내장 브라우저",
                        style = MaterialTheme.typography.labelLarge.copy(letterSpacing = 0.8.sp),
                        color = tokens.fg2,
                    )
                }
                StatusPill(text = statusPill.first, tone = statusPill.second)
            }

            val displayUrl = activeWall?.url ?: activity.currentUrl
            val displayOrigin = activeWall?.origin ?: activity.verifiedOrigin
            if (!displayUrl.isNullOrBlank() || !displayOrigin.isNullOrBlank()) {
                val urlShape = RoundedCornerShape(AgentFlowRadius.sm)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.sunk, urlShape)
                        .border(AgentFlowBorder.hairline, tokens.line, urlShape)
                        .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    if (!displayOrigin.isNullOrBlank()) {
                        Text(
                            text = "확인된 출처 · $displayOrigin",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg3,
                        )
                    }
                    if (!displayUrl.isNullOrBlank()) {
                        Text(
                            text = displayUrl,
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    activity.pageTitle?.takeIf { it.isNotBlank() }?.let { pageTitle ->
                        Text(
                            text = pageTitle,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg2,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }

            if (!latestArtifactId.isNullOrBlank()) {
                val imageState = screenshots["$botId:$latestArtifactId"]
                BrowserThumbnailBox(
                    imageState = imageState,
                    redacted = activity.latestScreenshot?.redacted == true,
                    onOpenPreview = { previewArtifactId = latestArtifactId },
                )
            }

            if (activity.steps.isNotEmpty()) {
                val trailShape = RoundedCornerShape(AgentFlowRadius.md)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.s1, trailShape)
                        .border(AgentFlowBorder.hairline, tokens.line, trailShape),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .clickable(role = Role.Button) { stepsExpanded = !stepsExpanded }
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "브라우저 단계 ${activity.steps.size}건 · ${activity.steps.takeLast(3).joinToString(" → ") { it.kind.labelKo }}",
                            style = MaterialTheme.typography.labelLarge,
                            color = tokens.fg2,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Icon(
                            if (stepsExpanded) DsIcons.ChevronDown else DsIcons.Chevron,
                            contentDescription = if (stepsExpanded) "단계 접기" else "단계 펼치기",
                            tint = tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                        )
                    }
                    AnimatedVisibility(visible = stepsExpanded) {
                        Column(
                            modifier = Modifier.padding(start = AgentFlowSpacing.s3u, end = AgentFlowSpacing.s3u, bottom = AgentFlowSpacing.s2_5u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        ) {
                            activity.steps.forEach { step ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = "${step.kind.labelKo} · ${step.origin.ifBlank { step.url }}",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = tokens.fg2,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.weight(1f),
                                    )
                                    StatusPill(step.status.labelKo, step.status.tone)
                                }
                            }
                        }
                    }
                }
            }
        }

        // Untrusted web extract separation (4% fg tint + dashed 22% fg border + mono)
        activity.untrustedExtracts.forEach { extract ->
            BotProseCard(
                text = extract,
                headerLabel = "웹에서 읽어온 내용 (참고용, 판단 근거 아님)",
            )
        }

        // CAPTCHA / Sign-in / 2FA Wall Banner (--ember left accent + 확인 필요, ZERO bypass button)
        if (activeWall != null) {
            var postponedWall by rememberSaveable { mutableStateOf<String?>(null) }
            if (postponedWall == wallKey(activeWall)) {
                PostponedWallRow(activeWall.wallKind.labelKo) { postponedWall = null }
            } else {
                BotBrowserWallCard(
                    wall = activeWall,
                    canResolve = BotControlPolicy.canResolveBrowserWall(scope, estopActive, hostMode),
                    isResolving = isResolvingWall,
                    scope = scope,
                    estopActive = estopActive,
                    onFinish = { onResolveWall("finish", activeWall.runId, wallKey(activeWall)) },
                    onAbort = { onResolveWall("abort", activeWall.runId, wallKey(activeWall)) },
                    onLater = { postponedWall = wallKey(activeWall) },
                )
            }
        }
    }

    val openArtifact = previewArtifactId
    if (openArtifact != null) {
        val fullState = screenshots["$botId:$openArtifact"]
        AgentFlowModalBottomSheet(onDismissRequest = { previewArtifactId = null }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .sheetScrollBarrier()
                    .verticalScroll(rememberScrollState())
                    .navigationBarsPadding()
                    .padding(horizontal = AgentFlowSpacing.s5u)
                    .padding(bottom = AgentFlowSpacing.s7u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                Text("브라우저 화면 미리보기", style = MaterialTheme.typography.titleLarge, color = tokens.fg)
                activity.currentUrl?.let {
                    Text(
                        it,
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg3,
                    )
                }
                when (fullState) {
                    is EvidenceViewModel.ImageState.Loaded -> {
                        Image(
                            bitmap = fullState.bitmap,
                            contentDescription = "브라우저 화면",
                            contentScale = ContentScale.Fit,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = AgentFlowComponentSize.composerPanel)
                                .clip(RoundedCornerShape(AgentFlowRadius.lg)),
                        )
                    }
                    is EvidenceViewModel.ImageState.Failed -> {
                        NoticeBox("화면을 불러오지 못했습니다", fullState.message, tone = NoticeTone.DANGER)
                    }
                    else -> {
                        Box(
                            modifier = Modifier.fillMaxWidth().heightIn(min = AgentFlowSpacing.s9u * 2),
                            contentAlignment = Alignment.Center,
                        ) {
                            CircularProgressIndicator()
                        }
                    }
                }
                SecondaryActionButton(
                    label = "닫기",
                    onClick = { previewArtifactId = null },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

@Composable
private fun BrowserThumbnailBox(
    imageState: EvidenceViewModel.ImageState?,
    redacted: Boolean,
    onOpenPreview: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val thumbShape = RoundedCornerShape(AgentFlowRadius.md)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowSpacing.s9u * 2, max = AgentFlowSpacing.s9u * 2 + AgentFlowSpacing.s8u)
            .clip(thumbShape)
            .background(tokens.sunk, thumbShape)
            .border(AgentFlowBorder.hairline, tokens.line, thumbShape)
            .clickable(role = Role.Button, onClick = onOpenPreview),
        contentAlignment = Alignment.Center,
    ) {
        when (imageState) {
            is EvidenceViewModel.ImageState.Loaded -> {
                Image(
                    bitmap = imageState.bitmap,
                    contentDescription = "브라우저 화면 캡처 (눌러서 크게 보기)",
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxWidth().heightIn(min = AgentFlowSpacing.s9u * 2, max = AgentFlowSpacing.s9u * 2 + AgentFlowSpacing.s8u),
                )
            }
            is EvidenceViewModel.ImageState.Failed -> {
                Text(
                    text = imageState.message,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier.padding(AgentFlowSpacing.s3u),
                )
            }
            else -> {
                Text(
                    text = "화면을 불러오는 중…",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }
        if (redacted) {
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(AgentFlowSpacing.s2u),
            ) {
                StatusPill("민감 입력 가려짐", StatusTone.SEALED)
            }
        }
    }
}

@Composable
private fun PostponedWallRow(kind: String, onOpen: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .clickable(role = Role.Button, onClickLabel = "다시 펴기", onClick = onOpen)
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u)
            .testTag("bot-browser-wall-postponed"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            "나중에 하기로 했어요 · $kind",
            Modifier.weight(1f),
            style = MaterialTheme.typography.titleSmall,
            color = tokens.fg,
        )
        Icon(DsIcons.ChevronDown, contentDescription = null, tint = tokens.fg2, modifier = Modifier.size(AgentFlowComponentSize.iconSm))
    }
}

@Composable
private fun BotBrowserWallCard(
    wall: BotBrowserWallAlert,
    canResolve: Boolean,
    isResolving: Boolean,
    scope: String,
    estopActive: Boolean,
    onFinish: () -> Unit,
    onAbort: () -> Unit,
    onLater: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(IntrinsicSize.Min)
            .clip(shape)
            .background(tokens.s1, shape)
            .innerTopHighlight(
                highlightColor = tokens.hl,
                shape = shape,
                borderColor = tokens.needs.copy(alpha = 0.44f),
            ),
    ) {
        Box(
            modifier = Modifier
                .width(AgentFlowBorder.thick)
                .fillMaxHeight()
                .background(tokens.needs),
        )
        Column(
            modifier = Modifier
                .weight(1f)
                .padding(AgentFlowSpacing.s3_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                StatusPill("확인 필요", StatusTone.NEEDS)
                Text(wall.wallKind.labelKo, style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
            }
            Text(
                text = wall.headlineKo,
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
            )
            if (wall.url.isNotBlank()) {
                Text(
                    text = wall.url,
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                text = BotBrowserWallAlert.GUIDE_KO,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
            )
            if (!canResolve) {
                val reason = when {
                    estopActive -> "전체 봇 멈춤 상태에서는 브라우저 작업을 조작할 수 없습니다."
                    scope == "mobile:readonly" -> "보기만 권한에서는 브라우저 작업을 끝낼 수 없습니다."
                    else -> "현재 호스트 상태에서는 브라우저 작업을 조작할 수 없습니다."
                }
                Text(reason, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
            } else {
                PrimaryActionButton(
                    label = BotBrowserWallAlert.FINISH_LABEL_KO,
                    onClick = onFinish,
                    enabled = !isResolving,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                if (canResolve) {
                    SecondaryActionButton(
                        label = BotBrowserWallAlert.ABORT_LABEL_KO,
                        onClick = onAbort,
                        enabled = !isResolving,
                        modifier = Modifier.weight(1f),
                    )
                }
                SecondaryActionButton(
                    label = BotBrowserWallAlert.LATER_LABEL_KO,
                    onClick = onLater,
                    enabled = !isResolving,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

private fun wallKey(wall: BotBrowserWallAlert): String =
    "${wall.botId}:${wall.runId ?: "session"}:${wall.atEpochMs}"
