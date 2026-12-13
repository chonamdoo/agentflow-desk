package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.update.AppReleaseChannel
import com.agentflow.mobile.update.AppReleaseLastKnownStatus
import com.agentflow.mobile.update.AppReleasePhase
import com.agentflow.mobile.update.AppReleaseUpdateUiState

private val UpdateDownloadIcon: ImageVector by lazy {
    val builder = ImageVector.Builder(
        name = "app-update-download",
        defaultWidth = 24.dp,
        defaultHeight = 24.dp,
        viewportWidth = 24f,
        viewportHeight = 24f,
    )
    listOf(
        "M12 3v12m-5-5 5 5 5-5",
        "M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4",
    ).forEach { pathData ->
        builder.addPath(
            pathData = PathParser().parsePathString(pathData).toNodes(),
            stroke = SolidColor(Color.Black),
            strokeLineWidth = 1.8f,
            strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
        )
    }
    builder.build()
}

private val UpdateClockIcon: ImageVector by lazy {
    val builder = ImageVector.Builder(
        name = "app-update-clock",
        defaultWidth = 24.dp,
        defaultHeight = 24.dp,
        viewportWidth = 24f,
        viewportHeight = 24f,
    )
    listOf(
        "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0Z",
        "M12 7v5l3 2",
    ).forEach { pathData ->
        builder.addPath(
            pathData = PathParser().parsePathString(pathData).toNodes(),
            stroke = SolidColor(Color.Black),
            strokeLineWidth = 1.75f,
            strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
        )
    }
    builder.build()
}

private val GooglePlayUpdateSteps = listOf(
    "Google Play에서 AgentFlow를 여세요.",
    "업데이트를 누르고 설치가 끝나면 앱을 다시 여세요.",
    "버튼이 없다면 이 기기에 아직 배포되지 않았을 수 있어요.",
)

@Composable
fun AppUpdateHomeNoticeBanner(
    versionName: String,
    onOpenUpdates: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val accent = tokens.merged
    val wash = accent.copy(alpha = 0.15f)
    val shape = RoundedCornerShape(AgentFlowRadius.lg)

    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowSpacing.s8u)
            .testTag("app-update-home-notice")
            .clip(shape)
            .background(wash, shape)
            .then(
                if (focused) {
                    Modifier.border(2.dp, accent, shape)
                } else {
                    Modifier
                },
            )
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClickLabel = "새 버전 $versionName 확인",
                onClick = onOpenUpdates,
            )
            .padding(horizontal = AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(9.dp),
    ) {
        Icon(
            imageVector = UpdateDownloadIcon,
            contentDescription = null,
            tint = accent,
            modifier = Modifier.size(AgentFlowSpacing.s5u),
        )
        Text(
            text = "새 버전 $versionName",
            style = MaterialTheme.typography.bodyMedium.copy(
                fontSize = 14.sp,
                lineHeight = 21.sp,
                fontWeight = FontWeight.SemiBold,
            ),
            color = accent,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Icon(
            imageVector = DsIcons.Chevron,
            contentDescription = null,
            tint = accent,
            modifier = Modifier
                .size(AgentFlowSpacing.s5u)
                .testTag("app-update-home-notice-arrow"),
        )
    }
}

