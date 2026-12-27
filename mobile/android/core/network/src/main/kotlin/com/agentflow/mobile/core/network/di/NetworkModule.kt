package com.agentflow.mobile.core.network.di

import android.content.Context
import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.network.api.AccountManagementApi
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.api.LiveSurfaceApi
import com.agentflow.mobile.core.network.api.OutboundSendApi
import com.agentflow.mobile.core.network.api.WorktreeConflictApi
import com.agentflow.mobile.core.network.api.PersonalAssistApi
import com.agentflow.mobile.core.network.api.SecretRequestApi
import com.agentflow.mobile.core.network.api.SessionWorkItemsApi
import com.agentflow.mobile.core.network.api.ReplyStyleApi
import com.agentflow.mobile.core.network.api.ReviewConfigApi
import com.agentflow.mobile.core.network.api.SwarmBatchApi
import com.agentflow.mobile.core.network.api.WorkspaceApi
import com.agentflow.mobile.core.network.api.UnauthenticatedAgentFlowApiService
import com.agentflow.mobile.core.network.api.createOutboundSendApi
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.RealtimeConnectionIdStore
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.realtime.LiveSurfaceWsClient
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import java.io.File
import java.util.concurrent.TimeUnit
import javax.inject.Qualifier
import javax.inject.Singleton
import kotlinx.serialization.json.Json
import okhttp3.Cache
import okhttp3.ConnectionPool
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.ResponseBody.Companion.toResponseBody
import retrofit2.Retrofit
import retrofit2.converter.kotlinx.serialization.asConverterFactory

@Qualifier
@Retention(AnnotationRetention.BINARY)
annotation class UnauthenticatedClient

@Module
@InstallIn(SingletonComponent::class)
object NetworkModule {

