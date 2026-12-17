package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.serialization.Serializable
import retrofit2.Response
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Query
import retrofit2.http.Tag

@Serializable
data class ReplyStyleIdentity(val accountId: String, val deviceId: String) {
    val valid: Boolean get() = identifier.matches(accountId) && identifier.matches(deviceId)

    private companion object {
        val identifier = Regex("[A-Za-z0-9._:-]{1,128}")
    }
}

@Serializable
data class ReplyStyleAccount(val accountId: String)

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
}