@Composable
fun AppDeviceConnectionUpdateEntryRow(
    installedVersion: String,
    availableVersion: String?,
    onOpenUpdates: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val accent = tokens.merged
    val shape = RoundedCornerShape(20.dp)
    val subtitle = if (!availableVersion.isNullOrBlank()) {
        "현재 $installedVersion · 새 버전 $availableVersion"
    } else {
        "이 휴대폰에 설치한 버전 확인 · $installedVersion"
    }

    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 68.dp)
            .testTag("app-update-device-entry")
            .clip(shape)
            .background(tokens.s1, shape)
            .border(
                width = if (focused) 2.dp else AgentFlowBorder.hairline,
                color = if (focused) accent else tokens.line,
                shape = shape,
            )
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClickLabel = "앱 업데이트 열기",
                onClick = onOpenUpdates,
            )
            .padding(horizontal = 13.dp, vertical = 11.dp),
        horizontalArrangement = Arrangement.spacedBy(11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(34.dp)
                .clip(RoundedCornerShape(AgentFlowRadius.lg))
                .background(accent.copy(alpha = 0.15f)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = DsIcons.Layers,
                contentDescription = null,
                tint = accent,
                modifier = Modifier.size(19.dp),
            )
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Text(
                text = "앱 업데이트",
                style = MaterialTheme.typography.titleMedium.copy(fontSize = 15.sp),
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodyMedium.copy(fontSize = 12.5.sp, lineHeight = 18.sp),
                color = tokens.fg3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Icon(
            imageVector = DsIcons.Chevron,
            contentDescription = null,
            tint = tokens.fg3,
            modifier = Modifier.size(17.dp),
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AppReleaseUpdateScreen(
    state: AppReleaseUpdateUiState,
    onCheckForUpdates: () -> Unit,
    onToggleReleaseNotes: () -> Unit,
    onOpenGuideSheet: () -> Unit,
    onCloseGuideSheet: () -> Unit,
    onToggleDefer: () -> Unit,
    onToggleAlerts: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .testTag("app-update-screen"),
    ) {
        AppReleaseHeader(onBack = onBack)
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(
                    start = AgentFlowSpacing.s4u,
                    end = AgentFlowSpacing.s4u,
                    top = AgentFlowSpacing.s1u,
                    bottom = 22.dp,
                ),
        ) {
            AppReleaseUpdateCard(
                state = state,
                onCheckForUpdates = onCheckForUpdates,
                onToggleReleaseNotes = onToggleReleaseNotes,
                onOpenGuideSheet = onOpenGuideSheet,
                onToggleDefer = onToggleDefer,
                modifier = Modifier.padding(top = AgentFlowSpacing.s2u, bottom = 22.dp),
            )
            AppReleaseAlertToggleCard(
                alertsEnabled = state.alertsEnabled,
                onToggleAlerts = onToggleAlerts,
            )
        }
    }

    val available = state.availableRelease
    if (state.isGuideSheetOpen && available != null) {
        AgentFlowModalBottomSheet(
            onDismissRequest = onCloseGuideSheet,
        ) {
            GooglePlayUpdateGuideSheetContent(
                channel = available.channel,
                versionName = available.versionName,
                onClose = onCloseGuideSheet,
            )
        }
    }
}

@Composable
private fun AppReleaseHeader(
    onBack: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 62.dp)
            .testTag("app-update-header")
            .padding(horizontal = 14.dp, vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(44.dp)
                .testTag("app-update-back-button")
                .clip(CircleShape)
                .background(tokens.s2, CircleShape)
                .then(
                    if (focused) {
                        Modifier.border(2.dp, tokens.merged, CircleShape)
                    } else {
                        Modifier
                    },
                )
                .clickable(
                    interactionSource = interactionSource,
                    indication = null,
                    role = Role.Button,
                    onClickLabel = "뒤로",
                    onClick = onBack,
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = DsIcons.Back,
                contentDescription = "뒤로",
                tint = tokens.fg,
                modifier = Modifier.size(22.dp),
            )
        }
        Text(
            text = "앱 업데이트",
            style = MaterialTheme.typography.headlineSmall.copy(
                fontSize = 19.sp,
                lineHeight = 28.sp,
                fontWeight = FontWeight.Bold,
            ),
            color = tokens.fg,
            maxLines = 1,
            modifier = Modifier.testTag("app-update-header-title"),
        )
        Spacer(modifier = Modifier.width(44.dp))
    }
}

