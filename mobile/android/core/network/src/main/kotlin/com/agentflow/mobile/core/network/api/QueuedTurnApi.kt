package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.interceptor.HostBinding
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton
import kotlinx.serialization.json.JsonObject
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.DELETE
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

interface QueuedTurnApi {
    @DELETE("/api/sessions/{id}/queue/{messageId}")
    suspend fun delete(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
        @Path("messageId") messageId: String,
    ): Response<JsonObject>

    @POST("/api/sessions/{id}/queue/{messageId}/send-now")
    suspend fun sendNow(
        @Tag host: HostBinding,
        @Path("id") sessionId: String,
        @Path("messageId") messageId: String,
    ): Response<JsonObject>
}

@Module
@InstallIn(SingletonComponent::class)
object QueuedTurnNetworkModule {
    @Provides
    @Singleton
    fun provideQueuedTurnApi(retrofit: Retrofit): QueuedTurnApi = retrofit.create(QueuedTurnApi::class.java)
}
