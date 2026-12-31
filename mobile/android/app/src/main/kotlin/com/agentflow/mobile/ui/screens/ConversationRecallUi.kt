package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraBackHandler
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AttachedQuoteDraft
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.ConversationRecallContract
import com.agentflow.mobile.core.model.ConversationRecallPolicy
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OwnerItemSource
import com.agentflow.mobile.core.model.OwnerTranscriptSearchHit
import com.agentflow.mobile.core.model.RecallMemory
import com.agentflow.mobile.core.model.RecallMemoryStatus
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.viewmodel.ApprovedMemoriesActions
import com.agentflow.mobile.viewmodel.ApprovedMemoriesUiState
import com.agentflow.mobile.viewmodel.ApprovedMemoriesViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionRecallActions
import com.agentflow.mobile.viewmodel.ProjectSessionRecallUiState

@Composable
internal fun AttachedQuotesComposerBanner(
    quotes: List<AttachedQuoteDraft>,
    sendBlockReason: ConversationRecallBlockReason?,
    isVerifying: Boolean,
    isSending: Boolean,
    onRemoveQuote: (sessionId: String, itemId: String) -> Unit,
    onDismissSendBlock: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    if (quotes.isEmpty() && sendBlockReason == null && !isVerifying) return
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("recall-attached-quotes-banner"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        if (sendBlockReason != null) {
            NoticeBox(
                title = "인용·기억 확인 후 전송을 멈췄어요",
                body = sendBlockReason.userFacingMessageKo,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("recall-send-block-notice"),
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                TextButton(
                    onClick = onDismissSendBlock,
                    modifier = Modifier.testTag("recall-dismiss-send-block"),
                ) {
                    Text("안내 닫기")
                }
            }
        }
        if (isVerifying) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("recall-verifying-banner"),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(AgentFlowComponentSize.iconSm),
                    strokeWidth = AgentFlowBorder.thick,
                    color = tokens.running,
                )
                Text(
                    text = "인용 원문 판과 권한을 서버에서 다시 확인하는 중…",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                )
            }
        }
        if (quotes.isNotEmpty()) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "이번만 인용 (${quotes.size}/${ConversationRecallContract.MAX_QUOTE_REFS}) · 지속 기억으로 저장되지 않음",
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                )
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                quotes.forEach { draft ->
                    AttachedQuoteChip(
                        draft = draft,
                        canRemove = !isVerifying && !isSending,
                        onRemove = { onRemoveQuote(draft.ref.sessionId, draft.ref.itemId) },
                    )
                }
            }
        }
    }
}

@Composable
private fun AttachedQuoteChip(
    draft: AttachedQuoteDraft,
    canRemove: Boolean,
    onRemove: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Row(
        modifier = Modifier
            .widthIn(max = AgentFlowComponentSize.composerPanel)
            .clip(shape)
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, tokens.line2, shape)
            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1_5u)
            .testTag("recall-quote-chip-${draft.ref.itemId}"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f, fill = false),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            Text(
                text = "${draft.authorLabelKo} · ${draft.visibilityLabelKo} · rev ${draft.ref.contentRevision}",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = draft.previewText.replace('\n', ' ').trim(),
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        val removeModifier = Modifier
            .size(NaraTouchMetrics.brandIconSize)
            .clip(RoundedCornerShape(AgentFlowRadius.sm))
            .testTag("recall-remove-quote-${draft.ref.itemId}")
            .then(
                if (canRemove) {
                    Modifier.clickable(
                        role = Role.Button,
                        onClickLabel = "인용 제거",
                        onClick = onRemove,
                    )
                } else {
                    Modifier.semantics {
                        contentDescription = "인용 제거 불가"
                        disabled()
                    }
                },
            )
        Row(
            modifier = removeModifier,
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = Icons.Rounded.Close,
                contentDescription = "인용 제거",
                tint = if (canRemove) tokens.fg2 else tokens.fg4,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
        }
    }
}

