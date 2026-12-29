package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.model.CompactCommand
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.domain.repository.RecentProjectMaterial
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
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.window.Dialog
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.MarkdownText
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraFileViewer
import com.agentflow.mobile.core.designsystem.components.nara.NaraInlineReportGroup
import com.agentflow.mobile.core.designsystem.components.nara.NaraPinnedSectionHeader
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.FileMetaResponse
import com.agentflow.mobile.core.model.FileViewerContent
import com.agentflow.mobile.core.model.FileViewerLimits
import com.agentflow.mobile.core.model.FileViewerPhase
import com.agentflow.mobile.core.model.FileViewerState
import com.agentflow.mobile.core.model.ViewerKind
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.partitionInlineReportBlocks
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.components.AgentFlowStartArrangement
import com.agentflow.mobile.core.designsystem.components.AgentFlowStartCard
import com.agentflow.mobile.core.designsystem.theme.AgentFlowStartMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.HomeProjectCandidate
import com.agentflow.mobile.core.model.HomeProjectRequestUiState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.homeProjectAmbiguityMessage
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.ComposerDraftProtection
import com.agentflow.mobile.domain.mvi.HomeChatMessage
import com.agentflow.mobile.domain.mvi.HomeChatRole
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import com.agentflow.mobile.domain.mvi.StarterDraftApplyMode
import com.agentflow.mobile.domain.repository.RecentSessionLogin
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.SettingsStart
import com.agentflow.mobile.ui.components.ChatAttachmentSheet
import com.agentflow.mobile.ui.components.ChatRunPermission
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.components.HostConnectionLine
import com.agentflow.mobile.ui.components.ConversationLoadingSkeleton
import com.agentflow.mobile.ui.components.LocalMobileMenu
import com.agentflow.mobile.ui.components.MobileActionRow
import com.agentflow.mobile.ui.components.MobileDrawerActions
import com.agentflow.mobile.ui.components.MobileMenuDrawer
import com.agentflow.mobile.ui.components.ServerRunPermission
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.rememberChatAttachmentPicker
import com.agentflow.mobile.ui.components.tabTopBarMinHeight
import com.agentflow.mobile.viewmodel.isPinEligible
import kotlinx.coroutines.ensureActive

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
    onSelectBot: ((String) -> Unit)? = null,
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>> = { Result.success(emptyList()) },
    onSelectModel: (ChatModelOption?) -> Unit = {},
    onRefreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)? = null,
    projects: List<RegisteredProject> = emptyList(),
    onSelectProjectTarget: (String?) -> Unit = {},
    onConfirmProjectCandidate: (HomeProjectCandidate) -> Unit = {},
    onDismissProjectRequestCard: () -> Unit = {},
    onAddAttachment: (ChatAttachmentDraft) -> Unit = {},
    onRemoveAttachment: (String) -> Unit = {},
    onAttachmentError: (String) -> Unit = {},
    onApplyStarter: (String, StarterDraftApplyMode) -> Unit = { prompt, mode ->
        val applied = ComposerDraftProtection.applyStarter(
            existingText = state.input,
            existingAttachments = state.attachments,
            prompt = prompt,
            mode = mode,
        )
        onEdit(applied.text)
    },
    onUndoStarter: () -> Unit = {},
    onDismissUndo: () -> Unit = {},
    onChoiceSelected: (String) -> Unit = {},
    onOpenProjectSession: (projectId: String, projectName: String, sessionId: String) -> Unit = { _, _, _ -> },
    onRecentSessionLogin: suspend (HostProfile, ProjectSessionSummary) -> RecentSessionLogin? = { _, _ -> null },
    onReadMaterial: suspend (HostProfile, String) -> RecentProjectMaterial? = { _, _ -> null },
    onReadMaterialResult: (suspend (HostProfile, String) -> Result<RecentProjectMaterial?>)? = null,
    onCachedMaterial: (HostProfile, String) -> RecentProjectMaterial? = { _, _ -> null },
    onOpenHostResources: (() -> Unit)? = null,
    onToggleSessionPin: ((ProjectSessionSummary, Boolean) -> Unit)? = null,
    pinEnabled: Boolean = true,
    onOpenBotCatalog: (() -> Unit)? = null,
    lastReadEpochMs: Long = 0L,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val contentState = HomeContentState.from(home)
    val approvalsAuthoritative = home.hasAuthoritativeApprovals()
    val effectivePendingConfirmCount = if (approvalsAuthoritative) pendingConfirmCount else 0
    val sessionId = state.sessionId
        ?: (contentState as? HomeContentState.Loaded)?.snapshot?.orchestratorSessionId
    val isConnected = contentState != HomeContentState.Unpaired && contentState !is HomeContentState.AuthExpired
    val hostOffline = home.isHostOffline ||
        state.connectionLost ||
        (state.resultIsError && HomeBriefingHelpers.isConnectivityError(state.resultMessage))
    val writable = contentState is HomeContentState.Loaded && !hostOffline &&
        MobileScope.isMobileOwner(activeScope) && MobileScope.isMobileOwner(home.activeHost?.scope)
    val targetAvailable = state.selectedProjectId == null || projects.any { it.projectId == state.selectedProjectId }
    val selectedProject = state.selectedProjectId?.let { id -> projects.firstOrNull { it.projectId == id } }
    val bots = home.snapshot?.bots.orEmpty()
    val mentionable = remember(bots) { HomeBriefingHelpers.mentionableBots(bots) }
    var pickedBotId by rememberSaveable(home.activeHost?.id) { mutableStateOf<String?>(null) }
    var pickedSlug by rememberSaveable(home.activeHost?.id) { mutableStateOf<String?>(null) }
    val botAvailable = !estopActive && (hostStatus == null || hostStatus.mode == HostMode.NORMAL)
    val pickedInDraft = !BriefingReducer.isProjectTargetedInput(state) &&
        pickedSlug?.let { HomeBriefingHelpers.containsMention(state.input, it) } == true
    val botUnavailable = pickedInDraft && (!botAvailable || mentionable.none { it.botId == pickedBotId && it.slug == pickedSlug })
    val canEditDraft = writable && targetAvailable && BriefingReducer.canSend(state, sessionId)
    val canSend = canEditDraft && !botUnavailable
    val topStatusPill = HomeBriefingHelpers.resolveTopStatusPill(
        contentState = contentState,
        estopActive = estopActive,
        pendingConfirmCount = effectivePendingConfirmCount,
        hostStatus = hostStatus,
        isOffline = hostOffline,
    )
    val heroStatusPill = HomeBriefingHelpers.resolveHeroStatusPill(
        contentState = contentState,
        estopActive = estopActive,
        pendingConfirmCount = effectivePendingConfirmCount,
        pendingQaCount = pendingQaCount,
        hostStatus = hostStatus,
        isOffline = hostOffline,
    )
    val attentionSection = remember(
        contentState,
        effectivePendingConfirmCount,
        pendingQaCount,
        nowMs,
        approvalsAuthoritative,
    ) {
        HomeBriefingHelpers.buildAttentionSection(
            contentState = contentState,
            pendingConfirmCount = effectivePendingConfirmCount,
            pendingQaCount = pendingQaCount,
            nowMs = nowMs,
            approvalsAuthoritative = approvalsAuthoritative,
        )
    }

    var showQuickMenu by key(home.activeHost, home.authExpired) {
        rememberSaveable { mutableStateOf(false) }
    }
    var showFiles by rememberSaveable { mutableStateOf(false) }
    var showStarterProjectPicker by rememberSaveable { mutableStateOf(false) }
    var starterPickerOpener by remember { mutableStateOf<FocusRequester?>(null) }
    var restoreStarterPickerFocus by remember { mutableStateOf(false) }
    var focusComposerAfterPicker by remember { mutableStateOf(false) }
    var pendingStarterConflict by remember { mutableStateOf<Pair<HomeStarterItem, FocusRequester>?>(null) }
    var restoreConflictFocusTarget by remember { mutableStateOf<FocusRequester?>(null) }
    val composerFocus = remember { FocusRequester() }

    LaunchedEffect(showStarterProjectPicker) {
        if (!showStarterProjectPicker) {
            if (focusComposerAfterPicker) {
                runCatching { composerFocus.requestFocus() }
                focusComposerAfterPicker = false
            } else if (restoreStarterPickerFocus) {
                runCatching { starterPickerOpener?.requestFocus() }
                restoreStarterPickerFocus = false
            }
        }
    }

    LaunchedEffect(pendingStarterConflict) {
        if (pendingStarterConflict == null && restoreConflictFocusTarget != null) {
            runCatching { restoreConflictFocusTarget?.requestFocus() }
            restoreConflictFocusTarget = null
        }
    }

    LaunchedEffect(
        home.activeHost?.id,
        home.activeHost?.baseUrl,
        home.activeHost?.pairedAtEpochMs,
        home.authExpired,
        state.selectedProjectId,
        state.isSending,
    ) {
        pendingStarterConflict = null
        restoreConflictFocusTarget = null
    }

    LaunchedEffect(
        home.activeHost?.id,
        home.activeHost?.baseUrl,
        home.activeHost?.pairedAtEpochMs,
        home.authExpired,
    ) {
        showStarterProjectPicker = false
        restoreStarterPickerFocus = false
        focusComposerAfterPicker = false
    }

    val attachmentPicker = rememberChatAttachmentPicker(
        onAttachmentReady = onAddAttachment,
        onError = onAttachmentError,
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

    val handleStarterSelected: (HomeStarterItem, FocusRequester) -> Unit = { item, opener ->
        if (!state.isSending) {
            when (val action = item.action) {
                HomeStarterAction.OpenProjectPicker -> {
                    starterPickerOpener = opener
                    restoreStarterPickerFocus = true
                    showStarterProjectPicker = true
                }
                is HomeStarterAction.InsertPrompt -> {
                    if (ComposerDraftProtection.requiresConfirmation(state.input, state.attachments)) {
                        pendingStarterConflict = item to opener
                    } else {
                        onApplyStarter(action.prompt, StarterDraftApplyMode.INSERT)
                        runCatching { composerFocus.requestFocus() }
                    }
                }
            }
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .imePadding(),
    ) {
        val permissionMode = resolveHomeComposerPermissionMode(selectedProject = selectedProject)
        val readOnlyDevice = contentState is HomeContentState.Loaded && !hostOffline && !writable
        val showHeaderContext = isConnected && (projects.isNotEmpty() || state.selectedProjectId != null)
        val targetPicker: (@Composable () -> Unit)? = if (showHeaderContext) {
            {
                HomeComposerContextRow(
                    projects = projects,
                    selectedProjectId = state.selectedProjectId,
                    permissionMode = permissionMode,
                    disabled = state.isSending,
                    onSelect = onSelectProjectTarget,
                )
            }
        } else {
            null
        }
        val hasConversation = state.messages.isNotEmpty() || state.pendingPrompt != null || state.isAwaitingReply
        val showConnectionGuide = contentState == HomeContentState.Unpaired && !hasConversation &&
            !estopActive && (hostStatus == null || hostStatus.mode == HostMode.NORMAL)
        val lastSnapshotAt = home.snapshot?.generatedAt
        val lastSnapshotEpochMs = remember(lastSnapshotAt) {
            HomeBriefingHelpers.parseTimestampEpochMs(lastSnapshotAt)
        }
        val activeHost = home.activeHost
        val connectionNotice = remember(activeHost, hostOffline, home.authExpired, home.isReconnecting, lastSnapshotEpochMs, nowMs) {
            activeHost?.takeIf { hostOffline && !home.authExpired }?.let { host ->
                HomeBriefingHelpers.resolveConnectionNotice(
                    hostName = host.displayName,
                    isReconnecting = home.isReconnecting,
                    lastSnapshotAt = lastSnapshotAt,
                    nowMs = nowMs,
                    lastSeenMs = lastSnapshotEpochMs,
                )
            }
        }
        val shownTopStatusPill = topStatusPill.takeUnless {
            showConnectionGuide ||
                home.authExpired ||
                it.tone == StatusTone.DONE ||
                (connectionNotice != null && it.action == HomeStatusPillAction.RETRY)
        }
        HomeTopChrome(
            projectSlot = if (selectedProject == null) targetPicker else null,
            projectSelected = selectedProject != null,
            title = selectedProject?.name ?: "새 대화",
            isUnpaired = showConnectionGuide,
            statusPill = shownTopStatusPill,
            onOpenDrawer = { showQuickMenu = true },
            onClickStatusPill = {
                handlePillAction(topStatusPill.action)
            },
        )
        if (connectionNotice != null) {
            HostConnectionLine(
                notice = connectionNotice,
                onReconnect = onRetry,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u),
            )
        }

        val isConversationLoading = contentState == HomeContentState.Loading || (state.isLoading && state.messages.isEmpty())
        val showStarters = !hasConversation && !isConversationLoading && showFollowUps && contentState is HomeContentState.Loaded && !hostOffline
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            if (showConnectionGuide) {
                HomeConnectionGuide(onOpenPairing, onOpenBots)
            } else if (hasConversation) {
                HomeConversationStream(
                    sessionId = sessionId,
                    messages = state.messages,
                    pendingPrompt = state.pendingPrompt,
                    isSending = state.isSending,
                    isAwaitingReply = state.isAwaitingReply,
                    canSubmitChoice = writable && state.canSubmitChoice,
                    attentionSection = attentionSection,
                    hostStatus = hostStatus,
                    activeScope = activeScope,
                    isResumingHost = isResumingHost,
                    onResumeHost = onResumeHost,
                    onOpenHostDetail = onOpenHostDetail,
                    onOpenApprovals = onOpenApprovals,
                    onOpenQaList = onOpenQaList,
                    onChoiceSelected = onChoiceSelected,
                )
            } else {
                BoxWithConstraints {
                    HomeIdleCanvas(
                        viewportHeight = maxHeight,
                        onOpenBots = onOpenBots,
                        selectedProject = selectedProject,
                        projects = projects,
                        heroStatusPill = heroStatusPill,
                        attentionSection = attentionSection,
                        isLoading = isConversationLoading,
                        showStarters = showStarters,
                        hostStatus = hostStatus,
                        activeScope = activeScope,
                        isResumingHost = isResumingHost,
                        onResumeHost = onResumeHost,
                        onOpenHostDetail = onOpenHostDetail,
                        onOpenApprovals = onOpenApprovals,
                        onOpenQaList = onOpenQaList,
                        onOpenProjectSession = onOpenProjectSession,
                        activeHost = home.activeHost,
                        onRecentSessionLogin = onRecentSessionLogin,
                        canReadMaterials = !hostOffline && contentState is HomeContentState.Loaded && home.snapshot?.projectMaterialsAvailable == true,
                        snapshotTime = home.snapshot?.generatedAt,
                        onReadMaterial = onReadMaterial,
                        onReadMaterialResult = onReadMaterialResult,
                        onCachedMaterial = onCachedMaterial,
                        onClickHeroPill = { heroStatusPill?.let { handlePillAction(it.action) } },
                        onSelectStarter = handleStarterSelected,
                    )
                }
            }
        }

        HomeProjectRequestCard(
            state = state.projectRequestState,
            writable = writable,
            onConfirmCandidate = onConfirmProjectCandidate,
            onDismiss = onDismissProjectRequestCard,
            onOpenSession = onOpenProjectSession,
        )

        if (state.activeUndoSnapshot != null) {
            HomeStarterUndoBanner(
                onUndo = {
                    onUndoStarter()
                    runCatching { composerFocus.requestFocus() }
                },
                onDismiss = onDismissUndo,
            )
        }

        if (showFollowUps && writable && state.input.isEmpty() && !state.isSending && !state.isAwaitingReply &&
            state.messages.lastOrNull()?.let { it.role == HomeChatRole.ASSISTANT && !it.isError } == true
        ) {
            val followUpFocus = remember { FocusRequester() }
            val followUpStarter = remember {
                HomeStarterItem(
                    id = "post-assistant-next-steps",
                    label = "다음에 할 일 정리하기",
                    icon = HomeStarterIcon.CHECKLIST,
                    action = HomeStarterAction.InsertPrompt("다음에 할 일을 정리해 주세요."),
                )
            }
            TextButton(
                onClick = { handleStarterSelected(followUpStarter, followUpFocus) },
                modifier = Modifier
                    .padding(horizontal = AgentFlowSpacing.s4u)
                    .heightIn(min = AgentFlowSpacing.s8u)
                    .focusRequester(followUpFocus),
            ) {
                Text("다음에 할 일 정리하기")
            }
        }

        val canSelectModel = writable && !BriefingReducer.isProjectTargetedInput(state)
        val directoryTarget = when {
            !writable || !targetAvailable || estopActive ||
                hostStatus?.mode == HostMode.QUARANTINE || hostStatus?.mode == HostMode.ADOPTING -> null
            state.selectedProjectId != null -> selectedProject?.projectId
                ?.trim()
                ?.takeIf { it.isNotEmpty() }
                ?.let { ComposerDirectoryTarget.Project(it) }
            else -> ComposerDirectoryTarget.Home
        }
        val directoryProvider = if (selectedProject != null) {
            selectedProject.defaultProvider
        } else {
            state.selectedModel?.provider ?: state.currentProvider
        }
        val matches = if (canEditDraft && botAvailable && canSelectModel) {
            HomeBriefingHelpers.mentionSuggestions(state.input, mentionable)
        } else {
            emptyList()
        }
        if (home.authExpired) {
            NaraReconnectionNote(
                draftCleared = true,
                onReconnect = onOpenPairing,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
            )
        } else if (showConnectionGuide) {
            Text(
                text = if (state.input.isNotEmpty() || state.attachments.isNotEmpty()) {
                    "연결 전에는 보낼 수 없어요. 기기를 연결하면 작성 중인 내용이 지워져요."
                } else {
                    "연결한 뒤에 보낼 수 있어요."
                },
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u),
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
            )
        }
        UnifiedChatComposer(
            modifier = if (showStarters) {
                Modifier
                    .layout { measurable, constraints ->
                        val starterHeight = AgentFlowSpacing.s8u + AgentFlowSpacing.s4u * 2
                        val reserved = if (matches.isEmpty()) minOf(starterHeight.roundToPx(), constraints.maxHeight / 2) else 0
                        val composer = measurable.measure(constraints.copy(maxHeight = constraints.maxHeight - reserved))
                        layout(composer.width, composer.height) { composer.placeRelative(0, 0) }
                    }
                    .verticalScroll(rememberScrollState(), reverseScrolling = true)
            } else {
                Modifier
            },
            value = state.input,
            placeholder = if (hasConversation) "이어서 시키기" else "무엇을 할까요?",
            footerSlot = if (selectedProject != null || readOnlyDevice) {
                {
                    Column {
                        if (selectedProject != null) targetPicker?.invoke()
                        if (readOnlyDevice) {
                            Text(
                                text = projectSessionLockNoticeText(ProjectSessionComposerLockReason.READ_ONLY),
                                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.fg3,
                            )
                        }
                    }
                }
            } else {
                null
            },
            leadingActionSlot = {
                val model = selectedProject?.defaultModel?.trim()
                if (isConnected && !hostOffline && !model.isNullOrEmpty()) {
                    Text(
                        text = model,
                        modifier = Modifier.weight(1f, fill = false).semantics { contentDescription = "프로젝트 기본 모델 $model" },
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            },
            canSend = canSend,
            isSending = state.isSending,
            onEdit = onEdit,
            onSend = { if (canSend) onSend(sessionId) },
            onOpenPlus = { showFiles = true },
            onPickPhoto = attachmentPicker.launchPhotoPicker,
            inputToolsSlot = { dismiss ->
                if (botAvailable && canSelectModel && !state.isSending && mentionable.isNotEmpty()) {
                    MobileActionRow("봇 멘션", DsIcons.TabBots, hint = "@") {
                        dismiss()
                        onEdit(state.input + if (state.input.isBlank() || state.input.last().isWhitespace()) "@" else " @")
                        composerFocus.requestFocus()
                    }
                }
                MobileActionRow("프로젝트에서 시작", DsIcons.TabProjects) { dismiss(); onOpenProjects() }
                MobileActionRow("확인함 열기", DsIcons.TabApprovals, hint = effectivePendingConfirmCount.takeIf { it > 0 }?.toString()) {
                    dismiss()
                    onOpenApprovals()
                }
                MobileActionRow("모바일 QA", DsIcons.CheckCircle, hint = pendingQaCount.takeIf { it > 0 }?.toString()) {
                    dismiss()
                    onOpenQaList()
                }
            },
            modelTargetId = sessionId.orEmpty(),
            currentModel = state.currentModel,
            selectedModel = state.selectedModel,
            showModelPicker = canSelectModel,
            usageSessionId = sessionId.orEmpty().takeIf { canSelectModel }.orEmpty(),
            modelEnabled = canSelectModel && !state.isSending && !sessionId.isNullOrBlank(),
            onLoadModels = onLoadModels,
            onSelectModel = onSelectModel,
            onRefreshModels = onRefreshModels.takeIf { canSelectModel },
            permission = permissionMode?.let {
                ChatRunPermission(
                    label = it.label,
                    detail = it.detail,
                    isFullAllow = selectedProject?.autonomy?.trim().equals("full", ignoreCase = true),
                )
            } ?: ServerRunPermission,
            voiceContext = listOf(sessionId, state.selectedProjectId, pickedBotId, activeScope),
            attachments = state.attachments,
            onRemoveAttachment = onRemoveAttachment,
            focusRequester = composerFocus,
            cursorToEndRevision = state.cursorToEndRevision,
            suggestionsSlot = if (matches.isEmpty()) null else {
                {
                    SectionLabel("봇", Modifier.semantics { heading() })
                    androidx.compose.foundation.lazy.LazyColumn(
                        modifier = Modifier.fillMaxWidth().heightIn(max = AgentFlowSpacing.s8u * 3)
                            .testTag("home-bot-mentions"),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        items(matches, key = { it.botId }) { bot ->
                            QuickMenuSheetRow(
                                title = bot.displayName,
                                subtitle = "@${bot.slug}",
                                icon = DsIcons.TabBots,
                                onClick = {
                                    pickedBotId = bot.botId
                                    pickedSlug = bot.slug
                                    onEdit(RoomThreadReducer.applyAtMention(state.input, bot.slug))
                                    composerFocus.requestFocus()
                                },
                            )
                        }
                    }
                }
            },
            errorBanner = if (botUnavailable) {
                { NoticeBox(title = "선택한 봇을 사용할 수 없습니다. 멘션을 다시 선택하세요.", body = "", tone = NoticeTone.DANGER) }
            } else if (state.resultIsError && !state.resultMessage.isNullOrBlank() &&
                !(connectionNotice != null && HomeBriefingHelpers.isConnectivityError(state.resultMessage))
            ) {
                {
                    NoticeBox(
                        title = HomeBriefingHelpers.formatUserFacingError(state.resultMessage.orEmpty()),
                        body = "",
                        tone = NoticeTone.DANGER,
                    )
                }
            } else if (state.resultMessage == CompactCommand.PENDING_NOTICE ||
                state.resultMessage == CompactCommand.REQUESTED_NOTICE
            ) {
                {
                    NoticeBox(
                        title = state.resultMessage.orEmpty(),
                        body = "",
                        tone = NoticeTone.INFO,
                        modifier = Modifier.testTag("compact_notice"),
                    )
                }
            } else {
                null
            },
            directoryTarget = directoryTarget,
            directoryProvider = directoryProvider,
        )
    }

    val conflict = pendingStarterConflict
    if (conflict != null) {
        val (item, opener) = conflict
        val prompt = (item.action as? HomeStarterAction.InsertPrompt)?.prompt.orEmpty()
        StarterDraftConflictDialog(
            starterLabel = item.label,
            existingText = state.input,
            attachmentCount = state.attachments.size,
            onAppend = {
                restoreConflictFocusTarget = composerFocus
                pendingStarterConflict = null
                onApplyStarter(prompt, StarterDraftApplyMode.APPEND)
            },
            onOverwrite = {
                restoreConflictFocusTarget = composerFocus
                pendingStarterConflict = null
                onApplyStarter(prompt, StarterDraftApplyMode.OVERWRITE)
            },
            onCancel = {
                restoreConflictFocusTarget = opener
                pendingStarterConflict = null
            },
        )
    }

    if (showStarterProjectPicker) {
        AgentFlowModalBottomSheet(
            onDismissRequest = { showStarterProjectPicker = false },
            dragHandle = null,
        ) {
            ProjectTargetList(
                projects = projects,
                selectedId = state.selectedProjectId,
                onSelect = { id ->
                    restoreStarterPickerFocus = false
                    showStarterProjectPicker = false
                    if (!state.isSending) {
                        onSelectProjectTarget(id)
                        focusComposerAfterPicker = true
                    }
                },
                onDismiss = { showStarterProjectPicker = false },
            )
        }
    }

    if (showQuickMenu) {
        MobileQuickMenuSheet(
            statusPill = topStatusPill.takeUnless {
                it.tone == StatusTone.DONE ||
                    it.action == HomeStatusPillAction.OPEN_PAIRING ||
                    it.action == HomeStatusPillAction.RETRY
            },
            projectlessSessions = home.snapshot?.projectlessSessions.orEmpty(),
            projects = projects,
            bots = bots,
            onSelectBot = onSelectBot?.let { selectBot ->
                { botId ->
                    showQuickMenu = false
                    selectBot(botId)
                }
            },
            onSearch = { showQuickMenu = false; onOpenSearch() },
            onSession = { project, session ->
                showQuickMenu = false
                onOpenProjectSession(project.projectId, project.name, session.sessionId)
            },
            onOpenApprovals = { showQuickMenu = false; onOpenApprovals() },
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
            onToggleSessionPin = onToggleSessionPin,
            pinEnabled = pinEnabled,
            pendingConfirmCount = effectivePendingConfirmCount,
            notifications = home.snapshot?.notifications.orEmpty(),
            lastReadEpochMs = lastReadEpochMs,
            onOpenBotCatalog = onOpenBotCatalog?.let { openCatalog ->
                {
                    showQuickMenu = false
                    openCatalog()
                }
            },
        )
    }

    if (showFiles) {
        ChatAttachmentSheet(
            onDismiss = { showFiles = false },
            onTakePhoto = attachmentPicker.launchCamera,
            onPickPhoto = attachmentPicker.launchPhotoPicker,
            onPickFile = attachmentPicker.launchFilePicker,
        )
    }
}

