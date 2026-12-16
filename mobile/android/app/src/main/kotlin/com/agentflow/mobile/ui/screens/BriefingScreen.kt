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
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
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
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.PhotoCamera
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.TextButton
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.MarkdownText
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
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
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.components.rememberChatAttachmentPicker
import com.agentflow.mobile.ui.components.rememberVoiceInputController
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
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>> = { Result.success(emptyList()) },
    onSelectModel: (ChatModelOption?) -> Unit = {},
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
    onReadMaterialKind: suspend (HostProfile, String) -> String? = { _, _ -> null },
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
    val attentionSection = HomeBriefingHelpers.buildAttentionSection(
        contentState = contentState,
        pendingConfirmCount = effectivePendingConfirmCount,
        pendingQaCount = pendingQaCount,
        nowMs = nowMs,
        approvalsAuthoritative = approvalsAuthoritative,
    )

    var showQuickMenu by rememberSaveable { mutableStateOf(false) }
    var showQuickActions by rememberSaveable { mutableStateOf(false) }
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

    val voiceController = rememberVoiceInputController(
        currentText = state.input,
        onEdit = onEdit,
    )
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
        HomeTopChrome(
            title = selectedProject?.name ?: "AgentFlow",
            statusPill = topStatusPill,
            onOpenDrawer = { showQuickMenu = true },
            onClickStatusPill = { handlePillAction(topStatusPill.action) },
        )

        val hasConversation = state.messages.isNotEmpty() || state.pendingPrompt != null || state.isAwaitingReply
        val showStarters = !hasConversation && showFollowUps && contentState is HomeContentState.Loaded && !hostOffline
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            if (hasConversation) {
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
                HomeIdleCanvas(
                    selectedProject = selectedProject,
                    projects = projects,
                    heroStatusPill = heroStatusPill,
                    attentionSection = attentionSection,
                    isLoading = contentState == HomeContentState.Loading,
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
                    canReadMaterials = home.snapshot?.projectMaterialsAvailable == true,
                    snapshotTime = home.snapshot?.generatedAt,
                    onReadMaterialKind = onReadMaterialKind,
                    onClickHeroPill = { heroStatusPill?.let { handlePillAction(it.action) } },
                    onSelectStarter = handleStarterSelected,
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
        val showHeaderContext = isConnected && (projects.isNotEmpty() || state.selectedProjectId != null)
        val matches = if (canEditDraft && botAvailable && canSelectModel) {
            HomeBriefingHelpers.mentionSuggestions(state.input, mentionable)
        } else {
            emptyList()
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
            placeholder = if (selectedProject != null) "요청을 입력하세요" else "메시지를 입력하세요",
            canSend = canSend,
            isSending = state.isSending,
            onEdit = onEdit,
            onSend = { if (canSend) onSend(sessionId) },
            onOpenPlus = { showQuickActions = true },
            modelTargetId = sessionId.orEmpty(),
            currentModel = state.currentModel,
            selectedModel = state.selectedModel,
            showModelPicker = canSelectModel,
            usageSessionId = sessionId.orEmpty().takeIf { canSelectModel }.orEmpty(),
            modelEnabled = canSelectModel && !state.isSending && !sessionId.isNullOrBlank(),
            onLoadModels = onLoadModels,
            onSelectModel = onSelectModel,
            voiceController = voiceController,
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
            headerContextSlot = if (showHeaderContext) {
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
            errorBanner = if (botUnavailable) {
                { NoticeBox(title = "선택한 봇을 사용할 수 없습니다. 멘션을 다시 선택하세요.", body = "", tone = NoticeTone.DANGER) }
            } else if (state.resultIsError && !state.resultMessage.isNullOrBlank()) {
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
            pendingConfirmCount = effectivePendingConfirmCount,
            pendingQaCount = pendingQaCount,
            onDismiss = { showQuickActions = false },
            onTakePhoto = {
                showQuickActions = false
                attachmentPicker.launchCamera()
            },
            onPickPhoto = {
                showQuickActions = false
                attachmentPicker.launchPhotoPicker()
            },
            onPickFile = {
                showQuickActions = false
                attachmentPicker.launchFilePicker()
            },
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
    val minHeight = com.agentflow.mobile.ui.components.tabTopBarMinHeight(config.screenWidthDp, config.screenHeightDp)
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
            text = title,
            modifier = Modifier
                .weight(1f)
                .padding(horizontal = AgentFlowSpacing.s2u)
                .semantics { heading() },
            style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold),
            textAlign = TextAlign.Center,
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        FloatingConnectionStatusPill(
            pill = statusPill,
            onClick = onClickStatusPill,
        )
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
            .testTag("home-drawer-button")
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
                .size(40.dp)
                .shadow(elevation = AgentFlowSpacing.s1u, shape = CircleShape, ambientColor = shadowColor, spotColor = shadowColor)
                .clip(CircleShape)
                .background(tokens.s2, CircleShape)
                .innerTopHighlight(highlightColor = tokens.hl, shape = CircleShape, borderColor = tokens.line2),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = DsIcons.DrawerMenu,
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
                .heightIn(min = 36.dp)
                .shadow(elevation = AgentFlowSpacing.s1u, shape = pillShape, ambientColor = shadowColor, spotColor = shadowColor)
                .clip(pillShape)
                .background(tokens.s2, pillShape)
                .innerTopHighlight(highlightColor = tokens.hl, shape = pillShape, borderColor = tokens.line2)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp7),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (pill.tone == StatusTone.DONE) {
                Icon(DsIcons.Device, null, Modifier.size(18.dp), tint = textColor)
            } else {
                Box(Modifier.size(7.dp).clip(CircleShape).background(toneColor, CircleShape))
            }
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

@Composable
private fun HomeIdleCanvas(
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
    onReadMaterialKind: suspend (HostProfile, String) -> String?,
    onClickHeroPill: () -> Unit,
    onSelectStarter: (HomeStarterItem, FocusRequester) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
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
    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .testTag("home-idle-scroll")
            .padding(
                start = AgentFlowSpacing.s4u,
                end = AgentFlowSpacing.s4u,
                top = AgentFlowSpacing.s2u,
                bottom = AgentFlowSpacing.s4u,
            ),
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

        if (isLoading) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = AgentFlowSpacing.s7u)
                    .testTag("home-loading-state"),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                BrandLogo(
                    size = 40.dp,
                    withTileBackground = false,
                    tint = tokens.ember.copy(alpha = 0.90f),
                )
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = tokens.fg3,
                    )
                    Text(
                        text = "현재 상태를 불러오는 중입니다",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            }
        } else {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = AgentFlowSpacing.s4u, bottom = AgentFlowSpacing.s1u)
                    .testTag("home-welcome-header"),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                BrandLogo(
                    size = 40.dp,
                    withTileBackground = false,
                    tint = tokens.ember.copy(alpha = 0.90f),
                )
                Text(
                    text = selectedProject?.name ?: "무엇을 도와드릴까요?",
                    style = MaterialTheme.typography.headlineSmall.copy(
                        fontWeight = FontWeight.Bold,
                    ),
                    color = tokens.fg,
                    textAlign = TextAlign.Center,
                )
                Text(
                    text = if (selectedProject != null) {
                        "목표나 아이디어를 한 줄로 적어 보세요."
                    } else {
                        "한 줄의 메모부터 함께 시작해요."
                    },
                    style = MaterialTheme.typography.bodyMedium,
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
                        .background(tokens.s1, shape)
                        .border(AgentFlowBorder.hairline, tokens.line, shape)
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
                            text = session.title,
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
                        modifier = Modifier.size(16.dp),
                    )
                }
            }

            if (showStarters) {
                val projectId = selectedProject?.projectId
                val fallback = remember(projectId) { HomeBriefingHelpers.homeStartItems(selectedProject) }
                val itemsState = remember(activeHost, projectId, canReadMaterials, snapshotTime) {
                    mutableStateOf(if (activeHost != null && projectId != null && canReadMaterials) null else fallback)
                }
                val latestOnReadMaterialKind by rememberUpdatedState(onReadMaterialKind)
                LaunchedEffect(itemsState) {
                    if (activeHost != null && projectId != null && canReadMaterials) {
                        val kind = latestOnReadMaterialKind(activeHost, projectId)
                        ensureActive()
                        itemsState.value = HomeBriefingHelpers.homeStartItems(selectedProject, kind)
                    }
                }
                val items = itemsState.value
                HomeStarterList(
                    items = items ?: fallback,
                    loadingFirst = items == null,
                    onSelect = onSelectStarter,
                )
            }
        }
    }
}