@Composable
internal fun NextSessionApprovedMemoriesCard(
    recall: ProjectSessionRecallUiState,
    canEdit: Boolean,
    isSending: Boolean,
    actions: ProjectSessionRecallActions,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val plan = recall.nextSessionPlan
    val activeMemories = recall.nextSessionMemories.filter { it.isActive }
    val hasContent = recall.isLoadingMemories ||
        recall.memoriesError != null ||
        recall.memoryNotice != null ||
        activeMemories.isNotEmpty() ||
        (plan != null && (plan.memoryIds.isNotEmpty() || plan.skipped.isNotEmpty()))
    if (!hasContent) return

    DsCard(modifier = modifier.testTag("recall-next-session-memories-card")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Text(
                    text = "이 새 대화 첫 요청에 적용될 승인 기억",
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg,
                )
                val activeCount = recall.activePlannedMemoryIds.size
                val plannedTotal = plan?.memoryIds?.size ?: 0
                val summary = when {
                    recall.isLoadingMemories -> "서버에서 승인 기억을 확인하는 중…"
                    plan != null -> "적용 예정 ${activeCount}/${plannedTotal}건 · ${plan.totalBytes}바이트 (이번 요청에서 개별 제외 가능)"
                    else -> "승인한 기억만 새 대화 첫 요청에 한 번 포함됩니다."
                }
                Text(
                    text = summary,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
            TextButton(
                onClick = actions.onRefreshMemories,
                enabled = !recall.isLoadingMemories,
                modifier = Modifier.testTag("recall-next-session-refresh"),
            ) {
                Text("새로고침")
            }
        }
        recall.memoryNotice?.let { notice ->
            NoticeBox(
                title = "승인 기억",
                body = notice,
                tone = NoticeTone.INFO,
                modifier = Modifier.testTag("recall-memory-notice"),
            )
        }
        recall.memoriesError?.let { error ->
            NoticeBox(
                title = "승인 기억을 불러오지 못했습니다",
                body = error.userFacingMessageKo,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("recall-memories-error"),
            )
        }
        val plannedSet = plan?.memoryIds?.toSet().orEmpty()
        val plannedMemories = recall.nextSessionMemories.filter { it.memoryId in plannedSet }
        plannedMemories.forEach { memory ->
            val excluded = memory.memoryId in recall.excludedMemoryIds
            val revoking = recall.revokingMemoryId == memory.memoryId
            HorizontalDivider(color = tokens.line)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("recall-planned-memory-${memory.memoryId}"),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        StatusPill(
                            text = if (excluded) "이번에는 뺌" else "적용 예정",
                            tone = if (excluded) StatusTone.IDLE else StatusTone.DONE,
                        )
                        if (memory.pinned) {
                            MonoTag("고정")
                        }
                        MonoTag(memory.visibilityLabelKo)
                    }
                    Text(
                        text = "${memory.memoryId} · rev ${memory.contentRevision}",
                        style = MaterialTheme.typography.bodySmall,
                        fontFamily = FontFamily.Monospace,
                        color = tokens.fg2,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = "승인 시각: ${memory.approvedAt}",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TextButton(
                        onClick = { actions.onToggleExcludeMemory(memory.memoryId) },
                        enabled = canEdit && !isSending && !recall.isVerifyingForSend && !revoking,
                        modifier = Modifier.testTag("recall-exclude-toggle-${memory.memoryId}"),
                    ) {
                        Text(if (excluded) "다시 포함" else "이번에는 빼기")
                    }
                    TextButton(
                        onClick = { actions.onRequestRevokeMemory(memory) },
                        enabled = canEdit && !isSending && !recall.isVerifyingForSend && recall.revokingMemoryId == null,
                        modifier = Modifier.testTag("recall-quick-revoke-${memory.memoryId}"),
                    ) {
                        Text(if (revoking) "철회 중…" else "철회")
                    }
                }
            }
        }
        if (!canEdit && plannedMemories.isNotEmpty()) {
            Text(
                text = "읽기 전용 또는 잠금 상태에서는 승인 기억 제외나 철회를 변경할 수 없습니다.",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier.testTag("recall-next-session-readonly-notice"),
            )
        }
        val skipped = plan?.skipped.orEmpty()
        if (skipped.isNotEmpty()) {
            HorizontalDivider(color = tokens.line)
            Text(
                text = "자동 제외됨 (${skipped.size}건): " + skipped.joinToString(", ") { "${it.memoryId}(${it.reasonLabelKo})" },
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier.testTag("recall-skipped-summary"),
            )
        }
    }

    val pendingRevoke = recall.pendingRevokeMemory
    if (pendingRevoke != null) {
        val isRevoking = recall.revokingMemoryId != null
        NaraAlert(
            onDismissRequest = { if (!isRevoking) actions.onDismissRevokeMemoryDialog() },
            modifier = Modifier.testTag("recall-session-revoke-dialog"),
            title = { Text("승인한 기억 철회", modifier = Modifier.semantics { heading() }) },
            text = {
                Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                    Text(
                        "이 승인 기억(${pendingRevoke.memoryId})을 철회합니다. 원래 대화 기록은 유지되지만 이후 새 대화에는 포함되지 않습니다. 이미 외부로 전송된 요청은 회수되지 않습니다.",
                    )
                }
            },
            confirmButton = {
                TextButton(
                    onClick = actions.onConfirmRevokeMemory,
                    enabled = !isRevoking,
                    modifier = Modifier.testTag("recall-session-revoke-confirm"),
                ) {
                    Text(if (isRevoking) "철회 중…" else "철회")
                }
            },
            dismissButton = {
                TextButton(
                    onClick = actions.onDismissRevokeMemoryDialog,
                    enabled = !isRevoking,
                    modifier = Modifier.testTag("recall-session-revoke-cancel"),
                ) {
                    Text("취소")
                }
            },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun OwnerRecallSearchSheet(
    recall: ProjectSessionRecallUiState,
    scope: String,
    isOffline: Boolean,
    authExpired: Boolean,
    targetProjectId: String?,
    actions: ProjectSessionRecallActions,
) {
    val tokens = AgentFlowTokens.colors
    val readGate = ConversationRecallPolicy.evaluateQuoteGate(
        capabilities = recall.capabilities,
        isConnected = !isOffline,
        authExpired = authExpired,
        scope = scope,
        forWrite = false,
    )
    val writeQuoteGate = ConversationRecallPolicy.evaluateQuoteGate(
        capabilities = recall.capabilities,
        isConnected = !isOffline,
        authExpired = authExpired,
        scope = scope,
        forWrite = true,
    )
    val approvedMemoryGate = ConversationRecallPolicy.evaluateApprovedRecallGate(
        capabilities = recall.capabilities,
        isConnected = !isOffline,
        authExpired = authExpired,
        scope = scope,
    )

    val controller = LocalNaraSheetController.current
    val currentOnDismiss by rememberUpdatedState(actions.onDismissSearchSheet)
    val sheetId = "recall-search"
    var admitted by remember(controller, sheetId) { mutableStateOf(controller == null) }
    DisposableEffect(controller, sheetId) {
        if (controller != null) {
            admitted = controller.openSheet(sheetId) { currentOnDismiss() }
        }
        onDispose {
            if (controller != null && admitted) {
                controller.clearSheetSlot(sheetId)
            }
        }
    }
    if (!admitted) return
    val dismissAction: () -> Unit = {
        if (controller != null) controller.closeSheet(sheetId) else currentOnDismiss()
    }
    LocalNaraBackHandler.current?.invoke(true, dismissAction)

    AgentFlowModalBottomSheet(
        onDismissRequest = dismissAction,
        modifier = Modifier.testTag("recall-search-sheet"),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                    Text(
                        text = "이전 내 지시 찾기",
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.fg,
                    )
                    Text(
                        text = "내가 직접 입력한 원문만 검색하고 원문 확인 뒤 인용하거나 승인합니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
                TextButton(
                    onClick = actions.onDismissSearchSheet,
                    modifier = Modifier.testTag("recall-search-close"),
                ) {
                    Text("닫기")
                }
            }

            if (recall.isLoadingCapabilities) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        strokeWidth = AgentFlowBorder.thick,
                        color = tokens.running,
                    )
                    Text(
                        text = "서버 회상 기능을 확인하는 중…",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            } else if (recall.capabilitiesError != null) {
                NoticeBox(
                    title = "기능 확인 실패",
                    body = recall.capabilitiesError.userFacingMessageKo,
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("recall-capabilities-error"),
                )
            } else if (!readGate.isAllowed) {
                NoticeBox(
                    title = "이전 지시 찾기를 사용할 수 없어요",
                    body = readGate.blockReason?.userFacingMessageKo ?: "서버에서 지원하지 않습니다.",
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("recall-read-gate-blocked"),
                )
            }

            val inspectedSource = recall.inspectedSource
            val inspectedHit = recall.inspectedHit
            if (inspectedHit != null || inspectedSource != null) {
                OwnerSourceInspectionPanel(
                    hit = inspectedHit,
                    source = inspectedSource,
                    isLoading = recall.isLoadingSource,
                    sourceError = recall.sourceError,
                    approveNotice = recall.approveNotice,
                    approveError = recall.approveError,
                    writeQuoteBlockReason = writeQuoteGate.blockReason,
                    approvedMemoryBlockReason = approvedMemoryGate.blockReason,
                    targetProjectId = targetProjectId,
                    onBackToResults = actions.onCloseSourceDetail,
                    onQuoteOnce = actions.onAttachQuoteOnce,
                    onOpenApproveDialog = actions.onOpenApproveDialog,
                )
            } else {
                OutlinedTextField(
                    value = recall.searchQuery,
                    onValueChange = actions.onEditSearchQuery,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("recall-search-input"),
                    label = { Text("내가 전에 말한 지시 검색") },
                    singleLine = true,
                    enabled = readGate.isAllowed && !recall.isSearching,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { actions.onSubmitSearch() }),
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FilterPill("전체 역할", recall.searchRoleFilter == null, { actions.onSelectSearchRole(null) })
                    ConversationRecallContract.ALLOWED_SEARCH_ROLES.sorted().forEach { role ->
                        FilterPill(role, recall.searchRoleFilter == role, { actions.onSelectSearchRole(role) })
                    }
                    FilterPill(
                        label = if (recall.includeArchived) "보관 포함" else "보관 제외",
                        selected = recall.includeArchived,
                        onClick = { actions.onToggleIncludeArchived(!recall.includeArchived) },
                    )
                }
                PrimaryActionButton(
                    label = if (recall.isSearching) "검색 중…" else "내 지시 검색",
                    onClick = actions.onSubmitSearch,
                    enabled = readGate.isAllowed && !recall.isSearching && recall.searchQuery.trim().isNotEmpty(),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("recall-search-submit"),
                )
                recall.searchError?.let { err ->
                    NoticeBox(
                        title = "검색하지 못했습니다",
                        body = err.userFacingMessageKo,
                        tone = NoticeTone.DANGER,
                        modifier = Modifier.testTag("recall-search-error"),
                    )
                }
                if (recall.hasSearchedOnce && recall.searchHits.isEmpty() && !recall.isSearching && recall.searchError == null) {
                    EmptyStateCard(
                        title = "일치하는 내 지시가 없어요",
                        body = "내가 직접 입력한 메시지만 검색합니다. 다른 키워드로 다시 찾아보세요.",
                        modifier = Modifier.testTag("recall-search-empty"),
                    )
                }
                recall.searchHits.forEach { hit ->
                    RecallSearchHitCard(
                        hit = hit,
                        onClick = { actions.onInspectHit(hit) },
                    )
                }
                if (recall.searchNextCursor != null) {
                    SecondaryActionButton(
                        label = if (recall.isSearching) "불러오는 중…" else "더 보기",
                        onClick = actions.onLoadMoreSearch,
                        enabled = !recall.isSearching,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("recall-search-load-more"),
                    )
                }
            }
            Spacer(modifier = Modifier.size(AgentFlowSpacing.s2u))
        }
    }

    if (recall.isApproveDialogOpen && recall.inspectedSource != null) {
        ApprovePersistentMemoryDialog(
            source = recall.inspectedSource,
            pinned = recall.approvePinned,
            isApproving = recall.isApprovingMemory,
            onTogglePinned = actions.onToggleApprovePinned,
            onDismiss = actions.onDismissApproveDialog,
            onConfirm = actions.onConfirmApproveMemory,
        )
    }
}

