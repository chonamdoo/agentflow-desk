package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile

sealed interface ProjectGithubCount {
    data class NotConnected(val reason: String?, val previous: Counted? = null) : ProjectGithubCount
    data object NeverSynced : ProjectGithubCount
    data class SyncFailed(val reason: String) : ProjectGithubCount
    data class Counted(
        val open: Int,
        val atLeast: Boolean,
        val syncFailed: Boolean,
        val syncedAt: String? = null,
    ) : ProjectGithubCount
}

data class ProjectBot(val botId: String, val name: String, val role: String?, val state: String)

interface ProjectOverviewRepository {
    suspend fun openIssues(host: HostProfile, projectId: String, repositoryKnown: Boolean): Result<ProjectGithubCount>
    suspend fun openPulls(host: HostProfile, projectId: String, repositoryKnown: Boolean): Result<ProjectGithubCount>
    suspend fun bots(host: HostProfile, projectId: String): Result<List<ProjectBot>>
}
