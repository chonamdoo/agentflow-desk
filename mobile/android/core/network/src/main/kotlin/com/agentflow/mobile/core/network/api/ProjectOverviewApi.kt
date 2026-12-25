package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.interceptor.HostBinding
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton
import kotlinx.serialization.Serializable
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.GET
import retrofit2.http.Path
import retrofit2.http.Tag

@Serializable
data class ProjectGithubConnectionDto(val connected: Boolean, val message: String? = null)

@Serializable
data class ProjectGithubSyncDto(val lastSyncAt: String? = null, val lastError: String? = null)

@Serializable
data class ProjectGithubRowDto(val state: String)

@Serializable
data class ProjectIssueListDto(
    val connection: ProjectGithubConnectionDto,
    val sync: ProjectGithubSyncDto? = null,
    val issues: List<ProjectGithubRowDto>,
)

@Serializable
data class ProjectPullListDto(
    val connection: ProjectGithubConnectionDto,
    val sync: ProjectGithubSyncDto? = null,
    val prs: List<ProjectGithubRowDto>,
)

@Serializable
data class ProjectBotRowDto(
    val botId: String,
    val slug: String = "",
    val displayName: String = "",
    val role: String? = null,
    val state: String = "",
    val projectId: String? = null,
)

@Serializable
data class ProjectBotListDto(val bots: List<ProjectBotRowDto>)

interface ProjectOverviewApi {
    @GET("/api/projects/{id}/github/issues")
    suspend fun issues(@Tag host: HostBinding, @Path("id") id: String): Response<ProjectIssueListDto>

    @GET("/api/projects/{id}/github/prs")
    suspend fun pullRequests(@Tag host: HostBinding, @Path("id") id: String): Response<ProjectPullListDto>

    @GET("/api/bots")
    suspend fun bots(@Tag host: HostBinding): Response<ProjectBotListDto>
}

@Module
@InstallIn(SingletonComponent::class)
object ProjectOverviewNetworkModule {
    @Provides
    @Singleton
    fun provideProjectOverviewApi(retrofit: Retrofit): ProjectOverviewApi =
        retrofit.create(ProjectOverviewApi::class.java)
}