@Composable
private fun RecallSearchHitCard(
    hit: OwnerTranscriptSearchHit,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClickLabel = "원문 확인", onClick = onClick)
            .testTag("recall-hit-${hit.itemId}"),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StatusPill(text = hit.authorLabelKo, tone = StatusTone.HUMAN)
            MonoTag(hit.visibilityLabelKo)
            hit.projectId?.takeIf { it.isNotBlank() }?.let { MonoTag(it) }
        }
        Text(
            text = hit.snippet,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = "시각: ${hit.createdAt} · 세션 ${hit.sessionId}",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.fg3,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun OwnerSourceInspectionPanel(
    hit: OwnerTranscriptSearchHit?,
    source: OwnerItemSource?,
    isLoading: Boolean,
    sourceError: ConversationRecallBlockReason?,
    approveNotice: String?,
    approveError: ConversationRecallBlockReason?,
    writeQuoteBlockReason: ConversationRecallBlockReason?,
    approvedMemoryBlockReason: ConversationRecallBlockReason?,
    targetProjectId: String?,
    onBackToResults: () -> Unit,
    onQuoteOnce: (OwnerItemSource) -> Unit,
    onOpenApproveDialog: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("recall-source-panel"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(
                onClick = onBackToResults,
                modifier = Modifier.testTag("recall-source-back"),
            ) {
                Text("← 검색 결과로")
            }
            hit?.let {
                MonoTag(it.itemId)
            }
        }
        if (isLoading) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    strokeWidth = AgentFlowBorder.thick,
                    color = tokens.running,
                )
                Text(
                    text = "서버에서 원문과 판 정보를 확인하는 중…",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
            }
        }
        sourceError?.let { err ->
            NoticeBox(
                title = "원문을 확인할 수 없습니다",
                body = err.userFacingMessageKo,
                tone = NoticeTone.DANGER,
                modifier = Modifier.testTag("recall-source-error"),
            )
        }
        approveNotice?.let { notice ->
            NoticeBox(
                title = "승인 완료",
                body = notice,
                tone = NoticeTone.INFO,
                modifier = Modifier.testTag("recall-approve-notice"),
            )
        }
        approveError?.let { err ->
            NoticeBox(
                title = "지속 기억을 승인하지 못했습니다",
                body = err.userFacingMessageKo,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("recall-approve-error"),
            )
        }
        if (source != null) {
            val crossScopeReason = when {
                source.isSharedRoom -> ConversationRecallBlockReason.CrossScopeRecallForbidden
                !targetProjectId.isNullOrBlank() && source.projectId != targetProjectId ->
                    ConversationRecallBlockReason.CrossScopeRecallForbidden
                else -> null
            }
            val effectiveQuoteBlock = writeQuoteBlockReason ?: crossScopeReason
            val effectiveApproveBlock = approvedMemoryBlockReason
                ?: if (source.isSharedRoom) ConversationRecallBlockReason.CrossScopeRecallForbidden else null

            DsCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StatusPill(text = source.authorLabelKo, tone = StatusTone.HUMAN)
                    MonoTag(source.visibilityLabelKo)
                    MonoTag("rev ${source.contentRevision}")
                }
                Text(
                    text = "출처: 세션 ${source.sessionId} · 항목 ${source.itemId}",
                    style = MaterialTheme.typography.labelSmall,
                    fontFamily = FontFamily.Monospace,
                    color = tokens.fg3,
                )
                Text(
                    text = "작성: ${source.createdAt} · SHA-256 ${source.contentSha256.take(12)}…",
                    style = MaterialTheme.typography.labelSmall,
                    fontFamily = FontFamily.Monospace,
                    color = tokens.fg3,
                )
                HorizontalDivider(color = tokens.line)
                SelectionContainer {
                    Text(
                        text = source.text,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .testTag("recall-source-verbatim-text"),
                    )
                }
            }
            Text(
                text = "원문은 참고 자료로만 전달되며 최신 지시가 항상 우선합니다. 이번만 인용은 다음 대화로 자동 승격되지 않습니다.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
            PrimaryActionButton(
                label = "이번만 인용",
                onClick = { onQuoteOnce(source) },
                enabled = effectiveQuoteBlock == null,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("recall-action-quote-once"),
            )
            effectiveQuoteBlock?.let { reason ->
                Text(
                    text = reason.userFacingMessageKo,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("recall-quote-disabled-reason"),
                )
            }
            SecondaryActionButton(
                label = "다음 대화에서도 사용",
                onClick = onOpenApproveDialog,
                enabled = effectiveApproveBlock == null,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("recall-action-approve-memory"),
            )
            effectiveApproveBlock?.let { reason ->
                Text(
                    text = reason.userFacingMessageKo,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("recall-approve-disabled-reason"),
                )
            }
        }
    }
}