@Composable
fun AppReleaseUpdateCard(
    state: AppReleaseUpdateUiState,
    onCheckForUpdates: () -> Unit,
    onToggleReleaseNotes: () -> Unit,
    onOpenGuideSheet: () -> Unit,
    onToggleDefer: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val accent = tokens.merged
    val wash = accent.copy(alpha = 0.15f)
    val soft = tokens.fg3.copy(alpha = 0.14f)
    val primaryBg = accent
    val primaryFg = if (tokens.isDark) tokens.bg else tokens.s1
    val cardShape = RoundedCornerShape(20.dp)
    val phase = state.phase
    val available = state.availableRelease
    val isChecking = phase is AppReleasePhase.Checking
    val isError = phase is AppReleasePhase.Error
    val isCurrent = phase is AppReleasePhase.Current
    val isAvailable = phase is AppReleasePhase.Available

    val statusTitle = when (phase) {
        AppReleasePhase.Checking -> "새 버전을 확인하고 있어요"
        is AppReleasePhase.Error -> "버전을 확인하지 못했어요"
        is AppReleasePhase.Current -> "최신 버전입니다"
        is AppReleasePhase.Available -> "새 버전이 있습니다"
        AppReleasePhase.Idle -> "버전 확인 전이에요"
    }
    val statusCopy = when (phase) {
        AppReleasePhase.Checking -> "잠시만 기다려 주세요."
        is AppReleasePhase.Error -> {
            val base = "현재 버전을 계속 사용할 수 있어요. 연결을 확인하고 다시 시도하세요."
            val detail = phase.detail?.takeIf { it.isNotBlank() }
            if (detail != null) "$base\n$detail" else base
        }
        is AppReleasePhase.Current -> "방금 확인했어요."
        is AppReleasePhase.Available -> phase.release.summary.ifBlank {
            "Google Play에서 새 버전을 확인할 수 있어요."
        }
        AppReleasePhase.Idle -> "현재 설치된 빌드와 Google Play 배포 정보를 비교합니다."
    }
    val markIcon = when (phase) {
        is AppReleasePhase.Current -> DsIcons.Check
        is AppReleasePhase.Error -> DsIcons.Warning
        AppReleasePhase.Checking,
        is AppReleasePhase.Available,
        AppReleasePhase.Idle,
        -> UpdateDownloadIcon
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("app-update-release-card")
            .clip(cardShape)
            .background(tokens.s1, cardShape)
            .border(AgentFlowBorder.hairline, tokens.line2, cardShape)
            .padding(18.dp),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s4u),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("app-update-card-top"),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "AgentFlow · Android",
                style = MaterialTheme.typography.bodyMedium.copy(
                    fontSize = 14.sp,
                    lineHeight = 22.sp,
                    fontWeight = FontWeight.SemiBold,
                ),
                color = tokens.fg,
            )
            Text(
                text = state.sourceBadgeLabel,
                style = MaterialTheme.typography.labelMedium.copy(
                    fontSize = 12.sp,
                    lineHeight = 18.sp,
                    fontWeight = FontWeight.Medium,
                ),
                color = tokens.fg3,
                modifier = Modifier.testTag("app-update-source-badge"),
            )
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("app-update-status-body")
                .semantics { liveRegion = LiveRegionMode.Polite },
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(46.dp)
                    .testTag("app-update-status-mark")
                    .clip(RoundedCornerShape(15.dp))
                    .background(if (isError) soft else wash),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = markIcon,
                    contentDescription = null,
                    tint = if (isError) tokens.fg else accent,
                    modifier = Modifier.size(AgentFlowSpacing.s5u),
                )
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = statusTitle,
                    style = MaterialTheme.typography.headlineSmall.copy(
                        fontSize = 18.sp,
                        lineHeight = 25.sp,
                        fontWeight = FontWeight.Bold,
                    ),
                    color = tokens.fg,
                    modifier = Modifier.testTag("app-update-status-title"),
                )
                Row(
                    modifier = Modifier
                        .padding(top = AgentFlowSpacing.s1u)
                        .testTag("app-update-version-row"),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "현재 ${state.installedBuild.versionName}",
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontSize = 14.sp,
                            lineHeight = 22.sp,
                            fontFeatureSettings = "tnum",
                        ),
                        color = tokens.fg3,
                    )
                    if (isAvailable && available != null) {
                        Text(
                            text = "→",
                            style = MaterialTheme.typography.bodyMedium.copy(
                                fontSize = 14.sp,
                                lineHeight = 22.sp,
                            ),
                            color = tokens.fg3,
                        )
                        Text(
                            text = available.versionName,
                            style = MaterialTheme.typography.bodyMedium.copy(
                                fontSize = 14.sp,
                                lineHeight = 22.sp,
                                fontWeight = FontWeight.Bold,
                                fontFeatureSettings = "tnum",
                            ),
                            color = accent,
                            modifier = Modifier.testTag("app-update-target-version"),
                        )
                    }
                }
            }
        }

        Text(
            text = statusCopy,
            style = MaterialTheme.typography.bodyMedium.copy(
                fontSize = 14.sp,
                lineHeight = 22.sp,
            ),
            color = tokens.fg3,
            modifier = Modifier.testTag("app-update-status-copy"),
        )

        if (isError && state.lastSuccess != null) {
            val lastLabel = when (state.lastSuccess.status) {
                AppReleaseLastKnownStatus.CURRENT -> "이전 확인 기록: 최신 버전으로 확인됨"
                AppReleaseLastKnownStatus.AVAILABLE -> {
                    val v = state.lastSuccess.availableVersionName.orEmpty()
                    if (v.isNotBlank()) "이전 확인 기록: 새 버전 $v 확인됨" else "이전 확인 기록 있음"
                }
            }
            Text(
                text = lastLabel,
                style = MaterialTheme.typography.labelMedium.copy(fontSize = 12.sp, lineHeight = 18.sp),
                color = tokens.fg3,
                modifier = Modifier.testTag("app-update-last-success-note"),
            )
        }

        if (isAvailable && available != null) {
            ReleaseNotesSection(
                expanded = state.isReleaseNotesExpanded,
                notes = available.releaseNotes,
                onToggle = onToggleReleaseNotes,
            )
        }

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("app-update-controls"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            when {
                isAvailable && available != null -> {
                    ReleaseActionButton(
                        label = "${available.channel.labelKo} 업데이트 안내",
                        isPrimary = true,
                        primaryBg = primaryBg,
                        primaryFg = primaryFg,
                        focusRing = accent,
                        onClick = onOpenGuideSheet,
                        modifier = Modifier.testTag("app-update-guide-button"),
                    )
                    ReleaseActionButton(
                        label = if (state.isDeferredForAvailable) "알림 숨기기 취소" else "나중에",
                        isPrimary = false,
                        primaryBg = primaryBg,
                        primaryFg = primaryFg,
                        focusRing = accent,
                        onClick = onToggleDefer,
                        modifier = Modifier.testTag("app-update-later-button"),
                    )
                }
                isChecking -> {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = AgentFlowSpacing.s8u)
                            .testTag("app-update-checking-label"),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        Text(
                            text = "확인 중…",
                            style = MaterialTheme.typography.bodyMedium.copy(
                                fontSize = 14.sp,
                                lineHeight = 22.sp,
                                fontWeight = FontWeight.Medium,
                            ),
                            color = tokens.fg3,
                        )
                    }
                }
                else -> {
                    ReleaseActionButton(
                        label = if (isError) "다시 시도" else "업데이트 확인",
                        isPrimary = true,
                        primaryBg = primaryBg,
                        primaryFg = primaryFg,
                        focusRing = accent,
                        onClick = onCheckForUpdates,
                        modifier = Modifier.testTag(if (isError) "app-update-retry-button" else "app-update-check-button"),
                    )
                }
            }
        }

        if (isAvailable && state.isDeferredForAvailable) {
            Text(
                text = "이번에 앱을 사용하는 동안 알림을 숨겼어요.",
                style = MaterialTheme.typography.bodyMedium.copy(fontSize = 14.sp, lineHeight = 22.sp),
                color = tokens.fg3,
                modifier = Modifier.testTag("app-update-deferred-copy"),
            )
        }
    }
}

