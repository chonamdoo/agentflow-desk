package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SecretRequest
import com.agentflow.mobile.core.model.SecretRequestAnswer
import com.agentflow.mobile.core.model.SecretRequestCopy
import com.agentflow.mobile.core.model.SecretRequestField
import com.agentflow.mobile.core.model.SecretRequestStatus
import com.agentflow.mobile.core.model.TailscaleHostValidator
import com.agentflow.mobile.core.network.api.SecretRequestAnswerBodyDto
import com.agentflow.mobile.core.network.api.SecretRequestAnswerDto
import com.agentflow.mobile.core.network.api.SecretRequestApi
import com.agentflow.mobile.core.network.api.SecretRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SecretRequestRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.time.OffsetDateTime
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json

@Singleton
class SecretRequestRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: SecretRequestApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : SecretRequestRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun list(host: HostProfile, sessionId: String): Result<List<SecretRequest>> =
        guard.execute(host) { binding ->
            val cleanSession = requireCleanId(sessionId, "세션")
            guard.unwrap(api.list(binding, cleanSession), SecretRequestCopy.LOAD_FAILED)
                .secretRequests
                .mapNotNull { mapRequest(it, cleanSession) }
        }

    override suspend fun answer(
        host: HostProfile,
        sessionId: String,
        requestId: String,
        answer: SecretRequestAnswer,
    ): Result<SecretRequestStatus> = guard.execute(host, write = true) { binding ->
        val cleanSession = requireCleanId(sessionId, "세션")
        val cleanRequest = requireCleanId(requestId, "비밀 값 요청")
        if (answer is SecretRequestAnswer.Save && !TailscaleHostValidator.isSecureForBearer(host.baseUrl)) {
            throw ParityFailureException(INSECURE_TRANSPORT, SecretRequestCopy.answerFailure(INSECURE_TRANSPORT))
        }
        val (body, expected) = when (answer) {
            is SecretRequestAnswer.Save -> SecretRequestAnswerDto("save", answer.values) to SecretRequestStatus.SAVED
            SecretRequestAnswer.Decline -> SecretRequestAnswerDto("decline") to SecretRequestStatus.DECLINED
        }
        val receipt = guard.unwrap(
            api.answer(binding, cleanSession, cleanRequest, SecretRequestAnswerBodyDto(body)),
            SecretRequestCopy.NOT_SAVED,
        )
        if (SecretRequestStatus.fromWire(receipt.status) != expected) {
            throw ParityFailureException("invalid_response", SecretRequestCopy.answerFailure("invalid_response"))
        }
        expected
    }

    private fun mapRequest(dto: SecretRequestDto, sessionId: String): SecretRequest? {
        val status = SecretRequestStatus.fromWire(dto.status) ?: return null
        if (dto.templateId != HOST_TEMPLATE_ID || dto.sessionId != sessionId) return null
        if (dto.requestId.isBlank() || dto.fields.isEmpty()) return null
        return SecretRequest(
            requestId = dto.requestId,
            sessionId = dto.sessionId,
            status = status,
            label = dto.label,
            reason = dto.reason,
            url = dto.url?.takeIf { it.startsWith("https://", ignoreCase = true) },
            fields = dto.fields.map {
                SecretRequestField(it.name, it.label, it.placeholder, it.secret, it.optional)
            }.toImmutableList(),
            createdAtEpochMs = runCatching { OffsetDateTime.parse(dto.createdAt).toInstant().toEpochMilli() }.getOrDefault(0L),
        )
    }

    private companion object {
        const val HOST_TEMPLATE_ID = "af.secret.request"
        const val INSECURE_TRANSPORT = "insecure_transport"
    }
}