    @Provides
    @Singleton
    fun provideJson(): Json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
        explicitNulls = false
        coerceInputValues = true
    }

    @Provides
    @Singleton
    @UnauthenticatedClient
    fun provideUnauthenticatedOkHttpClient(): OkHttpClient = OkHttpClient.Builder()
        .connectionPool(ConnectionPool(0, 1, TimeUnit.MILLISECONDS))
        .retryOnConnectionFailure(false)
        .followRedirects(false)
        .followSslRedirects(false)
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(90, TimeUnit.SECONDS)
        .build()

    const val HTTP_CACHE_DIR_NAME: String = "af_http_cache"
    const val HTTP_CACHE_SIZE_BYTES: Long = 10L * 1024L * 1024L

    @Provides
    @Singleton
    fun provideHttpCache(
        @ApplicationContext context: Context,
    ): Cache = createHttpCache(File(context.cacheDir, HTTP_CACHE_DIR_NAME), HTTP_CACHE_SIZE_BYTES)

    internal fun createHttpCache(
        directory: File,
        maxSizeBytes: Long = HTTP_CACHE_SIZE_BYTES,
    ): Cache = Cache(directory, maxSizeBytes)

    fun provideOkHttpClient(
        dynamicHostInterceptor: DynamicHostInterceptor,
    ): OkHttpClient = buildOkHttpClient(dynamicHostInterceptor = dynamicHostInterceptor, httpCache = null)

    @Provides
    @Singleton
    fun provideOkHttpClient(
        dynamicHostInterceptor: DynamicHostInterceptor,
        httpCache: Cache,
    ): OkHttpClient = buildOkHttpClient(dynamicHostInterceptor = dynamicHostInterceptor, httpCache = httpCache)

    internal fun buildOkHttpClient(
        dynamicHostInterceptor: DynamicHostInterceptor,
        httpCache: Cache?,
    ): OkHttpClient = OkHttpClient.Builder()
        .apply {
            if (httpCache != null) {
                cache(httpCache)
            }
        }
        .addInterceptor(dynamicHostInterceptor)
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(90, TimeUnit.SECONDS)
        .build()
        .also { client ->
            dynamicHostInterceptor.bindConnectionEviction {
                client.connectionPool.evictAll()
                runCatching { httpCache?.evictAll() }
            }
        }

    @Provides
    @Singleton
    fun provideRetrofit(
        okHttpClient: OkHttpClient,
        json: Json,
    ): Retrofit = Retrofit.Builder()
        .baseUrl(DynamicHostInterceptor.PLACEHOLDER_BASE_URL)
        .client(okHttpClient)
        .addConverterFactory(A2UiBlockConverterFactory(json))
        .addConverterFactory(json.asConverterFactory("application/json".toMediaType()))
        .build()

    @Provides
    @Singleton
    fun provideApiService(retrofit: Retrofit): AgentFlowApiService =
        retrofit.create(AgentFlowApiService::class.java)

    @Provides
    @Singleton
    fun provideUnauthenticatedApiService(
        @UnauthenticatedClient okHttpClient: OkHttpClient,
        json: Json,
    ): UnauthenticatedAgentFlowApiService = Retrofit.Builder()
        .baseUrl(DynamicHostInterceptor.PLACEHOLDER_BASE_URL)
        .client(okHttpClient)
        .addConverterFactory(json.asConverterFactory("application/json".toMediaType()))
        .build()
        .create(UnauthenticatedAgentFlowApiService::class.java)

    @Provides
    @Singleton
    fun provideWorkspaceApi(retrofit: Retrofit): WorkspaceApi = retrofit.create(WorkspaceApi::class.java)

    @Provides
    @Singleton
    fun provideReplyStyleApi(retrofit: Retrofit): ReplyStyleApi {
        val client = (retrofit.callFactory() as OkHttpClient).newBuilder()
            .addInterceptor { chain ->
                val response = chain.proceed(chain.request())
                if (response.code in setOf(401, 403, 503)) {
                    response.close()
                    response.newBuilder().body("".toResponseBody()).build()
                } else {
                    response
                }
            }
            .build()
        return retrofit.newBuilder().client(client).build().create(ReplyStyleApi::class.java)
    }

    @Provides
    @Singleton
    fun provideReviewConfigApi(retrofit: Retrofit): ReviewConfigApi = retrofit.create(ReviewConfigApi::class.java)

    @Provides
    @Singleton
    fun provideSessionWorkItemsApi(retrofit: Retrofit): SessionWorkItemsApi =
        retrofit.create(SessionWorkItemsApi::class.java)

    @Provides
    @Singleton
    fun provideSecretRequestApi(retrofit: Retrofit): SecretRequestApi =
        retrofit.create(SecretRequestApi::class.java)

    @Provides
    @Singleton
    fun provideSwarmBatchApi(retrofit: Retrofit): SwarmBatchApi =
        retrofit.create(SwarmBatchApi::class.java)

    @Provides
    @Singleton
    fun providePersonalAssistApi(retrofit: Retrofit): PersonalAssistApi =
        retrofit.create(PersonalAssistApi::class.java)

    @Provides
    @Singleton
    fun provideOutboundSendApi(retrofit: Retrofit, okHttpClient: OkHttpClient): OutboundSendApi =
        createOutboundSendApi(retrofit, okHttpClient)

    @Provides
    @Singleton
    fun provideBotParityApi(retrofit: Retrofit): BotParityApi =
        retrofit.create(BotParityApi::class.java)

    @Provides
    @Singleton
    fun provideAccountManagementApi(retrofit: Retrofit): AccountManagementApi =
        retrofit.create(AccountManagementApi::class.java)

    @Provides
    @Singleton
    fun provideWorktreeConflictApi(retrofit: Retrofit): WorktreeConflictApi =
        retrofit.create(WorktreeConflictApi::class.java)

    @Provides
    @Singleton
    fun provideAgUiSseClient(okHttpClient: OkHttpClient): AgUiSseClient =
        AgUiSseClient(okHttpClient)

    @Provides
    @Singleton
    fun provideDeskRealtimeClient(
        okHttpClient: OkHttpClient,
        connectionIdStore: RealtimeConnectionIdStore,
    ): DeskRealtimeClient =
        DeskRealtimeClient(
            httpClient = okHttpClient,
            connectionIdStore = connectionIdStore,
        )

    @Provides
    @Singleton
    fun provideLiveSurfaceApi(retrofit: Retrofit): LiveSurfaceApi =
        retrofit.create(LiveSurfaceApi::class.java)

    @Provides
    @Singleton
    fun provideLiveSurfaceWsClient(okHttpClient: OkHttpClient): LiveSurfaceWsClient =
        LiveSurfaceWsClient(httpClient = okHttpClient)
}
