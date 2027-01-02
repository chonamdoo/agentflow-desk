package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.serverErrorReasonKo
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
import java.net.URI
import java.nio.charset.StandardCharsets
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

object LoginCallbackRelayPolicy {
    const val UNSHIP_TRIGGER: String =
        "Remove LoginCallbackRelay once all supported providers support relay-free mobile login without pasting localhost callback URLs."
    const val MAX_INPUT_BYTES: Int = 4096
    const val MAX_CODE_BYTES: Int = 2048

    val isClassBDisabled: Boolean
        get() = isDisabledInEnv(System.getenv("AFDESK_B_OFF"), System.getenv("AF_B_OFF"))

    fun isDisabledInEnv(afdeskBOff: String?, afBOff: String? = null): Boolean =
        afdeskBOff?.trim() == "1" || afBOff?.trim() == "1"
}

internal sealed interface RelayBodyParseResult {
    data class Valid(val body: JsonObject) : RelayBodyParseResult
    data class Invalid(val code: String, val messageKo: String) : RelayBodyParseResult
}

interface LoginCallbackRelayApi {
    @POST("/api/provider-accounts/login-sessions/{attemptId}/callback")
    suspend fun relay(
        @Tag host: HostBinding,
        @Path("attemptId") attemptId: String,
        @Body body: JsonObject,
    ): Response<JsonObject>
}

@Singleton
class LoginCallbackRelayRepositoryImpl constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: LoginCallbackRelayApi,
    sessionExpiry: SessionExpiry,
    json: Json,
    private val isDisabled: () -> Boolean,
) : LoginCallbackRelayRepository {

    @Inject
    constructor(
        profiles: HostConnectionRepository,
        registry: ActiveHostRegistry,
        api: LoginCallbackRelayApi,
        sessionExpiry: SessionExpiry,
        json: Json,
    ) : this(
        profiles = profiles,
        registry = registry,
        api = api,
        sessionExpiry = sessionExpiry,
        json = json,
        isDisabled = { LoginCallbackRelayPolicy.isClassBDisabled },
    )

    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun relay(host: HostProfile, attemptId: String, pasted: String): Result<Unit> =
        guard.execute(host, write = true) { binding ->
            if (isDisabled()) {
                throw ParityFailureException(
                    "feature_disabled",
                    serverErrorReasonKo("feature_disabled")
                        ?: "연결된 컴퓨터에서 붙여넣기 로그인이 꺼져 있어요. 컴퓨터에서 로그인해 주세요.",
                )
            }
            val parsed = parseRelayBody(pasted)
            val body = when (parsed) {
                is RelayBodyParseResult.Valid -> parsed.body
                is RelayBodyParseResult.Invalid -> throw ParityFailureException(parsed.code, parsed.messageKo)
            }
            guard.unwrap(
                api.relay(binding, requireCleanId(attemptId, "로그인 시도"), body),
                "컴퓨터로 전달하지 못했어요",
            )
            Unit
        }
}

internal fun parseRelayBody(pasted: String): RelayBodyParseResult {
    val value = pasted.trim()
    if (value.isEmpty()) {
        return RelayBodyParseResult.Invalid("invalid_callback_input", "붙여넣은 주소나 코드가 없어요.")
    }
    val utf8Bytes = value.toByteArray(StandardCharsets.UTF_8).size
    if (utf8Bytes > LoginCallbackRelayPolicy.MAX_INPUT_BYTES) {
        return RelayBodyParseResult.Invalid(
            "invalid_callback_input",
            serverErrorReasonKo("invalid_callback_input")
                ?: "브라우저 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요.",
        )
    }
    if (value.any { it.isWhitespace() || it.isISOControl() || it == '\\' || it == '\u0000' }) {
        return RelayBodyParseResult.Invalid(
            "invalid_callback_input",
            serverErrorReasonKo("invalid_callback_input")
                ?: "브라우저 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요.",
        )
    }
    val lowered = value.lowercase()
    if (lowered.startsWith("localhost:") || lowered.startsWith("127.0.0.1:")) {
        return parseLoopbackCallbackUrl("http://$value")
    }
    if (lowered.contains("://")) {
        return parseLoopbackCallbackUrl(value)
    }
    if (value.startsWith("?") ||
        lowered.startsWith("code=") ||
        lowered.startsWith("state=") ||
        lowered.contains("&code=") ||
        lowered.contains("&state=")
    ) {
        return RelayBodyParseResult.Valid(buildJsonObject { put("query", value) })
    }
    if (utf8Bytes > LoginCallbackRelayPolicy.MAX_CODE_BYTES) {
        return RelayBodyParseResult.Invalid(
            "invalid_callback_input",
            serverErrorReasonKo("invalid_callback_input")
                ?: "브라우저 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요.",
        )
    }
    return RelayBodyParseResult.Valid(buildJsonObject { put("code", value) })
}

private fun parseLoopbackCallbackUrl(address: String): RelayBodyParseResult {
    if (address.contains('#')) {
        return RelayBodyParseResult.Invalid(
            "invalid_callback_input",
            serverErrorReasonKo("invalid_callback_input")
                ?: "브라우저 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요.",
        )
    }
    val uri = runCatching { URI(address) }.getOrNull()
        ?: return RelayBodyParseResult.Invalid(
            "invalid_callback_input",
            serverErrorReasonKo("invalid_callback_input")
                ?: "브라우저 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요.",
        )
    val scheme = uri.scheme?.lowercase().orEmpty()
    if (scheme != "http") {
        return RelayBodyParseResult.Invalid(
            "callback_scheme_forbidden",
            serverErrorReasonKo("callback_scheme_forbidden")
                ?: "http://localhost 또는 http://127.0.0.1 주소만 붙여넣을 수 있어요.",
        )
    }
    if (uri.rawUserInfo != null || uri.rawFragment != null) {
        return RelayBodyParseResult.Invalid(
            "invalid_callback_input",
            serverErrorReasonKo("invalid_callback_input")
                ?: "브라우저 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요.",
        )
    }
    val host = uri.host?.lowercase().orEmpty()
    if (host != "localhost" && host != "127.0.0.1") {
        return RelayBodyParseResult.Invalid(
            "callback_host_forbidden",
            serverErrorReasonKo("callback_host_forbidden")
                ?: "localhost 또는 127.0.0.1 주소만 붙여넣을 수 있어요.",
        )
    }
    val port = uri.port
    if (port !in 1..65535) {
        return RelayBodyParseResult.Invalid(
            "invalid_callback_input",
            serverErrorReasonKo("invalid_callback_input")
                ?: "브라우저 주소창의 localhost 주소나 코드를 그대로 붙여넣어 주세요.",
        )
    }
    return RelayBodyParseResult.Valid(buildJsonObject { put("callbackUrl", address) })
}

internal fun relayBody(pasted: String): JsonObject? =
    (parseRelayBody(pasted) as? RelayBodyParseResult.Valid)?.body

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
