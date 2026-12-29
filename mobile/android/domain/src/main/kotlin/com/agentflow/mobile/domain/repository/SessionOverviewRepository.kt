package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionOverviewData

interface SessionOverviewRepository {
    suspend fun loadOverview(
        host: HostProfile,
        sessionId: String,
        previous: SessionOverviewData? = null,
    ): Result<SessionOverviewData>

    suspend fun loadArtifactPreview(
        host: HostProfile,
        artifact: SessionArtifactSummary,
    ): Result<SessionArtifactPreview> =
        Result.failure(UnsupportedOperationException("미리보기를 지원하지 않아요."))
}
