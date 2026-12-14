package com.agentflow.mobile.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.TextButton
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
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
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.MarkdownText
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.HomeProjectCandidate
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.homeProjectAmbiguityMessage
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeChatMessage
import com.agentflow.mobile.domain.mvi.HomeChatRole
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.RecentSessionFailureKind
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.rememberVoiceInputController

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BriefingScreen(
    home: HomeUiState,
    state: BriefingUiState,
    unreadCount: Int,
    pendingConfirmCount: Int,
    estopActive: Boolean,
    nowMs: Long,
    onEdit: (String) -> Unit,
    onSend: (String?) -> Unit,
    onRetry: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenHalt: () -> Unit,
    onOpenPairing: () -> Unit,
    onOpenApprovals: () -> Unit,
    hostStatus: HostStatus? = null,
    activeScope: String = "mobile:readonly",
    isResumingHost: Boolean = false,
    pendingQaCount: Int = 0,
    onResumeHost: () -> Unit = {},
    onOpenHostDetail: () -> Unit = {},
    onOpenQaList: () -> Unit = {},
    onOpenProjects: () -> Unit = {},
    onOpenSearch: () -> Unit = onOpenProjects,
    showFollowUps: Boolean = true,
    onOpenBots: () -> Unit = {},
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>> = { Result.success(emptyList()) },
    onSelectModel: (ChatModelOption?) -> Unit = {},
    projects: List<RegisteredProject> = emptyList(),
    onSelectProjectTarget: (String?) -> Unit = {},
    onConfirmProjectCandidate: (HomeProjectCandidate) -> Unit = {},
    onDismissProjectRequestCard: () -> Unit = {},
    onOpenProjectSession: (projectId: String, projectName: String, sessionId: String) -> Unit = { _, _, _ -> },
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val contentState = HomeContentState.from(home)
    val sessionId = state.sessionId
        ?: (contentState as? HomeContentState.Loaded)?.snapshot?.orchestratorSessionId
    val isConnected = contentState != HomeContentState.Unpaired && contentState !is HomeContentState.AuthExpired
    val hostOffline = home.isHostOffline ||
        state.connectionLost ||
        (state.resultIsError && HomeBriefingHelpers.isConnectivityError(state.resultMessage))
    val writable = contentState is HomeContentState.Loaded && !hostOffline &&
        MobileScope.isMobileOwner(activeScope) && MobileScope.isMobileOwner(home.activeHost?.scope)
    val targetAvailable = state.selectedProjectId == null || projects.any { it.projectId == state.selectedProjectId }
    val canSend = writable && targetAvailable && BriefingReducer.canSend(state, sessionId)
    val topStatusPill = HomeBriefingHelpers.resolveTopStatusPill(
        contentState = contentState,
        estopActive = estopActive,
        pendingConfirmCount = pendingConfirmCount,
        hostStatus = hostStatus,
        isOffline = hostOffline,
    )
    val heroStatusPill = HomeBriefingHelpers.resolveHeroStatusPill(
        contentState = contentState,
        estopActive = estopActive,
        pendingConfirmCount = pendingConfirmCount,
        pendingQaCount = pendingQaCount,
        hostStatus = hostStatus,
        isOffline = hostOffline,
    )
    val attentionSection = HomeBriefingHelpers.buildAttentionSection(
        contentState = contentState,
        pendingConfirmCount = pendingConfirmCount,
        pendingQaCount = pendingQaCount,
        nowMs = nowMs,
    )
    val greeting = HomeBriefingHelpers.timeOfDayGreeting(nowMs)

    var showQuickMenu by rememberSaveable { mutableStateOf(false) }
    var showQuickActions by rememberSaveable { mutableStateOf(false) }
    val composerFocus = remember { FocusRequester() }

    val voiceController = rememberVoiceInputController(
        currentText = state.input,
        onEdit = onEdit,
    )

    val handlePillAction: (HomeStatusPillAction) -> Unit = { action ->
        when (action) {
            HomeStatusPillAction.OPEN_HALT -> onOpenHalt()
            HomeStatusPillAction.OPEN_PAIRING -> onOpenPairing()
            HomeStatusPillAction.RETRY -> onRetry()
            HomeStatusPillAction.OPEN_HOST_DETAIL -> onOpenHostDetail()
            HomeStatusPillAction.OPEN_APPROVALS -> onOpenApprovals()
            HomeStatusPillAction.OPEN_QA -> onOpenQaList()
            HomeStatusPillAction.OPEN_SETTINGS -> onOpenSettings()
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .imePadding(),
    ) {
        HomeTopChrome(
            title = projects.firstOrNull { it.projectId == state.selectedProjectId }?.name ?: "홈",
            statusPill = topStatusPill,
            onOpenDrawer = { showQuickMenu = true },
            onClickStatusPill = { handlePillAction(topStatusPill.action) },
        )

        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            val hasConversation = state.messages.isNotEmpty() || state.pendingPrompt != null || state.isAwaitingReply
            if (hasConversation) {
                HomeConversationStream(
                    sessionId = sessionId,
                    messages = state.messages,
                    pendingPrompt = state.pendingPrompt,
                    isSending = state.isSending,
                    isAwaitingReply = state.isAwaitingReply,
                    attentionSection = attentionSection,
                    hostStatus = hostStatus,
                    activeScope = activeScope,
                    isResumingHost = isResumingHost,
                    onResumeHost = onResumeHost,
                    onOpenHostDetail = onOpenHostDetail,
                    onOpenApprovals = onOpenApprovals,
                    onOpenQaList = onOpenQaList,
                )
            } else {
                HomeIdleCanvas(
                    greeting = greeting,
                    heroStatusPill = heroStatusPill,
                    guide = if (contentState is HomeContentState.Loaded && !hostOffline) {
                        {
                            HomeRequestGuide(
                                hostName = home.activeHost?.displayName.orEmpty(),
                                projects = projects,
                                projectId = state.selectedProjectId,
                                recentSessionFailures = state.recentSessionFailures,
                                showExamples = showFollowUps && state.input.isEmpty() && !state.isSending,
                                onOpenSearch = onOpenSearch,
                                onOpenSession = onOpenProjectSession,
                                onEdit = { prompt ->
                                    if (state.input.isEmpty() && !state.isSending) {
                                        onEdit(prompt)
                                        composerFocus.requestFocus()
                                    }
                                },
                            )
                        }
                    } else null,
                    attentionSection = attentionSection,
                    isLoading = contentState == HomeContentState.Loading,
                    hostStatus = hostStatus,
                    activeScope = activeScope,
                    isResumingHost = isResumingHost,
                    onResumeHost = onResumeHost,
                    onOpenHostDetail = onOpenHostDetail,
                    onOpenApprovals = onOpenApprovals,
                    onOpenQaList = onOpenQaList,
                    onClickHeroPill = { heroStatusPill?.let { handlePillAction(it.action) } },
                )
            }
        }

        HomeProjectRequestCard(
            state = state.projectRequestState,
            writable = writable,
            onConfirmCandidate = onConfirmProjectCandidate,
            onDismiss = onDismissProjectRequestCard,
            onOpenSession = onOpenProjectSession,
        )

        if (showFollowUps && writable && state.input.isEmpty() && !state.isSending && !state.isAwaitingReply &&
            state.messages.lastOrNull()?.let { it.role == HomeChatRole.ASSISTANT && !it.isError } == true
        ) {
            TextButton({ onEdit("다음에 할 일을 정리해 주세요.") }, modifier = Modifier.padding(horizontal = 16.dp)) {
                Text("다음에 할 일 정리하기")
            }
        }
        val canSelectModel = writable && !BriefingReducer.isProjectTargetedInput(state)
        UnifiedChatComposer(
            value = state.input,
            placeholder = "메시지를 입력하세요",
            focusRequester = composerFocus,
            headerContextSlot = if (isConnected) {
                {
                    HomeComposerContextRow(
                        projects = projects,
                        selectedProjectId = state.selectedProjectId,
                        writable = writable,
                        activeScope = activeScope,
                        disabled = state.isSending,
                        onSelect = onSelectProjectTarget,
                        onOpenSettings = onOpenSettings,
                        onOpenProjects = onOpenProjects,
                    )
                }
            } else {
                null
            },
            canSend = canSend,
            isSending = state.isSending,
            onEdit = onEdit,
            onSend = { if (canSend) onSend(sessionId) },
            onOpenPlus = { showQuickActions = true },
            modelTargetId = sessionId.orEmpty(),
            currentModel = state.currentModel,
            selectedModel = state.selectedModel,
            showModelPicker = canSelectModel,
            modelEnabled = canSelectModel && !state.isSending && !sessionId.isNullOrBlank(),
            onLoadModels = onLoadModels,
            onSelectModel = onSelectModel,
            voiceController = voiceController,
            errorBanner = if (state.resultIsError && !state.resultMessage.isNullOrBlank()) {
                {
                    NoticeBox(
                        title = HomeBriefingHelpers.formatUserFacingError(state.resultMessage.orEmpty()),
                        body = "",
                        tone = NoticeTone.DANGER,
                    )
                }
            } else {
                null
            },
        )
    }

    if (showQuickMenu) {
        HomeQuickMenuSheet(
            statusPill = topStatusPill,
            projects = projects,
            onSearch = { showQuickMenu = false; onOpenSearch() },
            onOpenBots = { showQuickMenu = false; onOpenBots() },
            onSelect = { id -> showQuickMenu = false; onSelectProjectTarget(id) },
            disabled = state.isSending,
            unreadCount = unreadCount,
            pendingQaCount = pendingQaCount,
            estopActive = estopActive,
            onDismiss = { showQuickMenu = false },
            onOpenProjects = {
                showQuickMenu = false
                onOpenProjects()
            },
            onOpenQaList = {
                showQuickMenu = false
                onOpenQaList()
            },
            onOpenNotifications = {
                showQuickMenu = false
                onOpenNotifications()
            },
            onOpenHalt = {
                showQuickMenu = false
                onOpenHalt()
            },
            onOpenSettings = {
                showQuickMenu = false
                onOpenSettings()
            },
            onOpenPairing = {
                showQuickMenu = false
                onOpenPairing()
            },
        )
    }

    if (showQuickActions) {
        HomeQuickActionsSheet(
            pendingConfirmCount = pendingConfirmCount,
            pendingQaCount = pendingQaCount,
            onDismiss = { showQuickActions = false },
            onLaunchVoice = {
                showQuickActions = false
                voiceController.toggleListening()
            },
            onOpenApprovals = {
                showQuickActions = false
                onOpenApprovals()
            },
            onOpenProjects = {
                showQuickActions = false
                onOpenProjects()
            },
            onOpenBots = {
                showQuickActions = false
                onOpenBots()
            },
            onOpenQaList = {
                showQuickActions = false
                onOpenQaList()
            },
        )
    }
}

