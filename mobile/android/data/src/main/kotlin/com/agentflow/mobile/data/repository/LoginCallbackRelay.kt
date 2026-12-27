package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.LoginCallbackRelayRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import dagger.Module
import dagger.Provides
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.http.Body
import retrofit2.http.POST
import retrofit2.http.Path
import retrofit2.http.Tag

interface LoginCallbackRelayApi {
    @POST("/api/provider-accounts/login-sessions/{attemptId}/callback")
    suspend fun relay(
        @Tag host: HostBinding,
        @Path("attemptId") attemptId: String,
        @Body body: JsonObject,
    ): Response<JsonObject>
}

@Singleton
class LoginCallbackRelayRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: LoginCallbackRelayApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : LoginCallbackRelayRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun relay(host: HostProfile, attemptId: String, pasted: String): Result<Unit> =
        guard.execute(host, write = true) { binding ->
            val body = relayBody(pasted)
                ?: throw ParityFailureException("invalid_callback_input", "붙여넣은 주소나 코드가 없어요.")
            guard.unwrap(
                api.relay(binding, requireCleanId(attemptId, "로그인 시도"), body),
                "컴퓨터로 전달하지 못했어요",
            )
            Unit
        }

}

internal fun relayBody(pasted: String): JsonObject? {
    val value = pasted.trim()
    if (value.isEmpty()) return null
    val key = when {
        value.startsWith("http://", ignoreCase = true) || value.startsWith("https://", ignoreCase = true) -> "callbackUrl"
        value.startsWith("?") ||
            value.startsWith("code=", ignoreCase = true) ||
            value.startsWith("state=", ignoreCase = true) ||
            value.contains("&code=", ignoreCase = true) ||
            value.contains("&state=", ignoreCase = true) -> "query"
        else -> "code"
    }
    return buildJsonObject { put(key, value) }
}

@Module
@InstallIn(SingletonComponent::class)
object LoginCallbackRelayModule {
    @Provides
    @Singleton
    fun provideLoginCallbackRelayApi(retrofit: Retrofit): LoginCallbackRelayApi =
        retrofit.create(LoginCallbackRelayApi::class.java)

    @Provides
    @Singleton
    fun provideLoginCallbackRelayRepository(
        implementation: LoginCallbackRelayRepositoryImpl,
    ): LoginCallbackRelayRepository = implementation
}
