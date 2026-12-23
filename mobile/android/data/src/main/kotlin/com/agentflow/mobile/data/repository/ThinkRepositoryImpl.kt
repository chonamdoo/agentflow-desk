package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.network.api.ThinkApi
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.ThinkRepository
import com.agentflow.mobile.domain.repository.ThinkStart
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject
import okhttp3.MediaType
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okio.BufferedSink

private val unansweredCodes = setOf("network_error", "invalid_response", "empty_response", "host_changed")

private class SentOnce(private val body: RequestBody) : RequestBody() {
    override fun contentType(): MediaType? = body.contentType()

    override fun contentLength(): Long = body.contentLength()

    override fun isOneShot(): Boolean = true

    override fun writeTo(sink: BufferedSink) = body.writeTo(sink)
}

private fun thinkBody(text: String): RequestBody = SentOnce(
    buildJsonObject {
        put("role", "agent")
        put("sessionMode", "ideation")
        put("lens", "free_brainstorm")
        putJsonObject("input") { put("text", text) }
    }.toString().toRequestBody("application/json".toMediaType()),
)

@Singleton
class ThinkRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: ThinkApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : ThinkRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun start(host: HostProfile, text: String): ThinkStart =
        guard.execute(host, write = true) { binding ->
            guard.unwrap(api.start(binding, thinkBody(text)), "대화를 만들지 못했습니다").session.id
        }.fold(
            onSuccess = { id -> if (id.isBlank()) ThinkStart.NoAnswer else ThinkStart.Started(id) },
            onFailure = { error ->
                if (error is ParityFailureException && (error.code in unansweredCodes || (error.httpStatus ?: 0) >= 500)) {
                    ThinkStart.NoAnswer
                } else {
                    ThinkStart.Refused(error.message.orEmpty())
                }
            },
        )
}

@Module
@InstallIn(SingletonComponent::class)
abstract class ThinkDataModule {
    @Binds
    abstract fun bindThinkRepository(impl: ThinkRepositoryImpl): ThinkRepository
}