@Composable
private fun HomeTopChrome(
    title: String,
    statusPill: HomeStatusPill,
    onOpenDrawer: () -> Unit,
    onClickStatusPill: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val config = LocalConfiguration.current
    val minHeight = if (config.screenHeightDp <= 760 && config.screenWidthDp <= 760) 62.dp else 74.dp
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = minHeight)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FloatingDrawerButton(onClick = onOpenDrawer)
        Text(
            title,
            modifier = Modifier.weight(1f).padding(horizontal = AgentFlowSpacing.s2u),
            fontSize = 19.sp,
            fontWeight = FontWeight.Bold,
            textAlign = TextAlign.Center,
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (statusPill.tone == StatusTone.DONE) {
            FloatingDeviceButton(
                statusLabel = statusPill.label,
                onClick = onClickStatusPill,
            )
        } else {
            FloatingConnectionStatusPill(
                pill = statusPill,
                onClick = onClickStatusPill,
            )
        }
    }
}

@Composable
private fun FloatingDeviceButton(
    statusLabel: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "device-btn-scale",
    )
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.5f) else tokens.fg.copy(alpha = 0.14f)

    Box(
        modifier = modifier
            .size(AgentFlowSpacing.s8u)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .testTag("home-device-button")
            .semantics { contentDescription = "기기 연결 · $statusLabel" }
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(44.dp)
                .shadow(elevation = AgentFlowSpacing.s1u, shape = CircleShape, ambientColor = shadowColor, spotColor = shadowColor)
                .clip(CircleShape)
                .background(tokens.s1, CircleShape)
                .innerTopHighlight(highlightColor = tokens.hl, shape = CircleShape, borderColor = tokens.line),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = DsIcons.Device,
                contentDescription = null,
                tint = tokens.fg,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

@Composable
private fun FloatingDrawerButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "drawer-btn-scale",
    )
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.5f) else tokens.fg.copy(alpha = 0.14f)

    Box(
        modifier = modifier
            .size(AgentFlowSpacing.s8u)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .semantics { contentDescription = "빠른 메뉴 열기" }
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(44.dp)
                .shadow(elevation = AgentFlowSpacing.s1u, shape = CircleShape, ambientColor = shadowColor, spotColor = shadowColor)
                .clip(CircleShape)
                .background(tokens.s1, CircleShape)
                .innerTopHighlight(highlightColor = tokens.hl, shape = CircleShape, borderColor = tokens.line),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = DsIcons.Folder,
                contentDescription = null,
                tint = tokens.fg,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

@Composable
private fun FloatingConnectionStatusPill(
    pill: HomeStatusPill,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val toneColor = tokens.toneColor(pill.tone)
    val textColor = tokens.accessibleToneTextColor(pill.tone)
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "status-pill-scale",
    )
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.45f) else tokens.fg.copy(alpha = 0.12f)

    Box(
        modifier = modifier
            .heightIn(min = AgentFlowSpacing.s8u)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.CenterEnd,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = 34.dp)
                .shadow(elevation = 4.dp, shape = pillShape, ambientColor = shadowColor, spotColor = shadowColor)
                .clip(pillShape)
                .background(tokens.s2, pillShape)
                .innerTopHighlight(highlightColor = tokens.hl, shape = pillShape, borderColor = tokens.line2)
                .padding(horizontal = 12.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(7.dp)
                    .clip(CircleShape)
                    .background(toneColor, CircleShape),
            )
            Text(
                text = pill.label,
                style = MaterialTheme.typography.labelLarge,
                color = textColor,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun HomeIdleCanvas(
    greeting: String,
    heroStatusPill: HomeStatusPill?,
    guide: (@Composable () -> Unit)?,
    attentionSection: HomeAttentionSectionModel?,
    isLoading: Boolean,
    hostStatus: HostStatus?,
    activeScope: String,
    isResumingHost: Boolean,
    onResumeHost: () -> Unit,
    onOpenHostDetail: () -> Unit,
    onOpenApprovals: () -> Unit,
    onOpenQaList: () -> Unit,
    onClickHeroPill: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        if (hostStatus != null && hostStatus.mode != HostMode.NORMAL) {
            HostModeBanner(
                status = hostStatus,
                scope = activeScope,
                isResuming = isResumingHost,
                onResume = onResumeHost,
                onOpenDetail = onOpenHostDetail,
            )
        }

        if (attentionSection != null) {
            HomeAttentionSection(
                model = attentionSection,
                onOpenApprovals = onOpenApprovals,
                onOpenQaList = onOpenQaList,
            )
        }

        if (guide != null) {
            if (heroStatusPill != null) HeroActionPill(pill = heroStatusPill, onClick = onClickHeroPill)
            guide()
            return@Column
        }

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f, fill = true)
                .heightIn(min = 240.dp),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                BrandLogo(
                    size = 40.dp,
                    withTileBackground = false,
                    tint = tokens.ember.copy(alpha = 0.90f),
                )
                Text(
                    text = greeting,
                    style = MaterialTheme.typography.displaySmall.copy(
                        fontWeight = FontWeight.SemiBold,
                    ),
                    color = tokens.fg,
                    textAlign = TextAlign.Center,
                )
                if (isLoading) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(14.dp),
                            strokeWidth = 2.dp,
                            color = tokens.fg3,
                        )
                        Text(
                            text = "현재 상태를 불러오는 중입니다",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                } else if (heroStatusPill != null) {
                    HeroActionPill(
                        pill = heroStatusPill,
                        onClick = onClickHeroPill,
                    )
                }
            }
        }
    }
}

