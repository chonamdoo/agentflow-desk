package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.Serializable
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Query
import retrofit2.http.Tag

@Serializable
data class ReplyStyleIdentity(val accountId: String, val deviceId: String) {
    val valid: Boolean get() = identifier.matches(accountId) && identifier.matches(deviceId)

    companion object {
        private val identifier = Regex("[A-Za-z0-9._:-]{1,128}")

        fun validRequestId(id: String): Boolean = identifier.matches(id) && id != "." && id != ".."
    }
}

@Serializable
data class ReplyStyleAccount(val accountId: String, val exampleId: String? = null)

@Serializable
data class CreatePersonalDraft(val clientRequestId: String, val input: String)

@Serializable
data class CreatedPersonalDraft(val requestId: String, val draft: String)

@Serializable
class ApplyPersonalStyle

@Serializable
data class StyledPersonalReply(val requestId: String, val styledDraft: String)

@Serializable
data class SaveReplyStyleExample(val accountId: String, val text: String)

@Serializable
data class SavedReplyStyleExample(val example: ReplyStyleAccount)

@Serializable
data class RevokedReplyStyle(val revoked: Boolean)

@Serializable
data class ReplyStyleResponse(val accountId: String, val styleActive: Boolean, val examples: List<ReplyStyleAccount>) {
    fun matches(identity: ReplyStyleIdentity) = identity.valid && accountId == identity.accountId &&
        styleActive == examples.isNotEmpty() && examples.size <= 10 && examples.all { it.accountId == accountId }
}

interface ReplyStyleApi {
    @GET("/api/personal-assist/context")
    suspend fun context(@Tag binding: HostBinding): Response<ReplyStyleIdentity>

    @GET("/api/personal-assist/style")
    suspend fun style(@Tag binding: HostBinding, @Query("accountId") account: String): Response<ReplyStyleResponse>

    @POST("/api/personal-assist/style/examples")
    suspend fun save(@Tag binding: HostBinding, @Body request: SaveReplyStyleExample): Response<SavedReplyStyleExample>

    @POST("/api/personal-assist/style/revoke")
    suspend fun revoke(@Tag binding: HostBinding, @Body request: ReplyStyleAccount): Response<RevokedReplyStyle>

    @POST("/api/personal-assist/drafts")
    suspend fun createDraft(@Tag binding: HostBinding, @Body request: CreatePersonalDraft): Response<CreatedPersonalDraft>

    @POST("/api/personal-assist/drafts/{requestId}/apply-style")
    suspend fun applyStyle(
        @Tag binding: HostBinding,
        @Path("requestId") requestId: String,
        @Body request: ApplyPersonalStyle,
    ): Response<StyledPersonalReply>
}
