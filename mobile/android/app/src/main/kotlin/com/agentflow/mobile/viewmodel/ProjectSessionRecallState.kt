package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.AttachedQuoteDraft
import com.agentflow.mobile.core.model.ConversationRecallBlockReason
import com.agentflow.mobile.core.model.ConversationRecallCapabilities
import com.agentflow.mobile.core.model.OwnerItemSource
import com.agentflow.mobile.core.model.OwnerTranscriptSearchHit
import com.agentflow.mobile.core.model.RecallMemory
import com.agentflow.mobile.core.model.RecallNextSessionPlan
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf

@Immutable
data class ProjectSessionRecallUiState(
    val capabilities: ConversationRecallCapabilities? = null,
    val capabilitiesError: ConversationRecallBlockReason? = null,
    val isLoadingCapabilities: Boolean = false,
    val isSearchSheetOpen: Boolean = false,
    val searchQuery: String = "",
    val searchRoleFilter: String? = null,
    val includeArchived: Boolean = true,
    val isSearching: Boolean = false,
    val searchHits: ImmutableList<OwnerTranscriptSearchHit> = persistentListOf(),
    val searchNextCursor: String? = null,
    val hasSearchedOnce: Boolean = false,
    val searchError: ConversationRecallBlockReason? = null,
    val inspectedHit: OwnerTranscriptSearchHit? = null,
    val inspectedSource: OwnerItemSource? = null,
    val isLoadingSource: Boolean = false,
    val sourceError: ConversationRecallBlockReason? = null,
    val isApproveDialogOpen: Boolean = false,
    val approvePinned: Boolean = false,
    val isApprovingMemory: Boolean = false,
    val approveNotice: String? = null,
    val approveError: ConversationRecallBlockReason? = null,
    val attachedQuotes: ImmutableList<AttachedQuoteDraft> = persistentListOf(),
    val isVerifyingForSend: Boolean = false,
    val sendBlockReason: ConversationRecallBlockReason? = null,
    val nextSessionMemories: ImmutableList<RecallMemory> = persistentListOf(),
    val nextSessionPlan: RecallNextSessionPlan? = null,
    val excludedMemoryIds: ImmutableSet<String> = persistentSetOf(),
    val isLoadingMemories: Boolean = false,
    val isLoadedMemoriesOnce: Boolean = false,
    val loadedMemoriesProjectId: String? = null,
    val memoriesError: ConversationRecallBlockReason? = null,
    val pendingRevokeMemory: RecallMemory? = null,
    val revokingMemoryId: String? = null,
    val memoryNotice: String? = null,
) {
    val activePlannedMemoryIds: List<String>
        get() = nextSessionPlan?.memoryIds.orEmpty().filterNot { it in excludedMemoryIds }
}

@Immutable
data class ProjectSessionRecallActions(
    val onOpenSearchSheet: () -> Unit = {},
    val onDismissSearchSheet: () -> Unit = {},
    val onEditSearchQuery: (String) -> Unit = {},
    val onSelectSearchRole: (String?) -> Unit = {},
    val onToggleIncludeArchived: (Boolean) -> Unit = {},
    val onSubmitSearch: () -> Unit = {},
    val onLoadMoreSearch: () -> Unit = {},
    val onInspectHit: (OwnerTranscriptSearchHit) -> Unit = {},
    val onCloseSourceDetail: () -> Unit = {},
    val onAttachQuoteOnce: (OwnerItemSource) -> Unit = {},
    val onRemoveAttachedQuote: (sessionId: String, itemId: String) -> Unit = { _, _ -> },
    val onOpenApproveDialog: () -> Unit = {},
    val onDismissApproveDialog: () -> Unit = {},
    val onToggleApprovePinned: (Boolean) -> Unit = {},
    val onConfirmApproveMemory: () -> Unit = {},
    val onToggleExcludeMemory: (memoryId: String) -> Unit = {},
    val onRequestRevokeMemory: (RecallMemory) -> Unit = {},
    val onDismissRevokeMemoryDialog: () -> Unit = {},
    val onConfirmRevokeMemory: () -> Unit = {},
    val onRefreshMemories: () -> Unit = {},
    val onDismissSendBlock: () -> Unit = {},
    val onDismissNotice: () -> Unit = {},
)