@Composable
private fun HomeRequestGuide(
    hostName: String,
    projects: List<RegisteredProject>,
    projectId: String?,
    recentSessionFailures: Map<String, RecentSessionFailureKind> = emptyMap(),
    showExamples: Boolean,
    onOpenSearch: () -> Unit,
    onOpenSession: (String, String, String) -> Unit,
    onEdit: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val recent = remember(projects, projectId) {
        projects.asSequence()
            .filter { projectId == null || it.projectId == projectId }
            .flatMap { project -> project.sessions.asSequence().filter { it.projectId == project.projectId } }
            .filterNot { it.isArchived }
            .maxByOrNull { it.updatedAtEpochMs }
    }
    val failureKind = recent?.let { recentSessionFailures[it.sessionId] }
    val failed = recent != null && (recent.statusTone == StatusTone.FAILED || failureKind != null)
    val heading = MaterialTheme.typography.titleMedium.copy(fontSize = 17.sp, lineHeight = 25.sp, fontWeight = FontWeight.SemiBold)
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
            Text("무엇을 맡길까요?", color = tokens.fg, style = MaterialTheme.typography.headlineSmall, fontSize = 25.sp, lineHeight = 31.sp, fontWeight = FontWeight.Bold)
            if (hostName.isNotBlank()) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    Icon(
                        imageVector = DsIcons.Device,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowSpacing.s4u),
                    )
                    Text(
                        text = "$hostName ·",
                        color = tokens.fg3,
                        fontSize = 15.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    Text(
                        text = "연결됨",
                        color = tokens.fg3,
                        fontSize = 15.sp,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
            Text(if (failed) "이어서 확인할 일" else "최근 대화", color = tokens.fg, style = heading, modifier = Modifier.weight(1f))
            Row(
                modifier = Modifier
                    .defaultMinSize(minWidth = 44.dp, minHeight = 44.dp)
                    .clip(RoundedCornerShape(AgentFlowRadius.md))
                    .clickable(role = Role.Button, onClick = onOpenSearch)
                    .padding(horizontal = AgentFlowSpacing.s1u),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Text("전체 대화", color = tokens.accent, style = MaterialTheme.typography.labelLarge)
                Icon(DsIcons.Chevron, null, Modifier.size(15.dp), tint = tokens.accent)
            }
        }
        if (recent != null) {
            val project = projects.first { it.projectId == recent.projectId }
            Row(
                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(tokens.s1)
                    .clickable(role = Role.Button) { onOpenSession(project.projectId, project.name, recent.sessionId) }
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                val isAuthExpired = failureKind == RecentSessionFailureKind.AUTH_EXPIRED
                val leadingIcon = when {
                    isAuthExpired -> DsIcons.Lock
                    failed -> DsIcons.Warning
                    else -> DsIcons.TabThreads
                }
                val leadingTint = if (failed) tokens.needs else tokens.accent
                Box(
                    modifier = Modifier
                        .size(36.dp)
                        .clip(RoundedCornerShape(AgentFlowRadius.md))
                        .background(leadingTint.copy(alpha = 0.14f)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(leadingIcon, null, tint = leadingTint, modifier = Modifier.size(18.dp))
                }
                Column(Modifier.weight(1f)) {
                    Text(recent.title, color = tokens.fg, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    val subtitle = when {
                        isAuthExpired -> "로그인 만료로 중단 · 이전 대화 열기"
                        failed && recent.statusTone != StatusTone.FAILED -> "${project.name} · 오류 · 이전 대화 열기"
                        else -> "${project.name} · ${recent.statusLabelKo} · 이전 대화 열기"
                    }
                    Text(subtitle, color = tokens.fg3, fontSize = 13.sp)
                }
                Icon(DsIcons.Chevron, null, Modifier.size(15.dp), tint = tokens.fg3)
            }
        }
        if (showExamples) {
            Text("새 요청 예시", style = heading, color = tokens.fg)
            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                RequestExample("주요 폴더와 처음 읽을 파일을 알려 줘", DsIcons.Folder, tokens.accent, onEdit, Modifier.weight(1f))
                RequestExample("최근 변경에서 주의할 부분을 짚어 줘", DsIcons.Checklist, tokens.running, onEdit, Modifier.weight(1f))
            }
            Text("누르면 입력창에서 수정할 수 있어요.", color = tokens.fg3, fontSize = 13.sp)
        }
    }
}

