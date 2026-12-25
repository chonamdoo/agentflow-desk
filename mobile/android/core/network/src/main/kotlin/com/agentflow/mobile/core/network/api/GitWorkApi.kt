package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import java.util.concurrent.TimeUnit
import kotlinx.serialization.Serializable
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.RequestBody
import okio.BufferedSink
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

@Serializable
data class GitCommitRequestDto(val message: String, val paths: List<String>?, val stageAll: Boolean)

@Serializable
data class GitCommitResponseDto(val sha: String = "")

@Serializable
data class GitPushRequestDto(val branch: String)

@Serializable
data class GitPushResponseDto(val remote: String = "", val branch: String? = null)

@Serializable
data class PullChecksDto(
    val state: String = "none",
    val total: Int = 0,
    val passed: Int = 0,
    val failed: Int = 0,
    val pending: Int = 0,
)

@Serializable
data class PullReviewDto(val author: String? = null, val state: String = "")

@Serializable
data class PullFileDto(val path: String, val additions: Int = 0, val deletions: Int = 0)

@Serializable
data class PullRequestDto(
    val id: String,
    val number: Int,
    val title: String = "",
    val state: String = "",
    val headBranch: String = "",
    val baseBranch: String = "",
    val headSha: String? = null,
    val checks: PullChecksDto = PullChecksDto(),
    val reviewDecision: String = "none",
    val reviews: List<PullReviewDto> = emptyList(),
    val mergeable: String = "unknown",
    val linkedIssues: List<Int> = emptyList(),
    val additions: Int = 0,
    val deletions: Int = 0,
    val changedFiles: Int = 0,
    val files: List<PullFileDto> = emptyList(),
)

@Serializable
data class GithubConnectionDto(val connected: Boolean = false, val message: String? = null)

@Serializable
data class SessionGithubDto(val connection: GithubConnectionDto = GithubConnectionDto(), val pr: PullRequestDto? = null)

@Serializable
class GithubSyncRequestDto

@Serializable
data class GithubSyncResponseDto(val ok: Boolean = false)

@Serializable
data class MergePullRequestDto(val method: String, val sha: String? = null)

@Serializable
data class MergePullResponseDto(val merged: Boolean = false)

interface GitWorkApi {
    @POST("/api/sessions/{id}/diff")
    suspend fun diff(@Tag host: HostBinding, @Path("id") session: String, @Body body: DiffRequestDto): Response<DiffResultDto>

    @POST("/api/sessions/{id}/git/commit")
    suspend fun commit(@Tag host: HostBinding, @Path("id") session: String, @Body body: GitCommitRequestDto): Response<GitCommitResponseDto>

    @POST("/api/sessions/{id}/git/push")
    suspend fun push(@Tag host: HostBinding, @Path("id") session: String, @Body body: GitPushRequestDto): Response<GitPushResponseDto>

    @POST("/api/projects/{id}/github/sync")
    suspend fun sync(@Tag host: HostBinding, @Path("id") project: String, @Body body: GithubSyncRequestDto): Response<GithubSyncResponseDto>

    @GET("/api/sessions/{id}/github")
    suspend fun github(@Tag host: HostBinding, @Path("id") session: String): Response<SessionGithubDto>

    @GET("/api/prs/{id}")
    suspend fun pull(@Tag host: HostBinding, @Path("id") pull: String): Response<PullRequestDto>

    @POST("/api/prs/{id}/merge")
    suspend fun merge(@Tag host: HostBinding, @Path("id") pull: String, @Body body: MergePullRequestDto): Response<MergePullResponseDto>
}

private const val READ_TIMEOUT_SECONDS = 180L
private const val HTTP_UNAUTHORIZED = 401
private const val HTTP_BAD_GATEWAY = 502
private const val ERROR_PEEK_BYTES = 64L * 1024
private const val GITHUB_LOGIN_CODE = "\"gh_unauthenticated\""

private class SentOnceBody(private val body: RequestBody) : RequestBody() {
    override fun contentType() = body.contentType()

    override fun contentLength() = body.contentLength()

    override fun writeTo(sink: BufferedSink) = body.writeTo(sink)

    override fun isOneShot() = true
}

private val sendOnce = Interceptor { chain ->
    val request = chain.request()
    val body = request.body
    chain.proceed(if (body == null) request else request.newBuilder().method(request.method, SentOnceBody(body)).build())
}

private val keepPairingWhenGithubIsSignedOut = Interceptor { chain ->
    val response = chain.proceed(chain.request())
    if (response.code == HTTP_UNAUTHORIZED && GITHUB_LOGIN_CODE in response.peekBody(ERROR_PEEK_BYTES).string()) {
        response.newBuilder().code(HTTP_BAD_GATEWAY).build()
    } else {
        response
    }
}

internal fun gitWorkApi(retrofit: Retrofit): GitWorkApi {
    val client = (retrofit.callFactory() as OkHttpClient).newBuilder()
        .readTimeout(READ_TIMEOUT_SECONDS, TimeUnit.SECONDS)
        .addInterceptor(keepPairingWhenGithubIsSignedOut)
        .addInterceptor(sendOnce)
        .build()
    return retrofit.newBuilder().client(client).build().create(GitWorkApi::class.java)
}
