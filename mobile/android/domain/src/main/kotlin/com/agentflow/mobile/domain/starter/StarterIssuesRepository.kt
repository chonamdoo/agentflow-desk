package com.agentflow.mobile.domain.starter

import com.agentflow.mobile.core.model.StarterIssueRevalidationResult
import com.agentflow.mobile.core.model.StarterIssuesListResult

interface StarterIssuesRepository {
    suspend fun listStarterIssues(
        projectId: String,
        limit: Int = StarterIssuesListResult.DEFAULT_LIMIT,
    ): StarterIssuesListResult

    suspend fun revalidateStarterIssue(
        projectId: String,
        number: Long,
        expectedRepo: String? = null,
        forSend: Boolean = false,
    ): StarterIssueRevalidationResult
}