@Composable
private fun HomeStarterList(
    items: List<HomeStarterItem>,
    loadingFirst: Boolean,
    onSelect: (HomeStarterItem, FocusRequester) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val groupShape = RoundedCornerShape(AgentFlowRadius.xl)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("home-starter-list"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(groupShape)
                .background(tokens.s1, groupShape)
                .border(AgentFlowBorder.hairline, tokens.line, groupShape)
                .testTag("home-starter-group"),
        ) {
            items.forEachIndexed { index, item ->
                if (index > 0) {
                    HorizontalDivider(
                        thickness = AgentFlowBorder.hairline,
                        color = tokens.line,
                    )
                }
                if (index == 0 && loadingFirst) {
                    Box(
                        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = AgentFlowSpacing.s4u),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        Text("자료에 맞는 예시를 불러오는 중", color = tokens.fg3, style = MaterialTheme.typography.bodyMedium)
                    }
                    return@forEachIndexed
                }
                val rowFocus = remember { FocusRequester() }
                val iconVector = when (item.icon) {
                    HomeStarterIcon.EDIT -> DsIcons.EditNote
                    HomeStarterIcon.CHECKLIST -> DsIcons.Checklist
                    HomeStarterIcon.FOLDER -> DsIcons.Folder
                }
                val trailingIcon = if (item.action is HomeStarterAction.OpenProjectPicker) {
                    DsIcons.Chevron
                } else {
                    DsIcons.ArrowUpRight
                }
                val actionLabel = if (item.action is HomeStarterAction.OpenProjectPicker) {
                    "프로젝트 목록 열기"
                } else {
                    "입력창에 예시 채우기"
                }
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 56.dp)
                        .focusRequester(rowFocus)
                        .clickable(role = Role.Button, onClickLabel = actionLabel) { onSelect(item, rowFocus) }
                        .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u)
                        .testTag("home-starter-row-${item.id}"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(36.dp)
                            .clip(RoundedCornerShape(AgentFlowRadius.md))
                            .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.md)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = iconVector,
                            contentDescription = null,
                            tint = tokens.fg2,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                    Text(
                        text = item.label,
                        style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                        color = tokens.fg,
                        modifier = Modifier.weight(1f),
                    )
                    Icon(
                        imageVector = trailingIcon,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }
        Text(
            text = "보내기 전에 내용을 고칠 수 있어요.",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .fillMaxWidth()
                .testTag("home-starter-hint"),
        )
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
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line2, shape)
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
                modifier = Modifier.size(16.dp),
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
            color = tokens.s1,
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
                    if (message.displayText.isNotBlank() || message.genuiBlocks.isEmpty()) {
                        HomeAssistantProse(text = message.displayText)
                    }
                    message.genuiBlocks.forEach { block ->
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
                .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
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
        modifier = Modifier.fillMaxWidth().padding(end = AgentFlowSpacing.s6u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.Top,
    ) {
        BrandLogo(
            size = 18.dp,
            withTileBackground = false,
            tint = tokens.ember,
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
            .border(AgentFlowBorder.hairline, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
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
                modifier = Modifier.size(18.dp),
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
            modifier = Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(horizontal = AgentFlowSpacing.s5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            item {
            Row(
                modifier = Modifier.fillMaxWidth().padding(bottom = AgentFlowSpacing.s1_5u),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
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
            HorizontalDivider(thickness = 1.dp, color = tokens.line, modifier = Modifier.padding(vertical = AgentFlowSpacing.s0_5u))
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
            .border(AgentFlowBorder.hairline, tokens.line, rowShape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = iconTint, modifier = Modifier.size(20.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp1)) {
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
    onTakePhoto: () -> Unit,
    onPickPhoto: () -> Unit,
    onPickFile: () -> Unit,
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
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(horizontal = AgentFlowSpacing.s5u)
                .padding(bottom = AgentFlowSpacing.s6u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Text(
                text = "빠른 동작",
                style = MaterialTheme.typography.headlineSmall,
                color = tokens.fg,
                modifier = Modifier.padding(bottom = AgentFlowSpacing.s1u),
            )
            QuickMenuSheetRow(
                title = "사진 선택",
                subtitle = "갤러리에서 이미지를 첨부합니다",
                icon = Icons.Rounded.PhotoLibrary,
                onClick = onPickPhoto,
            )
            QuickMenuSheetRow(
                title = "파일 선택",
                subtitle = "문서나 텍스트 파일을 첨부합니다",
                icon = Icons.Rounded.AttachFile,
                onClick = onPickFile,
            )
            QuickMenuSheetRow(
                title = "카메라 촬영",
                subtitle = "화면이나 문서를 촬영해 첨부합니다",
                icon = Icons.Rounded.PhotoCamera,
                onClick = onTakePhoto,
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
            runCatching { opener.requestFocus() }
            restoreFocus = false
        }
    }
    val selected = selectedProjectId?.let { id -> projects.firstOrNull { it.projectId == id } }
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
                Icon(
                    imageVector = DsIcons.Folder,
                    contentDescription = if (selectedProjectId == null) "프로젝트 선택" else null,
                    tint = if (disabled) tokens.fg3 else tokens.accent,
                    modifier = Modifier.size(AgentFlowSpacing.s4u),
                )
                if (selectedProjectId != null) {
                    Text(
                        text = selected?.let { "${it.name} · PM 직접 요청" } ?: "받는 곳 다시 선택",
                        style = MaterialTheme.typography.labelLarge,
                        color = if (disabled) tokens.fg3 else tokens.accent,
                        modifier = Modifier.weight(1f, fill = false),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Icon(
                    imageVector = DsIcons.ChevronDown,
                    contentDescription = null,
                    tint = if (disabled) tokens.fg3 else tokens.accent,
                    modifier = Modifier.size(AgentFlowSpacing.s3_5u),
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
                        modifier = Modifier.size(AgentFlowSpacing.s3_5u),
                    )
                }
            }
        }

        Row(
            modifier = Modifier
                .widthIn(min = AgentFlowSpacing.s8u)
                .heightIn(min = AgentFlowSpacing.s8u)
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .clickable(role = Role.Button, onClickLabel = "파일 변경 권한 확인") {
                    showPermissionSheet = true
                }
                .padding(horizontal = AgentFlowSpacing.s1u)
                .testTag("home-composer-permission-mode"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = if (permissionMode.isReadOnly) DsIcons.Lock else DsIcons.Shield,
                contentDescription = permissionMode.label.takeIf { permissionMode.isReadOnly },
                tint = tokens.fg3,
                modifier = Modifier.size(AgentFlowSpacing.s3_5u),
            )
            if (!permissionMode.isReadOnly) {
                Text(
                    text = permissionMode.label,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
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
                    modifier = Modifier.size(16.dp),
                    strokeWidth = 2.dp,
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
                    .border(AgentFlowBorder.hairline, tokens.needs.copy(alpha = 0.45f), cardShape)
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
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        state.candidates.forEach { candidate ->
                            val isSelected = state.confirmingProjectId == candidate.projectId
                            val btnShape = RoundedCornerShape(AgentFlowRadius.md)
                            Row(
                                modifier = Modifier
                                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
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
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(AgentFlowBorder.hairline, tokens.done.copy(alpha = 0.40f), cardShape)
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
                            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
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
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u)
                    .clip(cardShape)
                    .background(tokens.s1, cardShape)
                    .border(AgentFlowBorder.hairline, tokens.failed.copy(alpha = 0.42f), cardShape)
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