@Composable
private fun ApprovePersistentMemoryDialog(
    source: OwnerItemSource,
    pinned: Boolean,
    isApproving: Boolean,
    onTogglePinned: (Boolean) -> Unit,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    NaraAlert(
        onDismissRequest = { if (!isApproving) onDismiss() },
        modifier = Modifier.testTag("recall-approve-dialog"),
        title = { Text("다음 대화에서도 사용 승인", modifier = Modifier.semantics { heading() }) },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Text(
                    text = "아래 원문을 이 프로젝트의 새 대화 첫 요청에만 한 번 참고 자료로 포함합니다. 언제든 설정에서 철회할 수 있습니다.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                )
                DsCard {
                    Text(
                        text = "범위: ${source.projectId ?: "미지정"} · ${source.visibilityLabelKo} · rev ${source.contentRevision}",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                    Text(
                        text = source.text,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                        modifier = Modifier.testTag("recall-approve-dialog-verbatim"),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "우선 포함(고정)",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                    DsSwitch(
                        checked = pinned,
                        onCheckedChange = onTogglePinned,
                        enabled = !isApproving,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = onConfirm,
                enabled = !isApproving,
                modifier = Modifier.testTag("recall-approve-confirm"),
            ) {
                Text(if (isApproving) "승인 중…" else "승인")
            }
        },
        dismissButton = {
            TextButton(
                onClick = onDismiss,
                enabled = !isApproving,
                modifier = Modifier.testTag("recall-approve-cancel"),
            ) {
                Text("취소")
            }
        },
    )
}

@Composable
internal fun ApprovedMemoriesRoute(
    host: HostProfile?,
    projects: List<RegisteredProject>,
    writable: Boolean,
    onBack: () -> Unit,
    onOpenPairing: () -> Unit,
    modifier: Modifier = Modifier,
    viewModel: ApprovedMemoriesViewModel = hiltViewModel(),
    onCloseSettings: (() -> Unit)? = null,
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val defaultProjectId = projects.firstOrNull()?.projectId
    LaunchedEffect(host?.id, host?.baseUrl, host?.scope, host?.pairedAtEpochMs, defaultProjectId) {
        viewModel.syncHost(host, defaultProjectId)
    }
    ApprovedMemoriesScreen(
        state = state,
        host = host,
        projects = projects,
        writable = writable,
        actions = viewModel.actions,
        onCloseSettings = onCloseSettings,
        onBack = onBack,
        onOpenPairing = onOpenPairing,
        modifier = modifier,
    )
}

@Composable
internal fun ApprovedMemoriesScreen(
    state: ApprovedMemoriesUiState,
    host: HostProfile?,
    projects: List<RegisteredProject>,
    writable: Boolean,
    actions: ApprovedMemoriesActions,
    onBack: () -> Unit,
    onOpenPairing: () -> Unit,
    modifier: Modifier = Modifier,
    onCloseSettings: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val memoryGate = ConversationRecallPolicy.evaluateApprovedRecallGate(
        capabilities = state.capabilities,
        isConnected = host != null,
        authExpired = state.capabilitiesError == ConversationRecallBlockReason.Unauthorized,
        scope = host?.scope,
    )
    SettingsLayerList(onCloseSettings, modifier, onBack, listModifier = Modifier.testTag("approved-memories-screen")) {
        item {
            ScreenTitle(
                text = "승인한 기억",
                subtitle = "새 대화 첫 요청에만 포함되는 승인 기억을 확인하고 철회합니다.",
            )
        }
        if (host == null) {
            item {
                NoticeBox(
                    title = "연결된 호스트가 없습니다",
                    body = "기기를 연결한 뒤 승인한 기억을 확인할 수 있습니다.",
                )
            }
            item {
                PrimaryActionButton("기기 연결", onOpenPairing, Modifier.fillMaxWidth())
            }
            return@SettingsLayerList
        }
        if (projects.isNotEmpty()) {
            item {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    FilterPill(
                        label = "전체 프로젝트",
                        selected = state.selectedProjectId == null,
                        onClick = { actions.onSelectProject(null) },
                    )
                    projects.forEach { project ->
                        FilterPill(
                            label = project.name,
                            selected = state.selectedProjectId == project.projectId,
                            onClick = { actions.onSelectProject(project.projectId) },
                        )
                    }
                }
            }
        }
        item {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                SecondaryActionButton(
                    label = if (state.isLoadingCapabilities || state.isLoadingMemories) "새로고침 중…" else "새로고침",
                    onClick = actions.onRefresh,
                    enabled = !state.isLoadingCapabilities && !state.isLoadingMemories,
                    modifier = Modifier.testTag("approved-memories-refresh"),
                )
            }
        }
        state.revokeNotice?.let { notice ->
            item {
                NoticeBox(
                    title = "철회 완료",
                    body = notice,
                    tone = NoticeTone.INFO,
                    modifier = Modifier.testTag("approved-memories-revoke-notice"),
                )
            }
        }
        state.revokeError?.let { error ->
            item {
                NoticeBox(
                    title = "철회하지 못했습니다",
                    body = error.userFacingMessageKo,
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("approved-memories-revoke-error"),
                )
            }
        }
        val effectiveWritable = writable && MobileScope.isMobileOwner(host.scope)
        val showMemoryList = state.memories.isNotEmpty() || memoryGate.isAllowed
        if (!effectiveWritable && showMemoryList) {
            item {
                val readonlyBody = if (!MobileScope.isMobileOwner(host.scope)) {
                    ConversationRecallBlockReason.Readonly.userFacingMessageKo
                } else {
                    "읽기 전용 상태에서는 승인한 기억을 철회하거나 변경할 수 없습니다."
                }
                NoticeBox(
                    title = "읽기 전용",
                    body = readonlyBody,
                    tone = NoticeTone.INFO,
                    modifier = Modifier.testTag("approved-memories-readonly-notice"),
                )
            }
        }
        if (state.capabilitiesError != null) {
            item {
                NoticeBox(
                    title = "기능 상태를 확인하지 못했습니다",
                    body = state.capabilitiesError.userFacingMessageKo,
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("approved-memories-capabilities-error"),
                )
            }
        } else if (!state.isLoadingCapabilities && !showMemoryList) {
            item {
                NoticeBox(
                    title = "승인한 기억을 사용할 수 없어요",
                    body = memoryGate.blockReason?.userFacingMessageKo ?: "서버에서 지원하지 않습니다.",
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("approved-memories-gate-blocked"),
                )
            }
        } else {
            state.memoriesError?.let { error ->
                item {
                    NoticeBox(
                        title = "기억 목록을 불러오지 못했습니다",
                        body = error.userFacingMessageKo,
                        tone = NoticeTone.DANGER,
                        modifier = Modifier.testTag("approved-memories-list-error"),
                    )
                }
            }
            state.nextSessionPlan?.let { plan ->
                item {
                    DsCard(modifier = Modifier.testTag("approved-memories-next-plan")) {
                        Text(
                            text = "다음 새 대화 적용 예정: ${plan.memoryIds.size}건 · ${plan.totalBytes}바이트",
                            style = MaterialTheme.typography.titleSmall,
                            color = tokens.fg,
                        )
                        if (plan.skipped.isNotEmpty()) {
                            Text(
                                text = "제외됨: " + plan.skipped.joinToString(", ") { "${it.memoryId}(${it.reasonLabelKo})" },
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.fg3,
                            )
                        }
                    }
                }
            }
            if (!state.isLoadingMemories && state.memories.isEmpty() && state.memoriesError == null) {
                item {
                    EmptyStateCard(
                        title = "승인한 기억이 없어요",
                        body = "대화에서 원문을 확인하고 '다음 대화에서도 사용'을 승인하면 여기에 표시됩니다.",
                        modifier = Modifier.testTag("approved-memories-empty"),
                    )
                }
            }
            items(state.memories.size, key = { "mem-${state.memories[it].memoryId}" }) { idx ->
                val memory = state.memories[idx]
                ApprovedMemoryRowCard(
                    memory = memory,
                    writable = effectiveWritable,
                    verifiedSource = state.verifiedSourceByMemoryId[memory.memoryId],
                    sourceError = state.sourceErrorByMemoryId[memory.memoryId],
                    isLoadingSource = memory.memoryId in state.loadingSourceMemoryIds,
                    isRevoking = state.isRevoking && state.pendingRevokeMemory?.memoryId == memory.memoryId,
                    onInspectSource = { actions.onInspectSource(memory) },
                    onRequestRevoke = { actions.onRequestRevoke(memory) },
                )
            }
        }
        item { SectionLabel("회상 감사 기록 (원문 미포함)") }
        if (state.auditError != null) {
            item {
                NoticeBox(
                    title = "감사 기록을 불러오지 못했습니다",
                    body = state.auditError.userFacingMessageKo,
                    tone = NoticeTone.INFO,
                    modifier = Modifier.testTag("approved-memories-audit-error"),
                )
            }
        } else if (state.auditEntries.isEmpty() && !state.isLoadingAudit) {
            item {
                Text(
                    text = "기록된 회상 감사 항목이 없습니다.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("approved-memories-audit-empty"),
                )
            }
        } else {
            items(state.auditEntries.size, key = { "audit-${state.auditEntries[it].auditId}" }) { idx ->
                val entry = state.auditEntries[idx]
                DsCard(modifier = Modifier.testTag("approved-memories-audit-${entry.auditId}")) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        StatusPill(
                            text = entry.decisionLabelKo,
                            tone = when (entry.decision.lowercase()) {
                                "allow" -> StatusTone.DONE
                                "revoke", "invalidate" -> StatusTone.NEEDS
                                else -> StatusTone.FAILED
                            },
                        )
                        Text(
                            text = entry.actionLabelKo,
                            style = MaterialTheme.typography.titleSmall,
                            color = tokens.fg,
                        )
                        entry.reasonCode?.takeIf { it.isNotBlank() }?.let { reason ->
                            MonoTag(ConversationRecallPolicy.skippedReasonLabelKo(reason))
                        }
                    }
                    val idParts = listOfNotNull(
                        entry.memoryId?.let { "memory=$it" },
                        entry.sourceSessionId?.let { "src=$it" },
                        entry.sourceItemId?.let { "item=$it" },
                        entry.targetSessionId?.let { "target=$it" },
                    )
                    if (idParts.isNotEmpty()) {
                        Text(
                            text = idParts.joinToString(" · "),
                            style = MaterialTheme.typography.labelSmall,
                            fontFamily = FontFamily.Monospace,
                            color = tokens.fg3,
                        )
                    }
                    Text(
                        text = "${entry.actor} · ${entry.at}",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
            }
        }
    }

    val pendingRevoke = state.pendingRevokeMemory
    if (pendingRevoke != null) {
        NaraAlert(
            onDismissRequest = actions.onDismissRevokeDialog,
            modifier = Modifier.testTag("approved-memories-revoke-dialog"),
            title = { Text("승인한 기억 철회", modifier = Modifier.semantics { heading() }) },
            text = {
                Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                    Text(
                        "이 승인 기억(${pendingRevoke.memoryId})을 철회합니다. 원래 대화 기록은 유지되지만 이후 새 대화에는 포함되지 않습니다. 이미 외부로 전송된 요청은 회수되지 않습니다.",
                    )
                }
            },
            confirmButton = {
                TextButton(
                    onClick = actions.onConfirmRevoke,
                    enabled = !state.isRevoking,
                    modifier = Modifier.testTag("approved-memories-revoke-confirm"),
                ) {
                    Text(if (state.isRevoking) "철회 중…" else "철회")
                }
            },
            dismissButton = {
                TextButton(
                    onClick = actions.onDismissRevokeDialog,
                    enabled = !state.isRevoking,
                    modifier = Modifier.testTag("approved-memories-revoke-cancel"),
                ) {
                    Text("취소")
                }
            },
        )
    }
}