@Composable
private fun ReleaseNotesSection(
    expanded: Boolean,
    notes: List<String>,
    onToggle: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()

    Column(modifier = Modifier.fillMaxWidth()) {
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 46.dp)
                .testTag("app-update-release-summary")
                .then(
                    if (focused) {
                        Modifier.border(2.dp, tokens.merged, RoundedCornerShape(AgentFlowRadius.sm))
                    } else {
                        Modifier
                    },
                )
                .clickable(
                    interactionSource = interactionSource,
                    indication = null,
                    role = Role.Button,
                    onClickLabel = if (expanded) "변경 내용 접기" else "변경 내용 펼치기",
                    onClick = onToggle,
                )
                .padding(end = 6.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "변경 내용",
                style = MaterialTheme.typography.bodyMedium.copy(
                    fontSize = 14.sp,
                    lineHeight = 22.sp,
                    fontWeight = FontWeight.SemiBold,
                ),
                color = tokens.fg,
            )
            Icon(
                imageVector = if (expanded) DsIcons.ChevronDown else DsIcons.Chevron,
                contentDescription = null,
                tint = tokens.fg,
                modifier = Modifier
                    .size(AgentFlowSpacing.s5u)
                    .testTag("app-update-release-chevron"),
            )
        }
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)

        if (expanded) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("app-update-release-notes-list")
                    .padding(start = 21.dp, top = AgentFlowSpacing.s3u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                val displayItems = notes.ifEmpty { listOf("스토어에서 제공한 변경 내용이 없습니다.") }
                displayItems.forEachIndexed { index, item ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("app-update-release-note-$index"),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Text(
                            text = "•",
                            style = MaterialTheme.typography.bodyMedium.copy(fontSize = 14.sp, lineHeight = 22.sp),
                            color = tokens.fg3,
                        )
                        Text(
                            text = item,
                            style = MaterialTheme.typography.bodyMedium.copy(fontSize = 14.sp, lineHeight = 22.sp),
                            color = tokens.fg3,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ReleaseActionButton(
    label: String,
    isPrimary: Boolean,
    primaryBg: Color,
    primaryFg: Color,
    focusRing: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val shape = RoundedCornerShape(AgentFlowRadius.lg)

    Box(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowSpacing.s8u)
            .clip(shape)
            .background(if (isPrimary) primaryBg else Color.Transparent, shape)
            .then(
                if (focused) {
                    Modifier.border(2.dp, focusRing, shape)
                } else {
                    Modifier
                },
            )
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClickLabel = label,
                onClick = onClick,
            )
            .padding(horizontal = AgentFlowSpacing.s4u),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium.copy(
                fontSize = 14.sp,
                lineHeight = 21.sp,
                fontWeight = FontWeight.SemiBold,
            ),
            color = if (isPrimary) primaryFg else tokens.fg3,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
fun AppReleaseAlertToggleCard(
    alertsEnabled: Boolean,
    onToggleAlerts: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val accent = tokens.merged
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val cardShape = RoundedCornerShape(20.dp)
    val stateText = if (alertsEnabled) "켬" else "끔"

    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 68.dp)
            .testTag("app-update-alert-toggle")
            .clip(cardShape)
            .background(tokens.s1, cardShape)
            .border(
                width = if (focused) 2.dp else AgentFlowBorder.hairline,
                color = if (focused) accent else tokens.line,
                shape = cardShape,
            )
            .semantics {
                stateDescription = stateText
                contentDescription = "새 버전 알림 $stateText"
            }
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Switch,
                onClickLabel = "새 버전 알림 전환",
                onClick = onToggleAlerts,
            )
            .padding(horizontal = 10.dp, vertical = 11.dp),
        horizontalArrangement = Arrangement.spacedBy(9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(30.dp)
                .clip(RoundedCornerShape(AgentFlowRadius.lg))
                .background(accent.copy(alpha = 0.15f)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = UpdateClockIcon,
                contentDescription = null,
                tint = accent,
                modifier = Modifier.size(18.dp),
            )
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Text(
                text = "새 버전 알림",
                style = MaterialTheme.typography.titleMedium.copy(
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                    fontWeight = FontWeight.SemiBold,
                ),
                color = tokens.fg,
            )
            Text(
                text = "홈에서 새 버전을 알려 드려요.",
                style = MaterialTheme.typography.bodyMedium.copy(
                    fontSize = 12.sp,
                    lineHeight = 17.sp,
                ),
                color = tokens.fg3,
            )
        }
        Box(
            modifier = Modifier
                .testTag("app-update-alert-pill")
                .clip(RoundedCornerShape(AgentFlowSpacing.s2u))
                .background(if (alertsEnabled) accent.copy(alpha = 0.18f) else tokens.s2)
                .padding(horizontal = 7.dp, vertical = 5.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = stateText,
                style = MaterialTheme.typography.labelMedium.copy(
                    fontSize = 11.sp,
                    lineHeight = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                ),
                color = if (alertsEnabled) accent else tokens.fg3,
            )
        }
    }
}

