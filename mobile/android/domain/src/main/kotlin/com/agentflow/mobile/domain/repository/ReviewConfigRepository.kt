package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ReviewAccountState
import com.agentflow.mobile.core.model.ReviewAttemptSignal
import com.agentflow.mobile.core.model.ReviewConfigError
import com.agentflow.mobile.core.model.ReviewConfigStatus
import com.agentflow.mobile.core.model.ReviewLimitWindow
import com.agentflow.mobile.core.model.ReviewPolicyDraft

data class ReviewProjectOption(val id: String, val name: String)

data class ReviewConfigOverview(
    val capabilityAvailable: Boolean,
    val capabilityReason: String?,
    val projects: List<ReviewProjectOption>,
    val attempts: Map<String, List<ReviewAttemptSignal>> = emptyMap(),
    val providers: ProviderDirectory = ProviderDirectory(),
)

data class ReviewConfigContext(
    val status: ReviewConfigStatus,
    val accounts: List<ReviewAccountState> = emptyList(),
    val windows: List<ReviewLimitWindow> = emptyList(),
)

sealed interface ReviewSaveOutcome {
    data class Saved(val status: ReviewConfigStatus) : ReviewSaveOutcome
    data class Rejected(val error: ReviewConfigError) : ReviewSaveOutcome
}

interface ReviewConfigRepository {
    suspend fun overview(host: HostProfile): Result<ReviewConfigOverview>
    suspend fun load(host: HostProfile, projectId: String, refresh: Boolean): Result<ReviewConfigContext>
    suspend fun save(host: HostProfile, projectId: String, draft: ReviewPolicyDraft): Result<ReviewSaveOutcome>
}