@Composable
private fun ApprovedMemoryRowCard(
    memory: RecallMemory,
    writable: Boolean,
    verifiedSource: OwnerItemSource?,
    sourceError: ConversationRecallBlockReason?,
    isLoadingSource: Boolean,
    isRevoking: Boolean,
    onInspectSource: () -> Unit,
    onRequestRevoke: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val statusTone = when (memory.status) {
        RecallMemoryStatus.ACTIVE -> StatusTone.DONE
        RecallMemoryStatus.REVOKED -> StatusTone.FAILED
        RecallMemoryStatus.SUPERSEDED -> StatusTone.IDLE
        RecallMemoryStatus.INVALIDATED -> StatusTone.NEEDS
        RecallMemoryStatus.UNKNOWN -> StatusTone.IDLE
    }
    DsCard(modifier = Modifier.testTag("approved-memory-card-${memory.memoryId}")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StatusPill(text = memory.status.labelKo, tone = statusTone)
            if (memory.pinned) MonoTag("고정")
            MonoTag(memory.visibilityLabelKo)
            memory.projectId?.takeIf { it.isNotBlank() }?.let { MonoTag(it) }
        }
        Text(
            text = "${memory.memoryId} · rev ${memory.contentRevision}",
            style = MaterialTheme.typography.bodySmall,
            fontFamily = FontFamily.Monospace,
            color = tokens.fg2,
        )
        Text(
            text = "승인자: ${memory.approvedBy} · 승인: ${memory.approvedAt}",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.fg3,
        )
        memory.statusReason?.takeIf { it.isNotBlank() }?.let { reason ->
            Text(
                text = "사유: ${ConversationRecallPolicy.skippedReasonLabelKo(reason)}",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
            )
        }
        verifiedSource?.let { src ->
            HorizontalDivider(color = tokens.line)
            SelectionContainer {
                Text(
                    text = src.text,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg,
                    modifier = Modifier.testTag("approved-memory-source-${memory.memoryId}"),
                )
            }
        }
        sourceError?.let { err ->
            NoticeBox(
                title = "원문 확인 실패",
                body = err.userFacingMessageKo,
                tone = NoticeTone.WARN,
            )
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            SecondaryActionButton(
                label = if (isLoadingSource) "확인 중…" else "원문 확인",
                onClick = onInspectSource,
                enabled = !isLoadingSource,
                modifier = Modifier
                    .weight(1f)
                    .testTag("approved-memory-inspect-${memory.memoryId}"),
            )
            if (memory.isActive) {
                SecondaryActionButton(
                    label = if (isRevoking) "철회 중…" else "철회",
                    onClick = onRequestRevoke,
                    enabled = writable && !isRevoking,
                    modifier = Modifier
                        .weight(1f)
                        .testTag("approved-memory-revoke-${memory.memoryId}"),
                )
            }
        }
        if (memory.isActive && !writable) {
            Text(
                text = "읽기 전용 상태에서는 철회할 수 없습니다.",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier.testTag("approved-memory-revoke-disabled-reason-${memory.memoryId}"),
            )
        }
    }
}