@Composable
private fun HomeConnectionGuide(onOpenPairing: () -> Unit, onOpenBots: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(AgentFlowSpacing.s4u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        Text(
            text = "작업할 Mac을 연결하세요",
            modifier = Modifier.semantics { heading() },
            style = MaterialTheme.typography.titleLarge,
            color = tokens.fg,
        )
        Text(
            text = "요청은 연결한 Mac에서 실행됩니다.",
            modifier = Modifier.padding(bottom = AgentFlowSpacing.s3u),
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
        PrimaryActionButton("기기 연결", onOpenPairing, Modifier.fillMaxWidth())
        SecondaryActionButton("내 봇과 그룹", onOpenBots, Modifier.fillMaxWidth())
    }
}

@Composable
private fun HomeTopChrome(
    projectSlot: (@Composable () -> Unit)?,
    projectSelected: Boolean,
    title: String,
    isUnpaired: Boolean,
    statusPill: HomeStatusPill?,
    onOpenDrawer: () -> Unit,
    onClickStatusPill: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .testTag("home-top-chrome")
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .padding(horizontal = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FloatingDrawerButton(onClick = onOpenDrawer, modifier = Modifier.testTag("home-drawer-button"))
        if (projectSlot != null) {
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) { projectSlot() }
        } else Text(
            text = title,
            modifier = Modifier
                .weight(1f)
                .padding(horizontal = AgentFlowSpacing.s1u)
                .semantics { heading() },
            style = MaterialTheme.typography.titleMedium.copy(
                fontSize = AgentFlowTypeScale.titleSize,
                fontWeight = FontWeight.SemiBold,
            ),
            textAlign = TextAlign.Start,
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (isUnpaired) {
            Text(
                text = "연결 안 됨",
                style = MaterialTheme.typography.labelLarge,
                color = tokens.fg2,
            )
        } else if (statusPill != null) {
            FloatingConnectionStatusPill(
                pill = statusPill,
                onClick = onClickStatusPill,
            )
        }
    }
}

@Composable
internal fun FloatingDrawerButton(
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
    Box(
        modifier = modifier
            .size(NaraTouchMetrics.touchTarget)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .clip(CircleShape)
            .semantics { contentDescription = "빠른 메뉴 열기" }
            .clickable(
                interactionSource = interactionSource,
                indication = androidx.compose.foundation.LocalIndication.current,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = DsIcons.DrawerMenu,
            contentDescription = null,
            tint = tokens.fg2,
            modifier = Modifier.size(AgentFlowComponentSize.iconLg),
        )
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
    if (pill.tone == StatusTone.DONE) {
        Box(
            modifier = modifier
                .size(AgentFlowComponentSize.controlMd)
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                }
                .testTag("home-status-pill")
                .clip(CircleShape)
                .semantics { text = AnnotatedString(pill.label) }
                .clickable(
                    interactionSource = interactionSource,
                    indication = androidx.compose.foundation.LocalIndication.current,
                    role = Role.Button,
                    onClickLabel = "기기 연결 상태: ${pill.label}",
                    onClick = onClick,
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(DsIcons.Device, null, Modifier.size(AgentFlowComponentSize.iconLg), tint = tokens.fg)
        }
    } else {
        Box(
            modifier = modifier
                .heightIn(min = AgentFlowSpacing.s8u)
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                }
                .testTag("home-status-pill")
                .clickable(
                    interactionSource = interactionSource,
                    indication = null,
                    role = Role.Button,
                    onClickLabel = "기기 연결 상태: ${pill.label}",
                    onClick = onClick,
                ),
            contentAlignment = Alignment.CenterEnd,
        ) {
            Row(
                modifier = Modifier
                    .heightIn(min = AgentFlowComponentSize.controlMd)
                    .background(tokens.s2, pillShape)
                    .border(AgentFlowBorder.hairline, tokens.line, pillShape)
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp7),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.size(AgentFlowLegacySpacing.dp7).clip(CircleShape).background(toneColor, CircleShape))
                Text(
                    text = pill.label,
                    style = MaterialTheme.typography.labelLarge,
                    color = textColor,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun HomeIdleCanvas(
    viewportHeight: Dp,
    onOpenBots: () -> Unit,
    selectedProject: RegisteredProject?,
    projects: List<RegisteredProject>,
    heroStatusPill: HomeStatusPill?,
    attentionSection: HomeAttentionSectionModel?,
    isLoading: Boolean,
    showStarters: Boolean,
    hostStatus: HostStatus?,
    activeScope: String,
    isResumingHost: Boolean,
    onResumeHost: () -> Unit,
    onOpenHostDetail: () -> Unit,
    onOpenApprovals: () -> Unit,
    onOpenQaList: () -> Unit,
    onOpenProjectSession: (projectId: String, projectName: String, sessionId: String) -> Unit,
    activeHost: HostProfile?,
    onRecentSessionLogin: suspend (HostProfile, ProjectSessionSummary) -> RecentSessionLogin?,
    canReadMaterials: Boolean,
    snapshotTime: String?,
    onReadMaterial: suspend (HostProfile, String) -> RecentProjectMaterial?,
    onReadMaterialResult: (suspend (HostProfile, String) -> Result<RecentProjectMaterial?>)? = null,
    onCachedMaterial: (HostProfile, String) -> RecentProjectMaterial?,
    onClickHeroPill: () -> Unit,
    onSelectStarter: (HomeStarterItem, FocusRequester) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val config = LocalConfiguration.current
    val recentSession = remember(projects, selectedProject?.projectId) {
        val targetId = selectedProject?.projectId
        projects.asSequence()
            .filter { targetId == null || it.projectId == targetId }
            .flatMap { project ->
                project.sessions.asSequence()
                    .filter { it.projectId == project.projectId && !it.isArchived }
                    .map { project to it }
            }
            .maxByOrNull { (_, session) -> session.updatedAtEpochMs }
    }
    val compact = AgentFlowStartMetrics.compact(viewportHeight, showStarters && recentSession != null, LocalDensity.current.fontScale)
    val stacked = !compact && AgentFlowStartMetrics.stacked(config.screenWidthDp)
    val arrangement = if (selectedProject != null) {
        Arrangement.spacedBy(AgentFlowSpacing.s4u + AgentFlowSpacing.s0_5u)
    } else {
        Arrangement.spacedBy(AgentFlowSpacing.s4u, Alignment.CenterVertically)
    }
    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(key(activeHost, selectedProject?.projectId) { rememberScrollState() })
            .testTag("home-idle-scroll")
            .padding(
                start = AgentFlowStartMetrics.horizontalInset(stacked),
                end = AgentFlowStartMetrics.horizontalInset(stacked),
                top = if (selectedProject != null) AgentFlowSpacing.s3u else AgentFlowStartMetrics.panelTop,
                bottom = AgentFlowStartMetrics.panelBottom,
            ),
        verticalArrangement = arrangement,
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

        if (isLoading) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = AgentFlowSpacing.s7u)
                    .testTag("home-loading-state"),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s6u),
            ) {
                BrandLogo(size = AgentFlowComponentSize.controlMd - AgentFlowSpacing.s2u)
                ConversationLoadingSkeleton()
            }
        } else {
            if (selectedProject != null) {
                key(activeHost, selectedProject.projectId) {
                    ProjectWelcome(selectedProject.name, stacked)
                }
                if (heroStatusPill != null) {
                    HeroActionPill(pill = heroStatusPill, onClick = onClickHeroPill)
                }
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(
                            top = if (compact) AgentFlowSpacing.s2u else AgentFlowSpacing.s9u,
                            bottom = AgentFlowSpacing.s2u,
                        )
                        .testTag("home-welcome-header"),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    Text(
                        text = "무엇을 할까요?",
                        modifier = Modifier.fillMaxWidth().semantics { heading() },
                        style = MaterialTheme.typography.titleMedium.copy(
                            fontSize = AgentFlowTypeScale.h2Size,
                            fontWeight = FontWeight.SemiBold,
                        ),
                        color = tokens.fg,
                        textAlign = TextAlign.Center,
                    )
                    Text(
                        text = "말로 적으면 돼요. 코딩이 아니어도 괜찮아요.",
                        modifier = Modifier.fillMaxWidth(),
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontSize = AgentFlowTypeScale.uiSize,
                            fontWeight = FontWeight.Normal,
                        ),
                        color = tokens.fg3,
                        textAlign = TextAlign.Center,
                    )
                    if (heroStatusPill != null) {
                        HeroActionPill(
                            pill = heroStatusPill,
                            onClick = onClickHeroPill,
                        )
                    }
                }
            }

            if (showStarters && recentSession != null) {
                val (project, session) = recentSession
                val loginState = remember(activeHost, project.projectId, session.sessionId, session.updatedAtEpochMs, session.status) {
                    mutableStateOf<RecentSessionLogin?>(null)
                }
                LaunchedEffect(loginState) {
                    if (activeHost != null && session.sessionId.isNotBlank() &&
                        (session.statusTone == StatusTone.IDLE || session.statusTone == StatusTone.FAILED)
                    ) {
                        loginState.value = onRecentSessionLogin(activeHost, session)
                    }
                }
                val login = loginState.value
                val failed = login != null || session.statusTone == StatusTone.FAILED
                val shape = RoundedCornerShape(AgentFlowRadius.lg)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = AgentFlowSpacing.s8u)
                        .clip(shape)
                        .background(tokens.lift, shape)
                        .clickable(role = Role.Button, onClickLabel = "이전 대화 열기") {
                            onOpenProjectSession(project.projectId, project.name, session.sessionId)
                        }
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u)
                        .testTag("home-recent-session-row"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                ) {
                    Icon(
                        imageVector = when {
                            login != null -> DsIcons.Lock
                            failed -> DsIcons.Warning
                            else -> DsIcons.TabThreads
                        },
                        contentDescription = null,
                        tint = if (failed) tokens.needs else tokens.accent,
                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                    )
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                    ) {
                        Text(
                            text = session.displayTitle,
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.fg,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = if (login == null) "${project.name} · ${session.statusLabelKo}" else project.name,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (login != null) {
                            Text(
                                text = when (login) {
                                    RecentSessionLogin.EXPIRED -> "로그인 만료로 중단 · 이전 대화 열기"
                                    RecentSessionLogin.REQUIRED -> "로그인 필요 · 이전 대화 열기"
                                },
                                modifier = Modifier.fillMaxWidth(),
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg2,
                            )
                        }
                    }
                    Icon(
                        imageVector = DsIcons.Chevron,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                }
            }

            val projectId = selectedProject?.projectId
            val canLoad = activeHost != null && projectId != null && canReadMaterials
            val initialMaterial = remember(activeHost, projectId, canLoad) {
                if (canLoad) onCachedMaterial(activeHost!!, projectId!!) else null
            }
            val recent = remember(activeHost, projectId, canLoad) {
                mutableStateOf(initialMaterial)
            }
            var awaitingMaterial by remember(recent) {
                mutableStateOf(canLoad && initialMaterial == null)
            }
            val latestOnReadMaterial by rememberUpdatedState(onReadMaterial)
            val latestOnReadMaterialResult by rememberUpdatedState(onReadMaterialResult)
            val latestOnCachedMaterial by rememberUpdatedState(onCachedMaterial)
            LaunchedEffect(recent, snapshotTime) {
                if (activeHost != null && projectId != null && canReadMaterials) {
                    val cached = latestOnCachedMaterial(activeHost, projectId)
                    if (recent.value == null && cached != null) {
                        recent.value = cached
                        awaitingMaterial = false
                    }
                    val reader = latestOnReadMaterialResult
                    val readResult = if (reader != null) {
                        reader(activeHost, projectId)
                    } else {
                        Result.success(latestOnReadMaterial(activeHost, projectId))
                    }
                    ensureActive()
                    readResult.onSuccess { material ->
                        recent.value = material
                    }
                    awaitingMaterial = false
                }
            }
            val material = recent.value
            if (material != null && material.title.isNotBlank()) {
                key(activeHost, projectId, material.kind, material.title, material.excerpt) {
                    ProjectMaterialPreview(material, awaitingMaterial)
                }
            }
            if (showStarters) {
                HomeStarterList(
                    stacked = stacked,
                    compact = compact,
                    items = HomeBriefingHelpers.homeStartItems(selectedProject, material.takeUnless { awaitingMaterial }),
                    loadingFirst = awaitingMaterial,
                    onSelect = onSelectStarter,
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ProjectWelcome(name: String, stacked: Boolean) {
    val colors = AgentFlowTokens.colors
    val opened = remember { java.time.LocalTime.now().format(java.time.format.DateTimeFormatter.ofPattern("HH:mm")) }
    val body = MaterialTheme.typography.bodyLarge.copy(lineHeight = AgentFlowTypeScale.h2LineHeight)
    Column(
        Modifier.fillMaxWidth().testTag("home-welcome-header"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s4u),
    ) {
        val titleStyle = body.copy(fontWeight = FontWeight.Bold)
        val lineHeight = Modifier.heightIn(min = AgentFlowSpacing.s6u + AgentFlowSpacing.s0_5u)
        FlowRow(
            modifier = Modifier.semantics(mergeDescendants = true) { heading() },
            maxItemsInEachRow = if (stacked) 2 else 1,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Text("안녕하세요! ${name} 프로젝트의", modifier = lineHeight, style = titleStyle, color = colors.fg)
            Text("Nara PM이에요.", modifier = lineHeight, style = titleStyle, color = colors.fg)
        }
        Text("할 일을 말해 주세요. 예를 들면 이런 걸 도와드려요.", style = body, color = colors.fg2)
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
            for (line in listOf("프로젝트 상태 확인 (QA, 열린 작업, 실행 중인 런)", "새 작업 범위 정하기와 계획 세우기", "작업 진행 확인과 결과 리뷰")) {
                Row(
                    modifier = lineHeight,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.Top,
                ) {
                    Text("•", Modifier.widthIn(min = AgentFlowSpacing.s3_5u).clearAndSetSemantics {}, style = body, color = colors.fg3, textAlign = TextAlign.End)
                    Text(line, style = body, color = colors.fg2)
                }
            }
        }
        Text(opened, Modifier.padding(bottom = AgentFlowSpacing.s0_5u), style = MaterialTheme.typography.labelMedium, color = colors.fg3)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ProjectMaterialPreview(material: RecentProjectMaterial, refreshing: Boolean) {
    val colors = AgentFlowTokens.colors
    var expanded by remember { mutableStateOf(false) }
    if (!refreshing) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            SectionLabel("최근 자료")
            AgentFlowStartCard(
                label = material.title,
                icon = if (HomeBriefingHelpers.isEventMaterial(material)) DsIcons.Schedule else DsIcons.EditNote,
                iconBackground = colors.accentTint,
                iconTint = colors.accentTintInk,
                trailingIcon = DsIcons.Chevron,
                actionLabel = "최근 자료 미리보기",
                stacked = false,
                supportingText = material.excerpt,
                modifier = Modifier.testTag("project-start-material"),
            ) { expanded = true }
        }
    }
    if (expanded) {
        AgentFlowModalBottomSheet(onDismissRequest = { expanded = false }) {
            val excerptText = material.excerpt.ifBlank { "미리 볼 내용이 없어요." }
            val viewerState = remember(material, refreshing) {
                val lowerTitle = material.title.lowercase()
                val isMarkup = lowerTitle.endsWith(".html") || lowerTitle.endsWith(".htm") || lowerTitle.endsWith(".svg")
                val viewerKind = if (HomeBriefingHelpers.isEventMaterial(material) || isMarkup) ViewerKind.CODE else ViewerKind.MARKDOWN
                val meta = FileMetaResponse(
                    exists = true,
                    path = material.title,
                    name = material.title,
                    sizeBytes = excerptText.toByteArray(Charsets.UTF_8).size.toLong(),
                    etag = "material-${material.kind}-${material.title.hashCode()}",
                    viewerKind = viewerKind,
                    mimeType = if (viewerKind == ViewerKind.MARKDOWN) "text/markdown" else "text/plain",
                    isExecutable = false,
                    previewable = true,
                    maxPreviewBytes = FileViewerLimits.MAX_TEXT_PREVIEW_BYTES,
                )
                FileViewerState(
                    viewerId = "briefing-material",
                    activePath = meta.path,
                    activeEtag = meta.etag,
                    meta = meta,
                    phase = if (refreshing) FileViewerPhase.Loading else FileViewerPhase.Ready,
                    content = FileViewerContent.TextPayload(text = excerptText),
                    canShare = false,
                )
            }
            Column(
                Modifier.fillMaxWidth().padding(AgentFlowSpacing.s4u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                NaraFileViewer(
                    state = viewerState,
                    modifier = Modifier.fillMaxWidth().weight(1f, fill = false),
                )
                TextButton(onClick = { expanded = false }) { Text("닫기") }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HomeStarterList(
    stacked: Boolean,
    compact: Boolean,
    items: List<HomeStarterItem>,
    loadingFirst: Boolean,
    onSelect: (HomeStarterItem, FocusRequester) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val chipShape = RoundedCornerShape(AgentFlowRadius.md)
    FlowRow(
        modifier = modifier
            .fillMaxWidth()
            .testTag("home-starter-list"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.CenterHorizontally),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        items.forEachIndexed { index, item ->
            if (index == 0 && loadingFirst) {
                Box(
                    modifier = Modifier
                        .heightIn(min = AgentFlowSpacing.s7u)
                        .clip(chipShape)
                        .background(tokens.s2, chipShape)
                        .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1u),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        "불러오는 중",
                        color = tokens.fg3,
                        style = MaterialTheme.typography.labelMedium.copy(fontSize = AgentFlowTypeScale.xs2Size),
                    )
                }
                return@forEachIndexed
            }
            val rowFocus = remember { FocusRequester() }
            val actionLabel = if (item.action is HomeStarterAction.OpenProjectPicker) {
                "프로젝트 목록 열기"
            } else {
                "입력창에 예시 채우기"
            }
            Box(
                modifier = Modifier
                    .heightIn(min = NaraTouchMetrics.touchTarget)
                    .focusRequester(rowFocus)
                    .clip(chipShape)
                    .clickable(
                        role = Role.Button,
                        onClickLabel = actionLabel,
                        onClick = { onSelect(item, rowFocus) },
                    )
                    .testTag("home-starter-row-${item.id}"),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    modifier = Modifier
                        .heightIn(min = AgentFlowSpacing.s7u)
                        .clip(chipShape)
                        .background(tokens.s2, chipShape)
                        .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1u),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = item.label,
                        style = MaterialTheme.typography.labelMedium.copy(
                            fontSize = AgentFlowTypeScale.xs2Size,
                            fontWeight = FontWeight.Medium,
                        ),
                        color = tokens.fg2,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HomeStarterUndoBanner(
    onUndo: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u)
            .clip(shape)
            .background(tokens.lift, shape)
            .padding(start = AgentFlowSpacing.s3u, end = AgentFlowSpacing.s1u, top = AgentFlowSpacing.s1u, bottom = AgentFlowSpacing.s1u)
            .testTag("home-starter-undo-banner"),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FlowRow(
            modifier = Modifier.weight(1f),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Text(
                text = "예시를 입력창에 반영했어요.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
                modifier = Modifier.align(Alignment.CenterVertically),
            )
            Box(
                modifier = Modifier
                    .heightIn(min = AgentFlowSpacing.s8u)
                    .clip(RoundedCornerShape(AgentFlowRadius.md))
                    .clickable(role = Role.Button, onClickLabel = "이전 초안으로 되돌리기", onClick = onUndo)
                    .padding(horizontal = AgentFlowSpacing.s2u)
                    .testTag("home-starter-undo-button"),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "되돌리기",
                    style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.accent,
                )
            }
        }
        Box(
            modifier = Modifier
                .size(AgentFlowSpacing.s8u)
                .clip(CircleShape)
                .clickable(role = Role.Button, onClickLabel = "되돌리기 안내 닫기", onClick = onDismiss),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = Icons.Rounded.Close,
                contentDescription = "되돌리기 안내 닫기",
                tint = tokens.fg3,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
        }
    }
}

@Composable
private fun StarterDraftConflictDialog(
    starterLabel: String,
    existingText: String,
    attachmentCount: Int,
    onAppend: () -> Unit,
    onOverwrite: () -> Unit,
    onCancel: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val dialogShape = RoundedCornerShape(AgentFlowRadius.xl)
    val previewShape = RoundedCornerShape(AgentFlowRadius.md)
    Dialog(onDismissRequest = onCancel) {
        Surface(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("starter-conflict-dialog"),
            shape = dialogShape,
            color = tokens.sheetBg,
            contentColor = tokens.fg,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .border(AgentFlowBorder.hairline, tokens.line2, dialogShape)
                    .padding(AgentFlowSpacing.s5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                Text(
                    text = "작성 중인 내용이 있어요",
                    style = MaterialTheme.typography.titleLarge,
                    color = tokens.fg,
                    modifier = Modifier.semantics { heading() },
                )
                Text(
                    text = "'$starterLabel' 예시를 어떻게 넣을까요? 기존 첨부와 초안은 되돌리기로 복구할 수 있어요.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(previewShape)
                        .background(tokens.s2, previewShape)
                        .border(AgentFlowBorder.hairline, tokens.line, previewShape)
                        .padding(AgentFlowSpacing.s3u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    if (existingText.isNotEmpty()) {
                        Text(
                            text = if (existingText.isBlank()) "공백·줄바꿈 입력 유지됨" else existingText,
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg,
                            maxLines = 3,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.testTag("starter-conflict-draft-preview"),
                        )
                    }
                    if (attachmentCount > 0) {
                        Text(
                            text = "첨부 파일 ${attachmentCount}개 유지됨",
                            style = MaterialTheme.typography.labelLarge,
                            color = tokens.accent,
                            modifier = Modifier.testTag("starter-conflict-attachment-count"),
                        )
                    }
                }
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    if (existingText.isNotEmpty()) {
                        StarterConflictActionButton(
                            label = "이어 붙이기",
                            primary = true,
                            testTag = "starter-conflict-append",
                            onClick = onAppend,
                        )
                    }
                    StarterConflictActionButton(
                        label = "덮어쓰기",
                        primary = existingText.isEmpty(),
                        testTag = "starter-conflict-overwrite",
                        onClick = onOverwrite,
                    )
                    StarterConflictActionButton(
                        label = "취소",
                        primary = false,
                        testTag = "starter-conflict-cancel",
                        onClick = onCancel,
                    )
                }
            }
        }
    }
}

@Composable
private fun StarterConflictActionButton(
    label: String,
    primary: Boolean,
    testTag: String,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowSpacing.s8u)
            .clip(shape)
            .background(if (primary) tokens.action else tokens.s2, shape)
            .border(
                width = AgentFlowBorder.hairline,
                color = if (primary) tokens.action else tokens.line2,
                shape = shape,
            )
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u)
            .testTag(testTag),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
            color = if (primary) tokens.actionInk else tokens.fg,
            textAlign = TextAlign.Center,
        )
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
            .heightIn(min = AgentFlowSpacing.s8u)
            .clip(pillShape)
            .background(toneColor.copy(alpha = 0.14f), pillShape)
            .border(AgentFlowBorder.hairline, toneColor.copy(alpha = 0.30f), pillShape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = pill.label,
            style = MaterialTheme.typography.labelLarge,
            color = textColor,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Icon(
            imageVector = DsIcons.Chevron,
            contentDescription = null,
            tint = textColor,
            modifier = Modifier.size(AgentFlowSpacing.s3_5u),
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
    canSubmitChoice: Boolean,
    attentionSection: HomeAttentionSectionModel?,
    hostStatus: HostStatus?,
    activeScope: String,
    isResumingHost: Boolean,
    onResumeHost: () -> Unit,
    onOpenHostDetail: () -> Unit,
    onOpenApprovals: () -> Unit,
    onOpenQaList: () -> Unit,
    onChoiceSelected: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    ChatScreenList(
        conversationKey = sessionId,
        hasMessages = messages.isNotEmpty() || pendingPrompt != null || isAwaitingReply,
        modifier = modifier,
        spacing = AgentFlowSpacing.s3_5u,
        bottomPadding = AgentFlowSpacing.s4u,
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
        itemsIndexed(
            items = messages,
            key = { _, message -> message.id },
        ) { index, message ->
            when {
                message.role == HomeChatRole.USER -> HomeUserBubble(text = message.text)
                message.isError -> NoticeBox(
                    title = "실행 오류",
                    body = HomeBriefingHelpers.formatUserFacingError(message.text),
                    tone = NoticeTone.DANGER,
                )
                else -> Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    val (reportBlocks, otherBlocks) = remember(message.genuiBlocks) {
                        partitionInlineReportBlocks(message.genuiBlocks)
                    }
                    if (reportBlocks.isNotEmpty()) {
                        NaraInlineReportGroup(blocks = reportBlocks)
                    }
                    if (message.displayText.isNotBlank() || message.genuiBlocks.isEmpty()) {
                        HomeAssistantProse(text = message.displayText)
                    }
                    otherBlocks.forEach { block ->
                        SessionChoiceBlock(
                            block = block,
                            onSubmit = if (index == messages.lastIndex && canSubmitChoice) onChoiceSelected else null,
                        )
                    }
                }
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
    val bubbleShape = RoundedCornerShape(AgentFlowRadius.lg)
    BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
        val maxBubbleWidth = minOf(maxWidth * 0.78f, 528.dp)
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.End,
        ) {
            Box(
                modifier = Modifier
                    .widthIn(max = maxBubbleWidth)
                    .clip(bubbleShape)
                    .background(tokens.s2, bubbleShape)
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2_5u),
            ) {
                Text(
                    text = text,
                    style = MaterialTheme.typography.bodyMedium.copy(
                        fontSize = AgentFlowTypeScale.bodySize,
                        fontWeight = FontWeight.Normal,
                    ),
                    color = tokens.fg,
                )
            }
        }
    }
}

@Composable
private fun HomeAssistantProse(text: String) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth().padding(end = AgentFlowSpacing.s6u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.Top,
    ) {
        BrandLogo(
            size = AgentFlowLegacySpacing.dp18,
            modifier = Modifier.padding(top = AgentFlowSpacing.s0_5u),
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
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CircularProgressIndicator(
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            strokeWidth = AgentFlowBorder.thick,
            color = tokens.fg3,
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
            .border(AgentFlowBorder.hairline, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = AgentFlowComponentSize.controlMd)
                .clickable(role = Role.Button) { expanded = !expanded }
                .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
                modifier = Modifier.size(AgentFlowLegacySpacing.dp18),
            )
        }

        AnimatedVisibility(
            visible = expanded,
            enter = fadeIn() + expandVertically(),
            exit = fadeOut() + shrinkVertically(),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(start = AgentFlowSpacing.s3_5u, end = AgentFlowSpacing.s3_5u, bottom = AgentFlowSpacing.s3_5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            ) {
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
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
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
                modifier = Modifier.weight(1f).padding(end = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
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
            .heightIn(min = AgentFlowSpacing.s8u)
            .clip(shape)
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, tokens.line2, shape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = tokens.fg,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
    }
}

private const val RECENT_DRAWER_LIMIT = 5

internal data class DrawerPinnedState(
    val allPinnedIds: Set<String>,
    val visiblePinnedEntries: List<PinnedSessionEntry>,
)

internal fun resolveDrawerPinnedState(
    projects: List<RegisteredProject>,
    projectlessSessions: List<ProjectSessionSummary>,
    query: String,
): DrawerPinnedState {
    val allPinned = collectPinnedSessions(projects, projectlessSessions, query = "")
    val allPinnedIds = allPinned.mapTo(mutableSetOf()) { it.session.sessionId }
    val term = query.trim()
    val visible = if (term.isEmpty()) {
        allPinned
    } else {
        allPinned.filter { entry ->
            entry.session.displayTitle.contains(term, true) ||
                entry.projectName?.contains(term, true) == true
        }
    }
    return DrawerPinnedState(allPinnedIds = allPinnedIds, visiblePinnedEntries = visible)
}

internal fun shouldAutoExpandPinned(
    previousAllPinnedIds: Set<String>,
    nextAllPinnedIds: Set<String>,
): Boolean = (nextAllPinnedIds - previousAllPinnedIds).isNotEmpty()

internal fun recentDrawerSessions(
    projects: List<RegisteredProject>,
    projectlessSessions: List<ProjectSessionSummary> = emptyList(),
    excludeIds: Set<String> = emptySet(),
    filter: (ProjectSessionSummary) -> Boolean = { true },
    limit: Int? = RECENT_DRAWER_LIMIT,
): List<Pair<RegisteredProject, ProjectSessionSummary>> {
    val fromProjects = projects.flatMap { project ->
        project.sessions
            .filter { !it.isArchived && !it.isSideChat && !it.isEmptyInternalOrchestrator && it.sessionId !in excludeIds && (it.projectId == project.projectId || it.projectId.isBlank()) }
            .map { project to it }
    }
    val seenIds = fromProjects.mapTo(mutableSetOf()) { it.second.sessionId }
    val fromProjectless = projectlessSessions
        .filter { !it.isArchived && !it.isSideChat && !it.isEmptyInternalOrchestrator && it.sessionId !in seenIds && it.sessionId !in excludeIds }
        .map { session ->
            val label = if (session.role.equals("orchestrator", ignoreCase = true)) "총괄" else "일반"
            RegisteredProject(projectId = "", name = label) to session
        }
    val filtered = (fromProjects + fromProjectless)
        .filter { filter(it.second) }
        .sortedByDescending { it.second.updatedAtEpochMs }
    return if (limit != null) filtered.take(limit) else filtered
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MobileQuickMenuSheet(
    statusPill: HomeStatusPill?,
    initiallyRecent: Boolean = true,
    projects: List<RegisteredProject>,
    projectlessSessions: List<ProjectSessionSummary> = emptyList(),
    onOpenApprovals: () -> Unit,
    onSearch: () -> Unit,
    onSession: (RegisteredProject, ProjectSessionSummary) -> Unit,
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
    onToggleSessionPin: ((ProjectSessionSummary, Boolean) -> Unit)? = null,
    pinEnabled: Boolean = true,
    pendingConfirmCount: Int = 0,
    notifications: List<NotificationEntry> = emptyList(),
    lastReadEpochMs: Long = 0L,
    bots: List<BotSummary> = emptyList(),
    onSelectBot: ((String) -> Unit)? = null,
    onOpenBotCatalog: (() -> Unit)? = null,
    onRenameSession: ((ProjectSessionSummary) -> Unit)? = null,
    onArchiveSession: ((ProjectSessionSummary) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var query by rememberSaveable { mutableStateOf("") }
    var pinnedExpanded by rememberSaveable { mutableStateOf(true) }
    var overflowSession by remember { mutableStateOf<ProjectSessionSummary?>(null) }
    var drawerFilter by rememberSaveable { mutableStateOf(ConversationFilter.ALL) }
    var toolsExpanded by rememberSaveable { mutableStateOf(false) }
    val drawerPinnedState = remember(projects, projectlessSessions, query) {
        resolveDrawerPinnedState(projects, projectlessSessions, query)
    }
    val allPinnedIds = drawerPinnedState.allPinnedIds
    val unreadSessionIds = remember(notifications, lastReadEpochMs) {
        notifications
            .filter { !it.sessionId.isNullOrBlank() && NotificationProjection.isUnread(it, lastReadEpochMs) }
            .mapTo(mutableSetOf()) { it.sessionId.orEmpty() }
    }
    val filterMatches: (ProjectSessionSummary) -> Boolean = { session ->
        when (drawerFilter) {
            ConversationFilter.ALL -> true
            ConversationFilter.RUNNING -> session.isActiveTurn
            ConversationFilter.WAITING -> session.linkedCardState == CardState.NEEDS_YOU ||
                session.status.trim().lowercase() in setOf("waiting", "awaiting_owner", "needs_you", "waiting_approval")
            ConversationFilter.UNREAD -> session.sessionId in unreadSessionIds
        }
    }
    val pinnedEntries = remember(drawerPinnedState, drawerFilter, unreadSessionIds) {
        drawerPinnedState.visiblePinnedEntries.filter { filterMatches(it.session) }
    }
    val term = query.trim()
    val matchesQuery: (RegisteredProject, ProjectSessionSummary) -> Boolean = { project, session ->
        term.isEmpty() ||
            session.displayTitle.contains(term, true) ||
            (session.projectId.isNotBlank() && project.name.contains(term, true))
    }
    val allSortedDrawerSessions = remember(projects, projectlessSessions) {
        recentDrawerSessions(projects, projectlessSessions, excludeIds = emptySet(), limit = null)
    }
    val allDrawerSessions = remember(allSortedDrawerSessions, term) {
        if (term.isEmpty()) {
            allSortedDrawerSessions
        } else {
            allSortedDrawerSessions.filter { (project, session) -> matchesQuery(project, session) }
        }
    }
    val drawerFilterCounts = remember(allDrawerSessions, unreadSessionIds) {
        val unique = allDrawerSessions.map { it.second }.distinctBy { it.sessionId }
        ConversationFilterCounts(
            all = unique.size,
            running = unique.count { it.isActiveTurn },
            waiting = unique.count {
                it.linkedCardState == CardState.NEEDS_YOU ||
                    it.status.trim().lowercase() in setOf("waiting", "awaiting_owner", "needs_you", "waiting_approval")
            },
            unread = unique.count { it.sessionId in unreadSessionIds },
        )
    }
    var previousPinnedIds by remember { mutableStateOf(allPinnedIds) }
    LaunchedEffect(allPinnedIds) {
        if (shouldAutoExpandPinned(previousPinnedIds, allPinnedIds)) {
            pinnedExpanded = true
        }
        previousPinnedIds = allPinnedIds
    }
    val actions = LocalMobileMenu.current
    MobileMenuDrawer(
        onDismiss = onDismiss,
        onSettings = onOpenSettings,
        onNotifications = onOpenNotifications,
        footerExpanded = toolsExpanded,
        title = {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                BrandLogo(size = AgentFlowComponentSize.avatarSm)
                Text(
                    "Nara",
                    modifier = Modifier.weight(1f).testTag("home-drawer-heading"),
                    style = MaterialTheme.typography.titleMedium.copy(
                        fontSize = AgentFlowTypeScale.titleSize,
                        fontWeight = FontWeight.Medium,
                    ),
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (statusPill != null && statusPill.tone != StatusTone.DONE) {
                    StatusPill(text = statusPill.label, tone = statusPill.tone)
                }
            }
        },
        footerPrefix = {
            MobileActionRow(
                "모두 멈추기",
                DsIcons.Stop,
                hint = if (estopActive) "정지 중" else null,
                compact = true,
                active = estopActive,
                onClick = onOpenHalt,
            )
            MobileActionRow(
                "작업 도구",
                DsIcons.Layers,
                compact = true,
                modifier = Modifier.semantics { stateDescription = if (toolsExpanded) "펼쳐짐" else "접힘" },
                onClick = { toolsExpanded = !toolsExpanded },
            )
            if (toolsExpanded) {
                if (actions != null) {
                    MobileActionRow("작업 흐름", DsIcons.Flow, compact = true) { onDismiss(); actions.onSettingsTool(SettingsStart.FLOW) }
                    MobileActionRow("일정", DsIcons.Schedule, compact = true) { onDismiss(); actions.onSchedule() }
                    MobileActionRow("연결 · 채널", DsIcons.Channels, compact = true) { onDismiss(); actions.onSettingsTool(SettingsStart.CHANNELS) }
                    MobileActionRow("Diff · PR", DsIcons.Changes, compact = true) { onDismiss(); actions.onProjectTool(ProjectStart.CHANGES) }
                    MobileActionRow("운영 점검", DsIcons.Operations, compact = true) { onDismiss(); actions.onOperations() }
                    MobileActionRow("새 작업", DsIcons.Task, compact = true) { onDismiss(); actions.onProjectTool(ProjectStart.TASK) }
                }
                MobileActionRow("모바일 QA", DsIcons.CheckCircle, hint = pendingQaCount.takeIf { it > 0 }?.toString(), compact = true, onClick = onOpenQaList)
                MobileActionRow("기기 연결", DsIcons.QrGrid, compact = true, onClick = onOpenPairing)
            }
        },
    ) {
        var recent by rememberSaveable { mutableStateOf(initiallyRecent) }
        if (actions != null) {
            MobileDrawerActions(
                onNew = { onDismiss(); actions.onProjectTool(ProjectStart.NEW_CHAT) },
                onSearch = onSearch,
            )
        } else {
            MobileActionRow("검색", DsIcons.Search, compact = true, onClick = onSearch)
        }
        MobileActionRow(
            "확인",
            DsIcons.Shield,
            hint = pendingConfirmCount.takeIf { it > 0 }?.toString(),
            hintTint = if (pendingConfirmCount > 0) tokens.needs else null,
            active = pendingConfirmCount > 0,
            compact = true,
            onClick = onOpenApprovals,
        )
        NaraConversationFilterCapsules(
            selectedFilter = drawerFilter,
            counts = drawerFilterCounts,
            onSelect = { drawerFilter = it },
            modifier = Modifier.padding(vertical = AgentFlowSpacing.s1u),
        )
        if (pinnedEntries.isNotEmpty()) {
            val collapsible = pinnedEntries.size >= PINNED_COLLAPSE_THRESHOLD
            val isFiltering = query.trim().isNotEmpty()
            val showPinnedItems = !collapsible || pinnedExpanded || isFiltering
            NaraPinnedSectionHeader(
                count = pinnedEntries.size,
                expanded = showPinnedItems,
                collapsible = collapsible && !isFiltering,
                onToggle = { pinnedExpanded = !pinnedExpanded },
                modifier = Modifier.testTag("drawer-pinned-section-header"),
            )
            if (showPinnedItems) {
                pinnedEntries.forEach { entry ->
                    val hasOverflow = (onToggleSessionPin != null && isPinEligible(entry.session)) ||
                        onRenameSession != null ||
                        onArchiveSession != null
                    PinnedSessionListRow(
                        title = entry.session.displayTitle,
                        subtitle = entry.projectName,
                        pinned = true,
                        pinEnabled = pinEnabled && onToggleSessionPin != null,
                        showPinButton = !hasOverflow,
                        onOpen = {
                            onSession(
                                RegisteredProject(projectId = entry.projectId, name = entry.openProjectName),
                                entry.session,
                            )
                        },
                        onTogglePin = {
                            onToggleSessionPin?.invoke(entry.session, false)
                        },
                        onOverflow = if (hasOverflow) { { overflowSession = entry.session } } else null,
                        modifier = Modifier.testTag("drawer-pinned-row-${entry.session.sessionId}"),
                    )
                }
            }
        }
        MobileActionRow(
            "최근 대화",
            DsIcons.Recent,
            compact = true,
            modifier = Modifier.semantics { stateDescription = if (recent) "펼쳐짐" else "접힘" },
        ) { recent = !recent }
        if (recent) {
            val sessions = remember(allDrawerSessions, allPinnedIds, drawerFilter, unreadSessionIds) {
                allDrawerSessions
                    .asSequence()
                    .filter { (_, session) -> session.sessionId !in allPinnedIds && filterMatches(session) }
                    .take(RECENT_DRAWER_LIMIT)
                    .toList()
            }
            if (sessions.isEmpty()) {
                Column(Modifier.padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2u)) {
                    SectionLabel("최근 대화 없음")
                }
            }
            sessions.forEach { (project, session) ->
                if (onToggleSessionPin != null) {
                    val eligible = isPinEligible(session)
                    val hasOverflow = eligible || onRenameSession != null || onArchiveSession != null
                    PinnedSessionListRow(
                        title = session.displayTitle,
                        subtitle = if (session.projectId.isNotBlank()) project.name else null,
                        pinned = session.isPinned,
                        pinEnabled = pinEnabled && eligible,
                        showPinButton = eligible && !hasOverflow,
                        onOpen = { onSession(project, session) },
                        onTogglePin = {
                            val nextPinned = !session.isPinned
                            if (nextPinned) pinnedExpanded = true
                            onToggleSessionPin(session, nextPinned)
                        },
                        onOverflow = if (hasOverflow) { { overflowSession = session } } else null,
                        modifier = Modifier.testTag("drawer-recent-row-${session.sessionId}"),
                    )
                } else {
                    MobileActionRow(
                        session.displayTitle,
                        DsIcons.TabThreads,
                        hint = if (session.projectId.isNotBlank()) project.name else null,
                        compact = true,
                    ) {
                        onSession(project, session)
                    }
                }
            }
        }
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = AgentFlowSpacing.s3u, bottom = AgentFlowSpacing.s1u)
                .testTag("drawer-bots-section"),
        ) {
            SectionLabel("봇", Modifier.padding(horizontal = AgentFlowSpacing.s2u))
            val botGridEntries = buildList<BotSummary?> {
                addAll(bots)
                add(null)
            }
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                botGridEntries.chunked(3).forEach { rowEntries ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.Top,
                    ) {
                        rowEntries.forEach { bot ->
                            if (bot != null) {
                                Column(
                                    modifier = Modifier
                                        .weight(1f)
                                        .clip(RoundedCornerShape(AgentFlowRadius.md))
                                        .clickable(role = Role.Button) {
                                            if (onSelectBot != null) onSelectBot(bot.botId) else onOpenBots()
                                        }
                                        .padding(AgentFlowSpacing.s1u)
                                        .testTag("drawer-bot-item-${bot.botId}"),
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                ) {
                                    NaraBotFace(
                                        seed = bot.identitySeed,
                                        state = bot.characterState,
                                        size = 36.dp,
                                        ground = tokens.menuBackground,
                                    )
                                    Text(
                                        text = bot.displayName,
                                        style = MaterialTheme.typography.labelMedium,
                                        color = tokens.fg2,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            } else {
                                Column(
                                    modifier = Modifier
                                        .weight(1f)
                                        .clip(RoundedCornerShape(AgentFlowRadius.md))
                                        .clickable(role = Role.Button, onClick = { (onOpenBotCatalog ?: onOpenBots)() })
                                        .padding(AgentFlowSpacing.s1u)
                                        .testTag("drawer-new-bot-button"),
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                ) {
                                    Box(
                                        modifier = Modifier
                                            .size(36.dp)
                                            .clip(CircleShape)
                                            .background(tokens.s2, CircleShape),
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        Icon(
                                            imageVector = DsIcons.Plus,
                                            contentDescription = "새 봇",
                                            tint = tokens.fg2,
                                            modifier = Modifier.size(18.dp),
                                        )
                                    }
                                    Text(
                                        text = "새 봇",
                                        style = MaterialTheme.typography.labelMedium,
                                        color = tokens.fg3,
                                        maxLines = 1,
                                    )
                                }
                            }
                        }
                        repeat(3 - rowEntries.size) {
                            Spacer(modifier = Modifier.weight(1f))
                        }
                    }
                }
            }
        }
        MobileActionRow("그룹 대화", DsIcons.TabBots, compact = true, onClick = onOpenBots)
        MobileActionRow("프로젝트", DsIcons.Folder, compact = true, onClick = onOpenProjects)
        if (projects.isNotEmpty()) SearchInput("목록 필터", query, { query = it })
        projects.filter { it.name.contains(query.trim(), ignoreCase = true) }.forEach { project ->
            MobileActionRow("${project.name} · 담당 PM", DsIcons.Folder, compact = true, enabled = !disabled) { onSelect(project.projectId) }
        }
    }
    overflowSession?.let { target ->
        SessionOverflowSheet(
            session = target,
            onDismiss = { overflowSession = null },
            pinEnabled = pinEnabled && onToggleSessionPin != null,
            onTogglePin = {
                val nextPinned = !target.isPinned
                if (nextPinned) pinnedExpanded = true
                onToggleSessionPin?.invoke(target, nextPinned)
            },
            onRename = onRenameSession?.let { rename -> { rename(target) } },
            onArchive = onArchiveSession?.let { archive -> { archive(target) } },
        )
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
            .heightIn(min = AgentFlowLegacySpacing.dp56)
            .clip(rowShape)
            .background(tokens.liftControl, rowShape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = iconTint, modifier = Modifier.size(AgentFlowComponentSize.iconLg))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp1)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            Text(subtitle, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        }
        if (badgeText != null) {
            StatusPill(text = badgeText, tone = badgeTone)
        } else {
            Icon(DsIcons.Chevron, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(AgentFlowLegacySpacing.dp18))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HomeComposerContextRow(
    projects: List<RegisteredProject>,
    selectedProjectId: String?,
    permissionMode: HomeComposerPermissionMode?,
    disabled: Boolean,
    onSelect: (String?) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by rememberSaveable { mutableStateOf(false) }
    val opener = remember { FocusRequester() }
    var restoreFocus by remember { mutableStateOf(false) }
    LaunchedEffect(expanded, disabled) {
        if (!expanded && restoreFocus && !disabled) {
            runCatching { opener.requestFocus() }
            restoreFocus = false
        }
    }
    val selected = selectedProjectId?.let { id -> projects.firstOrNull { it.projectId == id } }

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = if (selectedProjectId == null) Arrangement.Center else Arrangement.SpaceBetween,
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
                    .widthIn(min = AgentFlowSpacing.s8u)
                    .heightIn(min = AgentFlowSpacing.s8u)
                    .clip(RoundedCornerShape(AgentFlowRadius.md))
                    .focusRequester(opener)
                    .clickable(enabled = !disabled, role = Role.Button) {
                        expanded = true
                        restoreFocus = true
                    }
                    .padding(horizontal = AgentFlowSpacing.s1u)
                    .testTag("home-project-target-picker"),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.CenterHorizontally),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (selectedProjectId == null) {
                    Text(
                        text = "새 대화",
                        modifier = Modifier.weight(1f, fill = false).semantics { contentDescription = "프로젝트 선택" },
                        style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Bold),
                        color = tokens.fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Icon(
                        imageVector = DsIcons.ChevronDown,
                        contentDescription = null,
                        tint = if (disabled) tokens.fg3 else tokens.fg,
                        modifier = Modifier.size(AgentFlowSpacing.s3_5u),
                    )
                } else {
                    if (selected != null) {
                        Icon(DsIcons.Folder, null, Modifier.size(AgentFlowComponentSize.iconSm), tint = tokens.fg3)
                    }
                    Text(
                        text = selected?.name ?: "받는 곳 다시 선택",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        modifier = Modifier.weight(1f, fill = false),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }

    }

    if (expanded) {
        AgentFlowModalBottomSheet(onDismissRequest = { expanded = false }, dragHandle = null) {
            ProjectTargetList(
                projects = projects,
                selectedId = selectedProjectId,
                permissionNote = permissionMode?.takeIf { selected != null }?.let { "실행 권한 · ${it.label}\n${it.detail}" },
                onSelect = { id ->
                    expanded = false
                    if (!disabled) onSelect(id)
                },
                onDismiss = { expanded = false },
            )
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
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(AgentFlowBorder.hairline, tokens.line, cardShape)
                    .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u)
                    .testTag("home-project-request-sending"),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    strokeWidth = AgentFlowBorder.thick,
                    color = tokens.running,
                )
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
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
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(AgentFlowBorder.hairline, tokens.line, cardShape)
                    .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s3u)
                    .testTag("home-project-ambiguity-card"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.Top,
                ) {
                    Column(
                        modifier = Modifier.weight(1f).padding(end = AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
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
                            .size(AgentFlowComponentSize.controlMd)
                            .clip(CircleShape)
                            .clickable(enabled = !busy, role = Role.Button, onClickLabel = "선택 취소", onClick = onDismiss),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "선택 취소",
                            tint = tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                }

                if (state.candidates.isNotEmpty()) {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth().testTag("home-project-ambiguity-candidates"),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        state.candidates.forEach { candidate ->
                            val isSelected = state.confirmingProjectId == candidate.projectId
                            val btnShape = RoundedCornerShape(AgentFlowRadius.md)
                            Row(
                                modifier = Modifier
                                    .defaultMinSize(minWidth = AgentFlowComponentSize.controlMd, minHeight = AgentFlowComponentSize.controlMd)
                                    .clip(btnShape)
                                    .background(tokens.s2, btnShape)
                                    .border(AgentFlowBorder.hairline, tokens.line2, btnShape)
                                    .clickable(enabled = writable && !busy, role = Role.Button) {
                                        onConfirmCandidate(candidate)
                                    }
                                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u)
                                    .testTag("home-project-candidate-${candidate.projectId}"),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (isSelected) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(AgentFlowSpacing.s3u),
                                        strokeWidth = AgentFlowBorder.thick,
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
                        color = tokens.fg2,
                        modifier = Modifier.testTag("home-project-ambiguity-error"),
                    )
                }
            }
        }
        is HomeProjectRequestUiState.Delivered -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(AgentFlowBorder.hairline, tokens.line, cardShape)
                    .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u)
                    .testTag("home-project-request-delivered"),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f).padding(end = AgentFlowSpacing.s2u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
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
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val actionShape = RoundedCornerShape(AgentFlowRadius.md)
                    Box(
                        modifier = Modifier
                            .defaultMinSize(minWidth = AgentFlowComponentSize.controlMd, minHeight = AgentFlowComponentSize.controlMd)
                            .clip(actionShape)
                            .background(tokens.s2, actionShape)
                            .border(AgentFlowBorder.hairline, tokens.line, actionShape)
                            .clickable(role = Role.Button) {
                                onOpenSession(state.projectId, state.projectName, state.sessionId)
                            }
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u)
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
                            .size(AgentFlowComponentSize.controlMd)
                            .clip(CircleShape)
                            .clickable(role = Role.Button, onClickLabel = "결과 닫기", onClick = onDismiss),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "결과 닫기",
                            tint = tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                }
            }
        }
        is HomeProjectRequestUiState.Error -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(AgentFlowBorder.hairline, tokens.line, cardShape)
                    .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u)
                    .testTag("home-project-request-error"),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f).padding(end = AgentFlowSpacing.s2u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = "${state.targetLabel} 요청을 전달하지 못했어요",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg,
                    )
                    Text(
                        text = state.message,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
                Box(
                    modifier = Modifier
                        .size(AgentFlowComponentSize.controlMd)
                        .clip(CircleShape)
                        .clickable(role = Role.Button, onClickLabel = "오류 닫기", onClick = onDismiss),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "오류 닫기",
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                }
            }
        }
    }
}