@Composable
private fun RequestExample(
    prompt: String,
    icon: ImageVector,
    tint: Color,
    onEdit: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(18.dp)
    Column(
        modifier = modifier.fillMaxHeight().clip(shape).background(tokens.s1).border(AgentFlowBorder.hairline, tokens.line, shape)
            .clickable(role = Role.Button) { onEdit(prompt) }.padding(AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Icon(icon, null, Modifier.size(36.dp).background(tint.copy(alpha = 0.12f), RoundedCornerShape(11.dp)).padding(AgentFlowSpacing.s2u), tint = tint)
        Text(prompt, color = tokens.fg, fontSize = 15.sp, lineHeight = 22.sp, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun HeroActionPill(
    pill: HomeStatusPill,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val toneColor = tokens.toneColor(pill.tone)
    val textColor = tokens.accessibleToneTextColor(pill.tone)

    Row(
        modifier = modifier
            .heightIn(min = 40.dp)
            .clip(pillShape)
            .background(toneColor.copy(alpha = 0.14f), pillShape)
            .border(1.dp, toneColor.copy(alpha = 0.30f), pillShape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = pill.label,
            style = MaterialTheme.typography.labelLarge,
            color = textColor,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
        )
        Icon(
            imageVector = DsIcons.Chevron,
            contentDescription = null,
            tint = textColor,
            modifier = Modifier.size(14.dp),
        )
    }
}

@Composable
private fun HomeConversationStream(
    sessionId: String?,
    messages: List<HomeChatMessage>,
    pendingPrompt: String?,
    isSending: Boolean,
    isAwaitingReply: Boolean,
    attentionSection: HomeAttentionSectionModel?,
    hostStatus: HostStatus?,
    activeScope: String,
    isResumingHost: Boolean,
    onResumeHost: () -> Unit,
    onOpenHostDetail: () -> Unit,
    onOpenApprovals: () -> Unit,
    onOpenQaList: () -> Unit,
    modifier: Modifier = Modifier,
) {
    ChatScreenList(
        conversationKey = sessionId,
        hasMessages = messages.isNotEmpty() || pendingPrompt != null || isAwaitingReply,
        modifier = modifier,
        spacing = 14.dp,
        bottomPadding = 16.dp,
    ) {
        if (hostStatus != null && hostStatus.mode != HostMode.NORMAL) {
            item(key = "host-banner") {
                HostModeBanner(
                    status = hostStatus,
                    scope = activeScope,
                    isResuming = isResumingHost,
                    onResume = onResumeHost,
                    onOpenDetail = onOpenHostDetail,
                )
            }
        }
        if (attentionSection != null) {
            item(key = "attention-section") {
                HomeAttentionSection(
                    model = attentionSection,
                    onOpenApprovals = onOpenApprovals,
                    onOpenQaList = onOpenQaList,
                )
            }
        }
        items(
            items = messages,
            key = { it.id },
        ) { message ->
            when {
                message.role == HomeChatRole.USER -> HomeUserBubble(text = message.text)
                message.isError -> NoticeBox(
                    title = "실행 오류",
                    body = message.text,
                    tone = NoticeTone.DANGER,
                )
                else -> HomeAssistantProse(text = message.text)
            }
        }
        if (pendingPrompt != null) {
            item(key = "pending-prompt") {
                HomeUserBubble(text = pendingPrompt)
            }
        }
        if (isSending || isAwaitingReply) {
            item(key = "home-sending-indicator") {
                HomeSendingIndicator(isSending = isSending)
            }
        }
    }
}

@Composable
private fun HomeUserBubble(text: String) {
    val tokens = AgentFlowTokens.colors
    val bubbleShape = RoundedCornerShape(AgentFlowRadius.xl)
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.End,
    ) {
        Box(
            modifier = Modifier
                .widthIn(max = 312.dp)
                .clip(bubbleShape)
                .background(tokens.s2, bubbleShape)
                .innerTopHighlight(
                    highlightColor = tokens.hl,
                    shape = bubbleShape,
                    borderColor = tokens.line2,
                )
                .padding(horizontal = 14.dp, vertical = 10.dp),
        ) {
            Text(
                text = text,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
            )
        }
    }
}

@Composable
private fun HomeAssistantProse(text: String) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth().padding(end = 24.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.Top,
    ) {
        BrandLogo(
            size = 18.dp,
            withTileBackground = false,
            tint = tokens.ember,
            modifier = Modifier.padding(top = 2.dp),
        )
        MarkdownText(
            text = text,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun HomeSendingIndicator(isSending: Boolean) {
    val tokens = AgentFlowTokens.colors
    Row(
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CircularProgressIndicator(
            modifier = Modifier.size(16.dp),
            strokeWidth = 2.dp,
            color = tokens.ember,
        )
        Text(
            text = if (isSending) "전달하는 중…" else "응답을 기다리는 중…",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
        )
    }
}

@Composable
private fun HomeAttentionSection(
    model: HomeAttentionSectionModel,
    onOpenApprovals: () -> Unit,
    onOpenQaList: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by rememberSaveable { mutableStateOf(false) }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s1, shape)
            .border(1.dp, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clickable(role = Role.Button) { expanded = !expanded }
                .padding(horizontal = 14.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = model.title,
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.fg2,
                )
                StatusPill(
                    text = model.badgeText,
                    tone = if (model.pendingConfirmCount > 0 || model.pendingQaCount > 0) StatusTone.NEEDS else StatusTone.RUNNING,
                )
            }
            Icon(
                imageVector = if (expanded) DsIcons.ChevronUp else DsIcons.ChevronDown,
                contentDescription = if (expanded) "접기" else "펼치기",
                tint = tokens.fg3,
                modifier = Modifier.size(18.dp),
            )
        }

        AnimatedVisibility(
            visible = expanded,
            enter = fadeIn() + expandVertically(),
            exit = fadeOut() + shrinkVertically(),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(start = 14.dp, end = 14.dp, bottom = 14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                HorizontalDivider(thickness = 1.dp, color = tokens.line)
                model.summaryLines.forEach { line ->
                    Text(line, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                }
                model.cards.forEach { card ->
                    CompactWorkCardRow(
                        card = card,
                        onClick = onOpenApprovals,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (model.pendingConfirmCount > 0) {
                        CompactSectionLink(
                            label = "확인 ${model.pendingConfirmCount}건 보기",
                            onClick = onOpenApprovals,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    if (model.pendingQaCount > 0) {
                        CompactSectionLink(
                            label = "모바일 QA ${model.pendingQaCount}건",
                            onClick = onOpenQaList,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun CompactWorkCardRow(
    card: BoardCard,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(onClick = onClick, contentPadding = 12) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f).padding(end = 8.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = card.title,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (card.meta.isNotBlank()) {
                    Text(
                        text = card.meta,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            CardStateBadge(card.cardState)
        }
    }
}

@Composable
private fun CompactSectionLink(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Box(
        modifier = modifier
            .heightIn(min = 40.dp)
            .clip(shape)
            .background(tokens.s2, shape)
            .border(1.dp, tokens.line2, shape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HomeQuickMenuSheet(
    statusPill: HomeStatusPill,
    projects: List<RegisteredProject>,
    onSearch: () -> Unit,
    onOpenBots: () -> Unit,
    onSelect: (String) -> Unit,
    disabled: Boolean,
    unreadCount: Int,
    pendingQaCount: Int,
    estopActive: Boolean,
    onDismiss: () -> Unit,
    onOpenProjects: () -> Unit,
    onOpenQaList: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenHalt: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenPairing: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var query by rememberSaveable { mutableStateOf("") }
    AgentFlowModalBottomSheet(onDismissRequest = onDismiss) {
        androidx.compose.foundation.lazy.LazyColumn(
            modifier = Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(horizontal = 20.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item {
            Row(
                modifier = Modifier.fillMaxWidth().padding(bottom = 6.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    BrandLogo(size = 22.dp, withTileBackground = false, tint = tokens.ember)
                    Text(
                        text = "빠른 이동",
                        style = MaterialTheme.typography.headlineSmall,
                        color = tokens.fg,
                    )
                }
                StatusPill(text = statusPill.label, tone = statusPill.tone)
            }

            SearchInput("목록 필터", query, { query = it })
            TextButton(onSearch) { Text("전체 대화 검색") }
            TextButton(onOpenBots) { Text("봇 대화") }
            }
            item {
            QuickMenuSheetRow(
                title = "프로젝트",
                subtitle = "진행 중인 작업 · PR과 변경 증거",
                icon = DsIcons.Folder,
                onClick = onOpenProjects,
            )
            QuickMenuSheetRow(
                title = "모바일 QA",
                subtitle = "검증 요청과 스크린샷 확인",
                icon = DsIcons.CheckCircle,
                badgeText = if (pendingQaCount > 0) "$pendingQaCount" else null,
                badgeTone = StatusTone.NEEDS,
                onClick = onOpenQaList,
            )
            QuickMenuSheetRow(
                title = "알림",
                subtitle = "승인 요청과 작업 알림 내역",
                icon = DsIcons.Bell,
                badgeText = if (unreadCount > 0) "$unreadCount" else null,
                badgeTone = StatusTone.NEEDS,
                onClick = onOpenNotifications,
            )
            QuickMenuSheetRow(
                title = "전체 봇 멈춤",
                subtitle = if (estopActive) "현재 모든 자동 작업이 멈춰 있습니다" else "긴급 정지 및 해제",
                icon = DsIcons.Stop,
                iconTint = tokens.failed,
                badgeText = if (estopActive) "정지 중" else null,
                badgeTone = StatusTone.FAILED,
                onClick = onOpenHalt,
            )
            HorizontalDivider(thickness = 1.dp, color = tokens.line, modifier = Modifier.padding(vertical = 2.dp))
            QuickMenuSheetRow(
                title = "설정",
                subtitle = "알림 · 사용량 · 연결된 기기",
                icon = Icons.Outlined.Settings,
                onClick = onOpenSettings,
            )
            QuickMenuSheetRow(
                title = "기기 연결",
                subtitle = "QR 스캔 또는 수동 호스트 연결",
                icon = DsIcons.QrGrid,
                onClick = onOpenPairing,
            )
            }
            items(projects.filter { it.name.contains(query.trim(), ignoreCase = true) }, key = { it.projectId }) { project ->
                TextButton({ onSelect(project.projectId) }, enabled = !disabled, modifier = Modifier.fillMaxWidth()) {
                    Text("${project.name} · 담당 PM")
                }
            }
        }
    }
}

@Composable
private fun QuickMenuSheetRow(
    title: String,
    subtitle: String,
    icon: ImageVector,
    onClick: () -> Unit,
    iconTint: Color = AgentFlowTokens.colors.fg2,
    badgeText: String? = null,
    badgeTone: StatusTone = StatusTone.IDLE,
) {
    val tokens = AgentFlowTokens.colors
    val rowShape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .clip(rowShape)
            .background(tokens.s2, rowShape)
            .border(1.dp, tokens.line, rowShape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = iconTint, modifier = Modifier.size(20.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            Text(subtitle, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        }
        if (badgeText != null) {
            StatusPill(text = badgeText, tone = badgeTone)
        } else {
            Icon(DsIcons.Chevron, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(18.dp))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HomeQuickActionsSheet(
    pendingConfirmCount: Int,
    pendingQaCount: Int,
    onDismiss: () -> Unit,
    onLaunchVoice: () -> Unit,
    onOpenApprovals: () -> Unit,
    onOpenProjects: () -> Unit,
    onOpenBots: () -> Unit,
    onOpenQaList: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    AgentFlowModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = "빠른 동작",
                style = MaterialTheme.typography.headlineSmall,
                color = tokens.fg,
                modifier = Modifier.padding(bottom = 4.dp),
            )
            QuickMenuSheetRow(
                title = "음성으로 입력",
                subtitle = "음성은 지시 입력만 받으며 승인·정지 해제는 직접 눌러야 합니다",
                icon = Icons.Outlined.Mic,
                onClick = onLaunchVoice,
            )
            QuickMenuSheetRow(
                title = "확인함 열기",
                subtitle = "승인이 필요한 요청 검토",
                icon = DsIcons.TabApprovals,
                badgeText = if (pendingConfirmCount > 0) "$pendingConfirmCount" else null,
                badgeTone = StatusTone.NEEDS,
                onClick = onOpenApprovals,
            )
            QuickMenuSheetRow(
                title = "봇 대화",
                subtitle = "개별 봇과 대화 및 작업 상태 확인",
                icon = DsIcons.TabBots,
                onClick = onOpenBots,
            )
            QuickMenuSheetRow(
                title = "프로젝트",
                subtitle = "프로젝트별 변경 Diff와 증거 보기",
                icon = DsIcons.TabProjects,
                onClick = onOpenProjects,
            )
            QuickMenuSheetRow(
                title = "모바일 QA",
                subtitle = "모바일 검증 대기 및 결과 확인",
                icon = DsIcons.CheckCircle,
                badgeText = if (pendingQaCount > 0) "$pendingQaCount" else null,
                badgeTone = StatusTone.NEEDS,
                onClick = onOpenQaList,
            )
        }
    }
}

private data class HomeComposerPermissionMode(
    val label: String,
    val detail: String,
    val isReadOnly: Boolean,
    val policyLabel: String,
)

private fun resolveHomeComposerPermissionMode(
    writable: Boolean,
    selectedProject: RegisteredProject?,
): HomeComposerPermissionMode {
    if (!writable) {
        return HomeComposerPermissionMode(
            label = "읽기 전용",
            detail = "이 기기는 읽기 전용 권한으로 연결되어 있어 파일을 바꾸지 않습니다.",
            isReadOnly = true,
            policyLabel = "기기 읽기 전용",
        )
    }
    val projectName = selectedProject?.name ?: "선택한 프로젝트"
    return when (val rawAutonomy = selectedProject?.autonomy?.trim()?.lowercase()) {
        "readonly", "read_only", "read-only" -> HomeComposerPermissionMode(
            label = "읽기 전용",
            detail = "${projectName}는 서버 정책상 읽기 전용으로 설정되어 있습니다.",
            isReadOnly = true,
            policyLabel = "프로젝트 읽기 전용",
        )
        "supervised" -> HomeComposerPermissionMode(
            label = "승인 후 수정",
            detail = "파일을 바꾸기 전에 확인 탭에서 변경 내용을 먼저 검토하고 승인합니다.",
            isReadOnly = false,
            policyLabel = "승인 후 수정 (supervised)",
        )
        "auto" -> HomeComposerPermissionMode(
            label = "자동 수정",
            detail = "${projectName}는 작업공간 자동 수정(auto) 정책이라 별도 승인 없이 파일이 바뀔 수 있습니다.",
            isReadOnly = false,
            policyLabel = "자동 수정 (auto)",
        )
        "full" -> HomeComposerPermissionMode(
            label = "전체 허용",
            detail = "${projectName}는 전체 허용(full) 정책이라 별도 승인 없이 작업이 실행될 수 있습니다.",
            isReadOnly = false,
            policyLabel = "전체 허용 (full)",
        )
        else -> HomeComposerPermissionMode(
            label = "서버 정책",
            detail = "선택된 프로젝트와 서버 기본 자율 정책에 따라 자동 수정 또는 승인 후 수정이 적용됩니다.",
            isReadOnly = false,
            policyLabel = rawAutonomy?.takeIf { it.isNotBlank() } ?: "서버 기본 정책",
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HomeComposerContextRow(
    projects: List<RegisteredProject>,
    selectedProjectId: String?,
    writable: Boolean,
    activeScope: String,
    disabled: Boolean,
    onSelect: (String?) -> Unit,
    onOpenSettings: () -> Unit,
    onOpenProjects: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by rememberSaveable { mutableStateOf(false) }
    var showPermissionSheet by rememberSaveable { mutableStateOf(false) }
    val opener = remember { FocusRequester() }
    var restoreFocus by remember { mutableStateOf(false) }
    LaunchedEffect(expanded, disabled) {
        if (!expanded && restoreFocus && !disabled) {
            opener.requestFocus()
            restoreFocus = false
        }
    }
    val selected = selectedProjectId?.let { id -> projects.firstOrNull { it.projectId == id } }
    val label = selected?.name ?: if (selectedProjectId == null) "홈 전체" else "받는 곳 다시 선택"
    val permissionMode = resolveHomeComposerPermissionMode(
        writable = writable,
        selectedProject = selected,
    )

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            modifier = Modifier.weight(1f, fill = false),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                modifier = Modifier
                    .weight(1f, fill = false)
                    .heightIn(min = AgentFlowSpacing.s8u)
                    .clip(RoundedCornerShape(AgentFlowRadius.md))
                    .focusRequester(opener)
                    .clickable(enabled = !disabled, role = Role.Button) {
                        expanded = true
                        restoreFocus = true
                    }
                    .padding(horizontal = AgentFlowSpacing.s1u)
                    .testTag("home-project-target-picker"),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = DsIcons.Folder,
                    contentDescription = null,
                    tint = if (disabled) tokens.fg3 else tokens.accent,
                    modifier = Modifier.size(AgentFlowSpacing.s4u),
                )
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelLarge,
                    color = if (disabled) tokens.fg3 else tokens.accent,
                    modifier = Modifier.weight(1f, fill = false),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Icon(
                    imageVector = DsIcons.ChevronDown,
                    contentDescription = null,
                    tint = if (disabled) tokens.fg3 else tokens.accent,
                    modifier = Modifier.size(14.dp),
                )
            }

            if (selected != null) {
                Box(
                    modifier = Modifier
                        .size(AgentFlowSpacing.s8u)
                        .clip(CircleShape)
                        .clickable(enabled = !disabled, role = Role.Button, onClickLabel = "프로젝트 지정 해제") {
                            onSelect(null)
                        }
                        .testTag("home-project-target-clear"),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "프로젝트 지정 해제",
                        tint = tokens.fg3,
                        modifier = Modifier.size(14.dp),
                    )
                }
            }
        }

        Row(
            modifier = Modifier
                .heightIn(min = AgentFlowSpacing.s8u)
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .clickable(role = Role.Button, onClickLabel = "파일 변경 권한 확인") {
                    showPermissionSheet = true
                }
                .padding(horizontal = AgentFlowSpacing.s1u)
                .testTag("home-composer-permission-mode"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = if (permissionMode.isReadOnly) DsIcons.Lock else DsIcons.Shield,
                contentDescription = null,
                tint = tokens.fg3,
                modifier = Modifier.size(14.dp),
            )
            Text(
                text = permissionMode.label,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                maxLines = 1,
                softWrap = false,
            )
        }
    }

    if (expanded) {
        AgentFlowModalBottomSheet(onDismissRequest = { expanded = false }, dragHandle = null) {
            ProjectTargetList(
                projects = projects,
                selectedId = selectedProjectId,
                onSelect = { id ->
                    expanded = false
                    if (!disabled) onSelect(id)
                },
                onDismiss = { expanded = false },
            )
        }
    }

    if (showPermissionSheet) {
        AgentFlowModalBottomSheet(onDismissRequest = { showPermissionSheet = false }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .navigationBarsPadding()
                    .padding(horizontal = AgentFlowSpacing.s5u)
                    .padding(bottom = AgentFlowSpacing.s6u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                Text(
                    text = "파일 변경 권한",
                    style = MaterialTheme.typography.headlineSmall,
                    color = tokens.fg,
                )
                DsCard {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = if (permissionMode.isReadOnly) DsIcons.Lock else DsIcons.Shield,
                                contentDescription = null,
                                tint = tokens.accent,
                                modifier = Modifier.size(18.dp),
                            )
                            Text(
                                text = permissionMode.label,
                                style = MaterialTheme.typography.titleMedium,
                                color = tokens.fg,
                            )
                        }
                        Text(
                            text = permissionMode.detail,
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg2,
                        )
                        Text(
                            text = "기기 권한: $activeScope · 정책: ${permissionMode.policyLabel}",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    }
                }
                QuickMenuSheetRow(
                    title = "기기 · 권한 설정",
                    subtitle = "연결된 기기와 권한 범위 확인",
                    icon = Icons.Outlined.Settings,
                    onClick = {
                        showPermissionSheet = false
                        onOpenSettings()
                    },
                )
                if (projects.isNotEmpty()) {
                    QuickMenuSheetRow(
                        title = "프로젝트 목록",
                        subtitle = "프로젝트별 실행 권한 확인",
                        icon = DsIcons.Folder,
                        onClick = {
                            showPermissionSheet = false
                            onOpenProjects()
                        },
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HomeProjectRequestCard(
    state: HomeProjectRequestUiState,
    writable: Boolean,
    onConfirmCandidate: (HomeProjectCandidate) -> Unit,
    onDismiss: () -> Unit,
    onOpenSession: (projectId: String, projectName: String, sessionId: String) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val cardShape = RoundedCornerShape(AgentFlowRadius.lg)
    when (state) {
        HomeProjectRequestUiState.Idle -> Unit
        is HomeProjectRequestUiState.Sending -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(1.dp, tokens.line, cardShape)
                    .padding(horizontal = 14.dp, vertical = 10.dp)
                    .testTag("home-project-request-sending"),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(16.dp),
                    strokeWidth = 2.dp,
                    color = tokens.running,
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "${state.targetLabel} PM에게 요청 전달 중",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg,
                    )
                    Text(
                        text = state.content,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        is HomeProjectRequestUiState.Ambiguous -> {
            val busy = state.confirmingProjectId != null
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(1.dp, tokens.needs.copy(alpha = 0.45f), cardShape)
                    .padding(horizontal = 14.dp, vertical = 12.dp)
                    .testTag("home-project-ambiguity-card"),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.Top,
                ) {
                    Column(
                        modifier = Modifier.weight(1f).padding(end = 8.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            StatusPill(text = "프로젝트 선택 필요", tone = StatusTone.NEEDS)
                            Text(
                                text = state.content,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg3,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Text(
                            text = homeProjectAmbiguityMessage(state.reason),
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg,
                        )
                    }
                    Box(
                        modifier = Modifier
                            .size(48.dp)
                            .clip(CircleShape)
                            .clickable(enabled = !busy, role = Role.Button, onClickLabel = "선택 취소", onClick = onDismiss),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "선택 취소",
                            tint = tokens.fg3,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }

                if (state.candidates.isNotEmpty()) {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth().testTag("home-project-ambiguity-candidates"),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        state.candidates.forEach { candidate ->
                            val isSelected = state.confirmingProjectId == candidate.projectId
                            val btnShape = RoundedCornerShape(AgentFlowRadius.md)
                            Row(
                                modifier = Modifier
                                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                                    .clip(btnShape)
                                    .background(tokens.s2, btnShape)
                                    .border(1.dp, tokens.line2, btnShape)
                                    .clickable(enabled = writable && !busy, role = Role.Button) {
                                        onConfirmCandidate(candidate)
                                    }
                                    .padding(horizontal = 12.dp, vertical = 8.dp)
                                    .testTag("home-project-candidate-${candidate.projectId}"),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (isSelected) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(12.dp),
                                        strokeWidth = 2.dp,
                                        color = tokens.fg,
                                    )
                                }
                                Text(
                                    text = candidate.projectName,
                                    style = MaterialTheme.typography.labelLarge,
                                    color = if (busy && !isSelected) tokens.fg3 else tokens.fg,
                                )
                            }
                        }
                    }
                } else {
                    Text(
                        text = "선택할 수 있는 활성 프로젝트가 없어요. 먼저 프로젝트를 추가해 주세요.",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }

                val errorText = state.error?.takeIf { it.isNotBlank() }
                if (errorText != null) {
                    Text(
                        text = errorText,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.failed,
                        modifier = Modifier.testTag("home-project-ambiguity-error"),
                    )
                }
            }
        }
        is HomeProjectRequestUiState.Delivered -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(1.dp, tokens.done.copy(alpha = 0.40f), cardShape)
                    .padding(horizontal = 14.dp, vertical = 10.dp)
                    .testTag("home-project-request-delivered"),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f).padding(end = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        text = "${state.projectName} PM에게 요청을 전달했어요",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg,
                    )
                    Text(
                        text = state.content,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val actionShape = RoundedCornerShape(AgentFlowRadius.md)
                    Box(
                        modifier = Modifier
                            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(actionShape)
                            .background(tokens.s2, actionShape)
                            .border(1.dp, tokens.line, actionShape)
                            .clickable(role = Role.Button) {
                                onOpenSession(state.projectId, state.projectName, state.sessionId)
                            }
                            .padding(horizontal = 12.dp, vertical = 8.dp)
                            .testTag("home-project-open-session"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = "PM 대화 보기",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg,
                        )
                    }
                    Box(
                        modifier = Modifier
                            .size(48.dp)
                            .clip(CircleShape)
                            .clickable(role = Role.Button, onClickLabel = "결과 닫기", onClick = onDismiss),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "결과 닫기",
                            tint = tokens.fg3,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                }
            }
        }
        is HomeProjectRequestUiState.Error -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(1.dp, tokens.failed.copy(alpha = 0.42f), cardShape)
                    .padding(horizontal = 14.dp, vertical = 10.dp)
                    .testTag("home-project-request-error"),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f).padding(end = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        text = "${state.targetLabel} 요청을 전달하지 못했어요",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.failed,
                    )
                    Text(
                        text = state.message,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
                Box(
                    modifier = Modifier
                        .size(48.dp)
                        .clip(CircleShape)
                        .clickable(role = Role.Button, onClickLabel = "오류 닫기", onClick = onDismiss),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "오류 닫기",
                        tint = tokens.fg3,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }
    }
}
