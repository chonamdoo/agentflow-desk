package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.interceptor.HostBinding
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Singleton
import okhttp3.RequestBody
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.Body
import retrofit2.http.POST
import retrofit2.http.Tag

interface ThinkApi {
    @POST("/api/sessions")
    suspend fun start(@Tag host: HostBinding, @Body body: RequestBody): Response<SessionResultDto>
}

@Module
@InstallIn(SingletonComponent::class)
object ThinkNetworkModule {
    @Provides
    @Singleton
    fun provideThinkApi(retrofit: Retrofit): ThinkApi = retrofit.create(ThinkApi::class.java)
}