@Composable
fun GooglePlayUpdateGuideSheetContent(
    channel: AppReleaseChannel,
    versionName: String,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val accent = tokens.merged
    val closeInteraction = remember { MutableInteractionSource() }
    val closeFocused by closeInteraction.collectIsFocusedAsState()
    val confirmInteraction = remember { MutableInteractionSource() }
    val confirmFocused by confirmInteraction.collectIsFocusedAsState()
    val sheetShape = RoundedCornerShape(
        topStart = AgentFlowRadius.sheetTop,
        topEnd = AgentFlowRadius.sheetTop,
    )
    val confirmShape = RoundedCornerShape(15.dp)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("app-update-install-sheet")
            .clip(sheetShape)
            .background(tokens.s1, sheetShape)
            .navigationBarsPadding()
            .padding(
                start = AgentFlowSpacing.s5u,
                end = AgentFlowSpacing.s5u,
                top = AgentFlowSpacing.s2u,
                bottom = AgentFlowSpacing.s6u,
            ),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = AgentFlowSpacing.s3u),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "${channel.labelKo}에서 업데이트",
                style = MaterialTheme.typography.headlineSmall.copy(
                    fontSize = 20.sp,
                    lineHeight = 28.sp,
                    fontWeight = FontWeight.Bold,
                ),
                color = tokens.fg,
                modifier = Modifier
                    .weight(1f)
                    .testTag("app-update-install-title"),
            )
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .testTag("app-update-install-close")
                    .clip(CircleShape)
                    .background(tokens.s2, CircleShape)
                    .then(
                        if (closeFocused) {
                            Modifier.border(2.dp, accent, CircleShape)
                        } else {
                            Modifier
                        },
                    )
                    .clickable(
                        interactionSource = closeInteraction,
                        indication = null,
                        role = Role.Button,
                        onClickLabel = "닫기",
                        onClick = onClose,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = DsIcons.Close,
                    contentDescription = "닫기",
                    tint = tokens.fg,
                    modifier = Modifier.size(22.dp),
                )
            }
        }

        Text(
            text = "${channel.labelKo} · $versionName",
            style = MaterialTheme.typography.titleMedium.copy(
                fontSize = 15.sp,
                lineHeight = 23.sp,
                fontWeight = FontWeight.Bold,
            ),
            color = tokens.fg,
            modifier = Modifier
                .padding(top = AgentFlowSpacing.s3u)
                .testTag("app-update-install-channel"),
        )

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = AgentFlowSpacing.s1u, top = AgentFlowSpacing.s4u, bottom = 22.dp),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            GooglePlayUpdateSteps.forEachIndexed { index, step ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("app-update-install-step-$index"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.Top,
                ) {
                    Text(
                        text = "${index + 1}.",
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontSize = 15.sp,
                            lineHeight = 23.sp,
                            fontFeatureSettings = "tnum",
                        ),
                        color = tokens.fg3,
                    )
                    Text(
                        text = step,
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontSize = 15.sp,
                            lineHeight = 23.sp,
                        ),
                        color = tokens.fg3,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }

        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)

        Text(
            text = "설치와 업데이트는 Google Play에서 직접 진행됩니다. 새 버전 설치 후 앱을 다시 열면 버전이 반영됩니다.",
            style = MaterialTheme.typography.bodyMedium.copy(
                fontSize = 15.sp,
                lineHeight = 23.sp,
            ),
            color = tokens.fg3,
            modifier = Modifier
                .padding(top = 14.dp, bottom = AgentFlowSpacing.s5u)
                .testTag("app-update-install-note"),
        )

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = AgentFlowSpacing.s8u)
                .testTag("app-update-install-confirm")
                .clip(confirmShape)
                .background(accent, confirmShape)
                .then(
                    if (confirmFocused) {
                        Modifier.border(2.dp, tokens.fg, confirmShape)
                    } else {
                        Modifier
                    },
                )
                .clickable(
                    interactionSource = confirmInteraction,
                    indication = null,
                    role = Role.Button,
                    onClickLabel = "확인",
                    onClick = onClose,
                )
                .padding(horizontal = 15.dp, vertical = AgentFlowSpacing.s2u),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = "확인",
                style = MaterialTheme.typography.bodyMedium.copy(
                    fontSize = 15.sp,
                    lineHeight = 22.sp,
                    fontWeight = FontWeight.SemiBold,
                ),
                color = if (tokens.isDark) tokens.bg else tokens.s1,
            )
        }
    }
}
