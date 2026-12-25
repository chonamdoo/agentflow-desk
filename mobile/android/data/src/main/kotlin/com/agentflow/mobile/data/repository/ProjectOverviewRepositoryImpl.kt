package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.network.api.ProjectGithubConnectionDto
import com.agentflow.mobile.core.network.api.ProjectGithubRowDto
import com.agentflow.mobile.core.network.api.ProjectGithubSyncDto
import com.agentflow.mobile.core.network.api.ProjectOverviewApi
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ProjectBot
import com.agentflow.mobile.domain.repository.ProjectGithubCount
import com.agentflow.mobile.domain.repository.ProjectOverviewRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.serialization.json.Json

private const val GITHUB_SYNC_WINDOW = 100
private val openIssueStates = setOf("open")
private val openPullStates = setOf("open", "draft")

@Singleton
class ProjectOverviewRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: ProjectOverviewApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : ProjectOverviewRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun openIssues(
        host: HostProfile,
        projectId: String,
        repositoryKnown: Boolean,
    ): Result<ProjectGithubCount> = guard.execute(host) { binding ->
        val body = guard.unwrap(api.issues(binding, projectId), "이슈를 읽지 못했습니다")
        githubCount(body.connection, body.sync, body.issues, openIssueStates, repositoryKnown)
    }

    override suspend fun openPulls(
        host: HostProfile,
        projectId: String,
        repositoryKnown: Boolean,
    ): Result<ProjectGithubCount> = guard.execute(host) { binding ->
        val body = guard.unwrap(api.pullRequests(binding, projectId), "PR을 읽지 못했습니다")
        githubCount(body.connection, body.sync, body.prs, openPullStates, repositoryKnown)
    }

    override suspend fun bots(host: HostProfile, projectId: String): Result<List<ProjectBot>> =
        guard.execute(host) { binding ->
            guard.unwrap(api.bots(binding), "담당 봇을 읽지 못했습니다").bots
                .filter { it.projectId == projectId && !it.state.equals("archived", ignoreCase = true) }
                .map { bot ->
                    ProjectBot(
                        botId = bot.botId,
                        name = bot.displayName.ifBlank { bot.slug.ifBlank { bot.botId } },
                        role = bot.role?.takeIf { it.isNotBlank() },
                        state = bot.state,
                    )
                }
        }

    private fun githubCount(
        connection: ProjectGithubConnectionDto,
        sync: ProjectGithubSyncDto?,
        rows: List<ProjectGithubRowDto>,
        openStates: Set<String>,
        repositoryKnown: Boolean,
    ): ProjectGithubCount {
        if (!connection.connected) return ProjectGithubCount.NotConnected(connection.message)
        val synced = sync?.lastSyncAt != null
        val failure = sync?.lastError?.takeIf { it.isNotBlank() }
        if (rows.isEmpty() && !synced) {
            return when {
                !repositoryKnown -> ProjectGithubCount.NotConnected(null)
                failure != null -> ProjectGithubCount.SyncFailed(failure)
                else -> ProjectGithubCount.NeverSynced
            }
        }
        val counted = ProjectGithubCount.Counted(
            open = rows.count { it.state in openStates },
            atLeast = !synced || rows.size >= GITHUB_SYNC_WINDOW,
            syncFailed = failure != null,
            syncedAt = sync?.lastSyncAt,
        )
        return if (!repositoryKnown) {
            ProjectGithubCount.NotConnected(null, previous = counted)
        } else {
            counted
        }
    }
}

@Module
@InstallIn(SingletonComponent::class)
abstract class ProjectOverviewDataModule {
    @Binds
    abstract fun bindProjectOverviewRepository(impl: ProjectOverviewRepositoryImpl): ProjectOverviewRepository
}
