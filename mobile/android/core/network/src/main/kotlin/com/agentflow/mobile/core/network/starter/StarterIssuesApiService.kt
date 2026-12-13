package com.agentflow.mobile.core.network.starter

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
import retrofit2.http.Query
import retrofit2.http.Tag

@Serializable
data class StarterIssueItemDto(
    val repo: String = "",
    val number: Long = 0L,
    val title: String = "",
    val state: String = "",
    val reasonKind: String = "",
    val lastActivityAt: String = "",
    val latestSessionId: String? = null,
    val latestSessionTitle: String? = null,
    val linkedSessionCount: Int = 0,
    val linkSource: String = "session",
)

@Serializable
data class StarterIssuesListResponseDto(
    val status: String = "",
    val repo: String? = null,
    val syncedAt: String? = null,
    val staleAfterSec: Long = 900L,
    val items: List<StarterIssueItemDto> = emptyList(),
)

@Serializable
data class StarterIssueRevalidationResponseDto(
    val valid: Boolean = false,
    val status: String = "",
    val repo: String? = null,
    val number: Long = 0L,
    val syncedAt: String? = null,
    val staleAfterSec: Long = 900L,
    val item: StarterIssueItemDto? = null,
)

interface StarterIssuesApiService {
    @GET("api/projects/{projectId}/starter-issues")
    suspend fun listStarterIssues(
        @Path("projectId") projectId: String,
        @Query("limit") limit: Int = 3,
        @Tag binding: HostBinding,
    ): Response<StarterIssuesListResponseDto>

    @GET("api/projects/{projectId}/starter-issues/{number}")
    suspend fun revalidateStarterIssue(
        @Path("projectId") projectId: String,
        @Path("number") number: Long,
        @Query("repo") repo: String? = null,
        @Query("forSend") forSend: Boolean? = null,
        @Tag binding: HostBinding,
    ): Response<StarterIssueRevalidationResponseDto>
}

@Module
@InstallIn(SingletonComponent::class)
object StarterIssuesNetworkModule {
    @Provides
    @Singleton
    fun provideStarterIssuesApiService(retrofit: Retrofit): StarterIssuesApiService =
        retrofit.create(StarterIssuesApiService::class.java)
}
